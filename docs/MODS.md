# Mods in Heronite

The goal is to let an extension add support for a new mod format or loader
without changing Game Settings, conflict detection or launch code each time.
The common boundary is **one installed mod, one file layer, one position in
the game's load order**. Heronite already stores mods this way.

## What to expect

On desktop, **Game Settings → Mods** and the Collection's **Mods** shortcut
open the same panel. Players enable and move whole mods. Later mods win
when two mods supply the same file. Turning off **Play with mods** skips
deployment and keeps the list available to edit.

Search the installed list by name, author or archive filename. Ctrl-click
to toggle individual rows or Shift-click to select a range. Drag a selected
handle to move the selection together, or use **Enable** and **Disable** to
change all selected mods. A row's switch affects just that mod. Filtering
drops hidden rows from the selection and keeps their positions fixed when
you reorder the results.

This covers files under the game directory. Some games also need a launcher,
a plugin list or an external tool. A file conflict check cannot determine
whether two scripts work together or which plugins the game should load first.

## Terms and decisions

| Term | Meaning in Heronite |
| --- | --- |
| Mod | An installed item a player can enable, configure and move independently for one game. Its ID links its saved settings to its files. |
| Layer | The prepared tree of game-relative files belonging to one mod. It takes its identity, enabled state and position from that mod. |
| Package | Input to installation, such as a folder or a downloaded archive. Its layout and the meaning of any nested components belong to the format that defines them. |
| Mod loader | Software that loads mods for a game, such as SMAPI. A **provider** is the Heronite integration that understands a loader or file format. A simple file provider can work without a runtime loader. |
| Modpack (proposed) | A versioned recipe referencing independently manageable mods. It can recommend versions, configuration overrides and an order. Each member supplies its own layer. |

A source such as Nexus Mods answers *where do the files come from?* A
provider answers *what do these files mean for this game?* A local download
and the same archive fetched from Nexus should use the same installer.

**Why keep packages out of the load order?** A folder of loose files might
need no choices. A Fluffy archive might contain a base and several options
that write the same texture. The provider can resolve those choices and
supply the final texture once. Requiring a package hierarchy in the host
would force the folder installer to invent one and expose Fluffy's internal
ordering to every other provider. A cached archive is useful for reinstalling
even when it has no independent entry in the UI.

**Why one layer?** Moving a mod moves all its files together. A conflict
report can name the same item the player can move. A future solver can
therefore express ordering constraints in mod IDs. This rules out inserting
a third-party patch between two options inside a mod. Handle that case in
the provider, or distribute a patch against the finished mod as a separate
item that loads after it.

**Why distinguish modpacks from loadouts?** A pack author might recommend
a base mod and a patch, with a particular option selected. The player
should still be able to configure each member. A named loadout would save
the player's own selection and order for that game. Neither concept needs
another position in the order. Today Heronite saves one list per game.

## Storage

Under the mods root, each game has a folder containing `mods.json`,
`mods/<id>/` for each installed mod and `downloads/` for cached archives.
The default root is `<data>/mods`. `ModList.mods` holds the order.
[GameDirs::enabled_layers](../crates/mods/src/paths.rs) pairs each enabled
entry with its managed folder, lowest priority first. No second list of
layer IDs or migration is needed.

Launch, conflict checks, loader discovery, launch probes and installer
file checks use that same sequence. An installer can exclude the old
version of a mod during replacement. Launch stops if an enabled mod's
folder is missing, so a save does not silently open without that mod.

## Mounting

On Linux, choose **Game Settings → Mods → Game → Deployment backend**
while the game is stopped. The choice is saved per game in `mods.json`.
All three modes keep the same mod order and writable `overwrite/` folder.

| Mode | How Heronite prepares the mount |
| --- | --- |
| fuse-overlayfs (default) | Uses one lower directory per enabled mod. This keeps preparation short for a few large mods. |
| consolidated fuse-overlayfs | Combines the winning files in one temporary lower directory. This reduces the number of directories searched during play. |
| consolidated + static_nlink | Uses the same combined tree and reports one link per directory to avoid counting subdirectories. Use ordinary consolidation if a game or tool relies on directory link counts. |

Consolidation merges directories in load order. Later mods win at the
same path. Heronite hard-links the winning files into `.layers/000` and
copies them when hard links are unavailable. It removes the temporary
tree after unmounting and rebuilds it at the next launch. The original
mod folders stay separate. Switching modes requires no reinstall.

On Windows, Heronite places files in the game folder and keeps a journal
for restoration. It preserves the Linux setting when saving the list.

## Proposed extension boundary

Today the installers and site integrations are native. The
[source provider proposal](extension/source-providers.md) covers finding
a mod, downloading a specific file and checking it for updates. A local
archive or folder skips this step.

The [mod provider proposal](extension/mod-providers.md) covers installation
and configuration of one mod.

1. A provider declares the games and formats it supports. Heronite offers
   applicable providers for the selected game and installation input.
2. The provider interprets the input and describes any choices for the
   Mods panel. It resolves internal ordering and returns a file plan for
   one mod, with paths relative to the input and game roots.
3. Heronite validates paths, stages the result and replaces the managed
   folder only on success. The provider needs no direct write access to
   the game. The host owns cleanup and recovery across all providers.

A first-party folder and archive provider would exercise the smallest
possible plan. A configurable provider such as Fluffy would test that the
same boundary can support choices without changing the host's load order.

The [deployment provider proposal](extension/deployment-providers.md)
covers decisions that depend on the enabled order, such as numbering PAK
files or generating a shared loader configuration. A single extension
can offer any combination of these contributions. Heronite combines the
deployment plans for each game before mounting or placing any files.
The player's choice of FUSE mode affects only that final mounting step.
