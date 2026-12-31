# Mod providers

## Try the example

Run `heronite-rs --ext-dev crates/ext/tests/addons/seasonal-textures`
from a checkout with the extension host installed beside the app. The
example uses fictional game IDs. Replace `products` in `extension.toml`
with the target game or remove it for a local test game. Use a disposable
game folder for the example.

1. In **Game Settings → Mods → Game**, enable the installer. This grants
   read access to matching inputs for this game. With no markers Heronite
   asks before probing each input.
2. Create a folder containing `seasons.json` with
   `{"format":"seasonal-textures","name":"Forest"}`. Put different files
   at `base/ground.dds` and `winter/ground.dds`.
3. Add that folder under **Installed**, toggle snow and apply. Inspect
   `Data/ground.dds` in the resulting mod folder. The GOG example uses
   `Content` instead. Use **⋯ → Configure** to rebuild from the kept input.

A provider turns a staged archive or folder and the player's choices into
**one file tree for one installed mod**. Heronite can then show, move,
disable and check that mod for conflicts exactly as it does a local folder.
A new format should require no changes to the mod list or launch code.

## Register a provider

An extension can contribute several providers. This example recognizes a
fictional texture format for two editions of a game.

```toml
[[contributes.mod_providers]]
api = 1
id = "seasons"
label = "Seasonal textures"
products = ["steam:12345", "gog:67890"]
markers = ["seasons.json"]
```

Heronite stores the extension ID and provider ID together. A product is an
exact store and game ID. Omit `products` for a cross-game format. Markers
are alternative paths relative to the input root. Heronite checks these
before giving a provider access to the input. Omit them for a provider
the player selects manually, such as a plain folder installer. Show the
scope of this contribution when granting access to mod inputs.

## One handler, two operations

Use the existing [JavaScript handler convention](extensions.md#the-script).
Heronite calls `onModProvider(request, ctx)` with a single game and input.
The host dispatches only the operations defined for the declared API version.

```json
{
  "api": 1,
  "provider": "seasons",
  "op": "plan",
  "game": { "product": "steam:12345", "platform": "windows" },
  "input": { "handle": "input-7", "name": "Forest.zip" },
  "config": { "version": 1, "values": { "snow": true } }
}
```

- **`probe`** runs for matching providers with no `config`. Return `null` to
  decline or `{ name, author?, version? }` to recognize the mod. Heronite
  asks the player to choose if several providers match. A recognized but
  broken input returns `{ error: { message } }` and stops automatic fallback.
  If all providers decline, keep the ordinary file installer available.
- **`plan`** runs for the chosen provider on install, Configure and update.
  `config` is initially `null`, a saved configuration, or the current draft.
  The provider supplies defaults and handles changes to its config version.
  Heronite renders the returned controls. Editing a field changes
  `config.values[field.id]` in the draft and triggers another `plan` call.
  Only the latest reply can update the preview. Applying it commits that
  exact plan. Cancelling discards the draft. Calls are independent, so
  a provider can rebuild its answer after the extension restarts.

`platform` describes the game build, so a Windows game under Proton still
reports `windows`. A manually added game may have no known `product`.

## Example

The input contains `seasons.json`, a `base/` folder and a winter texture.
Both editions use the same files in different locations.

```js
export async function onModProvider({ op, game, input, config }, ctx) {
  if (op === "probe") {
    const text = await ctx.call("mods.readText", {
      handle: input.handle, path: "seasons.json"
    })
    let meta
    try {
      meta = JSON.parse(text)
    } catch {
      return { error: { message: "Invalid seasons.json" } }
    }
    if (meta?.format !== "seasonal-textures") return null
    if (!meta.name) return { error: { message: "Missing texture set name" } }
    return { name: meta.name }
  }

  if (config && config.version !== 1) {
    return { error: { message: "Unsupported settings version" } }
  }
  const root = game.product === "gog:67890" ? "Content" : "Data"
  const snow = config?.values.snow === true
  const files = [{ op: "tree", from: "base", to: root }]
  if (snow) {
    files.push({
      op: "copy", from: "winter/ground.dds",
      to: root + "/ground.dds", replace: true
    })
  }
  return {
    config: { version: 1, values: { snow } },
    controls: [{ id: "snow", type: "toggle", label: "Snow on the ground" }],
    layer: { files }
  }
}
```

With snow enabled, the provider chooses the winter texture over the base
texture. Other mods see one writer for `Data/ground.dds` on Steam. Moving
the mod moves all its files together. A provider such as Fluffy can resolve
its own packages, dependencies between options and internal ordering in
the same way.

## What the host accepts

| Plan field | Contract |
| --- | --- |
| `config` | Versioned JSON with stable keys in `values`. Heronite saves it with the provider identity on successful apply. |
| `controls` | Optional native fields bound by ID to `values`. Start with boolean `toggle` and single `choice` with `options: [{ id, label }]`. Labels can change without losing choices. |
| `layer.files` | Ordered operations for a single output tree. `tree` copies a directory's contents. `copy` maps one file to an exact filename. An empty string names the root for `tree`. |

A provider with no choices can return just `{ layer: { files: [...] } }`.
If the player must correct a choice, return `config`, `controls` and
`error: { message }` without a layer. Keep Apply disabled until a valid
plan arrives. The host owns the installed ID, enabled state and load order.

## Host responsibilities

1. **Inspect.** Give the selected game and staged input to the provider
   through a read-only handle valid for one call.
   `mods.list({ handle, path, cursor? })` returns a directory page as
   `{ entries: [{ name, kind }], nextCursor? }`.
   `mods.readText({ handle, path })` returns bounded UTF-8 metadata.
   Keep large files in the host.
   The host checks source paths again during placement. Keep the input unchanged during installation.
2. **Validate.** Resolve `from` inside the staged input and `to` relative to
   the game directory. Reject escapes, links outside the tree, missing
   files, file/directory clashes and empty output. Detect collisions using
   the same path rules as conflict checks. Only an explicit `replace: true`
   can overwrite an earlier file in this plan. It grants no priority over
   another mod.
3. **Commit.** Build in a temporary folder, scan the result and replace the
   mod using the existing [installer](../../crates/mods/src/install/mod.rs).
   Preserve the old files, settings and list position on failure. Use the
   original provider on reconfiguration. If it or the input is missing,
   keep the installed layer usable and explain what is needed to rebuild it.
   Launch reads the prepared tree without invoking the provider.

This first contract covers loaders whose installation can be expressed as
file placement. Generated files, custom archive decoding and runtime launch
requirements need separate capabilities. Keeping them separate lets a
simple provider work without permission to execute programs or write to the
game directory.
