//! Compose all providers against one immutable inventory. No disk changes until stage.
use crate::{
    fsutil::remove_any,
    provider::{existing, relative},
    GameDirs, ModList,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub fn matches(patterns: &[String], path: &str) -> bool {
    patterns.iter().any(|pattern| {
        let mut parts = path.split('/');
        pattern.split('/').all(|pat| {
            let Some(part) = parts.next() else { return false };
            match pat.split_once('*') {
                None => part == pat,
                Some((a, b)) => part.len() >= a.len() + b.len() && part.starts_with(a) && part.ends_with(b),
            }
        }) && parts.next().is_none()
    })
}

#[derive(Debug, PartialEq)]
struct File {
    owner: Option<String>, // None for the base game and Overwrite
    path: String,
    source: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
    overwrite: bool,
}
#[derive(Debug, PartialEq)]
pub struct Snapshot {
    files: Vec<File>,
    dirs: HashSet<String>,
    mods: Vec<String>,
}

impl Snapshot {
    pub fn collect(dirs: &GameDirs, game: &Path, list: &ModList) -> Result<Self, String> {
        let mut snapshot = Self { files: vec![], dirs: HashSet::new(), mods: vec![] };
        snapshot.scan(game, None, false, "")?;
        for (m, path) in dirs.enabled_layers(list) {
            snapshot.mods.push(m.id.clone());
            let begin = snapshot.files.len();
            snapshot.scan(&path, Some(&m.id), false, "")?;
            if let Some(installer) = &m.installer {
                let order: HashMap<_, _> = installer.order.iter().enumerate().map(|(i, p)| (p.to_lowercase(), i)).collect();
                snapshot.files[begin..].sort_by_key(|f| order.get(&f.path.to_lowercase()).copied().unwrap_or(usize::MAX));
            }
        }
        if dirs.overwrite().exists() {
            snapshot.scan(&dirs.overwrite(), None, true, "")?
        }
        Ok(snapshot)
    }

    fn scan(&mut self, dir: &Path, owner: Option<&str>, overwrite: bool, prefix: &str) -> Result<(), String> {
        let err = |e: std::io::Error| e.to_string();
        if !dir.symlink_metadata().map_err(err)?.is_dir() {
            return Err("Invalid deployment root".into());
        }
        let mut entries = fs::read_dir(dir).map_err(err)?.collect::<Result<Vec<_>, _>>().map_err(err)?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().into_string().map_err(|_| "Non-UTF-8 deployment path")?;
            let path = format!("{prefix}{name}");
            if path.len() > 4096 || path.split('/').count() > 128 || self.files.len() + self.dirs.len() > 1_000_000 {
                return Err("Deployment inventory too large".into());
            }
            let source = entry.path();
            let meta = source.symlink_metadata().map_err(err)?;
            if meta.is_dir() {
                self.dirs.insert(path.to_lowercase());
                self.scan(&source, owner, overwrite, &format!("{path}/"))?;
            } else {
                if owner.is_some() {
                    relative(&path)?;
                    if !meta.is_file() {
                        return Err(format!("Unsupported link or special file in mod: {path}"));
                    }
                }
                self.files.push(File {
                    owner: owner.map(String::from),
                    path,
                    source,
                    size: meta.len(),
                    modified: meta.modified().ok(),
                    overwrite,
                });
            }
        }
        Ok(())
    }

    pub fn request(&self, inputs: &[String], targets: &[String], inspect: &[String]) -> serde_json::Value {
        let mut mods = vec![];
        for id in &self.mods {
            let files: Vec<_> =
                self.files.iter().filter(|f| f.owner.as_ref() == Some(id) && matches(inputs, &f.path)).map(|f| &f.path).collect();
            if !files.is_empty() {
                mods.push(serde_json::json!({"id":id,"files":files}))
            }
        }
        let reserved: Vec<_> = self
            .files
            .iter()
            .filter(|f| matches(targets, &f.path) && (f.owner.is_none() || !matches(inputs, &f.path)))
            .map(|f| &f.path)
            .collect();
        let present: Vec<_> = inspect.iter().filter(|p| self.files.iter().any(|f| f.path == **p)).collect();
        serde_json::json!({"mods":mods,"reserved":reserved,"present":present})
    }

    pub fn config(&self, path: &str) -> Result<serde_json::Value, String> {
        relative(path)?;
        match self.files.iter().rev().find(|f| f.path == path) {
            None => Ok(serde_json::Value::Null),
            Some(f) if f.source.symlink_metadata().is_ok_and(|m| m.is_file()) => crate::provider::text(&f.source),
            Some(_) => Err("Cannot read a configuration link".into()),
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    #[serde(default)]
    mappings: Vec<Mapping>,
    #[serde(default)]
    generated: Vec<Generated>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    #[serde(rename = "mod")]
    id: String,
    from: String,
    to: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Generated {
    path: String,
    content: String,
}

#[derive(Default)]
pub struct Claims {
    moved: HashMap<(String, String), (String, String)>,
    generated: BTreeMap<String, String>,
    destinations: BTreeMap<String, String>,
}

impl Claims {
    fn claim(&mut self, owner: &str, path: &str) -> Result<(), String> {
        relative(path)?;
        let key = path.to_lowercase();
        if let Some(other) = self.destinations.insert(key.clone(), owner.to_owned()) {
            return Err(format!("{path} claimed by {other} and {owner}"));
        }
        Ok(())
    }
    pub fn add(&mut self, owner: &str, inputs: &[String], targets: &[String], generates: &[String], reply: Reply) -> Result<(), String> {
        for m in reply.mappings {
            if !matches(inputs, &m.from) || !matches(targets, &m.to) {
                return Err(format!("{owner} requested an undeclared mapping"));
            }
            self.claim(owner, &m.to)?;
            let path = m.from.clone();
            if let Some((other, _)) = self.moved.insert((m.id, m.from), (owner.to_owned(), m.to)) {
                return Err(format!("{path} claimed by {other} and {owner}"));
            }
        }
        for g in reply.generated {
            if !generates.contains(&g.path) || g.content.len() > 65536 {
                return Err(format!("Invalid configuration from {owner}"));
            }
            self.claim(owner, &g.path)?;
            self.generated.insert(g.path, g.content);
        }
        Ok(())
    }

    pub fn finish(self, snapshot: Snapshot, reads: &HashSet<(String, String)>) -> Result<Plan, String> {
        let mut files = HashSet::new();
        let mut found = 0;
        for f in &snapshot.files {
            let key = f.path.to_lowercase();
            let moving = f.owner.as_ref().is_some_and(|id| self.moved.contains_key(&(id.clone(), f.path.clone())));
            if moving {
                found += 1
            }
            if let Some(owner) = self.destinations.get(&key) {
                if self.generated.contains_key(&f.path) {
                    if moving || f.overwrite || !reads.contains(&(owner.clone(), f.path.clone())) {
                        return Err(format!("{owner} cannot replace {} without an unmodified, read configuration", f.path));
                    }
                } else if !moving {
                    return Err(format!("{owner} targeted occupied path {}", f.path));
                }
            }
            files.insert(key);
        }
        if self.moved.len() != found {
            return Err("Mapping refers to a missing input".into());
        }
        for (key, owner) in &self.destinations {
            if snapshot.dirs.contains(key)
                || key.match_indices('/').any(|(i, _)| files.contains(&key[..i]) || self.destinations.contains_key(&key[..i]))
            {
                return Err(format!("File/directory collision at {key} for {owner}"));
            }
        }
        Ok(Plan { snapshot, claims: self })
    }
}
pub struct Plan {
    snapshot: Snapshot,
    claims: Claims,
}
#[derive(Debug)]
pub struct Projection {
    root: PathBuf,
    pub layers: Vec<PathBuf>,
}
impl Drop for Projection {
    fn drop(&mut self) {
        let _ = remove_any(&self.root);
    }
}

impl Plan {
    pub fn summary(&self) -> Vec<String> {
        let mut lines: Vec<_> =
            self.claims.moved.iter().map(|((id, from), (owner, to))| format!("{owner} · {id} · {from} → {to}")).collect();
        lines.extend(self.claims.generated.keys().map(|path| format!("{} · {path}", self.claims.destinations[&path.to_lowercase()])));
        lines.sort();
        lines
    }

    pub fn stage(self, dirs: &GameDirs, game: &Path) -> Result<Projection, String> {
        let list = crate::store::load(dirs);
        if self.snapshot != Snapshot::collect(dirs, game, &list)? {
            return Err("Deployment inputs changed, try again".into());
        }
        let root = dirs.root().join(".provider-view");
        let err = |e: std::io::Error| e.to_string();
        if crate::deployment::in_use(&crate::ModsRoot::at(dirs.root().parent().ok_or("Missing mods root")?.to_owned()), game) {
            return Err("Game already deployed".into());
        }
        remove_any(&root).map_err(err)?;
        fs::create_dir(&root).map_err(err)?;
        let mut projection = Projection { root, layers: vec![] };
        for (i, id) in self.snapshot.mods.iter().enumerate() {
            let layer = projection.root.join(i.to_string());
            fs::create_dir(&layer).map_err(err)?;
            for file in self.snapshot.files.iter().filter(|f| f.owner.as_ref() == Some(id)) {
                let dest = self.claims.moved.get(&(id.clone(), file.path.clone())).map_or(&file.path, |(_, to)| to);
                let target = layer.join(dest);
                let source = existing(&dirs.mod_dir(id), &file.path)?;
                fs::create_dir_all(target.parent().unwrap()).map_err(err)?;
                if fs::hard_link(&source, &target).is_err() {
                    let mut input = fs::File::open(source).map_err(err)?;
                    let mut output = fs::File::create_new(target).map_err(err)?;
                    std::io::copy(&mut input, &mut output).map_err(err)?;
                    output.set_permissions(input.metadata().map_err(err)?.permissions()).map_err(err)?;
                }
            }
            projection.layers.push(layer);
        }
        if !self.claims.generated.is_empty() {
            let layer = projection.root.join("generated");
            for (path, content) in self.claims.generated {
                let dest = layer.join(path);
                fs::create_dir_all(dest.parent().unwrap()).map_err(err)?;
                fs::write(dest, content).map_err(err)?;
            }
            projection.layers.push(layer);
        }
        Ok(projection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{store, ModEntry, ModsRoot};
    use serde_json::json;

    fn put(p: PathBuf, value: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, value).unwrap();
    }

    fn fixture() -> (tempfile::TempDir, GameDirs, PathBuf, ModList) {
        let t = tempfile::tempdir().unwrap();
        let dirs = ModsRoot::at(t.path().join("mods")).game("game");
        let game = t.path().join("base");
        put(game.join("packs/0.pak"), "reserved");
        put(game.join("config.txt"), "base");
        let mut list = ModList::new("game", "Demo");
        for id in ["b", "a", "off"] {
            list.mods.push(ModEntry { id: id.into(), enabled: id != "off", ..Default::default() });
            put(dirs.mod_dir(id).join("mod/x.pak"), id);
            put(dirs.mod_dir(id).join("unchanged"), "old");
        }
        store::save(&dirs, &list).unwrap();
        (t, dirs, game, list)
    }
    fn mapping(c: &mut Claims, id: &str, target: &str) -> Result<(), String> {
        c.add(
            id,
            &["mod/*.pak".into()],
            &["packs/*.pak".into()],
            &[],
            serde_json::from_value(json!({"mappings":[{"mod":"b","from":"mod/x.pak","to":target}]})).unwrap(),
        )
    }
    fn generate(c: &mut Claims) -> Result<(), String> {
        c.add(
            "config",
            &[],
            &[],
            &["config.txt".into()],
            serde_json::from_value(json!({"generated":[{"path":"config.txt","content":"base\nextra"}]})).unwrap(),
        )
    }
    #[test]
    fn plans_share_input_and_project_without_mutating_mods() {
        let (_t, dirs, game, list) = fixture();
        let snapshot = Snapshot::collect(&dirs, &game, &list).unwrap();
        let req = snapshot.request(&["mod/*.pak".into()], &["packs/*.pak".into()], &["config.txt".into()]);
        assert_eq!(req["mods"], json!([{"id":"b","files":["mod/x.pak"]},{"id":"a","files":["mod/x.pak"]}]));
        assert_eq!(req["reserved"], json!(["packs/0.pak"]));
        assert_eq!(snapshot.config("config.txt").unwrap(), "base");
        let mut c = Claims::default();
        mapping(&mut c, "packs", "packs/1.pak").unwrap();
        generate(&mut c).unwrap();
        let plan = c.finish(snapshot, &HashSet::from([("config".into(), "config.txt".into())])).unwrap();
        assert_eq!(plan.summary().len(), 2);
        let view = plan.stage(&dirs, &game).unwrap();
        assert_eq!(fs::read_to_string(view.layers[0].join("packs/1.pak")).unwrap(), "b");
        assert!(!view.layers[0].join("mod/x.pak").exists());
        assert!(view.layers[1].join("mod/x.pak").is_file());
        assert!(dirs.mod_dir("b").join("mod/x.pak").exists());
        let deployed = crate::journal_deploy::deploy(&dirs, &game, &view.layers).unwrap();
        assert_eq!(fs::read_to_string(game.join("config.txt")).unwrap(), "base\nextra");
        deployed.restore().unwrap();
        assert_eq!(fs::read_to_string(game.join("config.txt")).unwrap(), "base");
        let root = view.root.clone();
        drop(view);
        assert!(!root.exists());
    }

    #[test]
    fn reject_ambiguous_reserved_stale_and_unread_outputs() {
        let (_t, dirs, game, list) = fixture();
        let snapshot = || Snapshot::collect(&dirs, &game, &list).unwrap();
        let mut c = Claims::default();
        mapping(&mut c, "one", "packs/1.pak").unwrap();
        assert!(mapping(&mut c, "two", "packs/2.pak").is_err());
        assert!(mapping(&mut Claims::default(), "one", "packs/../odd.pak").is_err());
        let mut c = Claims::default();
        mapping(&mut c, "one", "packs/0.pak").unwrap();
        assert!(c.finish(snapshot(), &HashSet::new()).is_err());
        let mut c = Claims::default();
        generate(&mut c).unwrap();
        assert!(c.finish(snapshot(), &HashSet::new()).is_err());
        let mut c = Claims::default();
        generate(&mut c).unwrap();
        assert!(generate(&mut c).is_err());
        let plan = Claims::default().finish(snapshot(), &HashSet::new()).unwrap();
        put(game.join("new.txt"), "changed");
        assert!(plan.stage(&dirs, &game).is_err());
        assert!(!dirs.root().join(".provider-view").exists());
    }
}
