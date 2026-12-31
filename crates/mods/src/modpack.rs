//! Per-game pack definitions refer to installed logical mods. A preview is
//! disposable. Neither pack removal nor preview changes the source packages.
use crate::{catalog, options, order, ModList};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Modpack {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Source extension, for provenance only. Preview never runs code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Logical mods in recommended order, lowest priority first.
    pub members: Vec<Member>,
}

/// Package ID → stable option key → selection.
pub type Choices = BTreeMap<String, BTreeMap<String, bool>>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    /// The logical ID returned by [`catalog::InstalledMod::id`].
    pub mod_id: String,
    /// None for a required member, otherwise whether the player opted in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional_selected: Option<bool>,
    /// Exact versions keyed by package ID, including multi-package mods.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub defaults: Choices,
    /// Player choices scoped to this pack, separate from the author's defaults.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: Choices,
}

impl Modpack {
    /// Resolve one pack against local content only. Missing references and
    /// incompatible pins fail before any change reaches the caller.
    /// Unselected optional members retain their independent settings.
    pub fn preview(&self, base: &ModList) -> Result<ModList, String> {
        if self.id.trim().is_empty() || self.name.trim().is_empty() || self.version.trim().is_empty() {
            return Err("A modpack needs an ID, name and version".into());
        }
        let catalog: HashMap<_, _> = catalog::installed_mods(base).into_iter().map(|m| (m.id(), m)).collect();
        let mut result = base.clone();
        let mut seen = HashSet::new();
        let mut owners = HashMap::new();
        let mut blocks = Vec::new();
        for member in &self.members {
            let id = &member.mod_id;
            if !seen.insert(id) {
                return Err(format!("Duplicate mod {id}"));
            }
            if member.optional_selected == Some(false) {
                continue;
            }
            let group = catalog.get(id).ok_or_else(|| format!("Missing mod {id}"))?;
            let packages = group.members();
            result.paused_groups.remove(id);
            for &(index, _) in &packages {
                result.mods[index].set_enabled(true, group.is_standalone(base));
            }
            for (package, version) in &member.pins {
                if !packages.iter().any(|(_, p)| &p.id == package && p.version.as_ref() == Some(version)) {
                    return Err(format!("{id} requires {package} version {version}"));
                }
            }
            let layers = group.layer_ids();
            for choices in [&member.defaults, &member.overrides] {
                for (package, options) in choices {
                    for (key, &on) in options {
                        if !layers.iter().any(|l| &l.mod_id == package && l.option.as_ref() == Some(key)) {
                            return Err(format!("Unknown option {package}/{key} in {id}"));
                        }
                        let entry = result.get_mut(package).ok_or_else(|| format!("Missing package {package}"))?;
                        options::select(entry, key, on);
                    }
                }
            }
            if !layers.is_empty() {
                for layer in layers {
                    owners.insert(layer, blocks.len());
                }
                blocks.push(Vec::new());
            }
        }
        if blocks.is_empty() {
            return Ok(result);
        }
        // A previously disabled archive may also supply choices to other mods.
        // Do not turn those choices on by enabling a pack member.
        for (previous, current) in base.mods.iter().zip(&mut result.mods) {
            if !previous.enabled && current.enabled {
                for part in current.components.iter_mut().flatten() {
                    let layer = order::LayerId { mod_id: previous.id.clone(), option: Some(part.key.clone()) };
                    if !owners.contains_key(&layer) {
                        part.enabled = false;
                    }
                }
            }
        }
        // Substitute whole member blocks at their first occurrences. Keep the
        // current internal order, hidden slots and unrelated mods intact.
        let order = order::installed_ids(base);
        for layer in &order {
            if let Some(&i) = owners.get(layer) {
                blocks[i].push(layer.clone());
            }
        }
        let mut placed = HashSet::new();
        let mut blocks = blocks.into_iter();
        result.layer_order.clear();
        for layer in order {
            match owners.get(&layer) {
                None => result.layer_order.push(layer),
                Some(i) if placed.insert(i) => result.layer_order.extend(blocks.next().expect("one block per member")),
                _ => {}
            }
        }
        order::reconcile(&mut result);
        Ok(result)
    }

    pub(crate) fn migrate(&mut self, old: &str, new: &str, menus: &[(String, String)]) {
        for member in &mut self.members {
            if let Some((_, id)) = menus.iter().find(|(before, _)| before == &member.mod_id) {
                member.mod_id.clone_from(id);
            }
            if let Some(pin) = member.pins.remove(old) {
                member.pins.insert(new.into(), pin);
            }
            for choices in [&mut member.defaults, &mut member.overrides] {
                if let Some(values) = choices.remove(old) {
                    choices.insert(new.into(), values);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layers::enabled_layers, options::Part, order::LayerPolicy, Package};

    fn fixture() -> (ModList, Modpack) {
        let mut list = ModList::new("game", "Example");
        for id in ["patch", "other", "core"] {
            list.put_installed(Package { id: id.into(), enabled: true, version: Some("1".into()), ..Default::default() }, None);
        }
        let core = list.get_mut("core").unwrap();
        core.layer_policy = Some(LayerPolicy::Flattened);
        core.components = Some(["Blue", "Red"].map(|key| Part { key: key.into(), name: key.into(), ..Default::default() }).to_vec());
        order::reconcile(&mut list);
        let pack = serde_json::from_str(
            r#"{
            "id":"demo", "name":"Demo", "version":"1", "members":[
                {"modId":"download-core","pins":{"core":"1"},"defaults":{"core":{"Blue":true}}},
                {"modId":"download-patch"},
                {"modId":"missing","optionalSelected":false}
            ]
        }"#,
        )
        .unwrap();
        (list, pack)
    }

    #[test]
    fn previews_keep_pack_defaults_player_overrides_and_standalone_settings_separate() {
        let (mut list, mut pack) = fixture();
        let before = list.clone();
        let selected = |list: &ModList| enabled_layers(list).into_iter().map(|l| l.id()).collect::<Vec<_>>();
        assert_eq!(selected(&pack.preview(&list).unwrap())[0].option.as_deref(), Some("Blue"));
        pack.members[0].overrides = serde_json::from_str(r#"{"core":{"Red":true,"Blue":false}}"#).unwrap();
        let preview = pack.preview(&list).unwrap();
        let ids = selected(&preview);
        assert_eq!(ids.iter().map(|l| l.mod_id.as_str()).collect::<Vec<_>>(), ["core", "other", "patch"]);
        assert_eq!(ids[0].option.as_deref(), Some("Red"));
        assert_eq!(list, before);
        list.modpacks.push(pack.clone());
        list.modpacks.push(Modpack { id: "also".into(), ..pack });
        let temp = tempfile::tempdir().unwrap();
        let dirs = crate::ModsRoot::at(temp.path()).game("game");
        crate::store::save(&dirs, &list).unwrap();
        let mut loaded = crate::store::load(&dirs);
        assert_eq!(loaded, list);
        loaded.modpacks.remove(0);
        assert_eq!(selected(&loaded.modpacks[0].preview(&loaded).unwrap()), ids);
        loaded.modpacks.clear();
        assert_eq!(loaded, before);
        assert!(serde_json::to_value(&loaded).unwrap().get("modpacks").is_none());
        assert!(serde_json::from_str::<ModList>("{}").unwrap().modpacks.is_empty());
    }

    #[test]
    fn opting_in_does_not_activate_a_sibling_mod_from_the_same_package() {
        let (mut list, mut pack) = fixture();
        let core = list.get_mut("core").unwrap();
        core.enabled = false;
        for part in core.components.iter_mut().flatten() {
            part.enabled = true;
            part.bundle = Some(part.name.clone());
        }
        let blue = catalog::installed_mods(&list).into_iter().find(|m| m.name() == "Blue").unwrap().id();
        list.paused_groups.insert(blue.clone());
        pack.members = vec![Member { mod_id: blue, optional_selected: Some(false), ..Default::default() }];
        assert_eq!(pack.preview(&list).unwrap(), list);
        pack.members[0].optional_selected = Some(true);
        let preview = pack.preview(&list).unwrap();
        let layers = enabled_layers(&preview);
        let names = layers.iter().map(|l| l.name()).collect::<Vec<_>>();
        assert!(names.contains(&"Blue"));
        assert!(!names.contains(&"Red"));
        assert!(!list.get("core").unwrap().enabled);
    }

    #[test]
    fn a_pack_moves_whole_mods_and_keeps_their_hidden_components_in_order() {
        let (mut list, pack) = fixture();
        list.loadouts.push(crate::loadout::Loadout::capture("Solo".into(), &list));
        let preview = pack.preview(&list).unwrap();
        let slots = preview.layer_order.iter().map(|l| (l.mod_id.as_str(), l.option.as_deref())).collect::<Vec<_>>();
        assert_eq!(slots, [("core", Some("Blue")), ("core", Some("Red")), ("other", None), ("patch", None)]);
        assert_eq!(preview.loadouts, list.loadouts);
        list.remove_entries(&["patch".into()]);
        assert!(pack.preview(&list).unwrap_err().contains("download-patch"));
    }

    #[test]
    fn stale_pins_foreign_options_duplicates_and_missing_members_fail() {
        let (mut list, mut pack) = fixture();
        pack.members[2].optional_selected = Some(true);
        assert!(pack.preview(&list).is_err());
        pack.members.pop();
        pack.members.push(pack.members[0].clone());
        assert!(pack.preview(&list).is_err());
        pack.members.pop();
        pack.members[1].overrides = pack.members[0].defaults.clone();
        assert!(pack.preview(&list).is_err());
        pack.members[1].overrides.clear();
        list.modpacks.push(pack);
        let core = list.get("core").unwrap().clone();
        list.put_installed(Package { id: "core2".into(), version: Some("2".into()), ..core }, Some("core"));
        let pack = &list.modpacks[0];
        assert_eq!(pack.members[0].mod_id, "download-core2");
        assert!(pack.preview(&list).unwrap_err().contains("version 1"));
        list.get_mut("core2").unwrap().version = Some("1".into());
        assert!(list.modpacks[0].preview(&list).is_ok());
    }
}
