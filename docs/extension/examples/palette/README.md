# Add a mod format with a provider

The two fictional Canvas games load a colour scheme from a text file.
Canvas Demo reads `Colours/palette.txt` and Canvas Demo 2 reads
`Data/Colours/palette.txt`. A palette pack can include a second, high-contrast
version. The player should be able to switch versions without reinstalling.

The whole extension is [extension.toml](extension.toml) and [main.js](main.js).
It uses the [mod provider API](../../mod-providers.md). No game registration,
Rust changes or custom settings panel are needed.

## Run the example

From the repository root, run the integration test. It uses a temporary
library and the real extension host. It supplies the matched title directly,
so you can test the installation rules without a game or a desktop session.

```sh
cargo test --locked -p heronite-ext-host palette_provider
```

To try the UI, build the app and host, then start a development session with
the desktop app closed.

```sh
cargo build --locked --bin heronite-rs --bin heronite-ext-host
target/debug/heronite-rs --ext-dev docs/extension/examples/palette
```

Use an installed, manually added test game titled **Canvas Demo** with no
Steam ID. Create this folder outside its game directory.

```sh
mkdir -p Dusk/base Dusk/contrast
echo '{"version":1,"name":"Dusk"}' > Dusk/palette-pack.json
echo '#665577' > Dusk/base/palette.txt
echo '#fefefe' > Dusk/contrast/palette.txt
```

1. Import the `Dusk` folder in **Game Settings → Mods** using the default install folder.
2. Open **Installed → Configure**. **Base** starts enabled. Turn on **High contrast**.
3. The later high-contrast file wins. If you have other mods installed,
   use the arrows in **Installed** to change the pack's priority. The pack
   moves as a whole and its internal choices stay in the same order.
4. Reinstall from the same folder. The saved choice should survive. Close the
   app and start it without the development extension. The installed layers
   remain usable. Re-enable the provider for another import or update.

## Adapt it to your loader

- Choose a unique extension ID and declare the supported products, Steam IDs
  or title aliases in the manifest. Replace the metadata filename with the
  one the format uses. The host sends only the matching game identifier.
- In `onModInstall`, return `null` when the format is absent. Return an error
  when you recognize a broken pack so it cannot fall through to a plain overlay.
- Give each choice a stable key such as `contrast`. Use the current listing
  index for `source` and a game-relative directory for `into`. Indices change
  between imports. Keys preserve selections across updates.
- For simple placement, return `files` as the example does when the
  optional contrast file is absent. Use `components` for selectable files.
  Return them in the order you want them applied.
