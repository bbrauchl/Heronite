# Native sandbox: Assignment 2

## Baseline

- Branch: `codex/assignment-2-native-sandbox`
- Baseline commit: `03e4f0f095405708dd4f859dd49be88ee2c85ad3`
- Baseline tree includes the uncommitted Assignment 1 changes in this checkout.
- `cargo check -p heronite` passed.
- `cargo test -p heronite-launch sandbox --lib` passed (17 tests).
- A local Bubblewrap smoke command using user, PID and network namespaces completed successfully.
- A real Proton manual test is available in `crates/launch/tests/real_sandbox.rs`; its main game isolation checks can be run with `HERONITE_REAL_PROTON=<folder> HERONITE_REAL_UMU=false HERONITE_SKIP_PROTON_AUXILIARY=1 cargo test -p heronite-launch --features manual-tests --test real_sandbox a_game_in_the_sandbox_sees_only_what_it_is_given -- --ignored --nocapture`.

## Existing launch paths

- Native Linux executables and GOG Linux builds are launched directly through Heronite's native plan. The plan wraps the game process with Bubblewrap.
- Wine and direct Proton launches wrap the runner and game in the same sandbox. Prefix creation and Wine tools are wrapped too. When sandboxing is enabled, the Wine path bypasses umu and invokes Proton directly.
- Steam URI launches delegate to the existing Steam client. The planner rejects this path while sandboxing is enabled instead of reporting the game as isolated.
- Before and after launch scripts are attached to the process plan and run outside the game sandbox. Store clients and download tools also run outside it.

## Existing Bubblewrap boundary

- The backend creates user, PID and UTS namespaces, tries a cgroup namespace, starts a new session, and unshares networking unless the network exception is enabled.
- `/usr`, `/etc`, `/opt`, `/nix`, `/sys`, and selected NixOS runtime paths are read-only. `/tmp` is private. `/run` is private except for selected display/audio sockets. Session bus, SSH agent, keyring, and XDG path variables are unset.
- `$HOME` is replaced with a Heronite private directory. Wine prefixes are mounted read/write; game folders are read-only unless explicitly opened; runtimes and helper programs are read-only. Device exposure is narrow by default, with an opt-in full `/dev` bind.
- Wayland, PipeWire/PulseAudio and MangoHud sockets are made available. X11 is supported through its socket and cookie, which permits broader host interaction than Wayland. Audio sockets may provide more access than playback alone.
- A namespace-aware wait loop keeps the wrapper alive while sandbox child processes remain. Wine shutdown commands are omitted for sandboxed plans so they do not start a second Wine server.
- The process inherits its launch environment except for a fixed unset list; this list is not yet a complete allowlist. Unix sockets can provide host services even with the network namespace isolated.

## Filesystem limitations found

- The initial sandbox policy had only boolean exceptions for network, game-folder writes, shared folders, and all devices. Assignment 2 adds a persisted denied/read-only/read-write filesystem policy, logical default resources, and UI controls for defaults and custom paths.
- Default launch paths retain the existing optional-mount behavior. Custom paths are canonicalized and required; missing or inaccessible entries stop launch. Bubblewrap 0.10+ FD binds pin custom paths and compare device/inode immediately before mounting, failing closed on replacement.
- Mount overlaps now use deterministic depth ordering: broad parents first, then more specific children; exact duplicate rules use the last rule. Custom paths reject duplicate canonical paths and grants that encompass the current game install or protected launcher data.
- Home replacement protects the real home by default, and broad grants that include the whole home are rejected. Custom grants overlapping SSH, GPG, AWS, Heronite config/data, or the current game installation are rejected. Alias paths and hard links are not globally immutable guarantees; the threat model remains limited by host services and kernel behavior.
- Game homes are currently stored under Heronite's data directory; Wine prefixes and game installs remain at their configured locations. Existing state is not migrated.

## Assignment 2 implementation notes

Implement filesystem policy and permission enforcement before presenting editable controls. Keep default resource identifiers logical so their paths are resolved from the current game settings on each launch. Preserve the existing no-fallback behavior for unsupported sandboxed launch modes. Do not treat the current Bubblewrap configuration as proof of complete isolation from kernel bugs or trusted host services.


## Assignment 2 implementation status

- Filesystem settings persist separately from legacy sandbox exception settings, preserving unknown fields for forward compatibility. Linux native and Wine/Proton plans resolve defaults from the current game configuration at launch.
- The settings UI displays resolved resource paths, supports denied/read-only/read-write selection where supported, custom file/folder selection, removal, and restore defaults. The advanced section remains collapsed by default; controls are disabled when sandboxing is off or unavailable.
- Custom path grants require Bubblewrap 0.10 or newer. Default resources keep the existing path-based mount behavior for compatibility. File identity checks prevent swapping a custom source after validation, while filesystem aliases, hard links, exposed host sockets, and privileged trusted services remain outside this protection.
- The sandbox now also removes inherited or launch-request environment variables whose names indicate tokens, secrets, passwords, credentials, authorization headers, access keys, or API keys before the game starts. Display and runtime variables such as `XAUTHORITY`, `WAYLAND_DISPLAY`, and `STEAM_COMPAT_DATA_PATH` are retained.
- The focused matrix now has 26 passing sandbox unit tests. A real Linux native test passed read/write/denied path checks, home-secret hiding, writable private home, and token environment scrubbing. A real GE-Proton 11 run passed game startup, separate user namespace, hidden host-home secret, visible writable prefix, loopback-only network, and teardown checks. The optional taskmgr companion did not appear in this headless host; without `HERONITE_SKIP_PROTON_AUXILIARY=1`, the manual test times out waiting for it.
- Emulator plan tests pass: emulator games with no explicit sandbox setting launch unsandboxed by default; an explicit sandbox-on request fails closed because this backend does not sandbox emulator processes.
- Validation completed: `cargo check -p heronite`, `cargo test -p heronite-launch sandbox --lib` (26 passed), emulator plan tests (6 passed), `cargo fmt --all -- --check`, `git diff --check`, real native Linux and Proton sandbox runs, and the local Bubblewrap FD-bind smoke test.
- The full security test matrix, Clippy run, native packaging, and AppImage artifact are not yet complete.

## Building the AppImage

Build on native x86_64 Ubuntu 22.04 or newer; 22.04 is the release workflow's compatibility baseline.

```sh
scripts/ci-deps.sh
sudo apt-get install -y zsync patchelf bison ninja-build
python3 -m pip install --user 'meson>=1.4'
export PATH="$HOME/.local/bin:$PATH"
curl -fsSL -o "$HOME/appimagetool-x86_64.AppImage" \
  https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
chmod +x "$HOME/appimagetool-x86_64.AppImage"
```

Then build the release binaries and package them:

```sh
cargo build --release --locked -p heronite -p heronite-epic-login -p heronite-ext-host
APPIMAGE_EXTRACT_AND_RUN=1 APPIMAGETOOL="$HOME/appimagetool-x86_64.AppImage" UPDATE_INFO='' scripts/appimage.sh
sha256sum dist/Heronite-x86_64.AppImage
```

`UPDATE_INFO=''` is important for fork builds: it prevents the package script's default upstream update metadata from being embedded. The artifact is written to `dist/Heronite-x86_64.AppImage`. The release workflow and `scripts/appimage.sh` contain the full library bundling and AppDir checks.
