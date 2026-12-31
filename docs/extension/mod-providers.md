# Mod providers

Use a JavaScript extension to support a new mod loader or format without
adding a native installer. Describe the files the game needs and, if
applicable, choices the player can change. Heronite validates the plan,
installs files and remembers the player's selections. Players reorder whole
mods. The provider determines the order of files within a mod.

Try the [palette pack example](examples/palette/README.md) to see both
plan types and run the host integration test without a game installation.

## Start with file placement

Suppose a loader expects a folder named `Plugins` under `Data`. A provider
can recognize this layout from entry names alone. Register the games in
`extension.toml` alongside the usual extension fields.

```toml
[permissions.mod_provider]
api = 1
products = ["gog:67890"]
steam_ids = ["12345"]
titles = ["Example Game"]
```

Export the handler in your extension's main JavaScript module.

```js
export function onModInstall({ entries, game }) {
  const source = entries.findIndex(e => e.folder && e.path === "Plugins")
  if (source < 0) return null
  const into = game.product === "gog:67890" ? "Content" : "Data"
  return { files: [{ source, into }] }
}
```

The host keeps the source basename. The result is `Content/Plugins` on GOG
and `Data/Plugins` elsewhere. Omit `into` for the game root. Each source is a
zero-based index valid only for this request. Heronite rejects unknown,
repeated or overlapping sources and unsafe destination paths.

## Read metadata when necessary

By default, the provider sees only archive-relative names and entry kinds.
To request file contents, add `metadata = ["pack.toml", "settings.xml"]`
to the permission. A single string is also accepted. Choose up to eight
exact filenames with an ini, json, toml, xml, txt, yaml, yml or cfg extension.
Matching ignores case. Only matching files have an `entry.metadata` string.
This sensitive permission includes local folder installs. Changing its
declaration requires fresh approval. It grants no filesystem handles.

## Describe configurable components

For a configurable mod, return `components` instead of `files`. Each
component needs a stable key and a display name. For example, given
the two source indices found in the current listing, return

```js
return { components: [
  { key: "base", name: "Base", enabled: true, files: [{ source: base, into: "Data" }] },
  { key: "contrast", name: "High contrast", enabled: false, files: [{ source: contrast, into: "Data" }] }
] }
```

Choices persist by key across updates. Later active components take priority
when files overlap. The whole mod moves together, including inactive choices.
A provider supplies no drag handles or load-order positions.

Optional fields describe presentation and activation.

- `group` combines related options across archives from the same provider.
  `parent` nests an option under a named option. Only `requires` gates
  activation on other active names.
- Higher `menuPriority` sorts first among siblings without affecting file
  order. A disabled `heading: true` entry has no files.
- `preview` is the index of a JPG, JPEG, PNG, BMP or TGA entry. Details can
  include `author`, `version`, `description`, `homepage` and `categories`.
- A sole component with `automatic: true` delegates to native overlay
  placement. Choose exactly one of files, heading or automatic per component.
  Include at least one installable component and at most 512 entries.

## How Heronite selects and runs providers

Check `modProvider` in `heronite-rs ext capabilities`. API 1 invokes
`onModInstall({ api, name, entries, game }, ctx)` with the normal event
budget. It exposes the matching declaration, such as
`{ product: "steam:12345" }` or `{ title: "Example Game" }`. A provider
can declare up to 512 Steam IDs, exact runner and product pairs, and title
aliases combined. Exact products and explicit Steam IDs take precedence.
An unmatched explicit Steam ID or a product list for that runner blocks
title fallback. Otherwise Heronite compares normalized titles.

Native FOMOD and scripted installer checks come first. Thunderstore skips
these providers. For other imports, the host tries matching extensions in
ID order. Return `null` to decline, or `{ error: "..." }` for a recognized
but malformed package. The first valid plan wins. Errors stop installation
before replacement. Unclaimed archives use native overlay placement.
Updates of managed components require their original provider. Installed
choices and files remain usable without running JavaScript at launch.

The host lists the root's children and six more levels. Declare up to 32
`opaque_folders` to skip large subtrees. A listed folder can always supply
its subtree. Limits are 256 KiB per metadata file, 16,384 entries, 2 MiB
of paths and decoded metadata combined, and 2 MiB of returned JSON.

API 1 works on staged directories and supported archives. A separate runtime,
a new decompressor, generated files or launch hooks require other support.
