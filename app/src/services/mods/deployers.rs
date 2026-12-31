use super::{
    jobs::Outcome,
    providers::{descriptor, product},
    ModsService,
};
use crate::services::extensions::provider_manager;
use gpui_kit::*;
use heronite_data::CollectionGame;
use heronite_ext::manifest::DeploymentProvider;
use heronite_mods::{
    deployment_plan::{Claims, Plan, Snapshot},
    GameDirs, ModList,
};
use serde_json::json;
use std::{
    collections::HashSet,
    path::Path,
    sync::{Arc, Mutex},
};

fn scope(p: &DeploymentProvider) -> String {
    format!(
        "{} · {} → {} · inspect [{}] · config [{}]",
        p.label,
        p.inputs.join(", "),
        p.map_to.join(", "),
        p.inspect.join(", "),
        p.generates.join(", ")
    )
}

pub(crate) fn available(game: &CollectionGame) -> Vec<(String, String)> {
    let Some(manager) = provider_manager() else { return vec![] };
    manager
        .deployment_providers()
        .into_iter()
        .filter(|(_, p)| product(game, &p.products).is_some())
        .map(|(id, p)| (format!("{id}/{}", p.id), scope(&p)))
        .collect()
}

impl ModsService {
    pub(crate) fn toggle_deployer(&mut self, game: &str, key: String, scope: String, cx: &mut Context<Self>) {
        self.edit_list(
            game,
            false,
            |list| {
                if list.deployments.remove(&key).is_none() && !scope.is_empty() {
                    list.deployments.insert(key, scope);
                }
                true
            },
            cx,
        );
    }

    pub(crate) fn preview_deployment(&mut self, game: &str, cx: &mut Context<Self>) {
        self.start_job(game, "Deployment preview".into(), cx, |env| {
            let facts = super::facts::resolve(&env.paths, &env.game);
            let dir = facts.dir.ok_or("Game folder unavailable")?;
            let list = env.shared.list();
            let summary = plan(&env.root.game(&env.key), &dir, &list, &env.game, facts.native)?.summary();
            let mut page = 0;
            loop {
                let mut actions = vec!["Done".to_string()];
                if (page + 1) * 10 < summary.len() {
                    actions.push("Next".into())
                }
                let lines = summary.iter().skip(page * 10).take(10).cloned().collect::<Vec<_>>().join("\n");
                if env.choose(format!("{} changes\n{lines}", summary.len()), actions)? == 0 {
                    break;
                }
                page += 1;
            }
            Ok(Outcome::Finished("Deployment preview complete".into()))
        });
    }
}

pub(super) fn plan(dirs: &GameDirs, game_dir: &Path, list: &ModList, game: &CollectionGame, native: bool) -> Result<Plan, String> {
    let manager = provider_manager().ok_or("Extension host unavailable")?;
    let snapshot = Arc::new(Snapshot::collect(dirs, game_dir, list)?);
    let mut claims = Claims::default();
    let mut reads = HashSet::new();
    for (key, approved) in &list.deployments {
        let (id, p) = manager
            .deployment_providers()
            .into_iter()
            .find(|(id, p)| format!("{id}/{}", p.id) == *key)
            .ok_or_else(|| format!("Unavailable deployment provider: {key}"))?;
        let product = product(game, &p.products).ok_or_else(|| format!("{key} does not support this game"))?;
        if scope(&p) != *approved {
            return Err(format!("Permissions changed for {key}. Disable and enable it again to approve."));
        }
        let mut req = snapshot.request(&p.inputs, &p.map_to, &p.inspect);
        req["api"] = json!(1);
        req["game"] = descriptor(&product, native);
        req["provider"] = json!(p.id);
        if req.to_string().len() > 1024 * 1024 {
            return Err(format!("Too many files for {key}"));
        }
        let allowed = p.generates.clone();
        let view = snapshot.clone();
        let read = Arc::new(Mutex::new(HashSet::new()));
        let log = read.clone();
        let reply = manager
            .invoke_provider(
                &id,
                "onModDeployment",
                req,
                Arc::new(move |op, args| {
                    let path = args["path"].as_str().ok_or("Missing path")?;
                    if op != "deployment.readText" || !allowed.iter().any(|a| a == path) {
                        return Err("Undeclared configuration".into());
                    }
                    let value = view.config(path)?;
                    log.lock().unwrap().insert(path.to_owned());
                    Ok(value)
                }),
            )
            .map_err(|e| format!("{key}: {e}"))?;
        if let Some(err) = reply.get("error") {
            return Err(format!("{key}: {}", err["message"]));
        }
        reads.extend(read.lock().unwrap().iter().map(|path| (key.clone(), path.clone())));
        claims.add(key, &p.inputs, &p.map_to, &p.generates, serde_json::from_value(reply).map_err(|e| format!("{key}: {e}"))?)?;
    }
    let snapshot = Arc::try_unwrap(snapshot).map_err(|_| "Deployment reads still in progress")?;
    claims.finish(snapshot, &reads)
}
