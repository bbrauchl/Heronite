//! Install a format known only to the example extension, then use it with the host gone.
use std::{
    fs,
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};

use heronite_ext::{
    net_broker::MemorySecretBackend, package, store::InstallOrigin, ExtManager, InvokeOptions, NoopLibraryHost, SupervisorConfig,
};
use heronite_mods::{
    games::Profile,
    install::{self, InstallCtx, Staged},
    layers, options, order, providers, store, GameLinks, ModList, ModsRoot, Package,
};
use serde_json::json;

#[test]
fn palette_provider_installs_per_game_and_keeps_choices_without_javascript() {
    let temp = tempfile::tempdir().unwrap();
    let mut config = SupervisorConfig::new(env!("CARGO_BIN_EXE_heronite-ext-host"));
    config.sandboxed = false;
    let manager =
        ExtManager::with_secrets(temp.path().join("ext"), config, Arc::new(NoopLibraryHost), Arc::new(MemorySecretBackend::new()));
    let example = package::read(Path::new("../../docs/extension/examples/palette")).unwrap();
    let installed = manager.store().install(&example, "test", InstallOrigin::File, &[]).unwrap().installed;
    manager.register_installed(&installed).unwrap();
    let providers = manager.mod_providers();
    assert_eq!(providers.len(), 1);
    let (id, spec) = providers.into_iter().next().unwrap();
    assert_eq!(spec.titles, ["Canvas Demo", "Canvas Demo 2"]);

    let root = temp.path().join("pack");
    fs::create_dir(&root).unwrap();
    let staged = Staged { root: root.clone(), owned: false, fomod: None };
    let entry = Package { name: "Dusk".into(), enabled: true, ..Default::default() };
    let inspect = |title: &str| {
        providers::inspect(&staged, &entry, &id, &spec.metadata, &spec.opaque_folders, |mut args| {
            args["game"] = json!({"title": title});
            manager.invoke(&id, "onModInstall", args, InvokeOptions::event()).map_err(|e| e.to_string())
        })
    };
    let manifest = root.join(&spec.metadata[0]);
    assert!(inspect(&spec.titles[0]).unwrap().is_none());
    fs::write(&manifest, "{").unwrap();
    assert!(inspect(&spec.titles[0]).is_err());
    fs::write(&manifest, r#"{"version":1,"name":"Dusk"}"#).unwrap();
    assert!(inspect(&spec.titles[0]).is_err());
    let profile = Profile::of(&GameLinks::default(), None);
    let mods = ModsRoot::at(temp.path().join("mods"));
    fs::create_dir(root.join("base")).unwrap();
    fs::write(root.join("base/palette.txt"), "base").unwrap();
    let dirs = mods.game("plain");
    let ctx = InstallCtx { dirs: &dirs, game_dir: None, profile: &profile };
    let mut plain = ModList::new("plain", "Canvas Demo");
    let plan = inspect(&spec.titles[0]).unwrap().unwrap();
    install::commit(&ctx, &mut plain, &staged, plan, entry.clone(), None, &AtomicBool::new(false)).unwrap();
    let path = layers::enabled_layers(&plain)[0].path(&dirs);
    assert_eq!(fs::read_to_string(path.join("Colours/palette.txt")).unwrap(), "base");

    fs::create_dir(root.join("contrast")).unwrap();
    fs::write(root.join("contrast/palette.txt"), "contrast").unwrap();
    for title in &spec.titles {
        let dirs = mods.game(title);
        let ctx = InstallCtx { dirs: &dirs, game_dir: None, profile: &profile };
        let mut list = ModList::new(title, title);
        let install = |list: &mut ModList, old: Option<&str>| {
            install::commit(&ctx, list, &staged, inspect(title).unwrap().unwrap(), entry.clone(), old, &AtomicBool::new(false)).unwrap()
        };
        let key = install(&mut list, None);
        assert_eq!(list.mods[0].provider.as_ref().unwrap().extension(), Some(id.as_str()));
        assert_eq!(layers::enabled_layers(&list).len(), 1);
        assert!(options::select_part(&mut list, &key, "contrast", true));
        install(&mut list, Some(&key));
    }
    manager.unregister(&id);
    drop(manager);

    for (title, path) in spec.titles.iter().zip(["Colours/palette.txt", "Data/Colours/palette.txt"]) {
        let dirs = mods.game(title);
        let mut list = store::load(&dirs);
        let active = layers::enabled_layers(&list);
        assert_eq!(active.len(), 2);
        assert_eq!(order::output_indices(&list, &active), [0, 0]);
        assert_eq!(fs::read_to_string(active[0].path(&dirs).join(path)).unwrap(), "base");
        assert_eq!(fs::read_to_string(active[1].path(&dirs).join(path)).unwrap(), "contrast");
        let key = active[1].entry.id.clone();
        assert!(options::select_part(&mut list, &key, "contrast", false));
        assert_eq!(layers::enabled_layers(&list).len(), 1);
    }
}
