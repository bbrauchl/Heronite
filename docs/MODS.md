# Mods, packages and layers

**Installed** shows logical mods alphabetically. A mod can combine a project's
downloads or expose a Fluffy menu spanning several archives. Configure opens
a centered dialog with that mod's options. You can open Load Order from
Configure and close it to return to the same options.
Changes to switches save immediately. Pausing the mod preserves its choices.
A package switch affects every menu using that archive.
Disabling a package locks its options in place and preserves their selections
and Fluffy menu order. Hover over a locked option to see which package to enable.

Search **Installed** by mod, package, archive, author or option name. Combine
search with **Enabled**, **Disabled** or **Conflicts**. The first two follow
the mod's switch. Conflicts includes saved Overwrite changes. Filtering
deselects hidden rows and leaves the game's load order unchanged.

In **Installed** and **Load Order**, Ctrl-click to select several rows or
Shift-click to select a range. Enable, Disable and Delete appear on the
right for multiple selections. Delete lists the packages for confirmation.
Removing a package removes all of its layers, including unselected layers and
options it supplies to other mods. Disable individual layers to keep their files.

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

## Load Order

New Fluffy imports default to **Individual layers**. Open **Load Order**,
expand a mod and drag any layer between other mods. For example, you can
place another mod between a base layer and its compatibility patch. Drag a
header to move its consecutive layers together. **Shift-drag** a handle to
move all layers of the selected mods together, even if they are split across
the list. This includes hidden and disabled layers and keeps their relative
order. Use **Ctrl+Z** to restore the split.

To change an existing mod, open **Installed → Configure → Layer order**.
Imports saved as **Flattened** retain that setting until you change it or
reinstall with a new provider default. **Flattened** gathers a mod at its
first layer's position and combines active files in provider order. Later
files win. Game-specific filenames are assigned first, so two numbered PAKs
can both survive. Save a loadout before flattening to preserve a custom
split. Switching back to **Individual layers** makes the slots movable again.

Load Order and Configure keep a fixed height and scroll as you expand rows.
The list runs from lowest to highest priority. Later files win. Expand a grouped mod
to see its packages and individual layers. Redundant levels are skipped.
Each group represents a contiguous run. In `AAA BBB C B`, dragging the first
B group moves only those three slots. The final B stays independent.

Selecting a group highlights its visible descendants. Expanding a group
keeps the current selection. Mod and package switches work just as they do
in Installed and Configure. Switching a mod or package affects every run
of that mod or package, even when other mods separate its layers.

Each layer has a switch. Inactive layers have dimmed names. A locked
switch preserves its choice while its package or group is disabled.
Load Order has its own search. Matching branches expand as you type.
Clearing the search restores the previous expansion state. **Active only**
is the default. Choose **All** to see every layer, **Disabled** to find
inactive layers, or **Conflicts only** to see competing entries. Selecting
a conflict clears the Load Order search to reveal the pair. Groups are
formed before filtering.
A group handle moves its entire run, including hidden members. The count
shows visible and total layers when they differ. Dragging individual rows
preserves the relative order of unselected slots. Ctrl-click and Shift-click
select multiple rows.

In Load Order, press **Ctrl+Z** to undo a move or **Ctrl+Y** to redo
it. Heronite tracks the last 50 manual moves while the Mods panel is open.
Each step restores the complete order, including hidden layers. Moving
something after undo discards the remaining redo steps. Changing the visible
filters preserves history. Installing or removing layers, or applying a
loadout with a different order, starts a fresh history.

With individual layers, surviving layer IDs retain their slots across updates. New options follow
the last surviving slot of their package. New packages follow the last run
of their logical mod. Unrelated downloads append. Disabled slots participate
in these decisions.

**Installed**, **Configure** and **Load Order** show both **Overrides** and
**Overridden by** when both apply. Each badge counts distinct installed
mods, even if several downloads supply the same files. Package counts cover
only the files the package supplies in the current mod. When all overrides
in one direction are internal, the badge counts layers in that direction.
Hover over **Overridden by** to see if every file has been overridden.

**Overwrite** is always last. Game-created files and changed copies persist
there between launches. Click a conflict badge to list the other layers under
**Overrides** and **Overridden by**. Expand a layer to see the files it shares
with the current mod. Click outside the mod to close its details.

**Overwrite** counts paths where a saved file or deletion takes priority
over a mod. The saved copy can have identical contents. Expand **Overwrite**
to see the paths. Its folder icon opens the game's writable folder.
Overwrite is always enabled and cannot be dragged, disabled or deleted.
It never participates in bulk actions.

In **Installed**, **Configure** or **Load Order**, choose **Show conflicts**
beside a specific entry. Load Order selects the current mod's affected
layers and the entry you chose. A flattened mod is selected as a single row. If the game changed the files, the other
side is the locked **Overwrite** row. Other writers of the same files stay
unselected. When you start in Load Order, the file list stays open so you
can compare another pair. Drag the selection by a handle, Ctrl-click to
adjust it, click another row to replace it, or click empty space to clear it.

## Packages and layers

A **package** owns the installed files, the archive reference, update identity
and installer settings. A **layer** is one game-root-relative file tree in
the load order. An ordinary overlay contributes one layer. A Fluffy archive
can supply multiple options to one or more mods. Menu headings have no files.
Each selected Fluffy option supplies its own layer by default.
