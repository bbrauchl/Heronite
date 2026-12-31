# Mods, packages and layers

A **mod** is the unit a player enables, configures and moves in load order.
A **package** owns installed files, the source reference, update identity
and installer settings. Multiple packages can contribute to one mod.
Internally, a **layer** is a game-relative file tree. Heronite keeps the
files for optional components separate so a player can change selections
without reinstalling. A simple overlay contributes a single tree.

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

The FUSE choices share the existing FUSE checks and fuse-overlayfs download.
When consolidating, Heronite resolves provider mappings, merges directories
in load order and keeps the last entry at each exact path. It links winning
files into `.layers/000` and copies files when hard links are unavailable.
It removes this temporary tree after play and rebuilds it at launch to
reflect package replacements, priority changes and game updates. Never edit
the links directly because they share file contents with installed packages.

The game is the lowest read-only layer and Overwrite is the writable top
layer.
