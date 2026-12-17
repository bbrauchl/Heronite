use anyhow::{Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use heronite_data::storefront_accounts::{AccountRef as StoreAccountRef, ConnectionState, Provider, StorefrontAccount, SyncState};
use heronite_data::{storefront_accounts::AccountStore, DataPaths};
use heronite_i18n::tr;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::Url;

use crate::butler::Butler;
use crate::db::{self, Account};
use crate::library;

/// Where the user makes an API key.
pub const KEYS_URL: &str = "https://itch.io/user/settings/api-keys";
pub const OAUTH_REDIRECT_URI: &str = "heronite://itch-auth";
/// Third-party OAuth scopes accepted by itch.io for Heronite's registered
/// client. The official itch app's special `itch` scope is first-party-only;
/// `collection:view` is required by the server API but is rejected by OAuth.
/// Use a user-generated API key for collection-game sync instead.
pub const OAUTH_SCOPES: &str = "profile:me profile:owned profile:collections game:view:uploads";
/// Opt-in experiment for requesting itch.io's documented write scope.
const EXPERIMENT_COLLECTION_EDIT_ENV: &str = "HERONITE_ITCH_EXPERIMENT_COLLECTION_EDIT";
/// Opt-in experiment for requesting the server API's read scope via OAuth.
const EXPERIMENT_COLLECTION_VIEW_ENV: &str = "HERONITE_ITCH_EXPERIMENT_COLLECTION_VIEW";
/// Public OAuth app ID registered for [`OAUTH_REDIRECT_URI`].
pub const DEFAULT_OAUTH_CLIENT_ID: &str = "3899a25f2bf2425068c7cdacacf9c58e";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthLoginRequest {
    pub url: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub verifier: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthCallback {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

pub fn oauth_client_id() -> Option<String> {
    std::env::var("HERONITE_ITCH_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| option_env!("HERONITE_ITCH_CLIENT_ID").map(str::to_owned))
        .or_else(|| Some(DEFAULT_OAUTH_CLIENT_ID.to_string()))
}

/// Creates itch.io's official OAuth 2.0 Authorization Code + PKCE request.
pub fn begin_oauth(client_id: &str) -> Result<OAuthLoginRequest> {
    let edit_experiment = std::env::var(EXPERIMENT_COLLECTION_EDIT_ENV).is_ok_and(|value| value == "1");
    let view_experiment = std::env::var(EXPERIMENT_COLLECTION_VIEW_ENV).is_ok_and(|value| value == "1");
    let scopes = requested_oauth_scopes(view_experiment, edit_experiment);
    begin_oauth_with_scopes(client_id, &scopes)
}

fn requested_oauth_scopes(collection_view_experiment: bool, collection_edit_experiment: bool) -> String {
    let mut scopes = OAUTH_SCOPES.to_string();
    if collection_view_experiment {
        scopes.push_str(" collection:view");
    }
    if collection_edit_experiment {
        scopes.push_str(" collection:edit");
    }
    scopes
}

fn begin_oauth_with_scopes(client_id: &str, scopes: &str) -> Result<OAuthLoginRequest> {
    anyhow::ensure!(!client_id.trim().is_empty(), "itch.io browser sign-in is not configured (missing OAuth client ID)");
    let mut verifier_bytes = [0u8; 32];
    let mut state_bytes = [0u8; 32];
    getrandom::fill(&mut verifier_bytes).map_err(|e| anyhow::anyhow!("creating itch.io PKCE verifier: {e}"))?;
    getrandom::fill(&mut state_bytes).map_err(|e| anyhow::anyhow!("creating itch.io OAuth state: {e}"))?;
    let verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);
    let state = URL_SAFE_NO_PAD.encode(state_bytes);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse("https://itch.io/user/oauth")?;
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("scope", scopes)
        .append_pair("redirect_uri", OAUTH_REDIRECT_URI)
        .append_pair("response_type", "code")
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    Ok(OAuthLoginRequest {
        url: url.to_string(),
        client_id: client_id.to_string(),
        redirect_uri: OAUTH_REDIRECT_URI.into(),
        verifier,
        state,
    })
}

/// Completes a browser callback only for the in-flight request that issued its
/// state value. Butler owns the resulting OAuth credentials.
pub fn complete_oauth(paths: &DataPaths, butler: &Butler, request: &OAuthLoginRequest, callback: &OAuthCallback) -> Result<Account> {
    let code = callback_code(request, callback)?;
    let mut daemon = butler.start(paths)?;
    let profile = daemon.call(
        "Profile.LoginWithOAuthCode",
        json!({
            "code": code,
            "codeVerifier": request.verifier,
            "redirectUri": request.redirect_uri,
            "clientId": request.client_id,
        }),
    )?;
    let id = profile.pointer("/profile/id").and_then(Value::as_i64).context("butler returned no itch.io profile")?;
    drop(daemon);
    let account = db::account_for_profile(paths, id).context("butler did not persist the authenticated itch.io profile")?;
    remember(paths, &account)?;
    library::write_library(paths)?;
    Ok(account)
}

fn callback_code<'a>(request: &OAuthLoginRequest, callback: &'a OAuthCallback) -> Result<&'a str> {
    anyhow::ensure!(
        callback.state.as_deref() == Some(request.state.as_str()),
        "itch.io sign-in callback did not match the pending login request"
    );
    if let Some(error) = callback.error.as_deref().filter(|e| !e.is_empty()) {
        anyhow::bail!("itch.io sign-in was not completed: {}", error.chars().take(160).collect::<String>());
    }
    callback.code.as_deref().filter(|s| !s.is_empty()).context("itch.io sign-in callback did not include an authorization code")
}

/// Whether an account is signed in. Reads the database, runs nothing.
pub fn is_logged_in(paths: &DataPaths) -> bool {
    !db::accounts(paths).is_empty()
}

/// The signed-in account.
pub fn account(paths: &DataPaths) -> Option<Account> {
    let accounts = db::accounts(paths);
    match AccountStore::load(paths).ok().and_then(|data| data.defaults.get(&Provider::Itch).cloned()) {
        Some(default) => accounts.into_iter().find(|a| a.user_id.to_string() == default.account_id),
        None => accounts.into_iter().next(),
    }
}

/// The key as pasted: trimmed, without the quotes or `Bearer ` a copy can carry.
fn clean_key(text: &str) -> String {
    let key = text.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    key.strip_prefix("Bearer ").unwrap_or(key).trim().to_string()
}

/// Adds or reauthenticates the stable identity returned by butler. Other
/// profiles and their credentials remain untouched.
pub fn login(paths: &DataPaths, butler: &Butler, key: &str) -> Result<Account> {
    let key = clean_key(key);
    anyhow::ensure!(!key.is_empty(), tr!("Paste your itch.io API key"));
    let mut daemon = butler.start(paths)?;
    let profile = daemon
        .call("Profile.LoginWithAPIKey", json!({ "apiKey": key }))
        .map_err(|e| e.context(tr!("itch.io did not accept the API key")))?;
    let id = profile.pointer("/profile/id").and_then(Value::as_i64).context("butler gave no profile")?;
    drop(daemon);
    let account = db::account_for_profile(paths, id).context(tr!("itch.io did not accept the API key"))?;
    remember(paths, &account)?;
    library::write_library(paths)?;
    Ok(account)
}

pub(crate) fn remember(paths: &DataPaths, account: &Account) -> Result<()> {
    remember_with_state(paths, account, SyncState::Never, false)
}

pub(crate) fn remember_with_state(paths: &DataPaths, account: &Account, sync: SyncState, refresh_time: bool) -> Result<()> {
    let identity = StoreAccountRef::new(Provider::Itch, account.user_id.to_string())?;
    AccountStore::update(paths, |data| {
        if sync != SyncState::Complete {
            for entitlement in data.entitlements.iter_mut().filter(|e| e.account == identity) {
                entitlement.freshness = heronite_data::storefront_accounts::Freshness::Stale;
            }
        }
        let last_sync_unix = refresh_time.then_some(chrono::Utc::now().timestamp());
        if let Some(saved) = data.accounts.iter_mut().find(|saved| saved.identity == identity) {
            saved.display_name = account.name().to_string();
            saved.credential_ref = Some(format!("butler-profile:{}", account.profile_id));
            saved.connection = ConnectionState::Connected;
            if sync != SyncState::Never {
                saved.sync = sync;
            }
            if last_sync_unix.is_some() {
                saved.last_sync_unix = last_sync_unix;
            }
            Ok(())
        } else {
            data.connect(StorefrontAccount {
                identity,
                display_name: account.name().to_string(),
                credential_ref: Some(format!("butler-profile:{}", account.profile_id)),
                connection: ConnectionState::Connected,
                sync,
                last_sync_unix,
                extra: Default::default(),
            })
        }
    })
}

pub(crate) fn mark_expired(paths: &DataPaths, account: &Account) -> Result<()> {
    let identity = StoreAccountRef::new(Provider::Itch, account.user_id.to_string())?;
    AccountStore::update(paths, |data| {
        for entitlement in data.entitlements.iter_mut().filter(|e| e.account == identity) {
            entitlement.freshness = heronite_data::storefront_accounts::Freshness::Stale;
        }
        if let Some(saved) = data.accounts.iter_mut().find(|a| a.identity == identity) {
            saved.connection = ConnectionState::Expired;
            saved.sync = SyncState::Failed;
        }
        Ok(())
    })
}

/// Signs out: butler forgets the key, and the library keeps only the installed games (their files stay), with no updates.
pub fn logout(paths: &DataPaths) -> Result<()> {
    let accounts = db::accounts(paths);
    for account in accounts {
        logout_account(paths, account.profile_id)?;
    }
    library::clear_collections(paths)?;
    library::write_library(paths)?;
    crate::ops::forget_updates(paths);
    Ok(())
}

/// Disconnects one itch.io identity without disturbing other saved profiles,
/// installations or the shared Butler database.
pub fn logout_account(paths: &DataPaths, profile_id: i64) -> Result<()> {
    let account = db::account_for_profile(paths, profile_id);
    if account.is_some() {
        let butler = Butler::locate_or_install(paths)?;
        let mut daemon = butler.start(paths)?;
        daemon.call("Profile.Forget", json!({ "profileId": profile_id }))?;
    }
    if let Some(account) = account {
        let identity = StoreAccountRef::new(Provider::Itch, account.user_id.to_string())?;
        AccountStore::update(paths, |data| {
            data.disconnect(&identity);
            Ok(())
        })?;
    }
    crate::ops::forget_updates(paths);
    library::write_library(paths)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_key_is_cleaned() {
        assert_eq!(clean_key("  abc123 \n"), "abc123");
        assert_eq!(clean_key("\"abc123\""), "abc123");
        assert_eq!(clean_key("Bearer abc123"), "abc123");
        assert_eq!(clean_key(" "), "");
    }

    #[test]
    fn browser_login_uses_pkce_s256_and_a_custom_callback() {
        let request = begin_oauth_with_scopes("public-client-123", OAUTH_SCOPES).unwrap();
        let url = Url::parse(&request.url).unwrap();
        let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(request.verifier.as_bytes()));
        assert_eq!(url.path(), "/user/oauth");
        assert_eq!(query["client_id"], "public-client-123");
        assert_eq!(query["scope"], OAUTH_SCOPES);
        assert!(!query["scope"].split_whitespace().any(|scope| scope == "collection:view"));
        assert_eq!(query["redirect_uri"], OAUTH_REDIRECT_URI);
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["code_challenge"], challenge);
        assert_eq!(query["state"], request.state);
        assert_ne!(request.verifier, request.state);
    }

    #[test]
    fn collection_edit_experiment_only_adds_the_opt_in_write_scope() {
        assert_eq!(requested_oauth_scopes(false, false), OAUTH_SCOPES);
        let scopes = requested_oauth_scopes(false, true);
        assert!(scopes.ends_with(" collection:edit"));
        assert!(!scopes.contains("collection:view"));

        let request = begin_oauth_with_scopes("public-client-123", &scopes).unwrap();
        let query: std::collections::HashMap<_, _> = Url::parse(&request.url).unwrap().query_pairs().into_owned().collect();
        assert_eq!(query["scope"], scopes);
    }

    #[test]
    fn collection_view_experiment_adds_only_the_api_read_scope() {
        assert_eq!(requested_oauth_scopes(false, false), OAUTH_SCOPES);
        let scopes = requested_oauth_scopes(true, false);
        assert!(scopes.ends_with(" collection:view"));
        assert!(!scopes.contains("collection:edit"));

        let request = begin_oauth_with_scopes("public-client-123", &scopes).unwrap();
        let query: std::collections::HashMap<_, _> = Url::parse(&request.url).unwrap().query_pairs().into_owned().collect();
        assert_eq!(query["scope"], scopes);
    }

    #[test]
    fn callback_state_is_bound_to_the_login_request() {
        let request = begin_oauth("public-client-123").unwrap();
        let good = OAuthCallback { code: Some("not-a-real-code".into()), state: Some(request.state.clone()), error: None };
        assert_eq!(callback_code(&request, &good).unwrap(), "not-a-real-code");
        let wrong = OAuthCallback { state: Some("another-login".into()), ..good };
        assert!(callback_code(&request, &wrong).unwrap_err().to_string().contains("did not match"));
    }
}
