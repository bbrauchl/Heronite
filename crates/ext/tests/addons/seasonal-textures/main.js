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
