use super::*;
use heronite_ext_runtime::{
    proto::{GuestToHost, HostToGuest},
    PersistentEngine,
};
use serde_json::json;

/// Exercise the actual example in QuickJS, without a desktop or a child binary.
pub(crate) fn fluffy(staged: &Staged, package: &Package) -> Result<Plan, String> {
    let js = include_str!("../../../../../docs/extension/examples/fluffy/main.js");
    let opaque = ["natives", "nativePC", "reframework", "pak_mods", "fomod"].map(String::from);
    Ok(inspect(staged, package, "fluffy", &["modinfo.ini".into()], &opaque, |args| {
        let (engine, ready) = PersistentEngine::start(HostToGuest::Activate {
            files: [("main.js".to_owned(), js.to_owned())].into(),
            entry: "main.js".into(),
            memory_limit: 32 * 1024 * 1024,
            granted_modules: vec![],
            ops: vec![],
        });
        let mut engine = engine.unwrap_or_else(|| panic!("{ready:?}"));
        let replies = engine.handle(HostToGuest::Invoke { req_id: 1, handler: "onModInstall".into(), args, turn_budget_ms: 500 });
        match replies.into_iter().next().unwrap() {
            GuestToHost::InvokeResult { result, .. } => result,
            other => panic!("{other:?}"),
        }
    })?
    .unwrap_or(Plan::Auto))
}

#[test]
fn provider_can_only_map_known_entries_once_to_relative_destinations() {
    let dir = tempfile::tempdir().unwrap();
    let staged = Staged { root: dir.path().into(), owned: false, fomod: None };
    std::fs::create_dir(dir.path().join("Data")).unwrap();
    std::fs::write(dir.path().join("Data/a.bin"), "not metadata").unwrap();
    for invalid in [
        json!({"files":[{"source":0,"into":"../outside"}]}),
        json!({"files":[{"source":1,"into":"C:/game"}]}),
        json!({"files":[{"source":1,"into":"/tmp"}]}),
        json!({"files":[{"source":1,"into":"a\\..\\game"}]}),
        json!({"files":[{"source":9}]}),
        json!({"files":[{"source":0},{"source":1}]}),
        json!({"files":[{"source":1},{"source":1}]}),
        json!({"files":[{"source":1}],"preview":1}),
        json!({"files":[{"source":1}],"dllOverrides":["x"]}),
        json!({"heading":true}),
        json!({"automatic":true,"files":[{"source":1}]}),
    ] {
        let mut option = invalid.clone();
        option["key"] = json!("a");
        option["name"] = json!("Test");
        assert!(
            inspect(&staged, &Package::default(), "demo", &["meta.json".into()], &[], |args| {
                assert_eq!(args["entries"], json!([{"path":"Data","folder":true},{"path":"Data/a.bin","folder":false}]));
                Ok(json!({"components":[option]}))
            })
            .is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn a_provider_can_install_by_path_alone_or_request_specific_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let staged = Staged { root: dir.path().into(), owned: false, fomod: None };
    for name in ["pack.toml", "other.txt", "info.XML"] {
        std::fs::write(dir.path().join(name), "text").unwrap();
    }
    let inspect_pack = |names: &[String], reply| {
        inspect(&staged, &Package::default(), "demo", names, &[], |args| {
            assert_eq!(args["api"], 1);
            assert!(args.get("supportsLayerPolicy").is_none());
            for entry in args["entries"].as_array().unwrap() {
                let requested = names.iter().any(|name| name.eq_ignore_ascii_case(entry["path"].as_str().unwrap()));
                assert_eq!(entry.get("metadata").is_some(), requested);
            }
            Ok(reply)
        })
    };
    let files = json!([{"source":0,"into":"Plugins"}]);
    for names in [vec![], vec!["pack.toml".into(), "info.xml".into()]] {
        let Some(Plan::Components(recipe)) = inspect_pack(&names, json!({"files":files})).unwrap() else { panic!("missing plan") };
        assert_eq!(recipe.parts.len(), 1);
        assert!(recipe.parts[0].part.enabled);
    }
    assert!(inspect_pack(&[], json!({"files":files,"components":[]})).is_err());
    assert!(inspect_pack(&[], json!({"files":files,"layerPolicy":"grouped"})).is_err());
    assert!(inspect_pack(&[], json!({"files":[{"source":0,"into":"../outside"}]})).is_err());
}

#[test]
fn invalid_fluffy_archive_does_not_fall_through_to_zip() {
    let dir = tempfile::tempdir().unwrap();
    let staged = Staged { root: dir.path().into(), owned: false, fomod: None };
    std::fs::write(dir.path().join("ModInfo.INI"), "Name=Empty").unwrap();
    assert!(fluffy(&staged, &Package::default()).err().unwrap().contains("no installable files"));
}
