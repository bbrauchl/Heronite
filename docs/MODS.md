# Mods, packages and layers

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
A **package** owns installed files, the source reference, update identity
and installer settings. Multiple packages can contribute to one mod.
Internally, a **layer** is a game-relative file tree. Heronite keeps the
files for optional components separate so a player can change selections
without reinstalling. A simple overlay contributes a single tree.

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
