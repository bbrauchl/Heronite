//! Archives and folders into mods, in two phases: [`stage`] unpacks (so a
//! FOMOD installer can ask its questions), [`commit`] builds the mod folder.

mod place;
mod scan;
mod stage;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use heronite_i18n::tr;

use crate::fsutil::{entries, remove_any};
use crate::games::Profile;
use crate::model::{ModEntry, ModList};
use crate::paths::{safe_name, GameDirs};
use crate::store;
use place::components;
pub(crate) use scan::scan;

pub use scan::{exe_dirs, is_proxy_dll, proxy_dlls, PROXY_DLLS};
pub use stage::{find_fomod, stage, sweep, Source, Staged};

/// Normalizes a user-selected game-relative directory. `.` selects the game folder itself.
pub fn normalize_install_folder(path: &str) -> Result<String, String> {
    let invalid = || tr!("Choose a folder inside the game folder.").to_string();
    if path.starts_with(['/', '\\']) || path.contains([':', '*', '?', '"', '<', '>', '|']) || path.chars().any(char::is_control) {
        return Err(invalid());
    }
    let parts = components(path).map_err(|_| invalid())?;
    if parts.iter().any(|part| part.ends_with(['.', ' '])) {
        return Err(invalid());
    }
    Ok(if parts.is_empty() { ".".into() } else { parts.join("/") })
}

/// The installed mod's files do not line up with the game: none of its
/// top-level names is a folder or file of the game folder, the first folder
/// of the game's mod folder, a marker of the game's tree, `BepInEx` or a
/// proxy DLL next to an executable, so the game will most likely not see
/// them.
pub fn looks_misplaced(mod_dir: &Path, game_dir: &Path, profile: &Profile) -> bool {
    let top = entries(mod_dir);
    if top.is_empty() {
        return false;
    }
    let game: HashSet<String> = entries(game_dir).into_iter().map(|(n, _)| n.to_lowercase()).collect();
    let first = profile.mod_root.split('/').next().unwrap_or("").to_lowercase();
    // A proxy DLL at the mod's root is next to an executable when the game
    // folder has one.
    let exe_at_root = || exe_dirs(game_dir).iter().any(String::is_empty);
    let fits = |(name, is_dir): &(String, bool)| {
        let lower = name.to_lowercase();
        game.contains(&lower)
            || (!first.is_empty() && lower == first)
            || profile.markers.iter().any(|m| m.eq_ignore_ascii_case(name))
            || (*is_dir && lower == "bepinex")
            || (!is_dir && is_proxy_dll(name) && exe_at_root())
    };
    !top.iter().any(fits)
}

pub mod providers;
pub use providers::Plan;

pub struct InstallCtx<'a> {
    pub dirs: &'a GameDirs,
    /// The game's folder, read for the spelling of its folders; never written.
    pub game_dir: Option<&'a Path>,
    pub profile: &'a Profile,
}

/// Builds `mods/<id>` from `staged` and adds `entry` to the list (saved).
pub fn commit(
    ctx: &InstallCtx,
    list: &mut ModList,
    staged: &Staged,
    plan: Plan,
    mut entry: ModEntry,
    replace: Option<&str>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    entry.install_folder = entry.install_folder.as_deref().map(normalize_install_folder).transpose()?;
    let id = pick_id(list, &entry, replace);
    let mods_dir = ctx.dirs.mods_dir();
    let partial = mods_dir.join(format!("{id}.partial"));
    fs::create_dir_all(&mods_dir).map_err(|e| format!("{}: {e}", mods_dir.display()))?;
    remove_any(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    fs::create_dir(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;

    let previous = replace.and_then(|old| list.get(old)).or_else(|| list.get(&id));
    let seeds = spelling_seeds(ctx, list, &[replace.unwrap_or(""), &id]);
    let job = providers::Build { ctx, staged, into: &partial, seeds, cancel };
    let scanned = plan.build(job, &mut entry, previous);
    let found = match scanned {
        Ok(f) => f,
        Err(e) => {
            let _ = remove_any(&partial);
            return Err(e);
        }
    };

    entry.name = if entry.name.trim().is_empty() { id.clone() } else { entry.name.trim().to_string() };
    entry.id = id.clone();
    entry.installed_at = store::now_rfc3339();
    entry.files = found.files;
    entry.size = found.size;
    entry.plugins = found.plugins;
    entry.dll_overrides = found.dll_overrides;
    put_in_place(ctx.dirs, list, &partial, entry, replace)?;
    Ok(id)
}

fn pick_id(list: &ModList, entry: &ModEntry, replace: Option<&str>) -> String {
    let wanted = entry.id.trim();
    if !wanted.is_empty() {
        let id = safe_name(wanted);
        return if list.get(&id).is_none() || replace == Some(id.as_str()) { id } else { store::unique_id(list, wanted) };
    }
    match replace {
        Some(old) => old.to_string(),
        None => store::unique_id(list, &entry.name),
    }
}

fn spelling_seeds(ctx: &InstallCtx, list: &ModList, except: &[&str]) -> Vec<PathBuf> {
    let mods = list
        .mods
        .iter()
        .filter(|m| !except.contains(&m.id.as_str()))
        .flat_map(crate::layers::layers)
        .map(|layer| layer.path(ctx.dirs))
        .filter(|d| d.is_dir());
    ctx.game_dir.map(Path::to_path_buf).into_iter().chain(mods).collect()
}

pub fn entry_looks_misplaced(entry: &ModEntry, dirs: &GameDirs, game_dir: &Path, profile: &Profile) -> bool {
    if entry.components.is_some() {
        // The package specifies explicit game-relative paths, including
        // directories the game may only create once the mod is loaded.
        return false;
    }
    let mut profile = profile.clone();
    if let Some(folder) = entry.install_folder.as_ref().filter(|_| entry.fomod.is_none()) {
        profile.mod_root.clone_from(folder);
    }
    looks_misplaced(&dirs.mod_dir(&entry.id), game_dir, &profile)
}

fn put_in_place(dirs: &GameDirs, list: &mut ModList, partial: &Path, entry: ModEntry, replace: Option<&str>) -> Result<(), String> {
    let final_dir = dirs.mod_dir(&entry.id);
    let displaced = final_dir.with_file_name(format!("{}.replaced", entry.id));
    let fail = |e: std::io::Error, p: &Path| format!("{}: {e}", p.display());
    let _ = remove_any(&displaced);
    let had_old = final_dir.symlink_metadata().is_ok();
    if had_old {
        fs::rename(&final_dir, &displaced).map_err(|e| fail(e, &final_dir))?;
    }
    if let Err(e) = fs::rename(partial, &final_dir) {
        if had_old {
            let _ = fs::rename(&displaced, &final_dir);
        }
        let _ = remove_any(partial);
        return Err(fail(e, &final_dir));
    }

    let backup = list.clone();
    list.put_installed(entry, replace);
    if let Err(e) = store::save(dirs, list) {
        *list = backup;
        let _ = remove_any(&final_dir);
        if had_old {
            let _ = fs::rename(&displaced, &final_dir);
        }
        return Err(fail(e, &dirs.list_file()));
    }
    let _ = remove_any(&displaced);
    if let Some(old) = replace.filter(|r| dirs.mod_dir(r) != final_dir) {
        if let Err(e) = remove_any(&dirs.mod_dir(old)) {
            log::warn!("mods: could not remove the replaced mod {old}: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::find;
    use crate::model::{CopyRule, GameLinks};
    use crate::options;
    use crate::paths::ModsRoot;
    use std::path::PathBuf;

    struct Env {
        _t: tempfile::TempDir,
        dirs: GameDirs,
        game: PathBuf,
        src: PathBuf,
        profile: Profile,
    }

    fn put(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn env(steam_id: &str) -> Env {
        let t = tempfile::tempdir().unwrap();
        let dirs = ModsRoot::at(t.path().join("mods")).game("g");
        let game = t.path().join("game");
        put(game.join("Data/Textures/old.dds"), "game");
        put(game.join("Data/Skyrim.esm"), "game");
        let src = t.path().join("src");
        fs::create_dir_all(&src).unwrap();
        let profile = Profile::of(&GameLinks::default(), find(Some(steam_id), ""));
        Env { _t: t, dirs, game, src, profile }
    }

    impl Env {
        fn ctx(&self) -> InstallCtx<'_> {
            InstallCtx { dirs: &self.dirs, game_dir: Some(&self.game), profile: &self.profile }
        }
        fn folder(&self) -> Staged {
            Staged { root: self.src.clone(), owned: false, fomod: find_fomod(&self.src) }
        }
        fn files(&self, id: &str) -> Vec<String> {
            let mut v = Vec::new();
            crate::fsutil::walk_files(&self.dirs.mod_dir(id), &mut |rel, _| v.push(rel.to_string()));
            v.sort();
            v
        }
    }

    fn entry(name: &str) -> ModEntry {
        ModEntry { name: name.into(), enabled: true, ..Default::default() }
    }

    const SKYRIM: &str = "489830";
    static NO: AtomicBool = AtomicBool::new(false);

    #[test]
    fn overlay_settings_accept_directories_and_supported_containers() {
        let e = env("123");
        let mut m = entry("test");
        for path in ["local.ZIP", "data.tar", "data.tar.gz", "data.tar.xz", "data.tar.zst", "data.rar", "data.7z", e.src.to_str().unwrap()]
        {
            m.archive = Some(path.into());
            assert!(providers::Overlay::configurable(&m), "{path}");
        }
        m.archive = Some("loose.pak".into());
        assert!(!providers::Overlay::configurable(&m));
        m.archive = Some("installer.7z".into());
        m.provider = Some(providers::Provider::Fluffy);
        assert!(!providers::Overlay::configurable(&m));
    }

    #[test]
    fn install_folders_are_relative_to_the_game() {
        assert_eq!(normalize_install_folder("reframework\\autorun/").unwrap(), "reframework/autorun");
        assert_eq!(normalize_install_folder(".").unwrap(), ".");
        for path in ["/tmp", "../mods", "mods/../other", "C:\\Game", "\\\\server\\Game", "mods/.. /other"] {
            assert!(normalize_install_folder(path).is_err(), "accepted {path}");
        }
    }

    #[test]
    fn custom_provider_layers_survive_reload_without_the_provider() {
        let e = env("12345");
        put(e.src.join("a.bin"), "mod");
        let staged = e.folder();
        let package = entry("Test");
        let plan = providers::inspect(&staged, &package, "demo", &["options.json".into()], &[], |_| {
            Ok(serde_json::json!({"components":[{
                "key":"base", "name":"Base", "enabled":true,
                "files":[{"source":0, "into":"Data/sub"}]
            }]}))
        })
        .unwrap()
        .unwrap();
        let mut list = ModList::new("g", "Game");
        let id = commit(&e.ctx(), &mut list, &staged, plan, package, None, &NO).unwrap();
        let mut saved = store::load(&e.dirs);
        assert_eq!(saved.get(&id).unwrap().provider.as_ref().and_then(|p| p.extension()), Some("demo"));
        let layers = crate::layers::enabled_layers(&saved);
        assert_eq!(layers.len(), 1);
        assert_eq!(fs::read(layers[0].path(&e.dirs).join("Data/sub/a.bin")).unwrap(), b"mod");
        assert!(options::select_part(&mut saved, &id, "base", false));
        assert!(crate::layers::enabled_layers(&saved).is_empty());
    }

    #[test]
    fn auto_install_unwraps_and_spells_like_the_game() {
        let e = env(SKYRIM);
        put(e.src.join("Cool Mod 1.0/textures/a.dds"), "mod");
        put(e.src.join("Cool Mod 1.0/CoolMod.esp"), "mod");
        let mut list = ModList::new("g", "Skyrim");
        let id = commit(&e.ctx(), &mut list, &e.folder(), Plan::Auto, entry("Cool Mod"), None, &NO).unwrap();
        assert_eq!(id, "cool-mod");
        assert_eq!(e.files(&id), ["Data/CoolMod.esp", "Data/Textures/a.dds"]);
        let m = list.get(&id).unwrap();
        assert_eq!((m.files, m.plugins.clone(), m.name.as_str()), (2, vec!["CoolMod.esp".to_string()], "Cool Mod"));
        assert!(m.installed_at.ends_with('Z') && m.enabled);
        assert_eq!(store::load(&e.dirs), list, "saved");
        assert!(e.src.join("Cool Mod 1.0/textures/a.dds").exists(), "a folder source is copied, not moved");
        assert!(!e.game.join("Data/Textures/a.dds").exists());
        let again = commit(&e.ctx(), &mut list, &e.folder(), Plan::Auto, entry("Cool Mod"), None, &NO).unwrap();
        assert_eq!(again, "cool-mod-2");
        assert!(!e.dirs.mods_dir().join("cool-mod-2.partial").exists());
    }

    #[test]
    fn fomod_rules_resolve_case_and_separators_and_skip_missing_sources() {
        let e = env(SKYRIM);
        put(e.src.join("Wrapper/fomod/ModuleConfig.xml"), "<config/>");
        put(e.src.join("Wrapper/Core/Core.esp"), "core");
        put(e.src.join("Wrapper/Core/textures/c.dds"), "core");
        put(e.src.join("Wrapper/Optional/Shiny.esp"), "optional");
        let staged = e.folder();
        assert_eq!(staged.fomod, Some(e.src.join("Wrapper")));
        let rule = |s: &str, d: &str, folder: bool, priority: i64| CopyRule {
            source: s.into(),
            destination: d.into(),
            is_folder: folder,
            priority,
        };
        let rules = vec![
            rule("optional\\shiny.esp", "", false, 5),
            rule("core", "", true, 0),
            rule("Core\\Core.esp", "Alt\\Core.esp", false, 1),
            rule("Missing", "x", true, 0),
        ];
        let mut list = ModList::new("g", "Skyrim");
        let id = commit(&e.ctx(), &mut list, &staged, Plan::Rules(rules), entry("Fancy"), None, &NO).unwrap();
        assert_eq!(e.files(&id), ["Data/Alt/Core.esp", "Data/Core.esp", "Data/Shiny.esp", "Data/Textures/c.dds"]);
        assert_eq!(list.get(&id).unwrap().plugins, ["Core.esp", "Shiny.esp"]);
    }

    #[test]
    fn replacing_keeps_position_and_switch() {
        let e = env(SKYRIM);
        put(e.src.join("v1/meshes/a.nif"), "1");
        put(e.src.join("v2/meshes/b.nif"), "2");
        let mut list = ModList::new("g", "Skyrim");
        let s1 = Staged { root: e.src.join("v1"), owned: false, fomod: None };
        commit(&e.ctx(), &mut list, &s1, Plan::Auto, entry("First"), None, &NO).unwrap();
        commit(&e.ctx(), &mut list, &s1, Plan::Auto, entry("Second"), None, &NO).unwrap();
        list.get_mut("first").unwrap().enabled = false;
        let s2 = Staged { root: e.src.join("v2"), owned: false, fomod: None };
        let id = commit(&e.ctx(), &mut list, &s2, Plan::Auto, entry("First 2"), Some("first"), &NO).unwrap();
        assert_eq!(id, "first", "the old id is kept");
        assert_eq!(
            list.mods.iter().map(|m| (m.id.as_str(), m.enabled, m.name.as_str())).collect::<Vec<_>>(),
            [("first", false, "First 2"), ("second", true, "Second")]
        );
        assert_eq!(e.files("first"), ["Data/meshes/b.nif"]);
        assert!(!e.dirs.mods_dir().join("first.replaced").exists());

        let ent = ModEntry { id: "first-v3".into(), ..entry("First 3") };
        let id = commit(&e.ctx(), &mut list, &s1, Plan::Auto, ent, Some("first"), &NO).unwrap();
        assert_eq!(id, "first-v3");
        assert!(!e.dirs.mod_dir("first").exists() && e.dirs.mod_dir("first-v3").exists());
        assert_eq!(list.mods[0].id, "first-v3");
    }
}
