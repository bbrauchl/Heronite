# Deployment providers

## Try the two-provider example

Run `heronite-rs --ext-dev crates/ext/tests/addons/pak-order` with the
extension host beside the desktop binary. Set both product lists in the
example manifest to the ID of a disposable test game. Install two folders
with files such as `Paks/A.pak`, `Paks/B.pak` and
`UE4SS/Mods/Weather/Scripts/main.lua`.

In **Game Settings → Mods → Game**, review and enable each contribution.
**Preview deployment** shows mappings and generated paths without touching
the game. Move a mod, then preview again to see its new PAK number. Launch
with mods to apply the plan until the game exits. Disable a contribution
here before uninstalling its extension. The example illustrates a simple
text list and assumes the loader is already installed.

A [mod provider](mod-providers.md) decides which files belong to **one mod**.
A deployment provider decides how **a game sees the enabled mods together**.
Heronite keeps one row and one layer per mod. It owns file conflicts, mounting,
restoration and recovery.

For example, Fluffy can select a cape and helmet from a bundle at install
time. If the game reserves PAK numbers 0–3, the next three numbers depend
on where the player puts a standalone armor mod.

| Load order | 4 | 5 | 6 |
| --- | --- | --- | --- |
| Bundle, armor | Cape | Helmet | Armor |
| Armor, bundle | Armor | Cape | Helmet |

The bundle keeps its internal order. The armor can come from an ordinary
folder installer. Neither mod needs reinstalling when the player moves it.
One Fluffy extension can contribute both handlers. Each is optional.

## What other loaders need

| Example | Decision that needs the whole list |
| --- | --- |
| Fluffy for RE Engine | Allocate PAK filenames in enabled order, skipping numbers already in use. A game update can change the first free number. |
| [Cyberpunk 2077 archives](https://wiki.redmodding.org/cyberpunk-2077-modding/for-mod-users/users-modding-cyberpunk-2077/load-order) | Translate priority into ASCII filename order when the game uses its default archive ordering. Detect an existing `modlist.txt` override before relying on names. |
| [UE4SS](https://docs.ue4ss.com/release/installation-guide.html) | Build one controlling `mods.txt` for the enabled mods, preserving built-in entries and user settings. |
| [Mod Engine 2](https://github.com/soulsmods/ModEngine2/blob/main/installer/dist/config_eldenring.toml) | Generate the TOML list of mod directories and their priorities when the launcher and configuration live inside the game directory. |
| [OpenMW](https://openmw.readthedocs.io/en/latest/reference/modding/mod-install.html) | Coordinate data directories and separately enabled content plugins. A configuration outside the game directory needs a future permission. |
| [REDmod](https://wiki.redmodding.org/cyberpunk-2077-modding/for-mod-users/users-modding-cyberpunk-2077/redmod/commands/deploy) | Supply an ordered set to a deployment tool that compiles several mods together. Running that tool is outside this proposal. |

The first version supports **file mappings** and **generated text files**
inside the game directory. Heronite already handles a related case for
[Bethesda plugins](../../crates/mods/src/plugins.rs). Its temporary
`Plugins.txt` lives in the user's profile, so that implementation stays
native under this proposal.

## Register a provider

This fictional Unreal Engine game uses numbered PAKs alongside UE4SS.
The two contributions can ship in separate extensions. Heronite identifies
each by extension ID and local contribution ID. Players enable them
independently per game.

```toml
[[contributes.deployment_providers]]
api = 1
id = "pak-order"
label = "Game PAK order"
products = ["steam:12345"]
inputs = ["Paks/*.pak"]
map_to = ["Content/Paks/*.pak"]

[[contributes.deployment_providers]]
api = 1
id = "ue4ss"
label = "UE4SS mod list"
products = ["steam:12345"]
inputs = ["UE4SS/Mods/*/Scripts/main.lua"]
generates = ["UE4SS/Mods/mods.txt"]
```

`products` lists exact game IDs. Heronite shows the paths and operations
for approval. `inputs` selects files from any enabled mod. `map_to` limits
rename destinations. `generates` lists exact text paths. An optional
`inspect` list grants existence checks for specific game-relative paths,
such as the Cyberpunk override above. Omitted permissions grant no access.
Patterns use `/` and `*` matches within one path component.

## Plan a deployment

Heronite calls `onModDeployment(request, ctx)` once per selected provider
for each new plan. Each receives the same read-only snapshot filtered to
its declarations. Here is the PAK provider's request.

```json
{
  "api": 1,
  "provider": "pak-order",
  "game": { "product": "steam:12345", "platform": "windows" },
  "mods": [
    { "id": "storm", "files": ["Paks/Clouds.pak"] },
    { "id": "armor", "files": ["Paks/Armor.pak"] }
  ],
  "reserved": ["Content/Paks/0000-Base.pak"],
  "present": []
}
```

- `mods` contains matching enabled mods in Heronite order, lowest priority
  first. Each ID identifies the installed row. Files are relative to its
  prepared layer. At install time, record the order of the provider's file
  operations, expanding directories in stable path order. For existing
  layers without that metadata, use stable path order.
- `reserved` lists occupied destinations matching `map_to` in the base game,
  Overwrite or other files outside the input set. `present` lists existing
  paths from `inspect`. Never expose absolute paths or archive contents.
- Reject an oversized request or reply with a diagnostic. Truncating a
  file list could allocate a name twice.

For this game, numeric prefixes set priority. The handler reserves the
numbers already in use and proposes names for the remaining files.

```js
export function onModDeployment({ mods, reserved }) {
  const used = new Set(reserved.map(path => path.split("/").pop().slice(0, 4)))
  const mappings = []
  let next = 0
  for (const mod of mods) {
    for (const from of mod.files) {
      while (used.has(String(next).padStart(4, "0"))) next++
      if (next > 9999) return { error: { message: "No free PAK number" } }
      const prefix = String(next++).padStart(4, "0")
      const name = from.split("/").pop()
      mappings.push({ mod: mod.id, from, to: "Content/Paks/" + prefix + "-" + name })
    }
  }
  return { mappings }
}
```

In the same game, Storm also supplies `UE4SS/Mods/Weather/Scripts/main.lua`.
A third mod supplies `UE4SS/Mods/Lighting/Scripts/main.lua`. The UE4SS
provider sees those two scripts and returns the following plan for a fresh
configuration.

```json
{
  "generated": [
    { "path": "UE4SS/Mods/mods.txt", "content": "Weather : 1\nLighting : 1\n" }
  ]
}
```

Both arrays are optional. Return `{}` for no changes or
`{ error: { message } }` if the game cannot be prepared.

## Combining providers

Heronite collects every answer before touching the game. Providers cannot
observe each other's results. There is no provider priority or chaining.
Two providers may work on different files of the same mod.

| Result in the example | Owner |
| --- | --- |
| `Content/Paks/0001-Clouds.pak` | Storm |
| `Content/Paks/0002-Armor.pak` | Armor |
| Both scripts at their original paths | Storm and Lighting respectively |
| `UE4SS/Mods/mods.txt` | UE4SS deployment provider, temporary for this launch |

A mapping replaces the source path in that mod's deployed view. It leaves
the stored tree untouched. Generated files belong to the deployment and
have no row or independent load-order position. Moving Armor above Storm
swaps the PAK numbers. The script order stays the same.

Heronite validates the combined result with the same path normalization
and case rules used for conflict detection.

1. Each mapping must name a listed file in the specified mod. Reject paths
   escaping the game, undeclared targets and file/directory collisions.
2. Overlapping input patterns are fine. If two mappings claim the same
   `(mod, from)`, or two proposed outputs claim the same destination, reject
   the plan. This includes a mapping and a generated file targeting one path.
   A mapping may only target a free path. Reject reserved names and
   collisions with files left in place. Ordinary unchanged mod files
   still follow the player's later-mod-wins rule.
3. For an existing configuration, `ctx.call("deployment.readText", { path })`
   returns bounded UTF-8 text from the winning file before deployment
   providers run, or `null` when absent.
   Only declared `generates` paths qualify. The provider must read an
   existing file before proposing a replacement and preserve unrelated
   entries. Fail if the format is unsupported. Reject generation over an
   Overwrite file or a path another provider is moving away.
4. On a duplicate claim, show the path and both owners in the deployment preview.
   For example, if two extensions generate `UE4SS/Mods/mods.txt`, the player
   can disable one contribution for that game and retry. Reordering mods
   cannot settle ownership of a shared file.

## Preview, launch and recovery

Preview works even with **Play with mods** off. A vanilla launch skips
providers. Recompute the plan at launch with the same validation as preview. The host checks the saved mod list, path inventory, file sizes and modification times before staging. A stale plan, missing selected provider, timeout or invalid
reply blocks that modded launch with a reason. Never apply a partial plan.
Games without deployment providers retain their usual deployment path.

Heronite stages the result and applies it through the existing
[Linux overlay](../../crates/mods/src/deploy.rs) or
[Windows journal](../../crates/mods/src/journal_deploy.rs). On failure,
exit or crash recovery, restore the original files and discard temporary
outputs. Keep the game's own writes under the existing Overwrite policy.
Recovery must work with the extension removed. Providers receive no
direct write access, cleanup callback or permission to run tools.
