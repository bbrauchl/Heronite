//! Which enabled mod wins each file: the later mod of the load order does.

use std::collections::HashMap;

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
}

/// Compares the files of the enabled mods (paths compared ignoring case, as
/// the game would see them).
pub fn compute(dirs: &GameDirs, list: &ModList) -> Conflicts {
    let mut mods = Vec::new();
    // Lower-cased path to the mods that have it, in load order.
    let mut owners: HashMap<String, Vec<u32>> = HashMap::new();
    let mut counts = Vec::new();
    for (i, (entry, root)) in dirs.enabled_layers(list).enumerate() {
        mods.push(entry.id.as_str());
        let mut count = 0usize;
        walk_files(&root, &mut |rel, _| {
            count += 1;
            let list = owners.entry(rel.to_lowercase()).or_default();
            if list.last() != Some(&(i as u32)) {
                list.push(i as u32);
            }
        });
        counts.push(count);
    }

    let mut over: Vec<HashMap<u32, usize>> = vec![HashMap::new(); mods.len()];
    let mut under: Vec<HashMap<u32, usize>> = vec![HashMap::new(); mods.len()];
    let mut lost = vec![0usize; mods.len()];
    for who in owners.values().filter(|w| w.len() > 1) {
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
    Conflicts { per_mod }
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
    fn moving_a_mod_changes_the_same_winner_in_preview_and_on_disk() {
        use crate::{journal_deploy, store, ModSource};

        let (_t, dirs, mut list) = setup(&[("file", true, &["a", "b"]), ("off", false, &["a"]), ("download", true, &["a", "b"])]);
        list.mods[2].source = ModSource::Nexus { domain: "game".into(), mod_id: 1, file_id: 2 };
        let game = tempfile::tempdir().unwrap();
        let check = |list: &ModList, first: &str, last: &str| {
            let roots: Vec<_> = dirs.enabled_layers(list).map(|(_, root)| root).collect();
            assert_eq!(roots, [dirs.mod_dir(first), dirs.mod_dir(last)]);
            let preview = compute(&dirs, list);
            assert_eq!(preview.per_mod[last].overrides, [(first.to_string(), 2)]);
            let deployed = journal_deploy::deploy(&dirs, game.path(), &roots).unwrap();
            for file in ["a", "b"] {
                assert_eq!(fs::read_to_string(game.path().join(file)).unwrap(), last);
            }
            deployed.restore().unwrap();
        };
        check(&list, "file", "download");
        store::move_mod(&mut list, "download", 0);
        list.active = false;
        assert!(!list.applies());
        assert!(compute(&dirs, &list).per_mod["download"].fully_overridden);
        list.active = true;
        check(&list, "download", "file");
    }

    #[test]
    fn a_mod_whose_files_are_all_taken_is_fully_overridden() {
        let (_t, dirs, list) = setup(&[("a", true, &["f1", "d/f2"]), ("b", true, &["F1", "D/F2", "extra"]), ("empty", true, &[])]);
        let c = compute(&dirs, &list);
        assert!(c.per_mod["a"].fully_overridden);
        assert!(!c.per_mod["b"].fully_overridden);
        assert!(!c.per_mod["empty"].fully_overridden);
    }
}
