use std::collections::hash_map::Entry;
use std::collections::HashMap;

use anyhow::{anyhow, Context, Result};
use heronite_data::models::OTHER_INSTALLS;
use heronite_data::storefront_accounts::AccountStore;
use heronite_data::storefront_accounts::{
    AccessKind, AccountRef as StoreAccountRef, ConnectionState, Entitlement, EntitlementSource, Freshness, Provider, SyncState,
};
use heronite_data::{json_store, DataPaths};
use heronite_epic::cache_store::CacheStore;
use heronite_epic::session::SessionExpired;
use heronite_epic::util::{file_size, remove_special_characters};
use heronite_i18n::tr;
use serde_json::{json, Value};

use crate::butler::{Butler, Daemon};
use crate::db::{self, Account, Cave, Owned};
use crate::files;

const CACHE: &str = "itch_library";
const KEY: &str = "library";
// The butlerd request name is hierarchical. `Fetch.CollectionGames` appears
// in older launcher documentation, but current butlerd exposes
// `Fetch.Collection.Games` (and returns the same paged result shape).
const COLLECTION_GAMES_METHOD: &str = "Fetch.Collection.Games";

fn store(paths: &DataPaths) -> CacheStore<'_> {
    CacheStore::new(paths, CACHE, None)
}

/// Starts butler with the account's key checked: a key itch.io refuses is an expired sign-in.
pub(crate) fn signed_in(paths: &DataPaths, butler: &Butler) -> Result<(Daemon, Account)> {
    let accounts = db::accounts(paths);
    let account =
        match AccountStore::load(paths).ok().and_then(|data| data.defaults.get(&Provider::Itch).cloned()) {
            Some(default) => accounts.iter().find(|a| a.user_id.to_string() == default.account_id).cloned().ok_or_else(|| {
                anyhow!(SessionExpired).context("the default itch.io account is disconnected; choose a connected account")
            })?,
            None => {
                let account =
                    accounts.first().cloned().ok_or_else(|| anyhow!(SessionExpired).context(tr!("You are not signed in to itch.io")))?;
                crate::user::remember(paths, &account)?;
                account
            }
        };
    let mut daemon = butler.start(paths)?;
    if let Err(err) = daemon.call("Profile.UseSavedLogin", json!({ "profileId": account.profile_id })) {
        crate::user::mark_expired(paths, &account)?;
        return Err(err.context(SessionExpired).context(tr!("itch.io refused the API key: sign in again")));
    }
    Ok((daemon, account))
}

pub(crate) fn signed_in_for(paths: &DataPaths, butler: &Butler, account_id: &str, app_name: &str) -> Result<(Daemon, Account)> {
    let account = db::accounts(paths)
        .into_iter()
        .find(|a| a.user_id.to_string() == account_id)
        .ok_or_else(|| anyhow!(SessionExpired).context("the selected itch.io account is disconnected"))?;
    let identity = StoreAccountRef::new(Provider::Itch, account.user_id.to_string())?;
    let has_entitlement = AccountStore::load(paths)?.entitlements.iter().any(|e| {
        e.account == identity
            && e.release_id == format!("itch/{app_name}")
            && e.freshness == Freshness::Current
            && e.available
            && matches!(e.access, AccessKind::Owned | AccessKind::Shared | AccessKind::Subscription | AccessKind::Free)
    });
    // A collection entry is discovery evidence, not a license. It permits us
    // to ask Butler to validate access for this exact profile; Install.Plan is
    // the provider check before Heronite queues any download.
    let can_validate_collection_item = app_name.parse::<i64>().ok().is_some_and(|game_id| has_cached_collection_game(paths, game_id));
    anyhow::ensure!(
        has_entitlement || can_validate_collection_item,
        "the selected itch.io account has no current verified access; refresh its library first"
    );
    let mut daemon = butler.start(paths)?;
    if let Err(err) = daemon.call("Profile.UseSavedLogin", json!({ "profileId": account.profile_id })) {
        crate::user::mark_expired(paths, &account)?;
        return Err(err.context(SessionExpired).context(tr!("itch.io refused the API key: sign in again")));
    }
    Ok((daemon, account))
}

pub(crate) fn account_for_game(paths: &DataPaths, app_name: &str, explicit: Option<&str>) -> Result<String> {
    let store = AccountStore::load(paths)?;
    let collection_item = app_name.parse::<i64>().ok().is_some_and(|game_id| has_cached_collection_game(paths, game_id));
    if let Some(id) = explicit {
        let identity = StoreAccountRef::new(Provider::Itch, id.to_string())?;
        let eligible = store.entitlements.iter().any(|e| {
            e.account == identity
                && e.release_id == format!("itch/{app_name}")
                && e.available
                && e.freshness == Freshness::Current
                && matches!(e.access, AccessKind::Owned | AccessKind::Shared | AccessKind::Subscription | AccessKind::Free)
        });
        anyhow::ensure!(
            store.accounts.iter().any(|a| a.identity == identity && a.connection == ConnectionState::Connected),
            "the selected itch.io account is disconnected"
        );
        anyhow::ensure!(eligible || collection_item, "the selected itch.io account has no current verified access to this game");
        return Ok(id.to_string());
    }
    match store.resolve(&format!("itch/{app_name}"), Provider::Itch) {
        heronite_data::storefront_accounts::Resolution::Selected(id) => Ok(id.account_id),
        heronite_data::storefront_accounts::Resolution::ChoiceRequired(_) => {
            anyhow::bail!("another connected itch.io account may have access; choose it explicitly before installing")
        }
        heronite_data::storefront_accounts::Resolution::Unavailable(_) => anyhow::bail!("the selected itch.io account is unavailable"),
        heronite_data::storefront_accounts::Resolution::NoEligibleAccount => {
            anyhow::ensure!(collection_item, "no connected itch.io account has verified current access; refresh the library or reconnect");
            let connected: Vec<_> = db::accounts(paths)
                .into_iter()
                .filter(|a| {
                    store.accounts.iter().any(|saved| {
                        saved.identity.account_id == a.user_id.to_string()
                            && saved.identity.provider == Provider::Itch
                            && saved.connection == ConnectionState::Connected
                    })
                })
                .collect();
            if let Some(default) = store.defaults.get(&Provider::Itch) {
                anyhow::ensure!(
                    connected.iter().any(|a| a.user_id.to_string() == default.account_id),
                    "the default itch.io account is unavailable; choose a connected account before validating this collection item"
                );
                Ok(default.account_id.clone())
            } else if connected.len() == 1 {
                Ok(connected[0].user_id.to_string())
            } else if connected.is_empty() {
                anyhow::bail!("no connected itch.io account can validate this collection item")
            } else {
                anyhow::bail!("choose a default itch.io account before validating this collection item")
            }
        }
    }
}

fn has_cached_collection_game(paths: &DataPaths, game_id: i64) -> bool {
    db::accounts(paths).iter().any(|account| {
        cached_collections_for(paths, account.user_id).iter().any(|collection| {
            collection
                .get("games")
                .and_then(Value::as_array)
                .is_some_and(|games| games.iter().any(|entry| entry.pointer("/game/id").and_then(Value::as_i64) == Some(game_id)))
        })
    })
}

/// Reuse the game object already returned by the collection API. Fetch.Game
/// requires a broader scope than third-party OAuth can request.
pub(crate) fn cached_game(paths: &DataPaths, profile_id: i64, game_id: i64) -> Option<Value> {
    let account = db::account_for_profile(paths, profile_id)?;
    cached_collections_for(paths, account.user_id).into_iter().find_map(|collection| {
        collection
            .get("games")?
            .as_array()?
            .iter()
            .filter_map(|entry| entry.get("game"))
            .find(|game| game.get("id").and_then(Value::as_i64) == Some(game_id))
            .cloned()
    })
}

/// Refreshes every saved itch.io identity independently, then rebuilds the
/// combined library. A failed account remains stale and does not prevent the
/// other accounts from syncing.
pub fn refresh(paths: &DataPaths, butler: &Butler) -> Result<usize> {
    let accounts = db::accounts(paths);
    anyhow::ensure!(!accounts.is_empty(), tr!("You are not signed in to itch.io"));
    let mut last_count = 0;
    let mut errors = Vec::new();
    for account in accounts {
        match refresh_account(paths, butler, account.profile_id) {
            Ok(count) => last_count = count,
            Err(err) => errors.push(format!("{}: {err:#}", account.name())),
        }
    }
    if errors.is_empty() {
        Ok(last_count)
    } else {
        anyhow::bail!("Some itch.io accounts could not be refreshed: {}", errors.join("; "))
    }
}

/// Refreshes one chosen account, used immediately after adding it so adding a
/// second identity does not change which account the default points to.
pub fn refresh_account(paths: &DataPaths, butler: &Butler, profile_id: i64) -> Result<usize> {
    let account = db::account_for_profile(paths, profile_id)
        .ok_or_else(|| anyhow!(SessionExpired).context("the selected itch.io account is disconnected"))?;
    let (mut daemon, account) = match signed_in_profile(paths, butler, account.clone()) {
        Ok(signed) => signed,
        Err(err) => {
            crate::user::remember_with_state(paths, &account, SyncState::Failed, false)?;
            return Err(err);
        }
    };
    crate::user::remember_with_state(paths, &account, SyncState::InProgress, false)?;
    mark_sync_incomplete(paths, Some(account.user_id))?;
    let result = refresh_snapshot(&mut daemon, account.profile_id);
    match result {
        Ok((owned_key_count, snapshot)) => {
            let collection_game_count: usize =
                snapshot.iter().filter_map(|collection| collection.get("games").and_then(Value::as_array)).map(Vec::len).sum();
            log::info!(
                "itch: account refresh completed: {owned_key_count} owned keys, {} collections, {collection_game_count} collection entries",
                snapshot.len()
            );
            drop(daemon);
            save_collections(paths, account.user_id, true, snapshot)?;
            reconcile_entitlements(paths, &account)?;
            write_library(paths)
        }
        Err(err) => {
            crate::user::remember_with_state(paths, &account, SyncState::Failed, false)?;
            Err(err)
        }
    }
}

fn signed_in_profile(paths: &DataPaths, butler: &Butler, account: Account) -> Result<(Daemon, Account)> {
    let mut daemon = butler.start(paths)?;
    if let Err(err) = daemon.call("Profile.UseSavedLogin", json!({ "profileId": account.profile_id })) {
        return Err(err.context(SessionExpired).context(tr!("itch.io refused the API key: sign in again")));
    }
    Ok((daemon, account))
}

fn reconcile_entitlements(paths: &DataPaths, account: &Account) -> Result<()> {
    let identity = StoreAccountRef::new(Provider::Itch, account.user_id.to_string())?;
    let conn = db::open(paths)?.context("butler database missing after a successful itch.io refresh")?;
    let owned = db::owned(&conn, account.user_id)?;
    AccountStore::update(paths, |data| {
        data.entitlements.retain(|e| e.account != identity);
        data.entitlements.extend(owned.iter().map(|game| Entitlement {
            account: identity.clone(),
            release_id: format!("itch/{}", game.id),
            access: AccessKind::Owned,
            source: EntitlementSource::ProviderApi,
            freshness: Freshness::Current,
            available: true,
            license_owner: Some(identity.clone()),
        }));
        Ok(())
    })?;
    crate::user::remember_with_state(paths, account, SyncState::Complete, true)
}

fn refresh_snapshot(daemon: &mut crate::butler::Daemon, profile_id: i64) -> Result<(usize, Vec<Value>)> {
    refresh_snapshot_with(profile_id, |method, params| daemon.call(method, params))
}

fn refresh_snapshot_with(profile_id: i64, mut call: impl FnMut(&str, Value) -> Result<Value>) -> Result<(usize, Vec<Value>)> {
    // Butler owns the API and cache semantics. Walk every cursor page, retry
    // stale pages with `fresh`, and only replace Heronite's collection cache
    // after the whole snapshot has arrived.
    let owned = fetch_all_pages_with(&mut call, "Fetch.ProfileOwnedKeys", profile_id, None)?;
    let collections = fetch_all_pages_with(&mut call, "Fetch.ProfileCollections", profile_id, None)?;
    let mut snapshot = Vec::new();
    for collection in collections {
        let id = collection.get("id").and_then(Value::as_i64).context("butler returned an itch.io collection without an id")?;
        let title = collection.get("title").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let games = fetch_all_pages_with(&mut call, COLLECTION_GAMES_METHOD, profile_id, Some(id))
            .map_err(|err| collection_games_error(id, err))?;
        snapshot.push(json!({ "id": id, "title": title, "games": games }));
    }
    Ok((owned.len(), snapshot))
}

fn collection_games_error(collection_id: i64, err: anyhow::Error) -> anyhow::Error {
    if format!("{err:#}").contains("collection:view") {
        err.context(format!(
            "itch.io denied access to collection {collection_id}: the current credential lacks `collection:view`. sign in with itch.io again to grant the newly available read-only scope. API keys may not include this permission"
        ))
    } else {
        err.context(format!("fetching games in itch.io collection {collection_id}"))
    }
}

fn mark_sync_incomplete(paths: &DataPaths, user_id: Option<i64>) -> Result<()> {
    let Some(user_id) = user_id else { return Ok(()) };
    save_collections(paths, user_id, false, cached_collections_for(paths, user_id))
}

fn save_collections(paths: &DataPaths, user_id: i64, complete: bool, collections: Vec<Value>) -> Result<()> {
    json_store::update_value(&paths.itch_collections(), |doc| {
        let mut accounts = doc.get("accounts").and_then(Value::as_object).cloned().unwrap_or_default();
        if accounts.is_empty() {
            if let (Some(legacy_id), Some(old)) = (doc.get("userId").and_then(Value::as_i64), doc.get("collections")) {
                let legacy_complete = doc.get("complete").and_then(Value::as_bool).unwrap_or(false);
                accounts.insert(legacy_id.to_string(), json!({ "complete": legacy_complete, "collections": old }));
            }
        }
        accounts.insert(user_id.to_string(), json!({ "complete": complete, "collections": collections }));
        *doc = json!({ "accounts": accounts });
        Ok(())
    })
}

fn cached_collections_for(paths: &DataPaths, user_id: i64) -> Vec<Value> {
    let value = json_store::read_value(&paths.itch_collections()).unwrap_or(Value::Null);
    value
        .pointer(&format!("/accounts/{user_id}/collections"))
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| {
            (value.get("userId").and_then(Value::as_i64) == Some(user_id))
                .then(|| value.get("collections").and_then(Value::as_array).cloned())
                .flatten()
        })
        .unwrap_or_default()
}

/// Fetches all of a Butler listing's cursor pages, retrying any stale page
/// once with a forced network refresh. `collection_id` is only used by
/// `Fetch.Collection.Games`.
fn fetch_all_pages_with(
    call: &mut impl FnMut(&str, Value) -> Result<Value>,
    method: &str,
    profile_id: i64,
    collection_id: Option<i64>,
) -> Result<Vec<Value>> {
    const PAGE_LIMIT: usize = 100;
    const ITEM_LIMIT: usize = 100;
    collect_pages(|params| call(method, params), profile_id, collection_id, ITEM_LIMIT, PAGE_LIMIT)
}

fn collect_pages(
    mut call: impl FnMut(Value) -> Result<Value>,
    profile_id: i64,
    collection_id: Option<i64>,
    item_limit: usize,
    page_limit: usize,
) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    let mut cursor: Option<Value> = None;
    for _ in 0..page_limit {
        let mut params = json!({ "profileId": profile_id, "limit": item_limit });
        if let Some(id) = collection_id {
            params["collectionId"] = json!(id);
        }
        if let Some(value) = &cursor {
            params["cursor"] = value.clone();
        }
        let mut fresh = false;
        let page = loop {
            params["fresh"] = json!(fresh);
            let page = call(params.clone())?;
            if page.get("stale").and_then(Value::as_bool) == Some(true) && !fresh {
                fresh = true;
                continue;
            }
            anyhow::ensure!(page.get("stale").and_then(Value::as_bool) != Some(true), "butler returned stale data after a forced refresh");
            break page;
        };
        items.extend(page.get("items").and_then(Value::as_array).into_iter().flatten().cloned());
        cursor = page.get("nextCursor").filter(|v| !v.is_null()).cloned();
        if cursor.is_none() {
            return Ok(items);
        }
    }
    anyhow::bail!("butler did not finish paging after {page_limit} pages")
}

/// Rebuilds `store_cache/itch_library.json` from butler's database, without the network.
pub fn write_library(paths: &DataPaths) -> Result<usize> {
    let mut games = build(paths)?;
    preserve_previous_library_on_failed_sync(paths, &mut games);
    let count = games.len();
    store(paths).set(KEY, Value::Array(games))?;
    Ok(count)
}

fn build(paths: &DataPaths) -> Result<Vec<Value>> {
    let Some(conn) = db::open(paths)? else { return Ok(Vec::new()) };
    // Each game's installs, the one Play starts and the folders of its other ones.
    let mut caves: HashMap<i64, Cave> = HashMap::new();
    let mut others: HashMap<i64, Vec<String>> = HashMap::new();
    for cave in files::main_first(db::caves(&conn)?, &files::Picks::read(paths)) {
        match caves.entry(cave.game_id) {
            Entry::Vacant(e) => {
                e.insert(cave);
            }
            Entry::Occupied(_) => others.entry(cave.game_id).or_default().push(cave.folder.to_string_lossy().into_owned()),
        }
    }
    // butler on Linux keeps no program for a Windows-only game (the itch app
    // runs none): it is asked for the Windows one, to run under Wine.
    if !cfg!(windows) && caves.values().any(|c| c.program.is_none()) {
        if let Some(butler) = Butler::locate(paths) {
            for cave in caves.values_mut().filter(|c| c.program.is_none() && c.folder.is_dir()) {
                match butler.configure(&cave.folder, "windows") {
                    Ok(verdict) => cave.program = db::program_in(&verdict, &cave.folder).filter(|p| p.windows),
                    Err(err) => log::warn!("itch: looking for the program in {}: {err:#}", cave.folder.display()),
                }
            }
        }
    }
    // The account's games and, signed in or out, the installed ones.
    let accounts = db::accounts(paths);
    let mut entitlements: HashMap<i64, Vec<(String, String)>> = HashMap::new();
    let mut games = Vec::new();
    for account in &accounts {
        for game in db::owned(&conn, account.user_id)? {
            let owners = entitlements.entry(game.id).or_default();
            owners.push((account.user_id.to_string(), account.name().to_string()));
            if !games.iter().any(|g: &Owned| g.id == game.id) {
                games.push(game);
            }
        }
    }
    let mut acquired = HashMap::new();
    for account in &accounts {
        acquired.extend(db::acquired(&conn, account.user_id)?);
    }
    for game in db::installed(&conn)? {
        if !games.iter().any(|g| g.id == game.id) {
            games.push(game);
        }
    }
    let collections = cached_collections(paths, &accounts);
    let mut members: HashMap<i64, Vec<String>> = HashMap::new();
    let mut collection_games = Vec::new();
    for collection in &collections {
        let Some(title) = collection.get("title").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else { continue };
        let Some(list) = collection.get("games").and_then(Value::as_array) else { continue };
        for entry in list {
            let Some(game) = entry.get("game").filter(|g| !g.is_null()) else { continue };
            let Some(id) = game.get("id").and_then(Value::as_i64) else { continue };
            let target = members.entry(id).or_default();
            if !target.iter().any(|name| name.eq_ignore_ascii_case(title)) {
                target.push(title.to_string());
            }
            if !games.iter().any(|g| g.id == id) && !collection_games.iter().any(|g: &Owned| g.id == id) {
                if let Some(game) = collection_game(game) {
                    collection_games.push(game);
                }
            }
        }
    }
    // Collection membership is a discovery source, not proof of a license.
    // Include native-platform entries so the user can see their collections,
    // while preserving an empty entitlement list for collection-only games.
    games.extend(collection_games);
    games.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()).then(a.id.cmp(&b.id)));
    Ok(games
        .iter()
        .filter(|g| g.windows || (g.linux && !cfg!(windows)) || caves.contains_key(&g.id))
        .map(|g| {
            let mut info = to_game_info(g, caves.get(&g.id), members.get(&g.id).map(Vec::as_slice).unwrap_or_default());
            if let Some(at) = acquired.get(&g.id).and_then(|at| instant(at)) {
                info["acquired"] = json!(at);
            }
            if let Some(folders) = others.get(&g.id) {
                info[OTHER_INSTALLS] = json!(folders);
            }
            let owners = entitlements.get(&g.id).cloned().unwrap_or_default();
            info["extra"]["itchEntitlements"] = json!(owners
                .iter()
                .map(|(id, name)| json!({ "accountId": id, "accountName": name, "access": "owned" }))
                .collect::<Vec<_>>());
            if owners.is_empty() && members.contains_key(&g.id) {
                info["extra"]["itchAccess"] = json!("collection_only");
            }
            let selected = AccountStore::load(paths).ok().and_then(|store| store.defaults.get(&Provider::Itch).cloned());
            let account_id = owners.iter().find(|(id, _)| selected.as_ref().is_some_and(|s| s.account_id == *id)).map(|(id, _)| id.clone());
            if let Some(id) = account_id {
                info["extra"]["itchAccountId"] = json!(id);
            }
            info
        })
        .collect())
}

/// A date of butler's database ("2019-03-07 12:34:56.789+00:00") as an RFC
/// 3339 instant; one in another form is kept when it starts with its day.
fn instant(raw: &str) -> Option<String> {
    let raw = raw.trim();
    match chrono::DateTime::parse_from_rfc3339(&raw.replacen(' ', "T", 1)) {
        Ok(at) => Some(at.to_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        Err(_) => chrono::NaiveDate::parse_from_str(raw.get(..10)?, "%Y-%m-%d").ok().map(|_| raw.to_string()),
    }
}

fn collection_game(game: &Value) -> Option<Owned> {
    let id = game.get("id")?.as_i64()?;
    let text = |camel: &str, snake: &str| {
        game.get(camel).or_else(|| game.get(snake)).and_then(Value::as_str).unwrap_or_default().trim().to_string()
    };
    let classification = game.get("classification").and_then(Value::as_str).unwrap_or("game");
    if !matches!(classification, "game" | "tool") {
        return None;
    }
    // butlerd serializes API game fields as camelCase. Platform support is in
    // `platforms` and `scannedPlatforms`, not the itch HTTP API's `traits`.
    let has_platform = |platform: &str| {
        let declared = game.get("platforms").and_then(|platforms| platforms.get(platform)).is_some_and(|value| match value {
            Value::String(s) => !s.trim().is_empty(),
            Value::Bool(enabled) => *enabled,
            Value::Null => false,
            _ => true,
        });
        let scanned = game.get("scannedPlatforms").or_else(|| game.get("scanned_platforms")).and_then(Value::as_array);
        declared
            || scanned.is_some_and(|items| {
                items.iter().filter_map(Value::as_str).any(|item| item == platform || item.starts_with(&format!("{platform}-")))
            })
    };
    Some(Owned {
        id,
        title: text("title", "title"),
        url: text("url", "url"),
        cover: text("coverUrl", "cover_url"),
        short_text: text("shortText", "short_text"),
        windows: has_platform("windows"),
        linux: has_platform("linux"),
    })
}

fn cached_collections(paths: &DataPaths, accounts: &[Account]) -> Vec<Value> {
    let value = json_store::read_value(&paths.itch_collections()).unwrap_or(Value::Null);
    let mut result = Vec::new();
    for account in accounts {
        let collections =
            value.pointer(&format!("/accounts/{}/collections", account.user_id)).and_then(Value::as_array).cloned().or_else(|| {
                (value.get("userId").and_then(Value::as_i64) == Some(account.user_id))
                    .then(|| value.get("collections").and_then(Value::as_array).cloned())
                    .flatten()
            });
        if let Some(collections) = collections {
            result.extend(collections);
        }
    }
    result
}

pub fn clear_collections(paths: &DataPaths) -> Result<()> {
    json_store::write(&paths.itch_collections(), &json!({ "userId": null, "complete": true, "collections": [] }))
}

fn preserve_previous_library_on_failed_sync(paths: &DataPaths, games: &mut Vec<Value>) {
    let Some(account) = db::account(paths) else { return };
    let cache = json_store::read_value(&paths.itch_collections()).unwrap_or(Value::Null);
    let incomplete = cache.pointer(&format!("/accounts/{}/complete", account.user_id)).and_then(Value::as_bool) == Some(false)
        || (cache.get("complete").and_then(Value::as_bool) == Some(false)
            && cache.get("userId").and_then(Value::as_i64) == Some(account.user_id));
    if !incomplete {
        return;
    }
    let Some(previous) = store(paths).get(KEY).and_then(|value| value.as_array().cloned()) else { return };
    for mut game in previous {
        let Some(app_name) = game.get("app_name").and_then(Value::as_str) else { continue };
        if games.iter().any(|current| current.get("app_name").and_then(Value::as_str) == Some(app_name)) {
            continue;
        }
        // Retain the title during an incomplete sync, but don't claim an old
        // install path is still present if Butler no longer reports its cave.
        game["is_installed"] = Value::Bool(false);
        game["install"] = json!({});
        games.push(game);
    }
}

/// One owned game (and its install) as a `GameInfo`.
pub(crate) fn to_game_info(game: &Owned, cave: Option<&Cave>, collections: &[String]) -> Value {
    let title = if game.title.is_empty() { "???" } else { game.title.as_str() };
    let linux_build = game.linux && !cfg!(windows);
    let (is_installed, install, linux) = match cave {
        Some(c) => {
            // Without a program found, the game settings can name one.
            let known = c.program.is_some() || c.tagged_windows.is_some();
            let linux = if known { !c.windows() } else { linux_build && !game.windows };
            let mut install = json!({
                "install_path": c.folder.to_string_lossy(),
                "install_size": file_size(c.size as f64),
                "platform": if linux { "linux" } else { "Windows" },
                "is_dlc": false,
            });
            if let Some(p) = &c.program {
                install["executable"] = json!(p.path.to_string_lossy());
            }
            (true, install, linux)
        }
        None => (false, json!({}), linux_build),
    };
    // butler names a new install's folder after the last part of the game's
    // page address: "Stop, delete files" deletes that one.
    let slug = game.url.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty() && !s.contains(':'));
    let folder = cave
        .and_then(|c| c.folder.file_name().map(|f| f.to_string_lossy().into_owned()))
        .or_else(|| slug.map(str::to_string))
        .unwrap_or_else(|| remove_special_characters(title));
    json!({
        "runner": "itch",
        "app_name": game.id.to_string(),
        "title": title,
        // itch.io has one picture of a game, 315 × 250.
        "art_cover": game.cover,
        "art_square": game.cover,
        "description": game.short_text,
        "is_installed": is_installed,
        "install": install,
        "folder_name": if folder.is_empty() { game.id.to_string() } else { folder },
        "is_linux_native": linux,
        "is_mac_native": false,
        "cloud_save_enabled": false,
        "canRunOffline": true,
        "extra": {
            "about": { "description": game.short_text },
            "storeUrl": game.url,
            "itchCollections": collections,
        },
    })
}

fn cached(paths: &DataPaths) -> Vec<Value> {
    match store(paths).get(KEY) {
        Some(Value::Array(list)) => list,
        _ => build(paths).unwrap_or_default(),
    }
}

pub fn game_info(paths: &DataPaths, app_name: &str) -> Option<Value> {
    cached(paths).into_iter().find(|g| g.get("app_name").and_then(Value::as_str) == Some(app_name))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub owned: usize,
    pub installed: usize,
}

pub fn stats(paths: &DataPaths) -> Stats {
    let games = cached(paths);
    Stats { owned: games.len(), installed: games.iter().filter(|g| g.get("is_installed").and_then(Value::as_bool) == Some(true)).count() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{cave, library, verdict};
    use heronite_data::json_store;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    #[test]
    fn pages_owned_keys_and_collections_and_forces_stale_pages_fresh() {
        let responses = RefCell::new(VecDeque::from([
            json!({ "stale": true, "items": [{"id": "stale"}], "nextCursor": {"page": 9} }),
            json!({ "stale": false, "items": [{"id": 1}], "nextCursor": {"page": 2} }),
            json!({ "items": [{"id": 2}] }),
        ]));
        let requests = RefCell::new(Vec::new());
        let found = collect_pages(
            |params| {
                requests.borrow_mut().push(params);
                Ok(responses.borrow_mut().pop_front().unwrap())
            },
            7,
            Some(42),
            1,
            3,
        )
        .unwrap();
        assert_eq!(found, [json!({"id": 1}), json!({"id": 2})]);
        let requests = requests.borrow();
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0]["fresh"], false);
        assert_eq!(requests[1]["fresh"], true);
        assert_eq!(requests[0]["collectionId"], 42);
        assert_eq!(requests[2]["cursor"], json!({ "page": 2 }));
    }

    #[test]
    fn refresh_uses_the_supported_nested_collection_games_request() {
        let requests = RefCell::new(Vec::new());
        let snapshot = refresh_snapshot_with(7, |method, params| {
            requests.borrow_mut().push((method.to_string(), params.clone()));
            let items = match method {
                "Fetch.ProfileOwnedKeys" => vec![],
                "Fetch.ProfileCollections" => vec![json!({ "id": 42, "title": "Favorites" })],
                COLLECTION_GAMES_METHOD => vec![json!({ "game": { "id": 55, "title": "Game" } })],
                other => anyhow::bail!("Method '{other}' not found"),
            };
            Ok(json!({ "items": items }))
        })
        .unwrap();

        assert_eq!(snapshot.0, 0);
        assert_eq!(snapshot.1[0]["id"], 42);
        assert_eq!(snapshot.1[0]["games"][0]["game"]["id"], 55);
        let requests = requests.borrow();
        assert_eq!(
            requests.iter().map(|(method, _)| method.as_str()).collect::<Vec<_>>(),
            ["Fetch.ProfileOwnedKeys", "Fetch.ProfileCollections", "Fetch.Collection.Games",]
        );
        assert_eq!(requests[2].1["collectionId"], 42);
        assert_eq!(requests[2].1["profileId"], 7);
    }

    #[test]
    fn collection_scope_failure_explains_reauthorization() {
        let err = collection_games_error(42, anyhow!("API key does not allow collection:view"));
        let message = format!("{err:#}");
        assert!(message.contains("sign in with itch.io again"));
        assert!(message.contains("API keys may not include this permission"));
        assert!(message.contains("API key does not allow collection:view"));
    }

    #[test]
    fn two_profiles_with_the_same_release_form_one_library_row_with_two_access_records() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        let conn = library(&paths);
        conn.execute_batch(
            "INSERT INTO profiles (id, api_key, user_id, last_connected) VALUES (7, 'key-a', 7, '2'), (8, 'key-b', 8, '1');
             INSERT INTO users (id, username, display_name) VALUES (7, 'same', 'Same name'), (8, 'same', 'Same name');
             INSERT INTO games (id, title, classification, linux) VALUES (42, 'A game', 'game', 'all');
             INSERT INTO download_keys (id, game_id, owner_id) VALUES (1, 42, 7), (2, 42, 8);",
        )
        .unwrap();

        assert_eq!(write_library(&paths).unwrap(), 1);
        let rows = store(&paths).get(KEY).unwrap();
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["app_name"], "42");
        assert_eq!(rows[0]["extra"]["itchEntitlements"].as_array().unwrap().len(), 2);
        assert_eq!(rows[0]["extra"]["itchEntitlements"][0]["accountName"], "Same name");
        assert_eq!(rows[0]["extra"]["itchEntitlements"][1]["accountName"], "Same name");
    }

    #[test]
    fn collection_items_resolve_to_the_default_for_butler_validation_without_claiming_access() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        let conn = library(&paths);
        conn.execute_batch(
            "INSERT INTO profiles (id, api_key, user_id) VALUES (7, 'key-a', 7);
             INSERT INTO users (id, username, display_name) VALUES (7, 'heron', 'Heron');",
        )
        .unwrap();
        let account = db::account_for_profile(&paths, 7).unwrap();
        crate::user::remember(&paths, &account).unwrap();
        json_store::write(
            &paths.itch_collections(),
            &json!({ "userId": 7, "complete": true, "collections": [{ "title": "Wishlist", "games": [{ "game": { "id": 55 } }] }] }),
        )
        .unwrap();

        assert_eq!(account_for_game(&paths, "55", None).unwrap(), "7");
        assert_eq!(account_for_game(&paths, "55", Some("7")).unwrap(), "7");
        assert!(account_for_game(&paths, "56", None).is_err(), "collection membership is required before provider validation");
        assert!(account_for_game(&paths, "55", Some("8")).is_err(), "a disconnected identity is never substituted");
        assert!(AccountStore::load(&paths).unwrap().entitlements.is_empty(), "selection must not invent an entitlement");
    }

    #[test]
    fn owned_games_with_their_installs_become_the_library() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        assert_eq!(write_library(&paths).unwrap(), 0, "no database yet");
        let conn = library(&paths);
        let games = dir.path().join("Games");
        conn.execute("INSERT INTO install_locations (id, path) VALUES ('heronite', ?1)", [games.to_string_lossy()]).unwrap();
        conn.execute_batch(
            "INSERT INTO profiles (id, api_key, user_id) VALUES (7, 'key', 7);
             INSERT INTO games (id, title, url, cover_url, short_text, classification, windows, linux) VALUES
               (10, 'Celeste Classic', 'https://maddy.itch.io/celeste', 'https://img.itch.zone/c.png', 'Climb', 'game', 'all', 'all'),
               (20, 'Penguin: Story', '', '', '', 'game', 'amd64', NULL),
               (30, 'Linux Only', '', '', '', 'game', NULL, 'all'),
               (40, 'Web Only', '', '', '', 'game', NULL, NULL);
             INSERT INTO download_keys (id, game_id, owner_id, created_at) VALUES
               (1, 10, 7, '2024-01-01 00:00:00+00:00'), (2, 20, 7, NULL), (3, 30, 7, '2021-05-02'), (4, 40, 7, NULL),
               (5, 10, 7, '2019-03-07 12:34:56.789+00:00'), (6, 20, 99, '2018-01-01 00:00:00+00:00');",
        )
        .unwrap();
        cave(&conn, "c1", 20, ("penguin-story", ""), &verdict(&[("Penguin.exe", "windows", "amd64")]), "2026-01-01T00:00:00Z");

        cave(&conn, "c2", 30, ("linux-only", ""), &json!({"candidates": null}).to_string(), "2026-01-01T00:00:00Z");

        json_store::write(
            &paths.itch_collections(),
            &json!({ "userId": 7, "complete": true, "collections": [
                { "id": 1, "title": "Favourites", "games": [
                    { "game": { "id": 10, "title": "Celeste Classic", "url": "https://maddy.itch.io/celeste", "coverUrl": "https://img.itch.zone/c.png", "classification": "game", "platforms": { "linux": "all", "windows": "all" } } },
                    { "game": { "id": 50, "title": "Collection Only", "url": "https://author.itch.io/collection-only", "coverUrl": "https://img.itch.zone/collection.png", "shortText": "A listed game", "classification": "game", "scannedPlatforms": ["linux-amd64"] } }
                ] },
                { "id": 2, "title": "Backlog", "games": [
                    { "game": { "id": 10, "title": "Celeste Classic", "url": "https://maddy.itch.io/celeste", "classification": "game", "platforms": { "linux": "all", "windows": "all" } } },
                    { "game": { "id": 50, "title": "Collection Only", "url": "https://author.itch.io/collection-only", "coverUrl": "https://img.itch.zone/collection.png", "shortText": "A listed game", "classification": "game", "scannedPlatforms": ["linux-amd64"] } }
                ] }
            ] }),
        )
        .unwrap();
        let expected: &[&str] = &["Celeste Classic", "Collection Only", "Linux Only", "Penguin: Story"];
        assert_eq!(write_library(&paths).unwrap(), expected.len());
        let raw = json_store::read_value(&paths.itch_library()).unwrap();
        assert!(raw["__timestamp"]["library"].is_string(), "the Collection reads a library only with its timestamp");
        let list = raw["library"].as_array().unwrap();
        let titles: Vec<_> = list.iter().map(|g| g["title"].as_str().unwrap()).collect();
        assert_eq!(titles, expected);

        let celeste = &list[0];
        assert_eq!((celeste["runner"].as_str(), celeste["app_name"].as_str()), (Some("itch"), Some("10")));
        assert_eq!((celeste["is_installed"].as_bool(), &celeste["install"]), (Some(false), &json!({})));
        assert_eq!(celeste["art_cover"], "https://img.itch.zone/c.png");
        assert_eq!(celeste["extra"]["storeUrl"], "https://maddy.itch.io/celeste");
        assert_eq!(celeste["extra"]["itchCollections"], json!(["Favourites", "Backlog"]));
        assert_eq!(celeste["extra"]["itchEntitlements"].as_array().unwrap().len(), 1);
        assert_eq!(celeste["folder_name"], "celeste", "the folder butler makes");
        assert_eq!(celeste["is_linux_native"], !cfg!(windows));
        assert_eq!(celeste["acquired"], "2019-03-07T12:34:56Z", "its first key");

        let collection_only = list.iter().find(|g| g["app_name"] == "50").unwrap();
        assert_eq!(collection_only["extra"]["itchCollections"], json!(["Favourites", "Backlog"]));
        assert_eq!(collection_only["extra"]["itchEntitlements"], json!([]));
        assert_eq!(collection_only["extra"]["itchAccess"], "collection_only");
        assert_eq!(collection_only["art_cover"], "https://img.itch.zone/collection.png");
        assert_eq!(collection_only["description"], "A listed game");
        assert_eq!(collection_only["is_linux_native"], !cfg!(windows));

        let penguin = list.iter().find(|g| g["app_name"] == "20").unwrap();
        assert_eq!(penguin["is_installed"], true);
        assert_eq!(penguin["folder_name"], "penguin-story");
        assert_eq!(penguin["install"]["install_path"].as_str(), Some(games.join("penguin-story").to_string_lossy().as_ref()));
        assert_eq!(
            penguin["install"]["executable"].as_str(),
            Some(games.join("penguin-story").join("Penguin.exe").to_string_lossy().as_ref())
        );
        assert_eq!(
            (penguin["install"]["platform"].as_str(), penguin["install"]["install_size"].as_str()),
            (Some("Windows"), Some("2 KiB"))
        );
        assert_eq!(penguin["is_linux_native"], false);
        assert!(penguin.get("acquired").is_none(), "no date, and another account's key does not count");

        let linux_only = list.iter().find(|g| g["app_name"] == "30").unwrap();
        assert_eq!(linux_only["is_installed"], true);
        assert!(linux_only["install"].get("executable").is_none(), "the game settings can name one");
        assert_eq!(linux_only["install"]["platform"], if cfg!(windows) { "Windows" } else { "linux" });
        assert_eq!(linux_only["acquired"], "2021-05-02");

        assert_eq!(stats(&paths), Stats { owned: expected.len(), installed: 2 });
        assert_eq!(game_info(&paths, "20").unwrap()["title"], "Penguin: Story");
        assert!(game_info(&paths, "40").is_none());

        // A second file of an installed game: the last one is the one Play starts, until another is picked.
        cave(&conn, "c3", 20, ("penguin-story 2", ""), &verdict(&[("Old.exe", "windows", "amd64")]), "2026-02-01T00:00:00Z");
        let folders = || {
            let game = game_info(&paths, "20").unwrap();
            let folder = |v: &Value| v.as_str().unwrap().rsplit(['/', '\\']).next().unwrap().to_string();
            (folder(&game["install"]["install_path"]), folder(&game[OTHER_INSTALLS][0]))
        };
        write_library(&paths).unwrap();
        assert_eq!(folders(), ("penguin-story 2".into(), "penguin-story".into()));
        files::set_main(&paths, "20", "c1").unwrap();
        assert_eq!(folders(), ("penguin-story".into(), "penguin-story 2".into()));
        assert!(files::set_main(&paths, "20", "c2").is_err(), "an install of another game");
        assert!(game_info(&paths, "30").unwrap().get(OTHER_INSTALLS).is_none());

        conn.execute("DELETE FROM profiles", []).unwrap();
        crate::ops::tests::write_updates(&paths, &["20"]);
        crate::user::logout(&paths).unwrap();
        let titles: Vec<String> = cached(&paths).iter().map(|g| g["title"].as_str().unwrap().to_string()).collect();
        assert_eq!(titles, ["Linux Only", "Penguin: Story"]);
        assert!(crate::ops::cached_updates(&paths).is_empty());
    }

    #[test]
    fn an_incomplete_account_sync_keeps_the_previous_library_entries() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        let conn = library(&paths);
        conn.execute("INSERT INTO profiles (id, api_key, user_id) VALUES (7, 'key', 7)", []).unwrap();
        json_store::write(&paths.itch_collections(), &json!({ "userId": 7, "complete": false, "collections": [] })).unwrap();
        store(&paths)
            .set(
                KEY,
                json!([{
                    "runner": "itch",
                    "app_name": "50",
                    "title": "Previously known game",
                    "is_installed": true,
                    "install": { "install_path": "/old/path" }
                }]),
            )
            .unwrap();

        assert_eq!(write_library(&paths).unwrap(), 1);
        let game = &store(&paths).get(KEY).unwrap()[0];
        assert_eq!(game["app_name"], "50");
        assert_eq!(game["title"], "Previously known game");
        assert_eq!(game["is_installed"], false);
        assert_eq!(game["install"], json!({}));
    }
}
