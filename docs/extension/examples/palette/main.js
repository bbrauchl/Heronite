// A palette pack has a base colour scheme and an optional high-contrast override.
export function onModInstall({ entries, game }) {
  const manifest = entries.find(e => !e.folder && e.path === "palette-pack.json");
  if (!manifest) return null; // Leave unrelated archives to other providers or the overlay.

  let pack;
  try {
    pack = JSON.parse(manifest.metadata);
  } catch {
    return { error: "Invalid palette-pack.json" };
  }
  if (pack?.version !== 1 || typeof pack.name !== "string" || !pack.name.trim()) {
    return { error: "Expected a version 1 palette pack with a name" };
  }

  const into = game?.title === "Canvas Demo 2" ? "Data/Colours" : "Colours";
  const source = path => entries.findIndex(e => !e.folder && e.path === path);
  const base = source("base/palette.txt");
  if (base < 0) return { error: "Missing base/palette.txt" };

  const files = [{ source: base, into }];
  const contrast = source("contrast/palette.txt");
  if (contrast < 0) return { files };

  // The player moves the pack as a unit. Later enabled files win inside it.
  const group = pack.name.trim();
  return { components: [
    { key: "base", name: "Base", group, enabled: true, files },
    { key: "contrast", name: "High contrast", group, enabled: false,
      files: [{ source: contrast, into }] }
  ] };
}
