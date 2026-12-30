//! The original game behind a project, including games installed before we kept it.

use anyhow::Result;
use heronite_data::library::metadata_key;
use heronite_data::models::{CollectionGameMetadata, LocalGameMeta, LocalMetaFile, MetadataFile, RecompInfo};
use heronite_data::sideload::RECOMP_SOURCE;
use heronite_data::{json_store, AppPaths, CollectionGame, DataPaths, Library};
use heronite_metadata::{merge, record, review, ArtKind};

use crate::{installed, Catalog, Recomp};

fn info(project: &str, recomp: Option<&Recomp>) -> RecompInfo {
    let mut info = RecompInfo { project: project.into(), ..Default::default() };
    if let Some(r) = recomp {
        info.game = r.game.trim().into();
        if crate::console_short(&r.console).is_some() {
            info.console = crate::console_name(&r.console).into();
        }
        info.about = r.about.trim().into();
    }
    info
}

fn needs_lookup(meta: &LocalGameMeta, next: &RecompInfo) -> bool {
    meta.recomp.as_deref().is_none_or(|old| old.game != next.game || old.console != next.console)
}

pub(crate) fn save_info(paths: &DataPaths, app: &str, recomp: &Recomp) -> Result<()> {
    json_store::update::<LocalMetaFile, _>(&paths.local_meta(), |file| {
        if let Some(meta) = file.games.get_mut(app) {
            let next = info(&recomp.name, Some(recomp));
            if meta.source == RECOMP_SOURCE {
                if next.game.is_empty() && meta.recomp.is_some() {
                    return Ok(());
                }
                if needs_lookup(meta, &next) {
                    reset_matches(paths, &[metadata_key("sideload", app)])?;
                }
            }
            meta.source = RECOMP_SOURCE.into();
            meta.recomp = Some(Box::new(next));
        }
        Ok(())
    })
}

/// Older versions also saved the project's pictures as store metadata.
/// Free those fields for matched art without touching the installed pictures.
pub fn upgrade_library(lib: &Library) -> Result<bool> {
    let duplicate = |g: &CollectionGame, md: &CollectionGameMetadata, kind: ArtKind| {
        let project = if kind == ArtKind::Cover { &g.game.art_square } else { &g.game.art_cover };
        md.field_sources.get(kind.as_str()).is_some_and(|s| s == "store")
            && !record::is_by_hand(md, kind.as_str())
            && project.as_deref().is_some_and(|url| !url.is_empty() && Some(url) == kind.of_record(md))
    };
    let mut missing = false;
    let mut copies = Vec::new();
    for g in &lib.games {
        if !g.meta.as_ref().is_some_and(|m| m.source == RECOMP_SOURCE) {
            continue;
        }
        missing |= g.recomp().is_none();
        for kind in [ArtKind::Cover, ArtKind::Hero] {
            if g.metadata.as_deref().is_some_and(|md| duplicate(g, md, kind)) {
                copies.push((g, kind));
            }
        }
    }
    let upgraded = missing && sync_library(&lib.paths, None)?;
    if copies.is_empty() {
        return Ok(upgraded);
    }
    json_store::update_if_changed::<MetadataFile, _>(&lib.paths.metadata(), |file| {
        for (g, kind) in copies {
            let Some(md) = file.games.get_mut(&g.metadata_key()).filter(|md| duplicate(g, md, kind)) else { continue };
            merge::clear_field(md, kind.as_str());
            md.field_sources.shift_remove(kind.as_str());
            md.fetched_at = None;
        }
        Ok(true)
    })
}

/// Backfill older entries by catalogue id, never by name. Without a catalogue
/// use the disk cache only, and only when an entry needs upgrading.
pub fn sync_library(paths: &DataPaths, catalog: Option<&Catalog>) -> Result<bool> {
    let records = installed::all(paths);
    if records.is_empty() {
        return Ok(false);
    }
    let overlay: LocalMetaFile = json_store::read(&paths.local_meta())?;
    let mut changes = Vec::new();
    let cached = std::cell::OnceCell::new();
    for record in records {
        let Some(meta) = overlay.games.get(&record.app_name).filter(|m| m.source == RECOMP_SOURCE) else { continue };
        if catalog.is_none() && meta.recomp.is_some() {
            continue;
        }
        let catalog = catalog.unwrap_or_else(|| cached.get_or_init(|| Catalog::from_cache(&AppPaths::for_data(paths))));
        let found = catalog.find(&record.from).or_else(|| catalog.of_project(&record.repo));
        if meta.recomp.is_some() && found.is_none_or(|r| r.game.is_empty()) {
            continue;
        }
        let next = info(&record.name, found);
        if meta.recomp.as_deref() != Some(&next) {
            changes.push((record.app_name, meta.recomp.clone(), next));
        }
    }
    if changes.is_empty() {
        return Ok(false);
    }
    json_store::update::<LocalMetaFile, _>(&paths.local_meta(), |file| {
        let mut reset = Vec::new();
        for (app, was, next) in changes {
            let Some(meta) = file.games.get_mut(&app).filter(|m| m.source == RECOMP_SOURCE && m.recomp == was) else { continue };
            if needs_lookup(meta, &next) {
                reset.push(metadata_key("sideload", &app));
            }
            meta.recomp = Some(Box::new(next));
        }
        reset_matches(paths, &reset)?;
        Ok(true)
    })
}

/// Forget automatic matches made with the wrong identity. Keep user choices,
/// including pinned providers, locks, notes, artwork and custom names.
fn reset_matches(paths: &DataPaths, keys: &[String]) -> Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    if paths.metadata_review().exists() {
        review::update(paths, |file| {
            for key in keys {
                file.games.shift_remove(key);
            }
            Ok(())
        })?;
    }
    json_store::update_if_changed::<MetadataFile, _>(&paths.metadata(), |file| {
        for key in keys {
            let Some(md) = file.games.get_mut(key) else { continue };
            let pins = record::pinned_ids(md);
            for field in heronite_data::settings::ALL_FIELDS {
                if md.field_sources.get(field).is_some_and(|s| s != "store" && !pins.contains_key(s)) && !record::is_by_hand(md, field) {
                    merge::clear_field(md, field);
                    md.field_sources.shift_remove(field);
                }
            }
            for (source, matched) in record::source_matches(md) {
                if !matched.pinned {
                    record::drop_link(md, &source);
                    if pins.is_empty() && !record::is_by_hand(md, "websites") {
                        md.websites.clear();
                    }
                }
            }
            if !pins.contains_key("steam") {
                md.extra.remove(heronite_metadata::steam::HEADER_URL);
                md.extra.remove(heronite_data::art::STEAM_CAPSULE_KEY);
            }
            md.extra.remove(merge::AGE_CHECKED);
            md.fetched_at = None;
            md.fetch_error = None;
        }
        Ok(())
    })
}
