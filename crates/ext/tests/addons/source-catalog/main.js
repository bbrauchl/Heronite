const files = [
  { artifactId: "snow-2", name: "Snow", version: "2" },
  { artifactId: "rain-1", name: "Rain", version: "1" }
]

export function onModSource(r) {
  const missing = { error: { code: "unavailable", message: "Unknown file" } }
  if (r.op === "match") return { games: [{ gameId: "valley", name: "Valley" }] }
  if (r.op === "link") {
    if (r.uri !== "forest://valley/snow") return missing
    return { gameId: "valley", itemId: "forest", artifactId: "snow-2" }
  }
  if (r.gameId !== "valley") return missing
  if (r.op === "search") {
    const item = { itemId: "forest", name: "Forest" }
    return { items: item.name.toLowerCase().includes(r.query.toLowerCase()) ? [item] : [] }
  }
  if (r.itemId !== "forest") return missing
  if (r.op === "files") return { files }
  if (r.op === "update") return { candidates: r.artifactId === "snow-1" ? [files[0]] : [] }
  if (r.op === "resolve" && files.some(f => f.artifactId === r.artifactId)) {
    // Replace this handoff with a download plan for your own archive.
    return { browser: { url: "https://example.org/" } }
  }
  return missing
}
