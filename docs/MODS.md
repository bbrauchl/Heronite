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
A **package** owns installed files, the source reference, update identity
and installer settings. Multiple packages can contribute to one mod.
Internally, a **layer** is a game-relative file tree. Heronite keeps the
files for optional components separate so a player can change selections
without reinstalling. A simple overlay contributes a single tree.
