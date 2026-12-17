# Assignment 3 account audit and plan

## Branch baseline

- Assignment 2 parent branch: `codex/assignment-2-native-sandbox`
- Parent commit: `77c103a4` (`feat: add native Linux sandbox controls and safety`)
- Assignment 3 branch: `codex/assignment-3-multi-account`
- Assignment 3 worktree: `/home/bryan/.codex/worktrees/assignment-3/Heronite`
- The parent commit contains the current itch.io and native sandbox changes as committed on request. The separate Assignment 2 test matrix remains unfinished and has not been treated as passing.
- No Assignment 2/sandbox branches or open PRs were present in the checked GitHub fork view. No open PRs were listed. The requested `Heronite-Design-Spec-v1.2.md` was not present in the checkout or returned by the connected Drive search; section-level design alignment therefore still needs review against the source document.
- Parent tree was dirty at start in 20 files (1,484 insertions, 136 deletions), including Linux sandbox, itch pagination/collection refresh, and settings work. User authorized committing it as-is. No existing edits were overwritten or stashed.

## Persistence and adapter map

Heronite stores its Collection in JSON sidecars under `local_library`, runner caches under `store_cache`, and provider state in provider-specific directories. There is no Heronite account SQLite schema or migration framework for this data. SQLite is used only inside imported/owned apps such as itch's Butler DB and Playnite fixtures.

| Provider | Existing identity and credentials | Current ingestion and operation boundary | Assignment 3 support assessment |
| --- | --- | --- | --- |
| itch.io | Butler SQLite `profiles.id` / `users.id`; Butler owns saved API keys and OAuth credentials. Heronite previously selected latest profile and deleted the others at login. | Butler API provides profile-scoped library, collections, installs and `profileId` on install planning/queue. Local `itch_library.json` was one merged snapshot. | Multi-account sign-in via itch API keys or browser OAuth + PKCE; account-by-account refresh; same-release direct ownership aggregation; default and queued install identity; independent disconnect. Browser OAuth requests the documented third-party scopes `profile:me profile:owned profile:collections game:view:uploads`. itch.io's server API requires `collection:view` for collection contents, but its OAuth scope list omits that scope; users need a user-generated API key from account settings for full collection-game sync. The official itch app uses first-party `scope=itch`, client ID and callback, which cannot be reused by Heronite's registered client. Opt-in experiments can request `collection:edit` with `HERONITE_ITCH_EXPERIMENT_COLLECTION_EDIT=1` or `collection:view` with `HERONITE_ITCH_EXPERIMENT_COLLECTION_VIEW=1`; both are off by default. Per-game account picker and explicit fallback choice UI remain follow-up work. Browser OAuth uses public client ID `3899a25f2bf2425068c7cdacacf9c58e` and redirect `heronite://itch-auth`. |
| GOG | `gogdl auth` returns stable `user_id`; access and refresh tokens are in `gog_store/auth.json`, helper cache under `gogdlConfig`. | One shared `auth.json`, one shared helper config and one library cache. Downloads and updates use that session. | Single-account only. No safe multi-account isolation API established in the current integration. |
| Amazon Games | Nile `current_user.json` stable `user_id`; Nile owns credentials under `nile_config`. | One shared Nile config/session and `nile_store` cache. | Single-account only. No verified per-account Nile state contract established. |
| Epic | Legendary `user.json` stable `account_id`; Legendary owns access/refresh tokens. | One `LEGENDARY_CONFIG_PATH`, shared cache, account and session. | Single-account only. Legendary can be pointed at another config directory, but Heronite's login and operation flows are not yet isolated/routed to multiple directories. |
| Steam | External Steam client identities are discoverable through client roots/local files. `steam_owned` is an imported client library cache, not a Heronite authenticated session. | Current Steam behavior launches through the external client. No supported Heronite-authenticated entitlement session exists in this code. | Discovered external identity only, not authenticated in Heronite. No live family-sharing identity ingestion or client account switching claimed. |

Relevant implementation files include `crates/data/src/paths.rs`, `crates/data/src/json_store.rs`, `crates/data/src/library.rs`, `crates/itch/src/{db,user,library,ops,butler}.rs`, `crates/gog/src/{user,library,ops}.rs`, `crates/amazon/src/{user,library,ops}.rs`, `crates/epic/src/{user,library,ops}.rs`, `crates/steam/src`, `crates/data/src/steam_roots.rs`, `app/src/services/downloads/{stores,types,ops}.rs`, and `app/src/pages/store/{mod,render}.rs`.

## Implementation plan

1. Add a versioned account sidecar with provider-scoped stable identity, per-provider defaults, entitlement evidence, sync state and per-game override references. Keep secrets out of this file.
2. Add one account resolver: explicit override first, then a usable default, otherwise return a clear choice-required or unresolved result. Never auto-select a different account.
3. Extend itch's existing Butler adapter without replacing Butler's auth database: stop forgetting other profiles, refresh by profile, retain complete per-profile collection caches, reconcile only the refreshed identity, deduplicate releases by itch game ID and pin the selected account in the queued game snapshot.
4. Extend the existing itch store page with connected account names, default state, set-default, add and disconnect actions. Keep GOG, Amazon and Epic functioning as single-account integrations until their helper state can be isolated safely.
5. Add account routing, migration/fixture, error preservation, packaging and sandbox regression coverage. Preserve native Linux/AppImage scope and all inherited sandbox policy.

## Backup and migration

Before running an Assignment 3 build against real data, close Heronite and copy the complete data directory (`$XDG_DATA_HOME/heronite`, normally `~/.local/share/heronite`) to a private backup location, including `itch_config/butler.db`, provider auth directories, `store_cache`, `local_library`, and game settings. The new file is `local_library/storefront-accounts.json` and is schema version 1. Writes are atomic through the existing JSON store. The old single itch profile is lazily registered from Butler's stable profile/user ID and becomes the first default; no API key is copied. Existing cached legacy entitlements are not assumed current: refresh the account before account-aware installs. The legacy itch collection cache is read and upgraded when that profile next syncs. Restoring the full backup rolls the account sidecar and provider credentials back together.

## Verification record

Baseline source SHA: `77c103a4`. Assignment 3 verification is recorded in the work completion summary. The baseline had not been independently rebuilt before editing. Assignment 2's documented sandbox matrix is a separate unfinished effort. No live storefront credentials were used.

Current automated checks: `cargo test -p heronite-data` (202 passed), `cargo test -p heronite-itch --lib` (10 passed), the targeted read-only/writable parent sandbox test (passed), `cargo test -p heronite --no-run` (passed), `cargo clippy --locked --no-deps -p heronite-data -p heronite-itch -p heronite --all-targets -- -D warnings` (passed), and `git diff --check` (passed). Full Clippy with dependency linting is blocked by five inherited warnings in `crates/launch/src/sandbox/mounts.rs`. The OAuth authorization URL was browser-checked with the registered client and callback and reached itch.io's login form using documented scopes; approval and code exchange were not performed. The AppImage extraction smoke check passed.
