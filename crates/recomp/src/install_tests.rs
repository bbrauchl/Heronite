use super::*;
use crate::{updates, Catalog, File, Source};
use heronite_data::sideload_uninstall::mark_uninstalled;
use heronite_data::{json_store, models::LocalMetaFile, sideload::RECOMP_SOURCE};
use heronite_launch::net::FakeNet;
use std::fs;
use std::io::Write;

const OS: Os = Os::THIS;

/// The bytes of a program of this system.
pub(crate) fn program(text: &str) -> Vec<u8> {
    [if OS == Os::Windows { "MZ" } else { "\x7fELF" }, text].concat().into_bytes()
}

pub(crate) fn exe(name: &str) -> String {
    format!("{name}{}", if OS == Os::Windows { ".exe" } else { "" })
}

pub(crate) fn zip_of(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        w.start_file(name.as_str(), zip::write::SimpleFileOptions::default().unix_permissions(0o644)).unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap().into_inner()
}

pub(crate) struct Pc {
    _dir: tempfile::TempDir,
    pub paths: DataPaths,
    pub into: PathBuf,
}

impl Pc {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self { paths: DataPaths::at(dir.path().join("data")), into: dir.path().join("Games"), _dir: dir }
    }

    /// Installs `version` of the recomp, a zip with these files.
    fn install(&self, version: &str, files: &[(String, Vec<u8>)]) -> Result<Outcome, InstallError> {
        let (recomp, net) = recomp(version, "game.zip", zip_of(files));
        install(&net, &self.paths, &recomp, &recomp.builds[0], &self.into, &AtomicBool::new(false), &|_| {})
    }

    pub fn game(&self, app_name: &str) -> serde_json::Value {
        sideload::find_game(&self.paths, app_name).unwrap().unwrap()
    }

    pub fn starts(&self, app_name: &str) -> PathBuf {
        PathBuf::from(self.game(app_name)["install"]["executable"].as_str().unwrap())
    }
}

pub(crate) fn recomp(version: &str, name: &str, bytes: Vec<u8>) -> (Recomp, FakeNet) {
    let url = format!("https://github.com/dev/party/{version}/{name}");
    let file = File::GitHub { tag: version.into(), pattern: name.into() };
    let api = format!("https://api.github.com/repos/dev/party/releases/tags/{version}");
    let release = serde_json::json!({"assets": [{"name": name, "browser_download_url": url, "size": bytes.len()}]});
    let recomp = Recomp {
        refs: vec![Ref { source: Source::RecompLauncher, id: "party".into() }],
        name: "Party: Recompiled".into(),
        game: "Party".into(),
        repo: "https://github.com/dev/party".into(),
        cover: "https://x/cover.jpg".into(),
        hero: "https://x/hero.jpg".into(),
        builds: vec![Build { source: Source::RecompLauncher, os: OS, version: version.into(), file }],
        ..Default::default()
    };
    (recomp, FakeNet::online().with_json(&api, release).with_file(&url, bytes))
}

#[test]
fn a_recomp_is_a_game_of_the_library_that_an_update_keeps() {
    let pc = Pc::new();
    let party = |v: &str| vec![(format!("party-{v}/{}", exe("party")), program(v)), (format!("party-{v}/data.bin"), v.into())];
    let first = pc.install("v1", &party("v1")).unwrap();
    assert!(first.added && first.new_to_wine == cfg!(windows));
    let game = pc.game(&first.app_name);
    assert_eq!((game["title"].as_str(), game["art_square"].as_str()), (Some("Party: Recompiled"), Some("https://x/cover.jpg")));
    let old = pc.starts(&first.app_name);
    assert_eq!(old, pc.into.join("Party Recompiled/app/party-v1").join(exe("party")));
    let metas: LocalMetaFile = json_store::read(&pc.paths.local_meta()).unwrap();
    assert_eq!(metas.games[&first.app_name].source, RECOMP_SOURCE);
    let record = &installed::list(&pc.paths)[0];
    assert_eq!((record.version.as_str(), record.program.as_path()), ("v1", old.as_path()));

    // The player's copy of the game and the saves are beside the program.
    fs::write(old.with_file_name("rom.z64"), b"rom").unwrap();
    let (next, _) = recomp("v2", "game.zip", vec![]);
    let catalog = Catalog { recomps: vec![next] };
    assert_eq!(updates::of(record, &catalog).unwrap().1.version, "v2");
    let second = pc.install("v2", &party("v2")).unwrap();
    assert_eq!((second.app_name.as_str(), second.added, second.new_to_wine), (first.app_name.as_str(), false, false));
    let new = pc.starts(&first.app_name);
    assert_eq!(fs::read(&new).unwrap(), program("v2"));
    assert_eq!(fs::read(new.with_file_name("rom.z64")).unwrap(), b"rom");
    assert!(!old.exists());
    let record = &installed::list(&pc.paths)[0];
    assert!(updates::of(record, &catalog).is_none() && !record.broken);
    fs::remove_file(&new).unwrap();
    assert!(installed::list(&pc.paths)[0].broken);
}

#[test]
fn settings_the_build_came_with_and_the_player_changed_stay() {
    let pc = Pc::new();
    let party = |v: &str| vec![(exe("party"), program(v)), ("settings.ini".into(), b"default".to_vec()), ("data.bin".into(), v.into())];
    let app = pc.install("v1", &party("v1")).unwrap().app_name;
    let settings = pc.starts(&app).with_file_name("settings.ini");
    fs::write(&settings, b"mine").unwrap();
    pc.install("v2", &party("v2")).unwrap();
    assert_eq!((fs::read(&settings).unwrap(), fs::read(settings.with_file_name("data.bin")).unwrap()), (b"mine".to_vec(), b"v2".to_vec()));
    remove(&pc.paths, &app, false, || Ok(())).unwrap();
    assert!(!settings.with_file_name("data.bin").exists());
    assert_eq!(fs::read(&settings).unwrap(), b"mine");
}

#[test]
fn a_folder_is_one_recomps_and_one_thing_happens_in_it_at_a_time() {
    let pc = Pc::new();
    let files = [(exe("party"), program("v1"))];
    let app = pc.install("v1", &files).unwrap().app_name;
    let folder = installed::of_game(&pc.paths, &app).unwrap().folder;
    // While it is being deleted, nothing is downloaded into it.
    remove(&pc.paths, &app, false, || {
        assert!(matches!(pc.install("v2", &files), Err(InstallError::Failed(_))));
        mark_uninstalled(&pc.paths, &app)
    })
    .unwrap();
    // Another project of the same name does not get a folder that was deleted by hand, nor loses
    // its own to the first one.
    let (mut other, net) = recomp("v1", "game.zip", zip_of(&files));
    other.refs[0].id = "other".into();
    let second = install(&net, &pc.paths, &other, &other.builds[0], &pc.into, &AtomicBool::new(false), &|_| {}).unwrap();
    let record = installed::of_game(&pc.paths, &second.app_name).unwrap();
    assert_eq!(record.folder, folder.with_file_name("Party Recompiled (2)"));
    // Something else was downloaded where the first one was.
    fs::rename(&record.folder, &folder).unwrap();
    let doc = fs::read_to_string(folder.join("install.json")).unwrap().replace("dev/party", "else/where");
    fs::write(folder.join("install.json"), doc).unwrap();
    remove(&pc.paths, &app, true, || Ok(())).unwrap();
    assert!(folder.join("app").join(exe("party")).is_file());
}

#[test]
fn the_version_of_a_quiver_release_is_the_one_downloaded() {
    let pc = Pc::new();
    let (mut recomp, net) = recomp("v1", "game.zip", zip_of(&[(exe("party"), program("v2"))]));
    recomp.builds[0].file = File::Quiver { slug: "party".into() };
    let url = "https://github.com/dev/party/v1/game.zip";
    let zip = pc.into.with_file_name("sum.zip");
    fs::write(&zip, zip_of(&[(exe("party"), program("v2"))])).unwrap();
    let sum = heronite_emulation::install::download::sha256_of(&zip).unwrap();
    let asset = serde_json::json!({"filename": "game.zip", "os": OS.name().to_lowercase(), "architecture": "x64", "url": url, "checksum": format!("sha256:{sum}")});
    let net = net.with_json(
        "https://api.quiverlauncher.com/api/v1/apps/party/releases?limit=1",
        serde_json::json!({"items": [{"version": "v2", "assets": [asset]}]}),
    );
    let out = install(&net, &pc.paths, &recomp, &recomp.builds[0], &pc.into, &AtomicBool::new(false), &|_| {}).unwrap();
    let record = &installed::list(&pc.paths)[0];
    assert_eq!((out.version.as_str(), record.version.as_str(), record.listed.as_str()), ("v2", "v2", "v1"));
}

#[test]
fn a_program_the_user_picked_stays_while_it_is_there() {
    let pc = Pc::new();
    let both = |v: &str| vec![(exe("party"), program(v)), (exe("party-launcher"), program(v))];
    let app = pc.install("v1", &both("v1")).unwrap().app_name;
    let other = pc.starts(&app).with_file_name(exe("party-launcher"));
    let picked = if pc.starts(&app) == other { other.with_file_name(exe("party")) } else { other };
    sideload::set_program(&pc.paths, &app, &picked.to_string_lossy(), platform(OS)).unwrap();
    pc.install("v2", &both("v2")).unwrap();
    assert_eq!(pc.starts(&app), picked);
    pc.install("v3", &[(exe("other"), program("v3"))]).unwrap();
    assert_eq!(pc.starts(&app), picked.with_file_name(exe("other")));
}

#[test]
fn uninstalling_keeps_the_players_files_and_installing_again_the_game() {
    let pc = Pc::new();
    let files = [(exe("party"), program("v1"))];
    let app = pc.install("v1", &files).unwrap().app_name;
    let started = pc.starts(&app);
    let save = started.with_file_name("save.dat");
    fs::write(&save, b"save").unwrap();
    remove(&pc.paths, &app, false, || mark_uninstalled(&pc.paths, &app)).unwrap();
    assert!(!started.exists() && save.exists() && installed::list(&pc.paths).is_empty());
    let again = pc.install("v1", &files).unwrap();
    assert_eq!((again.app_name.as_str(), again.added), (app.as_str(), false));
    assert!(started.exists() && save.exists() && installed::list(&pc.paths).len() == 1);
    assert_eq!(pc.game(&app)["is_installed"], true);
    // A library that could not be told leaves it installed, to try again.
    assert!(remove(&pc.paths, &app, false, || anyhow::bail!("no") as Result<()>).is_err());
    assert!(installed::of_game(&pc.paths, &app).unwrap().installed);
    remove(&pc.paths, &app, true, || Ok(())).unwrap();
    assert!(!pc.into.join("Party Recompiled").exists());
    // Taken out of the Collection meanwhile: a new game.
    json_store::write(&pc.paths.sideload_library(), &serde_json::json!({"games": []})).unwrap();
    assert!(pc.install("v1", &files).unwrap().added);
}

#[test]
fn a_file_without_a_program_or_with_another_checksum_changes_nothing() {
    let pc = Pc::new();
    let err = pc.install("v1", &[("readme.txt".into(), b"no program".to_vec())]).unwrap_err();
    assert!(err.to_string().contains("game.zip"), "{err}");
    let app = pc.install("v1", &[(exe("party"), program("v1"))]).unwrap().app_name;
    let (mut recomp, net) = recomp("v2", "game.zip", zip_of(&[(exe("party"), program("v2"))]));
    let url = "https://github.com/dev/party/v2/game.zip".to_string();
    recomp.builds[0].file = File::Known { name: "game.zip".into(), url, sha256: "0".repeat(64) };
    let run = |cancel| install(&net, &pc.paths, &recomp, &recomp.builds[0], &pc.into, &AtomicBool::new(cancel), &|_| {});
    assert!(matches!(run(false), Err(InstallError::Failed(_))));
    assert_eq!(run(true), Err(InstallError::Cancelled));
    assert_eq!(fs::read(pc.starts(&app)).unwrap(), program("v1"));
    assert_eq!(installed::list(&pc.paths)[0].version, "v1");
}

#[test]
fn an_archive_in_an_archive_is_opened_and_a_lone_program_gets_a_stable_name() {
    let pc = Pc::new();
    let inner = zip_of(&[(exe("party"), program("v1"))]);
    let app = pc.install("v1", &[("readme.txt".into(), b"x".to_vec()), ("inner.zip".into(), inner)]).unwrap().app_name;
    assert_eq!(pc.starts(&app).file_name().unwrap().to_string_lossy(), exe("party"));
    let (name, kept) = match OS {
        Os::Linux => ("Party-v2-x86_64.AppImage", "Party Recompiled.AppImage"),
        Os::Windows => ("Party-v2.exe", "Party Recompiled.exe"),
    };
    let (recomp, net) = recomp("v2", name, program("v2"));
    install(&net, &pc.paths, &recomp, &recomp.builds[0], &pc.into, &AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!(pc.starts(&app), pc.into.join("Party Recompiled").join(kept));
}

#[test]
fn an_existing_project_frees_duplicate_store_art_for_metadata_once() {
    let pc = Pc::new();
    let app = pc.install("v1", &[(exe("party"), program("v1"))]).unwrap().app_name;
    let key = format!("sideload:{app}");
    json_store::write(
        &pc.paths.metadata(),
        &serde_json::json!({"games": {&key: {
            "appName": &app, "runner": "sideload", "fetchedAt": "2026-01-01",
            "coverUrl": "https://x/cover.jpg", "heroUrl": "https://x/hero.jpg",
            "fieldSources": {"cover": "store", "hero": "store"}, "lockedFields": ["hero"]
        }}}),
    )
    .unwrap();
    let load = || heronite_data::Library::load(&pc.paths).unwrap();
    assert!(crate::upgrade_library(&load()).unwrap());
    let lib = load();
    let g = lib.get(&format!("sideload_{app}")).unwrap();
    assert_eq!(g.game.art_square.as_deref(), Some("https://x/cover.jpg"));
    let md = g.metadata.as_ref().unwrap();
    assert!(md.cover_url.is_none() && !md.field_sources.contains_key("cover") && md.fetched_at.is_none());
    assert_eq!(md.hero_url.as_deref(), Some("https://x/hero.jpg"));
    assert!(!crate::upgrade_library(&lib).unwrap());
}

#[test]
fn older_recomps_recover_the_game_by_id_and_forget_project_name_matches_once() {
    let pc = Pc::new();
    let files = [(exe("party"), program("v1"))];
    let app = pc.install("v1", &files).unwrap().app_name;
    let key = format!("sideload:{app}");
    let mut project = recomp("v1", "game.zip", vec![]).0;
    project.about = "A native port.".into();
    project.console = "gc".into();
    let library = || heronite_data::Library::load(&pc.paths).unwrap().get(&format!("sideload_{app}")).unwrap().clone();
    assert_eq!(library().title, "Party");
    json_store::update::<LocalMetaFile, _>(&pc.paths.local_meta(), |file| {
        file.games[&app].recomp = None;
        Ok(())
    })
    .unwrap();
    json_store::write(&pc.paths.metadata(), &serde_json::json!({"games": {&key: {
        "appName": &app, "runner": "sideload", "title": "Party: Recompiled",
        "description": "Unrelated", "releaseDate": "2025", "lutrisSlug": "party-recompiled",
        "developers": ["Mine"], "genres": ["Locked"], "platforms": ["Windows"], "publishers": ["Pinned"],
        "fieldSources": {"description": "lutris", "releaseDate": "lutris", "developers": "manual", "genres": "lutris", "platforms": "lutris", "publishers": "launchbox"},
        "lockedFields": ["genres"], "sourceMatches": {
            "lutris": {"id": "party-recompiled", "matchedBy": "exactTitle"},
            "launchbox": {"id": "123", "pinned": true}
        }
    }}})).unwrap();
    let catalog = Catalog { recomps: vec![project] };
    assert!(crate::sync_library(&pc.paths, Some(&catalog)).unwrap());
    let g = library();
    assert_eq!(g.title, "Party");
    assert!(heronite_data::collection::search_score(&g, &["recompiled"]).is_some());
    assert_eq!(g.details().description, "A native port.");
    assert_eq!(g.release_date(), None);
    assert_eq!(g.meta.as_ref().unwrap().recomp.as_ref().unwrap().console, "GameCube");
    let md = g.metadata.as_ref().unwrap();
    assert!(md.platforms.is_empty() && md.lutris_slug.is_none());
    assert_eq!(md.developers, ["Mine"]);
    assert_eq!(md.genres, ["Locked"]);
    assert_eq!(md.publishers, ["Pinned"]);
    assert_eq!(heronite_metadata::record::pinned_ids(md)["launchbox"], "123");
    assert!(!crate::sync_library(&pc.paths, Some(&catalog)).unwrap());
    assert!(!crate::sync_library(&pc.paths, None).unwrap());
}
