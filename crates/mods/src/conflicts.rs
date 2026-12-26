//! Which enabled mod wins each file: the later mod of the load order does.

use std::collections::{HashMap, HashSet};

use crate::fluffy::{self, InstalledGroup};
use crate::fsutil::walk_files;
use crate::model::ModList;
use crate::paths::GameDirs;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModConflicts {
    /// Mods this one wins files from, and how many files, most files first.
    pub overrides: Vec<(String, usize)>,
    /// Mods that win files from this one.
    pub overridden_by: Vec<(String, usize)>,
    /// Every file of the mod is won by another mod.
    pub fully_overridden: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conflicts {
    /// One entry per enabled mod.
    pub per_mod: HashMap<String, ModConflicts>,
    /// Conflicts between a group's active files and downloads outside the group.
    pub per_group: HashMap<String, ModConflicts>,
}

#[derive(Default)]
struct FileOwners {
    downloads: Vec<u32>,
    // Each group is listed once at its last contributing download's position.
    groups: Vec<(usize, u32)>,
}

#[derive(Default)]
struct GroupStats {
    members: HashSet<u32>,
    overrides: HashMap<u32, usize>,
    overridden_by: HashMap<u32, usize>,
    files: usize,
    lost: usize,
}

/// Compares the files of the enabled mods (paths compared ignoring case, as
/// the game would see them).
pub fn compute(dirs: &GameDirs, list: &ModList) -> Conflicts {
    let layers = crate::fluffy::enabled_layers(list);
    let mut mods: Vec<&str> = layers.iter().map(|layer| layer.entry.id.as_str()).collect();
    mods.dedup();
    let positions: HashMap<_, _> = mods.iter().enumerate().map(|(i, &id)| (id, i as u32)).collect();
    let mut groups = Vec::new();
    let mut layer_groups = HashMap::<(&str, Option<usize>), Vec<usize>>::new();
    for group in fluffy::installed_groups(list, true).into_iter().filter(|group| !group.is_standalone(list)) {
        let index = groups.len();
        let members = group.members().iter().filter_map(|(_, entry)| positions.get(entry.id.as_str()).copied()).collect();
        groups.push((group.id(), GroupStats { members, ..Default::default() }));
        match group {
            InstalledGroup::Downloads(downloads) => {
                for (_, entry) in downloads {
                    for layer in fluffy::layers(entry) {
                        layer_groups.entry((entry.id.as_str(), layer.part.map(|(i, _)| i))).or_default().push(index);
                    }
                }
            }
            InstalledGroup::Fluffy { options, .. } => {
                for row in options.rows {
                    layer_groups.entry((row.entry.id.as_str(), Some(row.index))).or_default().push(index);
                }
            }
        }
    }
    // Lower-cased path to the mods that have it, in load order.
    let mut owners: HashMap<String, FileOwners> = HashMap::new();
    let mut counts = vec![0usize; mods.len()];
    for layer in layers {
        let i = positions[layer.entry.id.as_str()];
        let memberships = layer_groups.get(&(layer.entry.id.as_str(), layer.part.map(|(i, _)| i)));
        walk_files(&layer.path(dirs), &mut |rel, _| {
            let file = owners.entry(rel.to_lowercase()).or_default();
            if file.downloads.last() != Some(&i) {
                file.downloads.push(i);
                counts[i as usize] += 1;
            }
            for &group in memberships.into_iter().flatten() {
                if let Some((_, last)) = file.groups.iter_mut().find(|(id, _)| *id == group) {
                    *last = i;
                } else {
                    file.groups.push((group, i));
                }
            }
        });
    }

    let mut over: Vec<HashMap<u32, usize>> = vec![HashMap::new(); mods.len()];
    let mut under: Vec<HashMap<u32, usize>> = vec![HashMap::new(); mods.len()];
    let mut lost = vec![0usize; mods.len()];
    for FileOwners { downloads: who, groups: file_groups } in owners.values() {
        for &(group, last) in file_groups {
            let stats = &mut groups[group].1;
            stats.files += 1;
            let mut lost_to_outsider = false;
            for &peer in who.iter().filter(|peer| !stats.members.contains(peer)) {
                if peer < last {
                    *stats.overrides.entry(peer).or_default() += 1;
                } else {
                    *stats.overridden_by.entry(peer).or_default() += 1;
                    lost_to_outsider = true;
                }
            }
            stats.lost += usize::from(lost_to_outsider);
        }
        if who.len() < 2 {
            continue;
        }
        for (k, &w) in who.iter().enumerate() {
            if k + 1 < who.len() {
                lost[w as usize] += 1;
            }
            for &l in &who[..k] {
                *over[w as usize].entry(l).or_default() += 1;
                *under[l as usize].entry(w).or_default() += 1;
            }
        }
    }

    let named = |m: &HashMap<u32, usize>| {
        let mut v: Vec<(String, usize)> = m.iter().map(|(&i, &n)| (mods[i as usize].to_string(), n)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v
    };
    let per_mod = mods
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let c = ModConflicts {
                overrides: named(&over[i]),
                overridden_by: named(&under[i]),
                fully_overridden: counts[i] > 0 && lost[i] == counts[i],
            };
            (id.to_string(), c)
        })
        .collect();
    let per_group = groups
        .into_iter()
        .map(|(id, stats)| {
            let c = ModConflicts {
                overrides: named(&stats.overrides),
                overridden_by: named(&stats.overridden_by),
                fully_overridden: stats.files > 0 && stats.lost == stats.files,
            };
            (id, c)
        })
        .collect();
    Conflicts { per_mod, per_group }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModEntry;
    use crate::paths::ModsRoot;
    use std::fs;

    fn setup(mods: &[(&str, bool, &[&str])]) -> (tempfile::TempDir, GameDirs, ModList) {
        let t = tempfile::tempdir().unwrap();
        let dirs = ModsRoot::at(t.path()).game("g");
        let mut list = ModList::new("g", "G");
        for (id, enabled, files) in mods {
            for f in *files {
                let p = dirs.mod_dir(id).join(f);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, id).unwrap();
            }
            fs::create_dir_all(dirs.mod_dir(id)).unwrap();
            list.mods.push(ModEntry { id: id.to_string(), enabled: *enabled, ..Default::default() });
        }
        (t, dirs, list)
    }

    #[test]
    fn the_later_mod_wins_ignoring_case() {
        let (_t, dirs, list) = setup(&[
            ("a", true, &["Data/x.esp", "Data/Textures/t.dds", "Data/only-a.txt"]),
            ("b", true, &["data/textures/T.DDS", "Data/x.esp"]),
            ("off", false, &["Data/x.esp"]),
            ("c", true, &["Data/x.esp"]),
        ]);
        let c = compute(&dirs, &list);
        assert_eq!(c.per_mod.len(), 3, "disabled mods are left out");
        let a = &c.per_mod["a"];
        assert_eq!(a.overridden_by, [("b".to_string(), 2), ("c".to_string(), 1)]);
        assert!(a.overrides.is_empty() && !a.fully_overridden, "only-a.txt is still its own");
        let b = &c.per_mod["b"];
        assert_eq!((b.overrides.clone(), b.overridden_by.clone()), (vec![("a".to_string(), 2)], vec![("c".to_string(), 1)]));
        assert!(!b.fully_overridden);
        let c_ = &c.per_mod["c"];
        assert_eq!(c_.overrides, [("a".to_string(), 1), ("b".to_string(), 1)]);
        assert!(c_.overridden_by.is_empty() && !c_.fully_overridden);
    }

    #[test]
    fn a_mod_whose_files_are_all_taken_is_fully_overridden() {
        let (_t, dirs, list) = setup(&[("a", true, &["f1", "d/f2"]), ("b", true, &["F1", "D/F2", "extra"]), ("empty", true, &[])]);
        let c = compute(&dirs, &list);
        assert!(c.per_mod["a"].fully_overridden);
        assert!(!c.per_mod["b"].fully_overridden);
        assert!(!c.per_mod["empty"].fully_overridden);
    }

    #[test]
    fn fluffy_menus_count_only_their_active_files_against_outside_downloads() {
        let (_t, dirs, mut list) = setup(&[
            ("earlier", true, &["shared", "disabled"]),
            ("base", true, &[]),
            ("addon", true, &[]),
            ("later", true, &["lost", "helmet"]),
        ]);
        let part = |name: &str, bundle: &str, enabled| fluffy::Part {
            name: name.into(),
            bundle: Some(bundle.into()),
            enabled,
            ..Default::default()
        };
        list.mods[1].fluffy = Some(vec![part("Base", "Costumes", true), part("Helmet", "Armor", true)]);
        list.mods[2].fluffy = Some(vec![part("Addon", "Costumes", true), part("Off", "Costumes", false)]);
        for (id, index, files) in [
            ("base", 0, &["shared", "internal"][..]),
            ("base", 1, &["helmet"]),
            ("addon", 0, &["SHARED", "lost", "internal"]),
            ("addon", 1, &["disabled"]),
        ] {
            let path = fluffy::part_dir(&dirs.mod_dir(id), index).join("files");
            fs::create_dir_all(&path).unwrap();
            for file in files {
                fs::write(path.join(file), id).unwrap();
            }
        }

        let groups = fluffy::installed_groups(&list, true);
        let costumes = groups.iter().find(|group| group.name() == "Costumes").unwrap().id();
        let armor = groups.iter().find(|group| group.name() == "Armor").unwrap().id();
        let conflicts = compute(&dirs, &list);
        assert_eq!(conflicts.per_group[&costumes].overrides, [("earlier".to_string(), 1)]);
        assert_eq!(conflicts.per_group[&costumes].overridden_by, [("later".to_string(), 1)]);
        assert!(!conflicts.per_group[&costumes].fully_overridden);
        assert_eq!(conflicts.per_group[&armor].overridden_by, [("later".to_string(), 1)]);
        assert!(conflicts.per_group[&armor].fully_overridden);
        assert!(conflicts.per_mod["addon"].overrides.iter().any(|(id, _)| id == "base"));

        list.paused_groups.insert(costumes.clone());
        let conflicts = compute(&dirs, &list);
        assert_eq!(conflicts.per_group[&costumes], ModConflicts::default());
        assert!(conflicts.per_group[&armor].fully_overridden);
    }
}
