// Route on the existing proxied hostname. The Rust service owns key rotation.
function reply(res, state) {
  const headers = new Headers(res.headers)
  headers.set("Cache-Control", "private, no-store")
  headers.delete("Cloudflare-CDN-Cache-Control")
  headers.delete("CDN-Cache-Control")
  headers.set("X-Kiwi-Cache", state)
  return new Response(res.body, { status: res.status, headers })
}

function media(res) {
  return res.status === 200 &&
    /^(audio|video)\/[a-z0-9.+-]+(?:;|$)/i.test(res.headers.get("Content-Type") || "") &&
    !["Set-Cookie", "Content-Range", "Vary"].some(h => res.headers.has(h)) &&
    !/private|no-store|no-cache/i.test(res.headers.get("Cache-Control") || "")
}

async function verifiedMedia(res) {
  const type = res.headers.get("Content-Type")?.split(";")[0].trim().toLowerCase()
  if (!res.body || !(type === "application/octet-stream" || /^(audio|video)\//.test(type))) return false
  const reader = res.clone().body.getReader()
  const prefix = new Uint8Array(12)
  let offset = 0
  try {
    while (offset < prefix.length) {
      const {done,value} = await reader.read()
      if (done) return false
      prefix.set(value.subarray(0, prefix.length - offset), offset)
      offset += value.length
    }
  } finally { reader.cancel().catch(() => {}) }
  const tag = String.fromCharCode(...prefix)
  let mime
  if (tag.startsWith("ID3") || (prefix[0] === 255 && (prefix[1] & 224) === 224)) {
    mime = (prefix[0] === 255 && (prefix[1] & 6) === 0) ? "audio/aac" : "audio/mpeg"
  } else if (tag.slice(4,8) === "ftyp") mime = "audio/mp4"
  else if (tag.startsWith("OggS")) mime = "audio/ogg"
  else if (tag.startsWith("fLaC")) mime = "audio/flac"
  else if (tag.startsWith("RIFF") && tag.endsWith("WAVE")) mime = "audio/wav"
  else if (tag.startsWith("\x1a\x45\xdf\xa3")) mime = "audio/webm"
  else return false
  return type === "application/octet-stream" ? mime : type
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url)
    if (url.hostname !== "music.kiwiapi.net") return new Response(null, {status: 404})
    const stream = /^\/(?:v1\/)?stream\/[^/]+$/.test(url.pathname)
    const headers = new Headers(request.headers)
    if (url.pathname === "/internal/verify-stream") return reply(new Response(null,{status:404}), "DENIED")
    const apiKey = headers.get("X-API-Key")
    if (stream) {
      headers.delete("X-Internal-Secret")
      if (!/^kiwi_[a-f0-9]{48}$/.test(apiKey || "")) {
        return reply(new Response(null, {status:403}), "DENIED")
      }
    }
    const eligible = stream && apiKey && request.method === "GET" && !url.search &&
      ![...headers.keys()].some(k => /^(range$|cookie$|authorization$|if-)/i.test(k))
    const key = new Request(url.origin + "/_kiwi_cache_v2" + url.pathname)
    if (eligible) {
      const hit = await caches.default.match(key)
      if (hit && media(hit)) {
        // Every hit consumes one quota unit through the same MongoDB middleware.
        const check = await fetch(url.origin + "/internal/verify-stream", {
          method: "POST", headers: {"X-API-Key":apiKey},
          redirect: "manual", cache: "no-store"
        })
        if (check.status === 204) return reply(hit, "HIT")
        return reply(new Response(null, {status: check.status === 403 ? 403 : 503}), "DENIED")
      }
    }
    const res = await fetch(new Request(request, {headers, redirect:"manual"}), {cache:"no-store"})
    // The authenticated Rust handler alone selects a verified alternate.
    // Reuse its edge copy without a second authorization or quota charge.
    const alternate = res.headers.get("X-Kiwi-Fallback")
    if (eligible && [404, 502].includes(res.status) && /^yt_[a-zA-Z0-9_-]{11}$/.test(alternate || "")) {
      const altKey = new Request(url.origin + "/_kiwi_cache_v2/stream/" + alternate)
      const backup = await caches.default.match(altKey)
      if (backup && media(backup)) {
        const result = reply(backup, "HIT")
        result.headers.set("X-Kiwi-Fallback", alternate)
        return result
      }
    }
    if (!eligible || res.status !== 200) return reply(res, "BYPASS")
    const mime = await verifiedMedia(res)
    if (!mime) return reply(res, "BYPASS")
    const normalized = new Response(res.body, res)
    normalized.headers.set("Content-Type", mime)
    if (!media(normalized)) return reply(normalized, "BYPASS")
    const copy = normalized.clone()
    const saved = new Headers({"Cache-Control":"public, max-age=86400"})
    for (const name of ["Content-Type","Content-Length","Content-Encoding","Accept-Ranges","X-Kiwi-Fallback"]) {
      if (copy.headers.has(name)) saved.set(name, copy.headers.get(name))
    }
    ctx.waitUntil(caches.default.put(key, new Response(copy.body, {headers:saved})))
    return reply(normalized, "MISS")
  }
}
