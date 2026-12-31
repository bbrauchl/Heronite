//! Match only the game being installed. Providers see archive-relative
//! entries and no library record, local path, account or file handle.
use heronite_ext::{manifest::ModProvider, ExtManager, InvokeOptions};
use heronite_i18n::tr;
use heronite_mods::{
    fluffy, games,
    install::{Plan, Staged},
    providers, ModSource, Package,
};

/// Return the matching manifest value only. Never disclose a custom library
/// title, path or account to a provider that matched a product ID.
fn game_match(spec: &ModProvider, steam_id: Option<&str>, title: &str, product: &str) -> Option<serde_json::Value> {
    if let Some(id) = spec.products.iter().find(|id| id.as_str() == product) {
        return Some(serde_json::json!({"product":id}));
    }
    if let Some(id) = steam_id.map(str::trim).filter(|s| !s.is_empty()) {
        let product = format!("steam:{id}");
        return (spec.steam_ids.iter().any(|s| s == id) || spec.products.contains(&product))
            .then(|| serde_json::json!({"product":product}));
    }
    if let Some((runner, _)) = product.split_once(':') {
        if spec.products.iter().any(|id| id.split_once(':').is_some_and(|(r, _)| r == runner)) {
            return None;
        }
    }
    let title = games::normalize_title(title);
    spec.titles.iter().find(|s| !title.is_empty() && games::normalize_title(s) == title).map(|matched| serde_json::json!({"title":matched}))
}

pub(super) fn plan(
    manager: Option<&ExtManager>,
    staged: &Staged,
    package: &Package,
    previous: Option<&Package>,
    steam_id: Option<&str>,
    title: &str,
    product: &str,
) -> Result<Plan, String> {
    if matches!(package.source, ModSource::Thunderstore { .. }) {
        return Ok(Plan::Auto);
    }
    // Never downgrade a managed package to a ZIP because its provider
    // disappeared. Legacy multi-option installs used the built-in reader.
    let required = previous.and_then(|p| match &p.provider {
        Some(provider) => provider.extension(),
        None if p.components.is_some() => Some("fluffy"),
        None => None,
    });
    if let Some(manager) = manager {
        for (id, spec) in manager.mod_providers() {
            if required.is_some_and(|required| required != id) {
                continue;
            }
            let Some(game) = game_match(&spec, steam_id, title, product) else { continue };
            let result = providers::inspect(staged, package, &id, &spec.metadata, &spec.opaque_folders, |mut args| {
                if manager.manifest(&id).and_then(|m| m.permissions.mod_provider).as_ref() != Some(&spec) {
                    return Err("Mod provider changed during installation".into());
                }
                args["game"] = game;
                manager.invoke(&id, "onModInstall", args, InvokeOptions::event()).map_err(|e| e.to_string())
            })
            .map_err(|e| format!("{id}: {e}"))?;
            if let Some(plan) = result {
                return Ok(plan);
            }
            if required.is_some() {
                return Err(tr!("The {id} extension no longer recognizes this mod.", id = id));
            }
        }
    }
    if let Some(id) = required {
        return Err(tr!("Enable the {id} extension to install this mod.", id = id));
    }
    // Protect new installs on previously supported games too. A bundle
    // flattened into a plain ZIP can activate mutually incompatible options.
    if fluffy::supported(steam_id, title) && fluffy::has_manifest(&staged.root) {
        return Err(tr!("Enable the {id} extension to install this mod.", id = "Fluffy"));
    }
    Ok(Plan::Auto)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches_game(spec: &ModProvider, id: Option<&str>, title: &str) -> bool {
        game_match(spec, id, title, "").is_some()
    }

    #[test]
    fn product_matches_are_scoped_and_do_not_expose_personal_titles() {
        let m = heronite_ext::manifest::parse(include_str!("../../../../docs/extension/examples/fluffy/extension.toml")).unwrap();
        let mut spec = m.permissions.mod_provider.unwrap();
        spec.products.push("gog:123".into());
        assert_eq!(game_match(&spec, None, "Private", "gog:123"), Some(serde_json::json!({"product":"gog:123"})));
        assert_eq!(game_match(&spec, Some("582010"), "Other", "steam:582010"), Some(serde_json::json!({"product":"steam:582010"})));
        assert!(game_match(&spec, None, "Monster Hunter Rise", "gog:456").is_none());
        assert_eq!(
            game_match(&spec, None, "MONSTER HUNTER RISE™ Deluxe Edition", "manual:1"),
            Some(serde_json::json!({"title":"Monster Hunter Rise"}))
        );
    }

    #[test]
    fn fluffy_profile_matches_known_games_and_respects_explicit_ids() {
        let m = heronite_ext::manifest::parse(include_str!("../../../../docs/extension/examples/fluffy/extension.toml")).unwrap();
        let spec = m.permissions.mod_provider.unwrap();
        for game in games::KNOWN.iter().filter(|game| fluffy::supported(None, game.name)) {
            for id in game.steam_app_ids {
                assert!(matches_game(&spec, Some(id), "Edited"), "{id}");
            }
            for name in game.titles.iter().copied().chain([game.name]) {
                assert!(matches_game(&spec, None, name), "{name}");
            }
        }
        assert!(!matches_game(&spec, Some("489830"), "Monster Hunter Rise"));
        assert!(matches_game(&spec, None, "MONSTER HUNTER RISE™ Deluxe Edition"));
    }

    #[test]
    fn missing_provider_preserves_existing_layers_and_leaves_other_zips_alone() {
        let temp = tempfile::tempdir().unwrap();
        let staged = Staged { root: temp.path().into(), owned: false, fomod: None };
        let package = Package::default();
        let detect = |old: Option<&Package>, id: &str| plan(None, &staged, &package, old, Some(id), "", "");
        let old = Package { provider: Some(providers::Provider::Extension("demo".into())), ..Default::default() };
        assert!(detect(Some(&old), "489830").is_err());
        assert!(matches!(detect(None, "2246340"), Ok(Plan::Auto)));
        std::fs::write(temp.path().join("MODINFO.ini"), "Name=A").unwrap();
        assert!(detect(None, "2246340").is_err());
        assert!(matches!(detect(None, "489830"), Ok(Plan::Auto)));
    }
}
