# Mods, packages and layers

**Installed** shows logical mods alphabetically. A mod can combine a project's
downloads or expose a Fluffy menu spanning several archives. Configure opens
a centered dialog with that mod's options. You can open Load Order from
Configure and close it to return to the same options.
Changes to switches save immediately. Pausing the mod preserves its choices.
A package switch affects every menu using that archive.
Disabling a package locks its options in place and preserves their selections
and Fluffy menu order. Hover over a locked option to see which package to enable.

## Loadouts

Saving a loadout captures package switches, option choices, paused mods and
the complete layer order, including inactive slots. Applying it restores that
order and recalculates Fluffy PAK numbers on the next launch. Removed layers
are skipped. Layers installed later receive slots using the usual insertion
rules and stay disabled until selected. Older loadouts without a saved order
keep the current one. Save again under the same name to record the order.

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
