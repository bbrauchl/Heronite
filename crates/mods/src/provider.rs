//! Validation shared by extension installers and the host. Only the host touches files.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Installer {
    pub key: String,
    pub config: Value,
    #[serde(default)]
    pub order: Vec<String>,
}

pub fn relative(path: &str) -> Result<(), String> {
    if path.len() > 1024
        || path.split('/').count() > 64
        || path.split('/').any(|c| {
            let stem = c.split('.').next().unwrap_or_default().trim().to_ascii_uppercase();
            c.is_empty()
                || c.ends_with(['.', ' '])
                || c.contains(['\\', ':', '*', '?', '<', '>', '"', '|'])
                || c.chars().any(char::is_control)
                || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
                || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit())
        })
    {
        return Err("Invalid provider path".into());
    }
    Ok(())
}

pub fn existing(root: &Path, path: &str) -> Result<PathBuf, String> {
    relative(path)?;
    let mut file = root.to_owned();
    for part in path.split('/') {
        file.push(part);
        let kind = file.symlink_metadata().map_err(|_| format!("Missing mod input: {path}"))?.file_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err("Links and special files are not provider inputs".into());
        }
    }
    Ok(file)
}

pub fn text(path: &Path) -> Result<Value, String> {
    if !path.is_file() {
        return Err("Expected a regular file".into());
    }
    let mut data = String::new();
    fs::File::open(path).and_then(|f| f.take(65537).read_to_string(&mut data)).map_err(|_| "Cannot read UTF-8 metadata")?;
    if data.len() > 65536 {
        return Err("Metadata exceeds 64 KiB".into());
    }
    Ok(Value::String(data))
}

fn children(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = vec![];
    for entry in fs::read_dir(dir).map_err(|_| "Cannot list mod directory")? {
        if names.len() >= 100_000 {
            return Err("Too many mod files".into());
        }
        let name = entry.map_err(|_| "Invalid mod entry")?.file_name().into_string().map_err(|_| "Expected UTF-8 name")?;
        relative(&name)?;
        names.push(name);
    }
    names.sort();
    Ok(names)
}

pub fn read(root: &Path, op: &str, args: &Value) -> Result<Value, String> {
    if args["handle"] != "input" {
        return Err("Unknown input".into());
    }
    let path = args["path"].as_str().ok_or("Missing path")?;
    let dir = if path.is_empty() { root.to_owned() } else { existing(root, path)? };
    match op {
        "mods.readText" => text(&dir),
        "mods.list" => {
            let offset = match args.get("cursor") {
                None | Some(Value::Null) => 0,
                Some(v) => v.as_str().and_then(|s| s.parse::<usize>().ok()).ok_or("Invalid cursor")?,
            };
            let names = children(&dir)?;
            let mut entries = vec![];
            for name in names.iter().skip(offset).take(128) {
                let file = existing(&dir, name)?;
                entries.push(json!({"name":name,"kind":if file.is_dir(){"directory"}else{"file"}}));
            }
            let mut page = json!({"entries":entries});
            if offset.saturating_add(128) < names.len() {
                page["nextCursor"] = json!((offset + 128).to_string())
            }
            Ok(page)
        }
        _ => Err("Unavailable input operation".into()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    files: Vec<Operation>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Operation {
    op: String,
    from: String,
    to: String,
    #[serde(default)]
    replace: bool,
}

pub struct Files(pub(crate) Vec<(String, String)>);
impl Files {
    pub fn order(&self) -> Vec<String> {
        self.0.iter().map(|(_, path)| path.clone()).collect()
    }
}
#[derive(Default)]
struct Builder {
    files: BTreeMap<String, (usize, String, String)>,
    directories: HashSet<String>,
    count: usize,
}
impl Builder {
    fn insert(&mut self, from: String, to: String, replace: bool) -> Result<(), String> {
        relative(&to)?;
        let key = to.to_lowercase();
        if self.directories.contains(&key) || (!replace && self.files.contains_key(&key)) {
            return Err(format!("Conflicting provider output: {to}"));
        }
        for (i, _) in key.match_indices('/') {
            if self.files.contains_key(&key[..i]) {
                return Err(format!("File blocks output: {to}"));
            }
            self.directories.insert(key[..i].to_string());
        }
        self.files.insert(key, (self.count, from, to));
        Ok(())
    }
    fn expand(&mut self, root: &Path, from: String, to: String, tree: bool, replace: bool) -> Result<(), String> {
        self.count += 1;
        if self.count > 200_000 {
            return Err("Too many provider operations".into());
        }
        let file = if tree && from.is_empty() { root.to_owned() } else { existing(root, &from)? };
        if file.is_dir() != tree {
            return Err(format!("Wrong input type: {from}"));
        }
        if !tree {
            return self.insert(from, to, replace);
        }
        if !to.is_empty() {
            relative(&to)?;
        }
        for name in children(&file)? {
            let join = |s: &str| if s.is_empty() { name.clone() } else { format!("{s}/{name}") };
            let src = join(&from);
            let directory = existing(root, &src)?.is_dir();
            self.expand(root, src, join(&to), directory, replace)?;
        }
        Ok(())
    }
}
pub fn files(root: &Path, value: Value) -> Result<Files, String> {
    let layer: Layer = serde_json::from_value(value).map_err(|e| e.to_string())?;
    let mut builder = Builder::default();
    for item in layer.files {
        let tree = match item.op.as_str() {
            "tree" => true,
            "copy" => false,
            _ => return Err("Invalid layer operation".into()),
        };
        builder.expand(root, item.from, item.to, tree, item.replace)?;
    }
    if builder.files.is_empty() {
        return Err("Empty provider layer".into());
    }
    let mut output: Vec<_> = builder.files.into_values().collect();
    output.sort_by_key(|entry| entry.0);
    Ok(Files(output.into_iter().map(|(_, a, b)| (a, b)).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tree_then_explicit_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("base"), "one").unwrap();
        fs::write(root.join("winter"), "two").unwrap();
        let mut layer = json!({"files":[{"op":"tree","from":"","to":"Data"},{"op":"copy","from":"winter","to":"data/Base"}]});
        assert!(files(root, layer.clone()).is_err());
        layer["files"][1]["replace"] = json!(true);
        let plan = files(root, layer.clone()).unwrap();
        assert_eq!(plan.0.len(), 2);
        assert_eq!(plan.0[1].1, "data/Base");
        for bad in ["data/base/sub", "../outside", "C:/file", "/abs", "foo/CON.txt", "data/..", ""] {
            layer["files"][1]["to"] = json!(bad);
            assert!(files(root, layer.clone()).is_err());
        }
    }
    #[test]
    fn input_is_bounded_and_relative() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("info"), "hello").unwrap();
        let get = |p: &str| read(root, "mods.readText", &json!({"handle":"input","path":p}));
        assert_eq!(get("info").unwrap(), "hello");
        assert!(get("../info").is_err());
        assert_eq!(read(root, "mods.list", &json!({"handle":"input","path":""})).unwrap()["entries"][0]["name"], "info");
        fs::write(root.join("info"), vec![0; 65537]).unwrap();
        assert!(get("info").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root, root.join("link")).unwrap();
            assert!(existing(root, "link/info").is_err());
        }
    }
}
