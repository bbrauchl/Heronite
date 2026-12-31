//! Match only the game being installed. Providers see archive-relative
//! entries and no library record, local path, account or file handle.
use heronite_ext::{manifest::ModProvider, ExtManager, InvokeOptions};
use heronite_i18n::tr;
use heronite_mods::{
    games,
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
    // disappeared.
    let required = previous.and_then(|p| match &p.provider {
        Some(provider) => provider.extension(),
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
    Ok(Plan::Auto)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_matches_are_scoped_and_do_not_expose_personal_titles() {
        let m = heronite_ext::manifest::parse(
            r#"api = 1
id = "demo"
name = "Demo installer"
version = "1.0.0"
author = "Heronite contributors"
license = "GPL-3.0-only"
description = "Fixture for permission and product matching tests."
main = "main.js"
[permissions.mod_provider]
api = 1
metadata = "modinfo.ini"
steam_ids = ["582010"]
titles = ["Monster Hunter Rise"]
"#,
        )
        .unwrap();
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
    fn missing_provider_preserves_existing_layers_and_leaves_other_zips_alone() {
        let temp = tempfile::tempdir().unwrap();
        let staged = Staged { root: temp.path().into(), owned: false, fomod: None };
        let package = Package::default();
        let detect = |old: Option<&Package>, id: &str| plan(None, &staged, &package, old, Some(id), "", "");
        let old = Package { provider: Some(providers::Provider::Extension("demo".into())), ..Default::default() };
        assert!(detect(Some(&old), "489830").is_err());
        assert!(matches!(detect(None, "2246340"), Ok(Plan::Auto)));
    }
}
