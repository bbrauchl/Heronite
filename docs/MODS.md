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
There is one overlay at the game root. An authored Fluffy layout supplies its
own paths.

## Packages and layers

A **package** owns the installed files, the archive reference, update identity
and installer settings. A **layer** is one game-root-relative file tree in
the load order. An ordinary overlay contributes one layer. A Fluffy archive
can supply multiple options to one or more mods. Menu headings have no files.
Each selected Fluffy option supplies its own layer by default.
