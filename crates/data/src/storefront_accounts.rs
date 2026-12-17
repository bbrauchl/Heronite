//! Storefront identities and evidence about their access to provider releases.
//!
//! Credentials are deliberately absent: each adapter keeps secrets in its own
//! existing private store. This sidecar is versioned JSON, matching the rest of
//! the data layer, and its updates use the atomic, per-path writer.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{json_store, DataPaths};

const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Itch,
    Gog,
    Amazon,
    Epic,
    Steam,
}

impl Provider {
    pub fn key(self) -> &'static str {
        match self {
            Self::Itch => "itch",
            Self::Gog => "gog",
            Self::Amazon => "amazon",
            Self::Epic => "epic",
            Self::Steam => "steam",
        }
    }
}

/// A stable provider ID, namespaced by `provider`; it is never a username.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AccountRef {
    pub provider: Provider,
    pub account_id: String,
}

impl AccountRef {
    pub fn new(provider: Provider, account_id: impl Into<String>) -> Result<Self> {
        let account_id = account_id.into();
        if account_id.trim().is_empty() {
            bail!("account ID must be a stable, nonempty provider ID");
        }
        Ok(Self { provider, account_id })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    #[default]
    Connected,
    Expired,
    Disconnected,
    Discovered,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    #[default]
    Never,
    InProgress,
    Complete,
    Partial,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorefrontAccount {
    pub identity: AccountRef,
    pub display_name: String,
    /// Opaque name/ID understood only by the provider adapter, never a token.
    pub credential_ref: Option<String>,
    pub connection: ConnectionState,
    pub sync: SyncState,
    pub last_sync_unix: Option<i64>,
    #[serde(default)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    Owned,
    Shared,
    Subscription,
    Free,
    #[default]
    Unknown,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntitlementSource {
    ProviderApi,
    ProviderClient,
    Collection,
    Imported,
    #[default]
    LegacyUnverified,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Current,
    Stale,
    #[default]
    Unverified,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entitlement {
    pub account: AccountRef,
    /// Provider release ID, including a provider namespace and any edition/platform suffix.
    pub release_id: String,
    pub access: AccessKind,
    pub source: EntitlementSource,
    pub freshness: Freshness,
    pub available: bool,
    /// Present only if the provider gave reliable owner identity evidence.
    pub license_owner: Option<AccountRef>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountStore {
    #[serde(default = "schema_version")]
    pub version: u32,
    #[serde(default)]
    pub accounts: Vec<StorefrontAccount>,
    /// At most one reference per provider. Removal never rewrites a missing default.
    #[serde(default)]
    pub defaults: BTreeMap<Provider, AccountRef>,
    #[serde(default)]
    pub entitlements: Vec<Entitlement>,
    /// Key is the existing stable Heronite game key, e.g. `itch/123`.
    #[serde(default)]
    pub overrides: BTreeMap<String, AccountRef>,
}

fn schema_version() -> u32 {
    VERSION
}

impl AccountStore {
    pub fn load(paths: &DataPaths) -> Result<Self> {
        let mut store: Self = json_store::read(&paths.storefront_accounts())?;
        if store.version == 0 {
            store.version = VERSION;
        }
        if store.version != VERSION {
            bail!("unsupported storefront account data version {}", store.version);
        }
        Ok(store)
    }

    pub fn save(&self, paths: &DataPaths) -> Result<()> {
        self.validate()?;
        json_store::write(&paths.storefront_accounts(), self)
    }

    pub fn update<R>(paths: &DataPaths, f: impl FnOnce(&mut Self) -> Result<R>) -> Result<R> {
        json_store::update(&paths.storefront_accounts(), |store: &mut Self| {
            if store.version == 0 {
                store.version = VERSION;
            }
            if store.version != VERSION {
                bail!("unsupported storefront account data version {}", store.version);
            }
            let result = f(store)?;
            store.validate()?;
            Ok(result)
        })
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != VERSION {
            bail!("unsupported storefront account data version {}", self.version);
        }
        for (provider, identity) in &self.defaults {
            if *provider != identity.provider {
                bail!("default account is stored under the wrong provider");
            }
            if !self.accounts.iter().any(|a| a.identity == *identity) {
                bail!("default account must preserve its identity record");
            }
        }
        for a in &self.accounts {
            if a.identity.account_id.trim().is_empty() {
                bail!("account ID must be nonempty");
            }
        }
        Ok(())
    }

    /// Upsert by provider plus stable ID; the first successful connection sets
    /// the default, while later accounts cannot change it.
    pub fn connect(&mut self, account: StorefrontAccount) -> Result<()> {
        if account.identity.account_id.trim().is_empty() {
            bail!("account ID must be nonempty");
        }
        if account.connection != ConnectionState::Connected {
            bail!("only a connected identity can be added");
        }
        let identity = account.identity.clone();
        if let Some(existing) = self.accounts.iter_mut().find(|a| a.identity == identity) {
            *existing = account;
        } else {
            self.accounts.push(account);
        }
        self.defaults.entry(identity.provider).or_insert(identity);
        Ok(())
    }

    pub fn set_default(&mut self, identity: &AccountRef) -> Result<()> {
        if !self.accounts.iter().any(|a| a.identity == *identity && a.connection == ConnectionState::Connected) {
            bail!("choose a connected account for the default");
        }
        self.defaults.insert(identity.provider, identity.clone());
        Ok(())
    }

    /// Drops authorization and that account's access evidence while retaining
    /// its identity record as a disconnected reference for explicit overrides.
    pub fn disconnect(&mut self, identity: &AccountRef) {
        if let Some(account) = self.accounts.iter_mut().find(|a| a.identity == *identity) {
            account.connection = ConnectionState::Disconnected;
            account.credential_ref = None;
            account.sync = SyncState::Never;
        }
        self.entitlements.retain(|e| e.account != *identity);
        // Keep the default pointing to the removed identity until a person
        // chooses a replacement. It cannot silently select another player.
    }

    pub fn resolve(&self, game_key: &str, provider: Provider) -> Resolution {
        let eligible: Vec<&Entitlement> = self
            .entitlements
            .iter()
            .filter(|e| {
                e.account.provider == provider
                    && e.release_id == game_key
                    && e.available
                    && e.freshness == Freshness::Current
                    && matches!(e.access, AccessKind::Owned | AccessKind::Shared | AccessKind::Subscription | AccessKind::Free)
                    && self.accounts.iter().any(|a| a.identity == e.account && a.connection == ConnectionState::Connected)
            })
            .collect();
        if let Some(explicit) = self.overrides.get(game_key) {
            return if eligible.iter().any(|e| e.account == *explicit) {
                Resolution::Selected(explicit.clone())
            } else {
                Resolution::Unavailable(explicit.clone())
            };
        }
        if let Some(default) = self.defaults.get(&provider) {
            if eligible.iter().any(|e| e.account == *default) {
                return Resolution::Selected(default.clone());
            }
        }
        let mut choices: Vec<AccountRef> = eligible.into_iter().map(|e| e.account.clone()).collect();
        choices.sort();
        choices.dedup();
        if choices.is_empty() {
            Resolution::NoEligibleAccount
        } else {
            Resolution::ChoiceRequired(choices)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Selected(AccountRef),
    Unavailable(AccountRef),
    ChoiceRequired(Vec<AccountRef>),
    NoEligibleAccount,
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn account(id: &str) -> StorefrontAccount {
        StorefrontAccount {
            identity: AccountRef::new(Provider::Itch, id).unwrap(),
            display_name: id.into(),
            credential_ref: Some(format!("butler-profile:{id}")),
            connection: ConnectionState::Connected,
            sync: SyncState::Complete,
            last_sync_unix: Some(100),
            extra: BTreeMap::new(),
        }
    }

    fn entitlement(id: &str, access: AccessKind, freshness: Freshness) -> Entitlement {
        Entitlement {
            account: AccountRef::new(Provider::Itch, id).unwrap(),
            release_id: "itch/42".into(),
            access,
            source: EntitlementSource::ProviderApi,
            freshness,
            available: true,
            license_owner: None,
        }
    }

    #[test]
    fn identities_are_provider_scoped_and_second_account_does_not_move_default() {
        let mut data = AccountStore { version: VERSION, ..Default::default() };
        data.connect(account("same-name-user-1")).unwrap();
        data.connect(account("same-name-user-2")).unwrap();
        assert_eq!(data.defaults[&Provider::Itch].account_id, "same-name-user-1");
        assert_eq!(data.accounts.len(), 2);
        let gog = AccountRef::new(Provider::Gog, "same-name-user-1").unwrap();
        assert_ne!(gog, data.accounts[0].identity);
    }

    #[test]
    fn default_is_unique_and_choice_does_not_silently_switch_identity() {
        let mut data = AccountStore { version: VERSION, ..Default::default() };
        data.connect(account("a")).unwrap();
        data.connect(account("b")).unwrap();
        data.entitlements =
            vec![entitlement("a", AccessKind::Shared, Freshness::Current), entitlement("b", AccessKind::Owned, Freshness::Current)];
        assert_eq!(data.resolve("itch/42", Provider::Itch), Resolution::Selected(data.accounts[0].identity.clone()));
        data.entitlements.retain(|e| e.account.account_id != "a");
        assert_eq!(data.resolve("itch/42", Provider::Itch), Resolution::ChoiceRequired(vec![data.accounts[1].identity.clone()]));
        data.overrides.insert("itch/42".into(), data.accounts[0].identity.clone());
        assert_eq!(data.resolve("itch/42", Provider::Itch), Resolution::Unavailable(data.accounts[0].identity.clone()));
    }

    #[test]
    fn unknown_or_stale_access_is_not_authorized_and_disconnect_retains_default_reference() {
        let mut data = AccountStore { version: VERSION, ..Default::default() };
        data.connect(account("a")).unwrap();
        data.entitlements = vec![entitlement("a", AccessKind::Unknown, Freshness::Current)];
        assert_eq!(data.resolve("itch/42", Provider::Itch), Resolution::NoEligibleAccount);
        data.entitlements = vec![entitlement("a", AccessKind::Owned, Freshness::Stale)];
        assert_eq!(data.resolve("itch/42", Provider::Itch), Resolution::NoEligibleAccount);
        let old_default = data.defaults[&Provider::Itch].clone();
        data.disconnect(&old_default);
        assert_eq!(data.defaults[&Provider::Itch], old_default);
        assert_eq!(data.accounts[0].connection, ConnectionState::Disconnected);
    }

    #[test]
    fn default_change_and_account_data_survive_restart() {
        let temp = tempdir().unwrap();
        let paths = DataPaths::at(temp.path());
        AccountStore::update(&paths, |data| {
            data.connect(account("a"))?;
            data.connect(account("b"))?;
            data.set_default(&AccountRef::new(Provider::Itch, "b")?)?;
            Ok(())
        })
        .unwrap();
        let reopened = AccountStore::load(&paths).unwrap();
        assert_eq!(reopened.defaults[&Provider::Itch].account_id, "b");
        assert_eq!(reopened.accounts.len(), 2);
    }
}
