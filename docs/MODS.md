# Mods, packages and layers

A **mod** is the unit a player enables, configures and moves in load order.
A **package** owns installed files, the source reference, update identity
and installer settings. Multiple packages can contribute to one mod.
Internally, a **layer** is a game-relative file tree. Heronite keeps the
files for optional components separate so a player can change selections
without reinstalling. A simple overlay contributes a single tree.

Install and enable the [Fluffy extension](extension/examples/fluffy) to
import or update Fluffy packages in this build. Previously installed options
and loadouts work even when the extension is disabled.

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

- **consolidated + static_nlink** uses fuse-overlayfs with one mod directory and reports
  a link count of one for directories to avoid counting subdirectories.
- **consolidated fuse-overlayfs** uses the same tree with ordinary directory
  link counts. Try it if a tool relies on those counts.
- **fuse-overlayfs** is the default and supplies one lower directory per enabled layer. This can
  reduce preparation for a few large mods. A layer that needs provider-specific
  filenames still gets its own temporary tree.

The FUSE choices share the existing FUSE checks and fuse-overlayfs download.
When consolidating, Heronite resolves provider mappings, merges directories
in load order and keeps the last entry at each exact path. It links winning
files into `.layers/000` and copies files when hard links are unavailable.
It removes this temporary tree after play and rebuilds it at launch to
reflect package replacements, priority changes and game updates. Never edit
the links directly because they share file contents with installed packages.

The game is the lowest read-only layer and Overwrite is the writable top
layer.
