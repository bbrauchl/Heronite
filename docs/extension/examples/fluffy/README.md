# Fluffy mod installer

This extension reads Fluffy archives for supported games and adds their
options, previews and file mappings to Heronite’s Mods panel. It needs a
Heronite build with mod provider API 1 and the matching extension host.

From this checkout, with the desktop app closed, run

```sh
cargo build --bin heronite-ext-host --bin heronite-rs
target/debug/heronite-rs --ext-dev docs/extension/examples/fluffy
```

For a persistent installation, run
`target/debug/heronite-rs ext pack docs/extension/examples/fluffy dist`.
In **Add-ons → Extensions → Install from file**, select the resulting
`.heronite-ext` file. Enable the extension before importing a Fluffy archive.

Open **Mods → Installed → Configure** to select options. Use the arrows
beside a mod in Installed to move the entire mod in load order. The reader
supplies the order of the files inside the mod.

Installed files and selections stay usable when the extension is disabled.
Enable it again to import, update or reinstall a Fluffy package. This reader
interprets metadata and maps files. A game may also need a separate runtime
or game-specific deployment rules.

The extension receives archive entry names and the contents of
`modinfo.ini` files. It has no network, library or filesystem permissions.
Install mods only from sources you trust. A mod can supply executable code
that runs with the game.
