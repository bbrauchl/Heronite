# Source providers

## Try the example

Run `heronite-rs --ext-dev crates/ext/tests/addons/source-catalog`
with the extension host beside the desktop binary. Open **Game Settings
→ Mods → Browse** and enter `Forest` in the extension search box.
Select **Forest catalog**, choose Valley, then Forest and a file. This
sample returns a browser handoff to `example.org` so you can test
selection and cancellation without downloading a mod. Paste
`forest://valley/snow` in the same box to try a direct link. Heronite
asks before passing the link to the selected extension.

To install your own archive, allow your server in `permissions.network`
and replace the sample's browser response with a download plan.

```js
return {
  download: {
    url: "https://cdn.example.org/forest/winter-2.zip",
    fileName: "winter-2.zip"
  }
}
```

The host streams up to 16 GiB per download. Provide `size` in bytes
and `sha256` as 64 hex digits whenever available. For authentication use
`auth: { secret: "token", scheme: "Bearer" }` with a stored secret.
A browser handoff requires an approved HTTPS host. Use the regular
`Check for updates` action under **Installed** to check saved artifacts.
Remove a catalog binding under **Game** to choose a different game on
the next search. Native Nexus Mods and Thunderstore remain available.

A source identifies **which file the player wants**. Heronite downloads
it and passes the staged input to a [mod provider](mod-providers.md).
The same Fluffy archive can come from a local disk or several sites. A
local file skips the source step entirely. Moving a mod or launching a
game never requires the site or the player's credentials.

## Identity and game selection

An item is a catalog entry. An artifact is one exact downloadable release
or variant of that item. Heronite stores the extension ID and contribution
ID alongside three opaque strings supplied by the source.

| Source | `gameId` | `itemId` | `artifactId` |
| --- | --- | --- | --- |
| Nexus Mods | Game domain | Mod page ID | File ID |
| Thunderstore | Community | Namespace and name | Package version |

Two optional files from the same Nexus page can occupy different rows.
Each row has its own stable Heronite mod ID. Following a file replacement
changes its artifact ID and keeps its position, settings and enabled state.
A display version like “2.0” alone cannot identify the right file.

## Register a source

This example binds a fictional catalog to one store product. Omit
`products` for a source that can match any game. The host checks the
product scope before calling the extension.

```toml
[permissions.network]
hosts = ["catalog.example.org", "cdn.example.org"]

[[contributes.source_providers]]
api = 1
id = "catalog"
label = "Example catalog"
products = ["steam:12345"]
operations = ["match", "search", "files", "resolve"]
```

Heronite saves a game binding for each (game, extension, source). Multiple
sources can serve the same game. Browse shows the source of each result.
The player chooses among ambiguous matches and can correct a binding.
Changing a binding only affects new searches. Existing installs retain
their original references for updates.

## Handler

Call `onModSource(request, ctx)` with the same game descriptor as the
mod provider. Every request includes `api`, `provider`, `game` and `op`.
The table lists the additional fields. Only `resolve` is required. A
source without search accepts an exact reference in its Browse input,
for example `{"gameId":"valley","itemId":"forest","artifactId":"snow-2"}`.
A provider with `link` can also accept a pasted URI. Heronite leaves
system-wide URL registration to the existing native integrations.

| Operation | Additional input | Result |
| --- | --- | --- |
| `match` | `query?` for manual lookup | `{ games: [{ gameId, name }] }` |
| `search` | `gameId, query, cursor?` | `{ items: [{ itemId, name, author?, pageUrl? }], nextCursor? }` |
| `files` | `gameId, itemId, cursor?` | `{ files: [{ artifactId, name, version?, size?, dependencies? }], nextCursor? }` |
| `resolve` | `gameId, itemId, artifactId, ticket?` | `{ download: { url, fileName, size?, sha256?, auth? } }` or `{ browser: { url } }` |
| `update` | `gameId, itemId, artifactId` | `{ candidates: [...] }` using the same file records as `files` |
| `link` | `uri` from an approved handler | `{ gameId, itemId, artifactId, ticket? }` |

A result page has at most 512 entries. IDs and names are nonempty strings
up to 256 bytes. For dependency metadata, return the exact pinned artifact
from `files`. The host checks for cycles and limits resolution to 64
artifacts in the same game. The confirmation lists all new dependencies.
Each is installed separately and remains installed if a later item fails.

A searchable source declares `match`, `search` and `files` together.
Cursors belong to one query. Dependencies are exact references within
the same source, each with all three IDs. Heronite can present them for
approval, detect cycles and resolve them separately. Each installed
dependency remains a regular mod. A modpack can additionally recommend
configuration and order.

## Example

The player selected the winter variant. The catalog issues a fresh URL
for that file when Heronite is ready to download it.

```json
{
  "api": 1,
  "provider": "catalog",
  "op": "resolve",
  "game": { "product": "steam:12345", "platform": "windows" },
  "gameId": "valley",
  "itemId": "forest",
  "artifactId": "winter-2"
}
```

```js
export async function onModSource(r, ctx) {
  if (r.op === "match") {
    return { games: [{ gameId: "valley", name: "Valley" }] }
  }
  if (r.gameId !== "valley") {
    return { error: { code: "unavailable", message: "Unknown game" } }
  }

  const enc = encodeURIComponent
  const base = "https://catalog.example.org/valley"
  const item = base + "/items/" + enc(r.itemId)
  const page = "cursor=" + enc(r.cursor ?? "")
  let url
  switch (r.op) {
    case "search": url = base + "/items?q=" + enc(r.query) + "&" + page; break
    case "files": url = item + "/files?" + page; break
    case "resolve": url = item + "/download?id=" + enc(r.artifactId); break
    default: throw new Error("Unsupported operation")
  }

  const res = await ctx.call("http.get", { url })
  if (res.status !== 200) {
    return { error: { code: "unavailable", message: "Catalog request failed" } }
  }
  const data = JSON.parse(res.body)
  if (r.op === "search") return { items: data.items, nextCursor: data.next }
  if (r.op === "files") return { files: data.files, nextCursor: data.next }
  return { download: { url: data.url, fileName: data.name, sha256: data.sha256 } }
}
```

## Host responsibilities

- Validate result shapes, lengths and IDs. Stream the download into a
  host-owned temporary file under the extension's network permissions.
  Check every redirect, restrict credentials to the original origin and
  use the existing [extension download conventions](extensions.md) for
  `auth` (a secret reference, header and scheme). Accept only a basename.
  Enforce size limits and check any supplied byte count and SHA-256 digest.
  Keep a separate downloaded archive for each install. Pass only the
  staged input to the installer.
- A browser handoff needs a user action. For a pasted link such
  as `nxm://`, route it only to the source the user confirms. Confirm the target game and file before resolving.
  Keep the URI, tickets and signed download URLs out of logs and saved
  references. On expiry, resolve again or request a fresh handoff.
- Support `{ error: { code, message, retryAfterSeconds? } }`. Distinguish
  `authRequired`, `expired`, `rateLimited` and `unavailable`. Respect retry
  delays. Discard partial downloads on failure or cancellation.
- The source checks the installed artifact for updates. Nexus can follow
  its [file replacement chain](../../crates/mods/src/nexus/update.rs).
  Zero candidates means no known update. Show several as choices. After
  approval, resolve the pinned replacement and run the saved mod provider
  again. Commit the new tree and reference together only if the installed
  revision still matches. Keep the working install on failure.
- Existing [native references](../../crates/mods/src/model.rs) keep their
  original handlers. A missing source
  disables online actions for that row. The installed layer stays usable
  by [deployment providers](deployment-providers.md) and native deployment.
