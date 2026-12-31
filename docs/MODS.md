# Mods, packages and layers

A **mod** is the unit a player enables, configures and moves in load order.
A [**modpack**](MODPACKS.md) references several mods and recommends their
order and settings. A **loadout** saves a player's choices for the game.

A **package** owns installed files, the source reference, update identity
and installer settings. Multiple packages can contribute to one mod.
Internally, a **layer** is a game-relative file tree. Heronite keeps the
files for optional components separate so a player can change selections
without reinstalling. A simple overlay contributes a single tree.
