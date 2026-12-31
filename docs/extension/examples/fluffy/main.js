// A modinfo.ini describes one option. Duplicate category and requirement
// keys are significant. Menu parentage and activation requirements differ.
function parse(text) {
  const option = { categories: [], requires: [] };
  let screenshot;
  for (const line of text.split(/\r?\n/)) {
    const split = line.indexOf("=");
    if (split < 0) continue;
    const key = line.slice(0, split).trim().toLowerCase();
    const value = line.slice(split + 1).trim();
    if (!value) continue;
    switch (key) {
      case "name":
      case "author":
      case "version": option[key] = value; break;
      case "description": option.description = value.replace(/\\n/g, "\n"); break;
      case "homepage": if (/^https?:\/\//.test(value)) option.homepage = value; break;
      case "category": option.categories.push(value); break;
      case "addonfor": option.parent = value; break;
      case "nameasbundle": option.group = value; break;
      case "requirement":
      case "requires": option.requires.push(value); break;
      case "dummymod": option.heading = value.toLowerCase() === "true"; break;
      case "menupriority": {
        const n = Number(value);
        option.menuPriority = /^[+-]?\d+$/.test(value) && (n | 0) === n ? n : 0;
        break;
      }
      case "screenshot": screenshot = value; break;
    }
  }
  return { option, screenshot };
}

function preview(children, named) {
  for (const name of [named, "screenshot.jpg", "screenshot.png"]) {
    if (!name || !/\.(png|jpe?g|bmp|tga)$/i.test(name)) continue;
    const match = children.find(e => !e.folder && e.lower === name.toLowerCase());
    if (match) return match.index;
  }
}

// An archive with just a screenshot still uses Heronite's ZIP layout.
function previewOnly(dirs) {
  let root = "";
  while (dirs.has(root)) {
    const children = dirs.get(root);
    if (preview(children) !== undefined) return root;
    const folders = children.filter(e => e.folder);
    if (folders.length !== 1 || children.some(e => !e.folder && !e.lower.startsWith("readme"))) break;
    root = folders[0].path;
  }
}

export function onModInstall({ name, entries }) {
  const dirs = new Map();
  const roots = new Map();
  const containers = new Set();
  entries.forEach((entry, index) => {
    const split = entry.path.lastIndexOf("/");
    const dir = split < 0 ? "" : entry.path.slice(0, split);
    const lower = entry.path.slice(split + 1).toLowerCase();
    if (!dirs.has(dir)) dirs.set(dir, []);
    dirs.get(dir).push({ ...entry, index, lower });
    if (entry.metadata !== undefined) {
      if (!roots.has(dir) || entry.path.split("/").pop() === "modinfo.ini") roots.set(dir, entry.metadata);
      for (let p = dir; p; p = p.slice(0, Math.max(0, p.lastIndexOf("/")))) containers.add(p);
    }
  });
  const automatic = roots.size === 0;
  if (automatic) {
    const root = previewOnly(dirs);
    if (root === undefined) return null;
    roots.set(root, "");
  }

  const options = [];
  // The listing visits parents first even when modinfo.ini sorts last.
  for (const [key, children] of dirs) {
    if (!roots.has(key)) continue;
    const text = roots.get(key);
    const { option, screenshot } = parse(text);
    option.key = key;
    option.name ||= roots.size === 1 ? name : key.split("/").pop() || name;
    const image = preview(children, screenshot);
    if (image !== undefined) option.preview = image;
    const payload = children.filter(e => e.folder
      ? !containers.has(e.path) && e.lower !== "fomod"
      : !e.lower.startsWith("readme") && !["modinfo.ini", "screenshot.jpg", "screenshot.png"].includes(e.lower)
        && e.index !== image);
    if (!payload.length && !option.heading) {
      if (!option.group || image === undefined) continue;
      option.heading = true;
    }
    if (!option.heading) {
      option.enabled = roots.size === 1 && !option.parent && !option.group;
      if (automatic) option.automatic = true;
      else option.files = payload.map(e => ({ source: e.index }));
    }
    options.push(option);
  }
  if (!options.some(o => !o.heading)) {
    return { error: "The Fluffy package has no installable files" };
  }
  return { components: options };
}
