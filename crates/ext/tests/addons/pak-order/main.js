function orderPaks({ mods, reserved }) {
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

export async function onModDeployment(request, ctx) {
  if (request.provider === "pak-order") return orderPaks(request)

  const path = "UE4SS/Mods/mods.txt"
  const previous = await ctx.call("deployment.readText", { path }) ?? ""
  const names = new Set()
  for (const mod of request.mods) {
    for (const file of mod.files) names.add(file.split("/")[2])
  }
  if (!names.size) return {}
  const lines = previous.split(/\r?\n/).filter(line => {
    const name = line.split(":")[0].trim()
    return !names.has(name)
  })
  for (const name of names) lines.push(name + " : 1")
  return { generated: [{ path, content: lines.join("\n") + "\n" }] }
}
