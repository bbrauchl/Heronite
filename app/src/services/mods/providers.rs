//! Run the selected installer on a job thread. Each reply replaces the draft.
use super::jobs::JobEnv;
use crate::services::extensions::provider_manager;
use heronite_data::CollectionGame;
use heronite_ext::manifest::ModProvider;
use heronite_mods::{
    install::{Plan, Staged},
    provider::{self, Installer},
    ModEntry, ModList,
};
use serde_json::{json, Value};
use std::sync::Arc;

pub(super) fn product(game: &CollectionGame, products: &[String]) -> Option<String> {
    let id = format!("{}:{}", game.runner, game.app_name);
    if products.is_empty() || products.contains(&id) {
        return Some(id);
    }
    game.steam_app_id.as_ref().map(|id| format!("steam:{id}")).filter(|id| products.contains(id))
}

pub(super) fn descriptor(product: &str, native: bool) -> Value {
    json!({"product":product,"platform":if native{"linux"}else{"windows"}})
}

pub(crate) fn installers(game: &CollectionGame) -> Vec<(String, String)> {
    let Some(manager) = provider_manager() else { return vec![] };
    manager
        .mod_providers()
        .into_iter()
        .filter(|(_, p)| product(game, &p.products).is_some())
        .map(|(id, p)| (format!("{id}/{}", p.id), p.label))
        .collect()
}

struct Candidate {
    extension: String,
    spec: ModProvider,
    game: Value,
    meta: Value,
}
impl Candidate {
    fn key(&self) -> String {
        format!("{}/{}", self.extension, self.spec.id)
    }
    fn call(&self, env: &JobEnv, input: &Staged, op: &str, config: Value, name: &str) -> Result<Value, String> {
        let manager = provider_manager().ok_or("Extensions unavailable")?;
        if !env.shared.list().installers.contains(&self.key())
            || !manager.manifest(&self.extension).is_some_and(|m| m.contributes.mod_providers.contains(&self.spec))
        {
            return Err("Installer disabled or changed".into());
        }
        let root = input.root.clone();
        let mut req = json!({"api":1,"op":op,"provider":self.spec.id,"game":self.game,"input":{"name":name,"handle":"input"}});
        if op == "plan" {
            req["config"] = config
        }
        manager
            .invoke_provider(&self.extension, "onModProvider", req, Arc::new(move |op, args| provider::read(&root, op, &args)))
            .map_err(|e| format!("{}: {e}", self.key()))
    }
}

fn label(v: &Value) -> Result<&str, String> {
    v.as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .ok_or_else(|| "Invalid installer label".into())
}

/// The guest supplies data, the host supplies the controls and applies changes.
fn choices(reply: &Value) -> Result<Vec<(String, Value)>, String> {
    let mut edits = vec![];
    let config = &reply["config"];
    if !config.is_null() && (config["version"].as_u64().is_none() || !config["values"].is_object() || config.to_string().len() > 65536) {
        return Err("Invalid installer configuration".into());
    }
    let Some(controls) = reply.get("controls") else { return Ok(edits) };
    let mut ids = std::collections::HashSet::new();
    for field in controls.as_array().ok_or("Invalid controls")? {
        let id = label(&field["id"])?;
        if !ids.insert(id) {
            return Err("Duplicate control".into());
        }
        let title = label(&field["label"])?;
        let current = &config["values"][id];
        let mut edit = |text: String, value: Value| -> Result<(), String> {
            if edits.len() >= 128 {
                return Err("Too many installer choices".into());
            }
            let mut next = config.clone();
            next["values"].as_object_mut().ok_or("Missing configuration")?.insert(id.into(), value);
            edits.push((text, next));
            Ok(())
        };
        match field["type"].as_str() {
            Some("toggle") => {
                let on = current.as_bool().ok_or("Invalid toggle value")?;
                edit(format!("{} {title}", if on { "☑" } else { "☐" }), json!(!on))?;
            }
            Some("choice") => {
                let mut options = std::collections::HashSet::new();
                for option in field["options"].as_array().ok_or("Missing options")? {
                    let value = label(&option["id"])?;
                    if !options.insert(value) {
                        return Err("Duplicate choice".into());
                    }
                    edit(format!("{} {title} · {}", if current == value { "●" } else { "○" }, label(&option["label"])?), json!(value))?;
                }
                if !options.contains(label(current)?) {
                    return Err("Unknown choice".into());
                }
            }
            _ => return Err("Unsupported installer control".into()),
        }
    }
    Ok(edits)
}

pub(super) fn plan(
    env: &JobEnv,
    list: &ModList,
    input: &Staged,
    entry: &mut ModEntry,
    old: Option<&ModEntry>,
    native: bool,
) -> Result<Option<Plan>, String> {
    let saved = old.and_then(|m| m.installer.as_ref());
    let mut matches = vec![];
    let name = entry.archive.as_deref().and_then(|s| std::path::Path::new(s).file_name()?.to_str()).unwrap_or("mod").to_owned();
    for (extension, spec) in provider_manager().map(|m| m.mod_providers()).unwrap_or_default() {
        let Some(id) = product(&env.game, &spec.products) else { continue };
        let mut c = Candidate { extension, spec, game: descriptor(&id, native), meta: Value::Null };
        if !list.installers.contains(&c.key()) || saved.is_some_and(|s| s.key != c.key()) {
            continue;
        }
        if !c.spec.markers.is_empty() && !c.spec.markers.iter().any(|marker| provider::existing(&input.root, marker).is_ok()) {
            continue;
        }
        if c.spec.markers.is_empty()
            && saved.is_none()
            && env.choose(format!("Use {} for {name}?", c.key()), vec!["Use installer".into(), "Skip".into()])? != 0
        {
            continue;
        }
        c.meta = c.call(env, input, "probe", Value::Null, &name)?;
        if c.meta.is_null() {
            continue;
        }
        if let Some(err) = c.meta.get("error") {
            return Err(label(&err["message"])?.into());
        }
        label(&c.meta["name"])?;
        matches.push(c)
    }
    if matches.is_empty() {
        return if let Some(s) = saved {
            Err(format!("Required installer {} unavailable or no longer recognizes this input", s.key))
        } else {
            Ok(None)
        };
    }
    let index =
        if matches.len() > 1 { env.choose(format!("Install {name} with"), matches.iter().map(Candidate::key).collect())? } else { 0 };
    let c = &matches[index];
    if old.is_none() {
        entry.name = label(&c.meta["name"])?.into()
    }
    if let Some(author) = c.meta.get("author") {
        entry.author = Some(label(author)?.into())
    }
    if let Some(version) = c.meta.get("version") {
        entry.version = Some(label(version)?.into())
    }
    let mut config = saved.map(|s| s.config.clone()).unwrap_or_default();
    loop {
        let reply = c.call(env, input, "plan", config, &name)?;
        let edits = choices(&reply)?;
        let error = reply.get("error").map(|e| label(&e["message"])).transpose()?;
        if !edits.is_empty() {
            let mut actions: Vec<_> = edits.iter().map(|e| e.0.clone()).collect();
            if error.is_none() {
                actions.push("Apply".into())
            }
            let idx = env.choose(format!("{} · {}  {}", entry.name, c.spec.label, error.unwrap_or_default()), actions)?;
            if let Some(edit) = edits.get(idx) {
                config = edit.1.clone();
                continue;
            }
        }
        if let Some(err) = error {
            return Err(err.into());
        }
        let files = provider::files(&input.root, reply["layer"].clone())?;
        entry.installer = Some(Installer { key: c.key(), order: files.order(), config: reply["config"].clone() });
        return Ok(Some(Plan::Provider(files)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_keep_other_values_and_reject_unknown_controls() {
        let mut v = json!({"config":{"version":1,"values":{"snow":false,"color":"red"}},"controls":[{"type":"toggle","label":"Snow","id":"snow"},{"type":"choice","label":"Color","id":"color","options":[{"id":"red","label":"Red"},{"id":"blue","label":"Blue"}]}]});
        let edits = choices(&v).unwrap();
        assert_eq!(edits[0].1["values"], json!({"snow":true,"color":"red"}));
        assert_eq!(edits[2].1["values"], json!({"snow":false,"color":"blue"}));
        v["controls"][0]["type"] = json!("other");
        assert!(choices(&v).is_err());
    }
}
