//! The wire format deliberately excludes paths outside staging, package ids,
//! DLL overrides, stored priorities and all other host-owned state.
use super::{Plan, Staged};
use crate::{
    fsutil::{entries, extension},
    layers::Component,
    options::preview_format,
    ModSource, Package,
};
use heronite_i18n::tr;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashSet, fs, io::Read, path::Path};

const MAX_METADATA: u64 = 256 * 1024;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_ENTRIES: usize = 16_384;

#[derive(Serialize)]
struct Entry {
    path: String,
    folder: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata: Option<String>,
}

struct Inventory<'a> {
    metadata: &'a [String],
    opaque: &'a [String],
    entries: Vec<Entry>,
    bytes: usize,
}

impl Inventory<'_> {
    fn visit(&mut self, dir: &Path, parent: &str, depth: usize) -> Result<(), String> {
        for (name, folder) in entries(dir) {
            let path = if parent.is_empty() { name.clone() } else { format!("{parent}/{name}") };
            let file = dir.join(&name);
            let metadata = if !folder && self.metadata.iter().any(|file| name.eq_ignore_ascii_case(file)) {
                let mut bytes = Vec::new();
                fs::File::open(&file).and_then(|f| f.take(MAX_METADATA + 1).read_to_end(&mut bytes)).map_err(|e| e.to_string())?;
                if bytes.len() as u64 > MAX_METADATA {
                    return Err(format!("{path} exceeds the mod metadata limit"));
                }
                Some(crate::fomod::text::decode_text(&bytes))
            } else {
                None
            };
            self.bytes += path.len() + metadata.as_ref().map_or(0, String::len);
            if self.bytes > MAX_BYTES || self.entries.len() >= MAX_ENTRIES {
                return Err("Mod provider archive listing is too large".into());
            }
            self.entries.push(Entry { path: path.clone(), folder, metadata });
            if folder && depth > 0 && !self.opaque.iter().any(|skip| name.eq_ignore_ascii_case(skip)) {
                self.visit(&file, &path, depth - 1)?;
            }
        }
        Ok(())
    }
}

/// A provider receives one bounded listing, never a directory grant. Only
/// null means "not my format". Malformed replies must stop the install.
pub fn inspect(
    staged: &Staged,
    package: &Package,
    provider: &str,
    metadata: &[String],
    opaque: &[String],
    invoke: impl FnOnce(Value) -> Result<Value, String>,
) -> Result<Option<Plan>, String> {
    if staged.fomod.is_some() || matches!(package.source, ModSource::Thunderstore { .. }) {
        return Ok(None);
    }
    let mut inventory = Inventory { metadata, opaque, entries: Vec::new(), bytes: 0 };
    inventory.visit(&staged.root, "", 6)?;
    let reply = invoke(serde_json::json!({"api":1, "name":package.name, "entries":inventory.entries}))?;
    if reply.is_null() {
        return Ok(None);
    }
    if let Some(error) = reply.get("error").and_then(Value::as_str) {
        return Err(error.chars().filter(|c| !c.is_control()).take(500).collect());
    }
    let recipe = validate(provider, &package.name, reply, &inventory.entries)?;
    if package.install_folder.is_some() && !recipe.automatic() {
        return Err(tr!("This mod has its own installer layout. Use the default install folder for this archive.").to_string());
    }
    Ok(Some(Plan::Components(recipe)))
}

pub struct Recipe {
    pub(super) provider: String,
    pub(super) parts: Vec<SourcePart>,
}
impl Recipe {
    pub(super) fn automatic(&self) -> bool {
        self.parts.len() == 1 && self.parts[0].automatic
    }
}

pub(super) struct SourcePart {
    pub part: Component,
    pub preview: Option<String>,
    pub automatic: bool,
    pub files: Vec<Mapping>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Reply {
    Files {
        files: Vec<FileSpec>,
    },
    Components {
        // Earlier development versions called these options.
        #[serde(alias = "options")]
        components: Vec<OptionSpec>,
    },
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct OptionSpec {
    key: String,
    name: String,
    author: Option<String>,
    version: Option<String>,
    description: Option<String>,
    homepage: Option<String>,
    group: Option<String>,
    parent: Option<String>,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    requires: Vec<String>,
    #[serde(default)]
    heading: bool,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    menu_priority: i32,
    preview: Option<usize>,
    #[serde(default)]
    automatic: bool,
    #[serde(default)]
    files: Vec<FileSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileSpec {
    source: usize,
    #[serde(default)]
    into: String,
}
pub(super) struct Mapping {
    pub source: String,
    pub destination: String,
}

fn checked_path(path: &str) -> Result<(), String> {
    if path == "."
        || path.is_empty()
        || path.len() > 4096
        || path.split('/').count() > 64
        || crate::install::normalize_install_folder(path)? != path
    {
        return Err(format!("Invalid mod path {path:?}"));
    }
    Ok(())
}

fn validate(provider: &str, name: &str, reply: Value, entries: &[Entry]) -> Result<Recipe, String> {
    if serde_json::to_vec(&reply).map_err(|e| e.to_string())?.len() > MAX_BYTES {
        return Err("Mod provider plan is too large".into());
    }
    let options = match serde_json::from_value(reply).map_err(|e| format!("Invalid mod provider plan: {e}"))? {
        Reply::Files { files } => vec![OptionSpec {
            key: "default".into(),
            name: if name.trim().is_empty() { provider } else { name }.to_owned(),
            enabled: true,
            files,
            ..Default::default()
        }],
        Reply::Components { components } => components,
    };
    let count = options.len();
    if count == 0 || count > 512 || options.iter().all(|o| o.heading) {
        return Err("Expected 1 to 512 options with at least one layer".into());
    }
    let mut parts = Vec::new();
    let mut keys = HashSet::new();
    let mut sources = HashSet::new();
    let mut previews = HashSet::new();
    let entry = |i: usize| entries.get(i).ok_or_else(|| format!("Missing archive entry {i}"));
    for o in options {
        // The archive root has historically used the empty component key.
        if o.key.len() > 1024
            || o.key.chars().any(char::is_control)
            || !keys.insert(o.key.clone())
            || o.name.trim().is_empty()
            || std::iter::once(&o.name)
                .chain(&o.parent)
                .chain(&o.group)
                .chain(&o.requires)
                .chain(&o.categories)
                .any(|s| s.trim().is_empty() || s.len() > 1024 || s.chars().any(char::is_control))
            || o.homepage.as_ref().is_some_and(|s| !s.starts_with("https://") && !s.starts_with("http://"))
            || o.requires.len() > 128
            || o.categories.len() > 128
        {
            return Err("Invalid option metadata or duplicate key".into());
        }
        let valid = match (o.heading, o.automatic) {
            (true, false) => o.files.is_empty() && !o.enabled,
            (false, true) => o.files.is_empty() && count == 1,
            (false, false) => !o.files.is_empty(),
            (true, true) => false,
        };
        if !valid {
            return Err("Each option needs files, a heading, or a single automatic layer".into());
        }
        let preview = if let Some(index) = o.preview {
            let e = entry(index)?;
            checked_path(&e.path)?;
            if e.folder || !preview_format(&extension(&e.path)) || !previews.insert(index) {
                return Err("Invalid option preview".into());
            }
            Some(e.path.clone())
        } else {
            None
        };
        let mut files = Vec::new();
        for mapping in o.files {
            let e = entry(mapping.source)?;
            checked_path(&e.path)?;
            if !sources.insert(e.path.as_str()) {
                return Err("Repeated mod provider source".into());
            }
            let name = e.path.rsplit('/').next().unwrap_or_default();
            let destination = if mapping.into.is_empty() {
                name.to_owned()
            } else {
                checked_path(&mapping.into)?;
                format!("{}/{name}", mapping.into)
            };
            files.push(Mapping { source: e.path.clone(), destination });
        }
        let part = Component {
            key: o.key,
            name: o.name,
            author: o.author,
            version: o.version,
            description: o.description,
            homepage: o.homepage,
            categories: o.categories,
            addon_for: o.parent,
            bundle: o.group,
            requirements: o.requires,
            dummy: o.heading,
            enabled: o.enabled,
            menu_priority: o.menu_priority,
            ..Default::default()
        };
        parts.push(SourcePart { part, preview, automatic: o.automatic, files });
    }
    for source in &sources {
        if source.match_indices('/').any(|(i, _)| sources.contains(&source[..i])) {
            return Err("Overlapping mod provider sources".into());
        }
    }
    Ok(Recipe { provider: provider.into(), parts })
}
