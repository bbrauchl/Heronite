use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use crate::common::{fixture, Req, Resp, Server};
use heronite_data::json_store;
use heronite_data::models::{CollectionGameMetadata, MetadataFile};
use heronite_data::paths::DataPaths;
use heronite_metadata::*;
use serde_json::{json, Value};

fn make_root(dir: &Path) -> DataPaths {
    let paths = DataPaths::at(dir);
    let w = |p: std::path::PathBuf, v: Value| {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        json_store::write(&p, &v).unwrap();
    };
    w(
        paths.sideload_library(),
        json!({"games": [
            {"runner": "sideload", "app_name": "steam_620", "title": "Portal 2", "developer": "Valve Corp",
             "art_square": "https://store/sq.jpg", "art_cover": "https://store/cv.jpg", "is_installed": false, "install": {},
             "extra": {"genres": ["Puzzle"], "releaseDate": "2011-04-19"}},
            {"runner": "sideload", "app_name": "plain", "title": "Plain Game", "is_installed": false, "install": {}}
        ]}),
    );
    w(
        paths.local_meta(),
        json!({"games": {
            "steam_620": {"appName": "steam_620", "runner": "sideload", "steamAppId": "620", "title": "Portal 2",
                          "playniteId": "", "source": "steam", "launchKind": "steam-uri"},
            "plain": {"appName": "plain", "runner": "sideload", "title": "Plain Game", "playniteId": "", "source": "manual", "launchKind": "executable"}
        }}),
    );
    w(
        paths.collection_settings(),
        json!({"metadata": {"igdbClientId": "id", "igdbClientSecret": "secret", "coverAspect": "steam",
                            "downloadImages": false, "autoFillMissing": true, "steamTags": false, "fieldPriority": {}}, "futureSetting": 1}),
    );
    w(
        paths.metadata(),
        json!({"games": {"sideload:other": {"appName": "other", "runner": "sideload", "title": "Other",
                "developers": [], "publishers": [], "genres": [], "themes": [], "gameModes": [], "platforms": [],
                "features": [], "websites": [], "fieldSources": {}, "futureField": {"a": 1}}}}),
    );
    paths
}

fn steam_body(req: &Req) -> Resp {
    let id = req.query("appids").unwrap_or_default();
    let all: Value = serde_json::from_str(&fixture("steam_appdetails_400.json")).unwrap();
    Resp::json(json!({ id: all["400"].clone() }))
}

struct Counters {
    tokens: AtomicUsize,
}

fn mock() -> (Server, Arc<Counters>) {
    let counters = Arc::new(Counters { tokens: AtomicUsize::new(0) });
    let c = counters.clone();
    let server = Server::start(move |req| {
        let path = req.path();
        match path {
            "/twitch/oauth2/token" => {
                c.tokens.fetch_add(1, Ordering::SeqCst);
                assert_eq!(req.query("client_id").as_deref(), Some("id"));
                assert_eq!(req.query("grant_type").as_deref(), Some("client_credentials"));
                Resp::json(json!({"access_token": "tok", "expires_in": 3600, "token_type": "bearer"}))
            }
            "/igdb/v4/games" => {
                assert_eq!(req.header("authorization"), Some("Bearer tok"));
                assert_eq!(req.header("client-id"), Some("id"));
                if req.body.starts_with("search") && req.body.contains("fields name,slug,first_release_date") {
                    Resp::raw_json(fixture("igdb_search_portal2.json"))
                } else {
                    Resp::raw_json(fixture("igdb_game_steam_620.json"))
                }
            }
            "/steam/api/appdetails" => steam_body(req),
            "/lutris/api/games" => Resp::raw_json(fixture("lutris_search_portal.json")),
            "/lutris/api/games/portal" => Resp::raw_json(fixture("lutris_detail_portal.json")),
            _ => Resp::status(404),
        }
    });
    (server, counters)
}

fn args(app: &str, title: &str) -> MetadataApplyArgs {
    MetadataApplyArgs { app_name: app.into(), runner: "sideload".into(), title: title.into(), ..Default::default() }
}

#[test]
fn preview_then_apply_merges_all_providers_and_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let paths = make_root(dir.path());
    let (server, counters) = mock();
    let svc = MetadataService::with_endpoints(paths.clone(), server.endpoints());

    let preview = svc.preview_game_metadata(&args("steam_620", "Portal 2")).unwrap();
    assert!(preview.igdb_configured);
    let sources: Vec<_> = preview.candidates.iter().map(|c| c.source.as_str()).collect();
    assert_eq!(sources, ["igdb", "steam", "store", "lutris"]);
    let igdb = &preview.candidates[0];
    assert_eq!(igdb.match_name.as_deref(), Some("Portal 2"));
    assert_eq!(igdb.match_year, Some(2011));
    assert!(preview.current.is_none());
    assert_eq!(preview.proposed.field_sources["description"], "igdb");
    assert_eq!(preview.proposed.field_sources["features"], "steam");
    assert!(json_store::read::<MetadataFile>(&paths.metadata()).unwrap().games.get("sideload:steam_620").is_none());

    let saved = svc.apply_game_metadata(&args("steam_620", "Portal 2")).unwrap();
    assert_eq!(saved.igdb_id.map(|n| n.get()), Some(72.0));
    assert_eq!(saved.steam_app_id.as_deref(), Some("620"));
    assert_eq!(saved.lutris_slug.as_deref(), Some("portal"));
    assert_eq!(saved.field_sources["genres"], "igdb");
    assert_eq!(saved.field_sources["cover"], "igdb");
    assert!(saved.cover_url.as_deref().unwrap().contains("t_cover_big_2x"));
    assert!(saved.fetched_at.is_some() && saved.fetch_error.is_none());
    assert_eq!(counters.tokens.load(Ordering::SeqCst), 1);

    let text = fs::read_to_string(paths.metadata()).unwrap();
    assert!(text.starts_with("{\n\t\"games\": {"));
    let raw: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(raw["games"]["sideload:other"]["futureField"], json!({"a": 1}));
    let typed: MetadataFile = json_store::read(&paths.metadata()).unwrap();
    let again: CollectionGameMetadata = typed.games["sideload:steam_620"].clone();
    assert_eq!(serde_json::to_value(&again).unwrap(), raw["games"]["sideload:steam_620"]);
    assert!(raw["games"]["sideload:steam_620"].get("fetchError").is_none());

    let cached = fs::read_to_string(paths.steam_details("620", "english")).unwrap();
    assert!(cached.starts_with(r#"{"steamAppId":"620","language":"english","name":"Portal""#));
    let n = server.count(|r| r.path() == "/steam/api/appdetails");
    svc.apply_game_metadata(&args("steam_620", "Portal 2")).unwrap();
    assert_eq!(server.count(|r| r.path() == "/steam/api/appdetails"), n, "second run served from the 30 day cache");
}

#[test]
fn manual_edits_survive_refetch_and_picks_override() {
    let dir = tempfile::tempdir().unwrap();
    let paths = make_root(dir.path());
    let (server, _) = mock();
    let svc = MetadataService::with_endpoints(paths.clone(), server.endpoints());
    svc.apply_game_metadata(&args("steam_620", "Portal 2")).unwrap();

    svc.update_game_details(&DetailsPatch {
        app_name: "steam_620".into(),
        runner: "sideload".into(),
        description: Some("My own text".into()),
        genres: Some(vec!["Puzzle".into(), "Mine".into()]),
        notes: Some("remember".into()),
        ..Default::default()
    })
    .unwrap();

    let mut a = args("steam_620", "Portal 2");
    a.overwrite_existing = Some(true);
    a.preserve_manual = Some(true);
    let md = svc.apply_game_metadata(&a).unwrap();
    assert_eq!(md.description.as_deref(), Some("My own text"));
    assert_eq!(md.genres, ["Puzzle", "Mine"]);
    assert_eq!(md.notes.as_deref(), Some("remember"));
    assert_eq!(md.field_sources["description"], "manual");
    assert_eq!(md.field_sources["releaseDate"], "igdb");

    let mut a = args("steam_620", "Portal 2");
    a.overwrite_existing = Some(false);
    a.field_picks = Some([("description".to_string(), "steam".to_string())].into_iter().collect());
    let md = svc.apply_game_metadata(&a).unwrap();
    assert_eq!(md.field_sources["description"], "steam");
    assert_ne!(md.description.as_deref(), Some("My own text"));
    assert_eq!(md.genres, ["Puzzle", "Mine"], "no overwrite: untouched fields stay");
}

#[test]
fn igdb_401_refreshes_the_token_once() {
    let dir = tempfile::tempdir().unwrap();
    let paths = make_root(dir.path());
    let tokens = Arc::new(AtomicUsize::new(0));
    let t = tokens.clone();
    let server = Server::start(move |req| match req.path() {
        "/twitch/oauth2/token" => {
            let n = t.fetch_add(1, Ordering::SeqCst);
            Resp::json(json!({"access_token": format!("tok{n}"), "expires_in": 3600}))
        }
        "/igdb/v4/games" => {
            if req.header("authorization") == Some("Bearer tok0") {
                Resp::status(401)
            } else {
                Resp::raw_json(fixture("igdb_search_portal2.json"))
            }
        }
        _ => Resp::status(404),
    });
    let svc = MetadataService::with_endpoints(paths, server.endpoints());
    let hits = svc.search_game_metadata("Portal 2");
    assert!(hits.iter().any(|h| h.id == "72" && h.name == "Portal 2" && h.year == Some(2011) && h.extra.as_deref() == Some("portal-2")));
    assert_eq!(tokens.load(Ordering::SeqCst), 2);
    assert!(svc.test_igdb_credentials().ok);
}

#[test]
fn bulk_job_reports_progress_skips_fetched_and_can_be_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let paths = make_root(dir.path());
    let (server, _) = mock();
    let svc = Arc::new(MetadataService::with_endpoints(paths.clone(), server.endpoints()));
    svc.apply_game_metadata(&args("plain", "Plain Game")).unwrap();

    let games = vec![
        BulkItem { app_name: "plain".into(), runner: "sideload".into(), title: "Plain Game".into(), steam_app_id: None },
        BulkItem { app_name: "steam_620".into(), runner: "sideload".into(), title: "Portal 2".into(), steam_app_id: Some("620".into()) },
    ];
    let events = Arc::new(parking_lot::Mutex::new(Vec::<BulkProgress>::new()));
    let ev = events.clone();
    let done = svc.run_bulk_metadata(&BulkArgs { games: games.clone(), ..Default::default() }, &move |p| ev.lock().push(p.clone()));
    assert_eq!(done.state, BulkState::Done);
    assert_eq!((done.total, done.processed, done.updated, done.skipped, done.failed, done.percent), (2, 2, 1, 1, 0, 100));
    let events = events.lock();
    assert_eq!(events.first().unwrap().state, BulkState::Running);
    assert_eq!(events.last().unwrap().state, BulkState::Done);
    let titles: Vec<_> = events.iter().filter_map(|e| e.current_title.clone()).collect();
    assert_eq!(titles, ["Plain Game", "Portal 2"]);
    assert_eq!(events.last().unwrap().percent, 100);
    drop(events);

    let (tx, rx) = std::sync::mpsc::channel();
    let svc2 = svc.clone();
    let first =
        svc.start_bulk_metadata(BulkArgs { games: games.clone(), overwrite_existing: Some(true), ..Default::default() }, move |p| {
            let _ = tx.send(p.clone());
        });
    assert_eq!(first.state, BulkState::Running);
    let mut last = BulkProgress::default();
    while let Ok(p) = rx.recv_timeout(std::time::Duration::from_secs(20)) {
        if p.current_title.is_some() && p.state == BulkState::Running && p.processed == 0 {
            svc2.cancel_bulk_metadata(&|_| {});
        }
        let end = p.state == BulkState::Done;
        last = p;
        if end {
            break;
        }
    }
    assert_eq!(last.state, BulkState::Done);
    assert!(last.processed <= 2);
    let again = svc.run_bulk_metadata(&BulkArgs::default(), &|_| {});
    assert_eq!((again.state, again.percent), (BulkState::Done, 100));
}

#[test]
fn recomp_lookups_use_the_game_and_require_its_console_unless_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let paths = make_root(dir.path());
    let title = "Paper Mario: The Thousand-Year Door";
    let server = Server::start(move |req| match req.path() {
        "/lutris/api/games" => Resp::json(json!({"results": [{"name": title, "slug": "ttyd"}]})),
        "/lutris/api/games/ttyd" => Resp::json(json!({
            "name": title, "description": "The original game", "year": 2004, "platforms": ["Nintendo GameCube"],
            "coverart": "https://provider/ttyd.jpg", "background_url": "https://provider/ttyd-hero.jpg"
        })),
        "/lutris/api/games/paper-cut" => Resp::json(json!({
            "name": "Paper Cut", "description": "Another game", "year": 2025, "platforms": ["Windows"]
        })),
        _ => Resp::status(404),
    });
    let entry = |project: &str, console: &str| {
        json!({
            "appName": project, "title": project, "runner": "sideload", "source": "recomp",
            "recomp": {"project": project, "game": title, "console": console}
        })
    };
    json_store::write(
        &paths.local_meta(),
        &json!({"games": {
            "Paper Cut": entry("Paper Cut", "GameCube"),
            "TTYDRecomp": entry("TTYDRecomp", "Nintendo Switch"),
            "unknown": {"appName": "unknown", "title": "Paper Cut", "runner": "sideload", "source": "recomp"}
        }}),
    )
    .unwrap();
    json_store::write(
        &paths.sideload_library(),
        &json!({"games": [{
            "runner":"sideload", "app_name":"Paper Cut", "title":"Paper Cut", "install":{},
            "art_square":"https://project/cover.jpg", "art_cover":"https://project/hero.jpg"
        }]}),
    )
    .unwrap();
    let service = MetadataService::with_endpoints(paths.clone(), server.endpoints());
    let lookup = |project: &str| MetadataApplyArgs {
        only_sources: Some(vec!["lutris".into()]),
        lutris_slug: Some("paper-cut".into()),
        ..args(project, "Paper Cut")
    };
    let project = MetadataApplyArgs { only_sources: Some(vec!["store".into(), "lutris".into()]), ..lookup("Paper Cut") };
    let saved = service.apply_game_metadata(&project).unwrap();
    assert_eq!(saved.description.as_deref(), Some("The original game"));
    assert_eq!(saved.release_date.as_deref(), Some("2004"));
    assert_eq!(saved.cover_url.as_deref(), Some("https://provider/ttyd.jpg"));
    assert_eq!(saved.hero_url.as_deref(), Some("https://provider/ttyd-hero.jpg"));
    let lib = heronite_data::Library::load(&paths).unwrap();
    let g = lib.get("sideload_Paper Cut").unwrap();
    let ctx = heronite_data::ArtContext::new(&paths, None);
    let url = |s: &str| heronite_data::ImageRef::Url(s.into());
    assert_eq!(heronite_data::art::card_cover(&ctx, g)[..2], [url("https://project/cover.jpg"), url("https://provider/ttyd.jpg")]);
    assert_eq!(heronite_data::art::stage_art(&ctx, g)[..2], [url("https://project/hero.jpg"), url("https://provider/ttyd-hero.jpg")]);
    let switch = service.preview_game_metadata(&lookup("TTYDRecomp")).unwrap();
    assert!(switch.candidates.is_empty());
    assert!(service.preview_game_metadata(&lookup("unknown")).unwrap().candidates.is_empty());
    assert_eq!(server.count(|r| r.query("search").as_deref() == Some(title)), 2);
    assert_eq!(server.count(|r| r.path().ends_with("paper-cut")), 0);
    let pinned = MetadataApplyArgs { pins: Some([("lutris".into(), Some("paper-cut".into()))].into()), ..lookup("unknown") };
    assert_eq!(service.preview_game_metadata(&pinned).unwrap().proposed.release_date.as_deref(), Some("2025"));
}
