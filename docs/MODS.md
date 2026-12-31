# Mods, packages and layers

**Installed** lists mods in load order. Use the arrows to move a whole
mod up or down. Later mods take priority when files overlap. The provider
sets the internal file order. Choose **Configure** to change options.
Pausing a mod preserves its choices. Disabling a package preserves its
selections across every menu that uses it.

## Loadouts

A loadout saves the mod order, paused mods, package switches and component
choices. Restoring it skips removed files and leaves new options disabled.

## Overlay placement

Heronite can install a directory or extract a ZIP, 7z, RAR, TAR or compressed
TAR (including .tar.gz, .tar.xz and .tar.zst) using the available extractors.
The native overlay handles ordinary content. Install a matching extension for
framework-specific choices and layouts.

Open **Configure** to change the **Install folder** of an overlay.
Each supported package has its own destination. Enter a path relative to the
game folder or choose **Browse**, then click **Reinstall** to rebuild that
package. Choosing **Game folder** pins the destination to the game root.
Explicit destinations persist across updates.

Choose **Use default** and click **Reinstall** to follow the game's **Mods go
into** setting again. Changing that setting queues reinstalls for all overlays
that inherit it. Heronite extracts downloads into staging, so keep the
original archives or directories available. A failed rebuild leaves the previous installed
files in place.

The automatic layout handles recognizable archive wrappers, game folders
and loader files. A destination such as `mods/tools` becomes parent directories
in the layer, so `example.bin` appears as `mods/tools/example.bin` under the game.
There is one overlay at the game root. A provider can supply its own paths.

## Packages and layers

A **mod** is the unit a player enables, configures and moves in load order.
A [**modpack**](MODPACKS.md) references several mods and recommends their
order and settings. A **loadout** saves a player's choices for the game.

A **package** owns installed files, the source reference, update identity
and installer settings. Multiple packages can contribute to one mod.
Internally, a **layer** is a game-relative file tree. Heronite keeps the
files for optional components separate so a player can change selections
without reinstalling. A simple overlay contributes a single tree.

Install and enable the [Fluffy extension](extension/examples/fluffy) to
import or update Fluffy packages in this build. Previously installed options
and loadouts work even when the extension is disabled.

## Fluffy PAK compatibility

**Bare PAKs are a Fluffy compatibility case.** A supported game's PAK rules
also apply to a standalone `.pak` or a ZIP without `modinfo.ini` containing
a PAK at the payload root or directly under `pak_mods/`. An inherited ZIP
folder leaves these files available to Fluffy. Explicit ZIP destinations
opt out, including an explicit game-root destination. PAKs inside unrelated
subdirectories, FOMOD placements and Thunderstore packages keep their paths.
Games without a PAK profile, including Monster Hunter World, skip allocation.

Heronite rebuilds the PAK filenames on **every launch**. No refresh or
reinstallation is needed after a game update. Numbers follow active layer
order, then case-insensitive source path within each layer.
Fixed placements and persistent writes also reserve slots. The stored mod
files keep their original names.

`pak_mods/` is an optional folder where REFramework looks for additional
archives. Heronite follows Fluffy's naming convention in that folder.
For example, `Cape.pak` becomes `pak_mods/x0000-Cape.pak` even if the game
already has 15 official patches. If the highest existing prefix is `x0004-`,
Heronite starts at `x0005-`. It replaces a previous prefix on an imported
PAK when assigning the new number. REFramework builds that read files in
directory listing order may load PAKs in a different order than their names
suggest.

The Fluffy provider chooses placement automatically on every launch. It
uses `pak_mods/` only when the game supports it, the active `dinput8.dll`
supports directory loading and `IntegrityCheckBypass_LoadPakDirectory` is
enabled in `re2_fw_config.txt`. The lookup includes active layers and
persistent game writes. With an older or missing loader, a missing setting
or directory loading turned off, Heronite uses numbered patches at the
game root. For example, Wilds sub-patch 015 is followed by
`re_chunk_000.pak.sub_000.pak.patch_016.pak`. Heronite creates no dummy
patches and leaves REFramework's settings untouched.

PAK conflicts use shared asset IDs.
The details show the competing archives when asset paths are unavailable.

## Provider boundary

- [Mod providers](extension/mod-providers.md) describe options and layers
  from a staged archive listing. The native builder in `install/providers/`
  validates the plan and builds into a temporary package directory. A recognized but invalid package reports an error.
  The core owns cancellation cleanup, replacement, registration and order.
- `catalog.rs` builds the Installed view. `layers.rs` resolves switches,
  pauses and requirements. `order.rs` maintains the single ordered list.
  Legacy JSON keys and component storage paths remain readable.
- Provider-specific target names belong in a deployment planner. Fluffy
  resolves PAKs and store-specific loose-file conversions here. Conflict
  analysis and deployment consume the same game-relative mapping.
- `apply.rs` passes the resolved layer order and planner to deployment.
  Linux selects a `DeploymentBackend` per game. Windows uses a journal to track files placed in the game directory
  and restore originals after play. Keep provider rules out of deployment.

A new provider should define its game matches, stable option keys and file mappings. Test replacement, inactive slots,
conflict reporting and deployment against the same root-relative trees.

## Linux deployment

Choose **Mods → Game → Deployment backend** while the game is stopped.
The choice belongs to the game (`deploymentBackend` in `mods.json`).
Switching backends keeps the same loadouts, priority order and Overwrite files.

- **consolidated + static_nlink** is the default for games without a saved
  preference. It uses fuse-overlayfs with one mod directory and reports
  a link count of one for directories to avoid counting subdirectories.
- **consolidated fuse-overlayfs** uses the same tree with ordinary directory
  link counts. Try it if a tool relies on those counts.
- **fuse-overlayfs** supplies one lower directory per enabled layer. This can
  reduce preparation for a few large mods. A layer that needs provider-specific
  filenames still gets its own temporary tree.
- **kernel OverlayFS** uses a consolidated tree and a private Linux user
  and mount namespace. The game and its children see the modded folder.
  Other programs see the original game. This requires a kernel and policy
  that allow unprivileged user namespaces and OverlayFS, plus an upper
  filesystem supporting the required file types and extended attributes.
  Heronite tests the actual mount before launch. A failed check stops the
  launch and suggests a FUSE backend. No host utilities or elevated
  privileges are required.

The FUSE choices share the existing FUSE checks and fuse-overlayfs download.
When consolidating, Heronite resolves provider mappings, merges directories
in load order and keeps the last entry at each exact path. It links winning
files into `.layers/000` and copies files when hard links are unavailable.
It removes this temporary tree after play and rebuilds it at launch to
reflect package replacements, priority changes and game updates. Never edit
the links directly because they share file contents with installed packages.

The game is the lowest read-only layer and Overwrite is the writable top
layer. On first use of kernel OverlayFS, Heronite converts alternate FUSE
deletion markers in Overwrite to markers understood by both drivers.

### Launching with kernel OverlayFS

For a direct launch Heronite wraps the final game command after preparing
the prefix. The helper preserves the user's UID, GID, arguments and working
directory, then replaces itself with the game process. The kernel releases
the private mount when the last process in its namespace exits.

For a Steam URI launch, use **Add to Steam launch options** in Mods.
Heronite asks before inserting its helper in front of `%command%`. The
existing Steam client stays outside the namespace. Starting from Steam
without an active Heronite kernel session passes the command through.
If you move or uninstall Heronite, remove the old helper from the game's
Steam launch options. Other store clients that start games independently
of Heronite need a FUSE backend.

To test the rootless mount and Overwrite lifecycle on Linux, run
`cargo test -p heronite-mods --features manual-tests --test kernel_overlay`.
