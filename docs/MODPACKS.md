# Modpack model

A modpack is a versioned list of logical mods for one game. The same mod can
belong to several packs and still be configured independently. A pack owns
its recommendations and the player's overrides for that pack. Removing a
pack leaves installed packages and saved loadouts in place.

The optional `modpacks` array in the game's `mods.json` stores
[pack definitions](../crates/mods/src/modpack.rs). Here is one entry.

```json
{
  "id": "armor",
  "name": "Armor",
  "version": "1",
  "members": [
    {
      "modId": "download-core",
      "pins": { "core": "1" },
      "defaults": { "core": { "Blue": true } },
      "overrides": { "core": { "Blue": false, "Red": true } }
    },
    { "modId": "download-patch", "optionalSelected": true }
  ]
}
```

Use `InstalledMod::id()` for each member. Pins refer to exact package
versions. Defaults and overrides use package IDs and stable component keys.
In this example, the pack recommends Blue. The player prefers Red for this
pack alone. The optional patch takes precedence over the core mod.

## Preview a pack

`Modpack::preview(&list)` returns a separate list using the installed files.
Members without `optionalSelected` are required. Set it to `false` to skip
an optional member and leave its standalone settings alone. Each selected
member starts from the local settings, then applies the pack defaults and
finally the player's pack-specific overrides.

Members are ordered from lowest to highest priority. Whole mods move together
and unrelated mods keep their relative order. Missing selected members,
duplicate members, mismatched versions and unknown choices return errors.
A package replacement updates stored references and keeps the requested
version pins so the next preview can report incompatibilities.

This model has no automatic activation, downloads, importer, extension
callback or management UI. A preview never writes a file or runs provider code.
