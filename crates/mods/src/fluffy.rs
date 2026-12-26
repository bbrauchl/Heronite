//! Fluffy package metadata and independent overlay layers for its selectable parts.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fsutil::{entries, extension, find_ci};
use crate::games::normalize_title;
use crate::model::{ModEntry, ModList};
use crate::paths::GameDirs;

/// FMM titles supported by this integration. Keep detection tied to a game
/// identity since unrelated games can also ship a file called modinfo.ini.
pub fn supported(steam_id: Option<&str>, title: &str) -> bool {
    const GAMES: &[(&str, &str)] = &[
        ("1446780", "Monster Hunter Rise"),
        ("2246340", "Monster Hunter Wilds"),
        ("883710", "Resident Evil 2"),
        ("952060", "Resident Evil 3"),
        ("2050650", "Resident Evil 4"),
        ("21690", "Resident Evil 5"),
        ("221040", "Resident Evil 6"),
        ("418370", "Resident Evil 7 Biohazard"),
        ("1196590", "Resident Evil Village"),
        ("3764200", "Resident Evil Requiem"),
        ("601150", "Devil May Cry 5"),
        ("2054970", "Dragon's Dogma 2"),
        ("1364780", "Street Fighter 6"),
        ("2527390", "Dead Rising Deluxe Remaster"),
        ("2510710", "Kunitsu-Gami: Path of the Goddess"),
    ];
    if let Some(steam_id) = steam_id.filter(|id| !id.is_empty()) {
        return GAMES.iter().any(|(id, _)| steam_id == *id);
    }
    let title = normalize_title(title);
    GAMES.iter().any(|(_, name)| title == normalize_title(name))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Part {
    /// Archive-relative folder, stable across reinstallations.
    pub key: String,
    pub name: String,
    pub author: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub homepage: Option<String>,
    pub categories: Vec<String>,
    pub addon_for: Option<String>,
    pub bundle: Option<String>,
    pub requirements: Vec<String>,
    pub dummy: bool,
    pub enabled: bool,
    #[serde(skip_serializing_if = "menu_priority_is_default")]
    pub menu_priority: i32,
    /// Order within one archive. The last part switched on takes precedence.
    pub priority: u64,
    pub screenshot: Option<String>,
    pub dll_overrides: Vec<String>,
}

fn menu_priority_is_default(priority: &i32) -> bool {
    *priority == 0
}

impl Part {
    pub fn preview(&self, dirs: &GameDirs, id: &str, index: usize) -> Option<PathBuf> {
        let ext = self.screenshot.as_deref().filter(|ext| preview_format(ext))?;
        Some(part_dir(&dirs.mod_dir(id), index).join(format!("preview.{ext}")))
    }
}

#[derive(Debug)]
pub struct SourcePart {
    pub(crate) part: Part,
    pub(crate) preview: Option<PathBuf>,
    pub(crate) payload: Payload,
}

#[derive(Debug)]
pub(crate) enum Payload {
    /// A screenshot without modinfo.ini does not specify where files go.
    Automatic,
    Relative {
        root: PathBuf,
        entries: Vec<String>,
    },
}

pub(crate) fn part_dir(mod_dir: &Path, index: usize) -> PathBuf {
    mod_dir.join(".fluffy").join(index.to_string())
}

fn preview_format(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "bmp" | "tga")
}

fn metadata(root: &Path, file: &str) -> std::io::Result<(Part, Option<String>)> {
    let mut source = Vec::new();
    fs::File::open(root.join(file))?.take(256 * 1024).read_to_end(&mut source)?;
    let text = crate::fomod::text::decode_text(&source);
    let mut part = Part::default();
    let mut screenshot = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with(['#', ';', '[']) {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim().to_ascii_lowercase().as_str() {
            "name" => part.name = value.into(),
            "author" => part.author = Some(value.into()),
            "version" => part.version = Some(value.into()),
            "description" => part.description = Some(value.replace("\\n", "\n")),
            "homepage" if value.starts_with("https://") || value.starts_with("http://") => part.homepage = Some(value.into()),
            "category" => part.categories.push(value.into()),
            "addonfor" => part.addon_for = Some(value.into()),
            "nameasbundle" => part.bundle = Some(value.into()),
            "requirement" | "requires" => part.requirements.push(value.into()),
            "dummymod" => part.dummy = value.eq_ignore_ascii_case("true"),
            "menupriority" => part.menu_priority = value.parse().unwrap_or_default(),
            "screenshot" => screenshot = Some(value.to_string()),
            _ => {}
        }
    }
    Ok((part, screenshot))
}

fn preview_at(root: &Path, named: Option<&str>) -> Option<PathBuf> {
    named
        .into_iter()
        .chain(["screenshot.jpg", "screenshot.png"])
        .filter(|name| !name.contains(['/', '\\', ':']) && preview_format(&extension(name)))
        .find_map(|name| {
            let (actual, dir) = find_ci(root, name)?;
            let path = root.join(actual);
            (!dir && path.is_file()).then_some(path)
        })
}

fn metadata_roots(dir: &Path, depth: usize, found: &mut Vec<(PathBuf, String)>) {
    if let Some((name, false)) = find_ci(dir, "modinfo.ini") {
        found.push((dir.to_path_buf(), name));
    }
    if depth == 0 {
        return;
    }
    for (name, is_dir) in entries(dir) {
        if is_dir && !matches!(name.to_ascii_lowercase().as_str(), "natives" | "nativepc" | "reframework" | "pak_mods" | "fomod") {
            metadata_roots(&dir.join(name), depth - 1, found);
        }
    }
}

fn preview_only_root(root: &Path) -> Option<PathBuf> {
    let mut root = root.to_path_buf();
    for _ in 0..=6 {
        if preview_at(&root, None).is_some() {
            return Some(root);
        }
        let entries = entries(&root);
        let mut folders = entries.iter().filter(|(_, dir)| *dir);
        let (folder, _) = folders.next()?;
        if folders.next().is_some() || entries.iter().any(|(name, dir)| !dir && !name.to_ascii_lowercase().starts_with("readme")) {
            break;
        }
        if matches!(folder.to_ascii_lowercase().as_str(), "natives" | "reframework" | "nativepc" | "pak_mods") {
            break;
        }
        root.push(folder);
    }
    None
}

/// An archive can contain one mod, a wrapper, or several folders with
/// independent modinfo.ini files. Parts keep their own payloads and previews.
pub fn discover(archive: &Path, fallback_name: &str) -> std::io::Result<Vec<SourcePart>> {
    let mut roots = Vec::new();
    metadata_roots(archive, 6, &mut roots);
    if roots.is_empty() {
        if let Some(root) = preview_only_root(archive) {
            roots.push((root, String::new()));
        }
    }
    let mut parts = Vec::new();
    for (root, file) in &roots {
        let (mut part, named) = if file.is_empty() { (Part::default(), None) } else { metadata(root, file)? };
        part.key = root
            .strip_prefix(archive)
            .expect("package root is under the archive")
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        if part.name.is_empty() {
            part.name =
                if roots.len() == 1 { fallback_name.to_string() } else { root.file_name().unwrap_or_default().to_string_lossy().into() };
        }
        let preview = preview_at(root, named.as_deref());
        let payload = entries(root)
            .into_iter()
            .filter(|(name, is_dir)| {
                if *is_dir {
                    let path = root.join(name);
                    !roots.iter().any(|(other, _)| other.starts_with(&path)) && !name.eq_ignore_ascii_case("fomod")
                } else {
                    let lower = name.to_ascii_lowercase();
                    !lower.starts_with("readme")
                        && !matches!(lower.as_str(), "modinfo.ini" | "screenshot.jpg" | "screenshot.png")
                        && preview.as_ref().is_none_or(|path| path.file_name() != Some(name.as_ref()))
                }
            })
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        if !part.dummy && payload.is_empty() {
            continue;
        }
        part.enabled = roots.len() == 1 && part.addon_for.is_none() && part.bundle.is_none() && !part.dummy;
        let payload = if file.is_empty() { Payload::Automatic } else { Payload::Relative { root: root.clone(), entries: payload } };
        parts.push(SourcePart { part, preview, payload });
    }
    if !roots.is_empty() && parts.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "The Fluffy package has no installable files"));
    }
    Ok(parts)
}

pub fn select(entry: &mut ModEntry, key: &str, on: bool) -> bool {
    let Some(parts) = &mut entry.fluffy else { return false };
    let priority = parts.iter().map(|p| p.priority).max().unwrap_or_default().saturating_add(1);
    let Some(part) = parts.iter_mut().find(|p| p.key == key && !p.dummy) else { return false };
    let changed = part.enabled != on || (on && !entry.enabled);
    if on && !part.enabled {
        part.priority = priority;
    }
    part.enabled = on;
    if on {
        entry.enabled = true;
    }
    changed
}

#[derive(Clone, Copy)]
pub struct Layer<'a> {
    pub entry: &'a ModEntry,
    pub part: Option<(usize, &'a Part)>,
}

impl Layer<'_> {
    pub fn path(&self, dirs: &GameDirs) -> PathBuf {
        let root = dirs.mod_dir(&self.entry.id);
        self.part.map_or_else(|| root.clone(), |(index, _)| part_dir(&root, index).join("files"))
    }

    pub fn name(&self) -> &str {
        self.part.map_or(&self.entry.name, |(_, part)| &part.name)
    }

    pub fn dll_overrides(&self) -> &[String] {
        self.part.map_or(&self.entry.dll_overrides, |(_, part)| &part.dll_overrides)
    }
}

pub fn layers(entry: &ModEntry) -> impl Iterator<Item = Layer<'_>> {
    let plain = entry.fluffy.is_none().then_some(Layer { entry, part: None });
    plain
        .into_iter()
        .chain(entry.fluffy.iter().flatten().enumerate().filter(|(_, part)| !part.dummy).map(move |part| Layer { entry, part: Some(part) }))
}

/// Resolve requested parts starting with mods that have no unmet dependency.
/// Cycles cannot satisfy themselves. Keep the original overlay order.
pub fn enabled_layers(list: &ModList) -> Vec<Layer<'_>> {
    let mut paused_downloads = HashSet::new();
    let mut paused_parts = HashSet::new();
    if !list.paused_groups.is_empty() {
        for group in installed_groups(list, true) {
            if list.paused_groups.contains(&group.id()) {
                match group {
                    InstalledGroup::Downloads(downloads) => paused_downloads.extend(downloads.into_iter().map(|(_, entry)| &entry.id)),
                    InstalledGroup::Fluffy { options, .. } => {
                        paused_parts.extend(options.rows.into_iter().map(|row| (&row.entry.id, row.index)));
                    }
                }
            }
        }
    }
    let candidates: Vec<_> = list
        .mods
        .iter()
        .filter(|entry| entry.enabled && !paused_downloads.contains(&entry.id))
        .flat_map(layers)
        .filter(|layer| layer.part.is_none_or(|(index, part)| part.enabled && !paused_parts.contains(&(&layer.entry.id, index))))
        .collect();
    let mut active = vec![false; candidates.len()];
    let mut names = HashSet::new();
    loop {
        let mut changed = false;
        for (layer, selected) in candidates.iter().zip(&mut active) {
            if !*selected && layer.part.is_none_or(|(_, part)| part.requirements.iter().all(|name| names.contains(&name.to_lowercase()))) {
                names.insert(layer.name().to_lowercase());
                *selected = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut ordered: Vec<_> = candidates.into_iter().zip(active).filter_map(|(layer, active)| active.then_some(layer)).collect();
    for layers in ordered.chunk_by_mut(|a, b| a.entry.id == b.entry.id) {
        layers.sort_by_key(|layer| layer.part.map_or(0, |(_, part)| part.priority));
    }
    ordered
}

#[derive(Clone, Copy)]
pub struct OptionRow<'a> {
    pub entry: &'a ModEntry,
    pub position: usize,
    pub index: usize,
    pub part: &'a Part,
    pub depth: usize,
}

pub struct Group<'a> {
    pub name: &'a str,
    pub rows: Vec<OptionRow<'a>>,
    key: GroupKey<'a>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum GroupKey<'a> {
    Bundle(String),
    MissingParent(String),
    Parent(&'a str, &'a str),
    Package(&'a str),
}

impl Group<'_> {
    pub fn id(&self) -> String {
        self.key.id()
    }
}

impl GroupKey<'_> {
    fn id(&self) -> String {
        match self {
            GroupKey::Bundle(name) => format!("fluffy-bundle-{name}"),
            GroupKey::MissingParent(name) => format!("fluffy-missing-parent-{name}"),
            GroupKey::Parent(entry, part) => format!("fluffy-parent-{}-{entry}-{part}", entry.len()),
            GroupKey::Package(entry) => format!("fluffy-package-{entry}"),
        }
    }
}

/// Group add-ons under their original metadata names. Prefer a parent from
/// the same archive or Nexus project when multiple mods have the same name.
pub fn groups(list: &ModList) -> Vec<Group<'_>> {
    let options: Vec<_> = list
        .mods
        .iter()
        .enumerate()
        .flat_map(|(position, entry)| {
            entry.fluffy.iter().flatten().enumerate().map(move |(index, part)| OptionRow { entry, position, index, part, depth: 0 })
        })
        .collect();
    let projects: Vec<_> = list.mods.iter().map(|entry| entry.source.nexus_project()).collect();
    let names: Vec<_> = options.iter().map(|row| row.part.name.to_lowercase()).collect();
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, name) in names.iter().enumerate() {
        by_name.entry(name.clone()).or_default().push(i);
    }
    let parents: Vec<_> = options
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let mut candidates = by_name.get(&row.part.addon_for.as_ref()?.to_lowercase())?.iter().copied().filter(|&parent| parent != i);
            let first = candidates.next()?;
            let project = &projects[row.position];
            let score = |parent: usize| {
                let pos = options[parent].position;
                (pos == row.position, project.is_some() && &projects[pos] == project)
            };
            let mut best = Some(first);
            let mut best_score = score(first);
            for parent in candidates {
                let rank = score(parent);
                match rank.cmp(&best_score) {
                    std::cmp::Ordering::Greater => {
                        best = Some(parent);
                        best_score = rank;
                    }
                    std::cmp::Ordering::Equal => best = None,
                    std::cmp::Ordering::Less => {}
                }
            }
            best
        })
        .collect();
    let has_addons: HashSet<_> = parents.iter().filter_map(|&parent| parent).collect();
    let mut groups: Vec<Group<'_>> = Vec::new();
    let mut indices = HashMap::new();
    let mut tree_order = Vec::new();
    for (i, row) in options.iter().enumerate() {
        if row.part.dummy && !has_addons.contains(&i) {
            continue;
        }
        let mut ancestors = vec![i];
        while let Some(parent) = parents[*ancestors.last().unwrap()] {
            if ancestors.contains(&parent) {
                ancestors.truncate(1);
                break;
            }
            ancestors.push(parent);
        }
        ancestors.reverse();
        let root = options[ancestors[0]];
        let parent_key = GroupKey::Parent(&root.entry.id, &root.part.key);
        let (key, name) = if let Some(bundle) = &root.part.bundle {
            (GroupKey::Bundle(bundle.to_lowercase()), bundle.as_str())
        } else if let Some(parent) = &root.part.addon_for {
            (GroupKey::MissingParent(parent.to_lowercase()), parent.as_str())
        } else if has_addons.contains(&ancestors[0]) || (!list.paused_groups.is_empty() && list.paused_groups.contains(&parent_key.id())) {
            (parent_key, root.part.name.as_str())
        } else {
            let name = if root.entry.fluffy.as_ref().is_some_and(|parts| parts.len() > 1) { &root.entry.name } else { &root.part.name };
            (GroupKey::Package(&root.entry.id), name.as_str())
        };
        let group = *indices.entry(key).or_insert_with_key(|key| {
            groups.push(Group { name, rows: Vec::new(), key: key.clone() });
            groups.len() - 1
        });
        tree_order.push((group, OptionRow { depth: ancestors.len() - 1, ..*row }, ancestors));
    }
    // Sort siblings for display while walking each tree parent-first.
    let mut menu_order: Vec<_> = (0..options.len()).collect();
    menu_order.sort_by_key(|&i| (std::cmp::Reverse(options[i].part.menu_priority), &names[i]));
    let mut order = vec![0; options.len()];
    for (rank, option) in menu_order.into_iter().enumerate() {
        order[option] = rank;
    }
    tree_order.sort_by(|(a, _, path_a), (b, _, path_b)| {
        a.cmp(b).then_with(|| path_a.iter().map(|&i| order[i]).cmp(path_b.iter().map(|&i| order[i])))
    });
    for (group, row, _) in tree_order {
        groups[group].rows.push(row);
    }
    groups
}

pub type Download<'a> = (usize, &'a ModEntry);

pub enum InstalledGroup<'a> {
    Downloads(Vec<Download<'a>>),
    Fluffy { options: Group<'a>, downloads: Vec<Download<'a>> },
}

impl InstalledGroup<'_> {
    pub fn id(&self) -> String {
        match self {
            InstalledGroup::Fluffy { options, .. } => options.id(),
            InstalledGroup::Downloads(files) => {
                let first = files[0].1;
                match first.source.nexus_project() {
                    Some((domain, id)) => format!("nexus-project-{domain}-{id}"),
                    None => format!("download-{}", first.id),
                }
            }
        }
    }

    pub fn is_standalone(&self, list: &ModList) -> bool {
        matches!(self, InstalledGroup::Downloads(files) if files.len() == 1) && !list.paused_groups.contains(&self.id())
    }

    pub fn members(&self) -> Vec<Download<'_>> {
        match self {
            InstalledGroup::Downloads(files) => files.clone(),
            InstalledGroup::Fluffy { options, .. } => {
                let mut files: Vec<_> = options.rows.iter().map(|row| (row.position, row.entry)).collect();
                files.sort_by_key(|(position, _)| *position);
                files.dedup_by_key(|(position, _)| *position);
                files
            }
        }
    }

    pub fn name(&self) -> &str {
        match self {
            InstalledGroup::Downloads(files) => &files[0].1.name,
            InstalledGroup::Fluffy { options, .. } => options.name,
        }
    }
}

/// Author-defined menus take precedence. A file that contributes to several
/// menus has one set of download actions and a toggle in each relevant menu.
pub fn installed_groups(list: &ModList, supported: bool) -> Vec<InstalledGroup<'_>> {
    let mut groups = if supported { groups(list) } else { Vec::new() };
    let mut grouped_positions: HashSet<_> = groups
        .iter()
        .filter(|group| !matches!(group.key, GroupKey::Package(_)) || list.paused_groups.contains(&group.id()))
        .flat_map(|group| group.rows.iter().map(|row| row.position))
        .collect();
    let remaining = list.mods.iter().enumerate().filter(|(position, _)| !grouped_positions.contains(position));
    let mut result: Vec<_> = ModList::group_downloads(remaining, supported)
        .into_iter()
        .map(|downloads| (downloads[0].0, InstalledGroup::Downloads(downloads)))
        .collect();
    groups.retain(|group| group.rows.iter().any(|row| grouped_positions.contains(&row.position)));
    // Assign file actions to the author-defined menu before any loose options
    // that happen to come from the same archive.
    groups.sort_by_key(|group| matches!(group.key, GroupKey::Package(_)));
    for options in groups {
        let position = options.rows.iter().map(|row| row.position).min().expect("groups have at least one option");
        let mut downloads = options
            .rows
            .iter()
            .filter_map(|row| grouped_positions.remove(&row.position).then_some((row.position, row.entry)))
            .collect::<Vec<_>>();
        downloads.sort_by_key(|(position, _)| *position);
        result.push((position, InstalledGroup::Fluffy { options, downloads }));
    }
    result.sort_by_key(|(position, _)| *position);
    result.into_iter().map(|(_, group)| group).collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Preset {
    pub name: String,
    pub mods: BTreeMap<String, Selection>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub paused_groups: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Selection {
    pub enabled: bool,
    pub parts: Vec<String>,
}

impl Preset {
    pub fn capture(name: String, list: &ModList) -> Self {
        let mods = list
            .mods
            .iter()
            .map(|m| {
                let mut parts: Vec<_> = m.fluffy.iter().flatten().filter(|part| part.enabled).collect();
                parts.sort_by_key(|part| part.priority);
                let parts = parts.into_iter().map(|part| part.key.clone()).collect();
                (m.id.clone(), Selection { enabled: m.enabled, parts })
            })
            .collect();
        Self { name, mods, paused_groups: list.paused_groups.clone() }
    }

    pub fn apply(&self, list: &mut ModList) {
        list.paused_groups.clone_from(&self.paused_groups);
        for entry in &mut list.mods {
            let state = self.mods.get(&entry.id);
            entry.enabled = state.is_some_and(|s| s.enabled);
            for part in entry.fluffy.iter_mut().flatten() {
                let priority = state.and_then(|s| s.parts.iter().position(|key| key == &part.key));
                part.enabled = !part.dummy && priority.is_some();
                part.priority = priority.map_or(0, |index| index as u64 + 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_supported_games_get_the_fluffy_installer() {
        assert!(supported(Some("1446780"), "Custom title"));
        assert!(supported(Some("2246340"), "Monster Hunter Wilds"));
        assert!(supported(None, "MONSTER HUNTER RISE"));
        assert!(!supported(Some("582010"), "Monster Hunter: World"));
        assert!(!supported(Some("489830"), "Monster Hunter Rise"));
        assert!(!supported(None, "Stardew Valley"));
    }

    #[test]
    fn separately_imported_addons_share_a_group_but_do_not_require_the_parent() {
        let mut list = ModList::new("g", "Rise");
        let entry = |id: &str, part: Part| ModEntry { id: id.into(), enabled: true, fluffy: Some(vec![part]), ..Default::default() };
        list.mods.push(entry(
            "left",
            Part { name: "Left sleeve".into(), addon_for: Some("Costume".into()), enabled: true, ..Default::default() },
        ));
        list.mods.push(entry("main", Part { name: "Costume".into(), bundle: Some("Costume options".into()), ..Default::default() }));
        list.mods.push(entry(
            "trim",
            Part {
                name: "Trim".into(),
                addon_for: Some("Left sleeve".into()),
                requirements: vec!["Costume".into()],
                enabled: true,
                ..Default::default()
            },
        ));
        let groups = groups(&list);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Costume options");
        assert_eq!(
            groups[0].rows.iter().map(|row| (row.part.name.as_str(), row.depth)).collect::<Vec<_>>(),
            [("Costume", 0), ("Left sleeve", 1), ("Trim", 2)]
        );
        assert_eq!(enabled_layers(&list).iter().map(Layer::name).collect::<Vec<_>>(), ["Left sleeve"]);
        assert!(select(&mut list.mods[1], "", true));
        assert_eq!(enabled_layers(&list).iter().map(Layer::name).collect::<Vec<_>>(), ["Left sleeve", "Costume", "Trim"]);
    }

    #[test]
    fn installed_menus_follow_metadata_before_download_source() {
        use crate::model::ModSource;
        let bundled = |name: &str, bundle: &str| Part {
            key: name.into(),
            name: name.into(),
            bundle: Some(bundle.into()),
            enabled: true,
            ..Default::default()
        };
        let entry = |id: &str, file_id, parts: Vec<Part>| ModEntry {
            id: id.into(),
            name: id.into(),
            enabled: true,
            source: ModSource::Nexus { domain: "monsterhunterrise".into(), mod_id: 42, file_id },
            fluffy: (!parts.is_empty()).then_some(parts),
            ..Default::default()
        };
        let mut list = ModList::new("g", "Rise");
        list.mods = vec![
            entry("two menus", 1, vec![bundled("Blue", "Costumes"), bundled("Helmet", "Armor")]),
            ModEntry { id: "local".into(), enabled: true, fluffy: Some(vec![bundled("Black", "Costumes")]), ..Default::default() },
            entry("plain", 2, vec![]),
            entry("plain option", 3, vec![]),
        ];
        let groups = installed_groups(&list, true);
        let [InstalledGroup::Fluffy { options: costumes, downloads: costume_files }, InstalledGroup::Fluffy { options: armor, downloads: armor_files }, InstalledGroup::Downloads(plain_files)] =
            groups.as_slice()
        else {
            panic!("expected the two author-defined menus and the Nexus fallback");
        };
        assert_eq!(costumes.name, "Costumes");
        assert_eq!(costumes.rows.iter().map(|row| row.part.name.as_str()).collect::<Vec<_>>(), ["Black", "Blue"]);
        assert_eq!(armor.name, "Armor");
        assert_eq!(armor.rows[0].part.name, "Helmet");
        assert_eq!(costume_files.iter().map(|(_, entry)| entry.id.as_str()).collect::<Vec<_>>(), ["two menus", "local"]);
        assert!(armor_files.is_empty(), "every download has only one set of file actions");
        assert_eq!(plain_files.iter().map(|(_, entry)| entry.id.as_str()).collect::<Vec<_>>(), ["plain", "plain option"]);

        let costume_menu = groups[0].id();
        let download_menu = groups[2].id();
        let layers = |list: &ModList| enabled_layers(list).into_iter().map(|layer| layer.name().to_string()).collect::<Vec<_>>();
        let all_layers = layers(&list);
        list.paused_groups.extend([costume_menu, download_menu]);
        assert_eq!(layers(&list), ["Helmet"], "pausing a menu keeps other parts of the same archive active");
        let paused = Preset::capture("Paused".to_string(), &list);
        list.paused_groups.clear();
        assert_eq!(layers(&list), all_layers, "resuming restores the original overlay order and individual choices");
        paused.apply(&mut list);
        assert_eq!(layers(&list), ["Helmet"], "saved loadouts restore which groups were paused");
    }

    #[test]
    fn an_addon_uses_the_parent_from_its_project_when_names_collide() {
        use crate::model::ModSource;
        let entry = |id: &str, mod_id, file_id, part| ModEntry {
            id: id.into(),
            source: ModSource::Nexus { domain: "monsterhunterrise".into(), mod_id, file_id },
            fluffy: Some(vec![part]),
            ..Default::default()
        };
        let mut list = ModList::new("g", "Rise");
        let base = Part { name: "Costume".into(), ..Default::default() };
        list.mods = vec![
            entry("other", 1, 1, base.clone()),
            entry("base", 2, 1, base),
            entry("option", 2, 2, Part { name: "Sleeves".into(), addon_for: Some("Costume".into()), ..Default::default() }),
        ];
        let groups = installed_groups(&list, true);
        let [InstalledGroup::Downloads(other), InstalledGroup::Fluffy { options, .. }] = groups.as_slice() else {
            panic!("expected an independent download and an add-on menu");
        };
        assert_eq!(other[0].1.id, "other");
        assert_eq!(options.rows.iter().map(|row| (row.entry.id.as_str(), row.depth)).collect::<Vec<_>>(), [("base", 0), ("option", 1)]);
    }
}
