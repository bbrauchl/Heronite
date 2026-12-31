use super::*;
use serde_json::json;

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
            inspect(&staged, &Package::default(), "demo", "meta.json", &[], |args| {
                assert_eq!(args["entries"], json!([{"path":"Data","folder":true},{"path":"Data/a.bin","folder":false}]));
                Ok(json!({"options":[option]}))
            })
            .is_err(),
            "{invalid}"
        );
    }
}
