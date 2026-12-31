//! Source providers choose a remote file. The host owns transfer, staging and installation.
use super::{
    install,
    jobs::{JobEnv, Msg, Outcome},
    providers::{descriptor, product},
    JobStage, ModsService,
};
use crate::services::extensions::provider_manager;
use gpui_kit::Context;
use heronite_data::CollectionGame;
use heronite_ext::{
    manifest::SourceProvider,
    store_download::{download_mod, DownloadTarget, ModDownload},
    ExtManager, InvokeOptions,
};
use heronite_mods::{ModEntry, ModSource, Progress, UpdateInfo};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

pub(crate) fn available(game: &CollectionGame) -> Vec<(String, String)> {
    let Some(manager) = provider_manager() else { return vec![] };
    manager
        .source_providers()
        .into_iter()
        .filter(|(_, p)| product(game, &p.products).is_some())
        .map(|(id, p)| (format!("{id}/{}", p.id), p.label))
        .collect()
}

struct Catalog {
    manager: Arc<ExtManager>,
    extension: String,
    key: String,
    spec: SourceProvider,
    game: Value,
}

fn field(v: &Value, k: &str) -> Result<String, String> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| format!("Invalid catalog field {k}"))
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Artifact {
    game: String,
    item: String,
    file: String,
}

impl Artifact {
    fn parse(v: &Value) -> Result<Self, String> {
        Ok(Self { game: field(v, "gameId")?, item: field(v, "itemId")?, file: field(v, "artifactId")? })
    }
    fn source(&self, key: &str) -> ModSource {
        ModSource::Extension {
            provider: key.to_owned(),
            game_id: self.game.clone(),
            item_id: self.item.clone(),
            artifact_id: self.file.clone(),
        }
    }
    fn reference(&self) -> Value {
        json!({"gameId":self.game,"itemId":self.item,"artifactId":self.file})
    }
}

static BACKOFF: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);

impl Catalog {
    fn new(key: &str, game: &CollectionGame, native: bool) -> Result<Self, String> {
        let manager = provider_manager().ok_or("Extension host unavailable")?;
        let (extension, spec) = manager
            .source_providers()
            .into_iter()
            .find(|(id, p)| format!("{id}/{}", p.id) == key)
            .ok_or_else(|| format!("Source unavailable: {key}"))?;
        let game = descriptor(&product(game, &spec.products).ok_or("Source does not support this game")?, native);
        Ok(Self { manager, extension, spec, key: key.into(), game })
    }

    fn call(&self, op: &str, mut request: Value) -> Result<Value, String> {
        if !self.spec.operations.iter().any(|o| o == op) {
            return Err(format!("{} does not support {op}", self.key));
        }
        if !self.manager.manifest(&self.extension).is_some_and(|m| m.contributes.source_providers.contains(&self.spec)) {
            return Err("Source changed or disabled".into());
        }
        if BACKOFF.lock().unwrap().get(&self.key).is_some_and(|until| *until > Instant::now()) {
            return Err("Source rate limit, retry later".into());
        }
        request["game"] = self.game.clone();
        request["provider"] = json!(self.spec.id);
        request["api"] = json!(1);
        request["op"] = json!(op);
        let reply = self
            .manager
            .invoke(&self.extension, "onModSource", request, InvokeOptions::command())
            .map_err(|_| format!("{} failed during {op}", self.key))?;
        if let Some(error) = reply.get("error") {
            let code = field(error, "code")?;
            if code == "rateLimited" {
                let delay = error["retryAfterSeconds"].as_u64().unwrap_or(60).clamp(1, 86400);
                BACKOFF.lock().unwrap().insert(self.key.clone(), Instant::now() + Duration::from_secs(delay));
            }
            return Err(format!("{} · {code} · {}", self.key, field(error, "message")?));
        }
        Ok(reply)
    }

    fn pick(&self, env: &JobEnv, op: &str, mut req: Value, group: &str) -> Result<Value, String> {
        let mut cursors = HashSet::new();
        loop {
            let reply = self.call(op, req.clone())?;
            let items = reply[group].as_array().filter(|a| a.len() <= 512).ok_or("Invalid catalog result page")?;
            let mut labels = Vec::new();
            for item in items {
                let mut name = field(item, "name")?;
                if let Some(ver) = item.get("version").and_then(Value::as_str) {
                    name.push_str(&format!(" · {ver}"))
                }
                if group == "files" || group == "candidates" {
                    name.push_str(&format!(" · {}", field(item, "artifactId")?))
                }
                if name.len() > 768 {
                    return Err("Catalog label too long".into());
                }
                labels.push(name)
            }
            let next = reply["nextCursor"].as_str().filter(|s| !s.is_empty() && s.len() <= 2048);
            if next.is_some() {
                labels.push("Next page".into())
            }
            if labels.is_empty() {
                return Err(format!("No {group} found"));
            }
            let i = env.choose(format!("{} · {group}", self.key), labels)?;
            if let Some(item) = items.get(i) {
                return Ok(item.clone());
            }
            if !cursors.insert(next.ok_or("Missing cursor")?.to_string()) || cursors.len() > 256 {
                return Err("Invalid catalog pagination".into());
            }
            req["cursor"] = json!(next);
        }
    }

    fn browse(&self, env: &JobEnv, query: &str) -> Result<Outcome, String> {
        if query.contains("://") {
            env.choose(format!("Send this link to {}?", self.key), vec!["Send link".into()])?;
            if query.len() > 8192 {
                return Err("Link too long".into());
            }
            let reply = self.call("link", json!({"uri":query}))?;
            let pin = Artifact::parse(&reply)?;
            let title = pin.item.clone();
            return self.install(env, pin, json!({"name":title}), reply.get("ticket").cloned(), None);
        }
        if !self.spec.operations.iter().any(|s| s == "search") {
            let pin = Artifact::parse(&serde_json::from_str(query).map_err(|_| "Enter an exact JSON artifact reference")?)?;
            let title = pin.item.clone();
            return self.install(env, pin, json!({"name":title}), None, None);
        }
        let game = match env.shared.list().catalogs.get(&self.key) {
            Some(id) => id.clone(),
            None => {
                let selected = self.pick(env, "match", json!({"query":query}), "games")?;
                let id = field(&selected, "gameId")?;
                env.shared.edit(|l| l.catalogs.insert(self.key.clone(), id.clone()));
                env.shared.save(&env.root.game(&env.key)).map_err(|e| e.to_string())?;
                env.send(Msg::ListChanged { game_key: env.key.clone() });
                id
            }
        };
        let result = self.pick(env, "search", json!({"gameId":game,"query":query}), "items")?;
        let item = field(&result, "itemId")?;
        let file = self.pick(env, "files", json!({"gameId":game,"itemId":item}), "files")?;
        let pin = Artifact { game, item, file: field(&file, "artifactId")? };
        self.install(env, pin, file, None, None)
    }

    fn dependencies(
        &self,
        env: &JobEnv,
        pin: &Artifact,
        file: &Value,
        seen: &mut HashSet<Artifact>,
        stack: &mut HashSet<Artifact>,
        order: &mut Vec<(Artifact, Value)>,
    ) -> Result<(), String> {
        if !stack.insert(pin.clone()) {
            return Err("Catalog dependency cycle".into());
        }
        if let Some(deps) = file.get("dependencies") {
            for dep in deps.as_array().ok_or("Invalid dependencies")? {
                let child = Artifact::parse(dep)?;
                if child.game != pin.game || stack.contains(&child) {
                    return Err("Cross-game or cyclic dependency".into());
                }
                if seen.contains(&child) || env.shared.list().mods.iter().any(|m| m.source == child.source(&self.key)) {
                    continue;
                }
                if seen.len() + stack.len() >= 64 || env.cancelled() {
                    return Err("Dependency check stopped".into());
                }
                let mut req = json!({"gameId":child.game,"itemId":child.item});
                let mut pages = 0;
                let meta = loop {
                    pages += 1;
                    if pages > 32 {
                        return Err("Too many dependency pages".into());
                    }
                    let page = self.call("files", req.clone())?;
                    if let Some(meta) =
                        page["files"].as_array().ok_or("Invalid dependency listing")?.iter().find(|f| f["artifactId"] == child.file)
                    {
                        break meta.clone();
                    }
                    req["cursor"] = json!(field(&page, "nextCursor").map_err(|_| "Dependency file unavailable")?);
                };
                self.dependencies(env, &child, &meta, seen, stack, order)?;
                seen.insert(child.clone());
                order.push((child, meta));
            }
        }
        stack.remove(pin);
        Ok(())
    }

    fn install(&self, env: &JobEnv, pin: Artifact, file: Value, ticket: Option<Value>, old: Option<ModEntry>) -> Result<Outcome, String> {
        let mut deps = vec![];
        self.dependencies(env, &pin, &file, &mut HashSet::new(), &mut HashSet::new(), &mut deps)?;
        let mut title = format!("{} · {} · {} · {}", self.key, pin.game, pin.item, pin.file);
        for (child, _) in &deps {
            title.push_str(&format!("\n+ {} · {}", child.item, child.file))
        }
        env.choose(title, vec!["Install".into()])?;
        for (dep, meta) in deps {
            if !matches!(self.fetch(env, dep, meta, None, None)?, Outcome::Installed { .. }) {
                return Err("Finish the dependency download first".into());
            }
        }
        self.fetch(env, pin, file, ticket, old)
    }

    fn fetch(&self, env: &JobEnv, pin: Artifact, file: Value, ticket: Option<Value>, old: Option<ModEntry>) -> Result<Outcome, String> {
        if env.cancelled() {
            return Err(install::cancelled());
        }
        let mut req = pin.reference();
        if let Some(ticket) = ticket {
            req["ticket"] = ticket
        }
        let reply = self.call("resolve", req)?;
        let ctx = self.manager.broker().context(&self.extension).ok_or("Source disabled")?;
        if let Some(browser) = reply.get("browser") {
            let url = browser["url"].as_str().ok_or("Missing browser URL")?;
            let checked = ctx.public_http.check_url(url).map_err(|_| "Unapproved browser destination")?;
            if checked.scheme() != "https" || !checked.username().is_empty() || checked.password().is_some() {
                return Err("Invalid browser destination".into());
            }
            env.choose(format!("Open {} in the browser?", checked.host_str().unwrap_or_default()), vec!["Open".into()])?;
            heronite_platform::shell::open(checked.as_str()).map_err(|_| "Could not open the browser")?;
            return Ok(Outcome::Finished("Continue in the browser".into()));
        }
        let plan: ModDownload = serde_json::from_value(reply["download"].clone()).map_err(|_| "Invalid download plan")?;
        heronite_mods::provider::relative(&plan.file_name)?;
        if plan.file_name.contains('/') || plan.file_name.len() > 170 {
            return Err("Expected a file name".into());
        }
        let name = field(&file, "name")?;
        if file.get("version").is_some() {
            field(&file, "version")?;
        }
        env.name(&name);
        env.stage(JobStage::Downloading);
        let dir = env.root.game(&env.key).downloads();
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let archive = format!("catalog-{nonce}-{}-{}", env.id, plan.file_name);
        let path = dir.join(&archive);
        {
            let _slot = env.download_slot().ok_or_else(install::cancelled)?;
            let mut progress = env.progress();
            download_mod(&DownloadTarget::of(&ctx), &plan, &path, &env.cancel, &mut |p| {
                progress(Progress { done: p.done, total: p.total.unwrap_or_default() })
            })
            .map_err(|e| match e {
                heronite_ext::store_download::DownloadError::Checksum => "Incorrect download checksum",
                heronite_ext::store_download::DownloadError::SecretMissing(_) => "Sign in to this source first",
                _ => "Source download failed",
            })?;
        }
        let mut entry = old.clone().unwrap_or_else(|| ModEntry { name, enabled: true, ..Default::default() });
        entry.source = pin.source(&self.key);
        entry.archive = Some(archive);
        entry.update = None;
        entry.version = file["version"].as_str().map(str::to_owned);
        let result = install::install_catalog(env, &path, entry, old.as_ref());
        if result.is_err() {
            let _ = fs::remove_file(&path);
        }
        result
    }
}

fn from_entry(game: &CollectionGame, native: bool, entry: &ModEntry) -> Result<(Catalog, Artifact), String> {
    let ModSource::Extension { provider, game_id, item_id, artifact_id } = &entry.source else {
        return Err("Expected a catalog source".into());
    };
    Ok((Catalog::new(provider, game, native)?, Artifact { game: game_id.clone(), item: item_id.clone(), file: artifact_id.clone() }))
}

pub(super) fn check(game: &CollectionGame, native: bool, entry: &ModEntry) -> Result<Option<UpdateInfo>, String> {
    let (catalog, pin) = from_entry(game, native, entry)?;
    let reply = catalog.call("update", pin.reference())?;
    let candidates = reply["candidates"].as_array().ok_or("Missing update candidates")?;
    let Some(first) = candidates.first() else { return Ok(None) };
    let version = field(first, "version").or_else(|_| field(first, "artifactId"))?;
    Ok(Some(UpdateInfo { version, file_id: None, checked_at: heronite_mods::store::now_rfc3339() }))
}

impl ModsService {
    pub(crate) fn browse_catalog(&mut self, game: &str, key: String, query: String, cx: &mut Context<Self>) {
        self.start_job(game, key.clone(), cx, move |env| {
            let native = super::facts::resolve(&env.paths, &env.game).native;
            Catalog::new(&key, &env.game, native)?.browse(env, &query)
        });
    }
    pub(super) fn catalog_update(&mut self, game: &str, entry: ModEntry, cx: &mut Context<Self>) {
        self.start_job(game, entry.name.clone(), cx, move |env| {
            let native = super::facts::resolve(&env.paths, &env.game).native;
            let (catalog, mut pin) = from_entry(&env.game, native, &entry)?;
            let file = catalog.pick(env, "update", pin.reference(), "candidates")?;
            pin.file = field(&file, "artifactId")?;
            catalog.install(env, pin, file, None, Some(entry))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn references_ignore_tickets_and_keep_variants_separate() {
        let mut v = json!({"gameId":"valley","itemId":"forest","artifactId":"winter","ticket":"private"});
        let pin = Artifact::parse(&v).unwrap();
        assert!(pin.reference().get("ticket").is_none());
        let source = pin.source("a/b");
        assert_ne!(source, pin.source("other/b"));
        v["artifactId"] = json!("summer");
        assert_ne!(source, Artifact::parse(&v).unwrap().source("a/b"));
        assert_eq!(serde_json::from_value::<ModSource>(serde_json::to_value(&source).unwrap()).unwrap(), source);
        v["itemId"] = json!("");
        assert!(Artifact::parse(&v).is_err());
    }
}
