import worker from "./worker.js"
import assert from "node:assert/strict"
let binary = false, saved, type, valid = "kiwi_" + "a".repeat(48)
globalThis.caches = {default:{match:async()=>saved?.clone(), put:async(k,v)=>{saved=v}}}
globalThis.fetch = async (r, opts) => {
  const h = new Headers(opts.headers || r.headers)
  if (h.get("X-API-Key") !== valid) return new Response("no",{status:403})
  if (opts.method === "POST") return new Response(null,{status:204})
  return new Response(binary || type === "audio/mpeg" ? "ID3abcdefghijk" : "<html>blocked</html>",{headers:{"content-type":type}})
}
async function check(key, state, extra={}) {
  const r = await worker.fetch(new Request("https://music.kiwiapi.net/stream/example",{headers:{"X-API-Key":key,...extra}}),{}, {waitUntil(){}})
  assert.equal(r.headers.get("X-Kiwi-Cache"),state)
  assert.equal(r.headers.get("Cache-Control"),"private, no-store")
  if(state==="DENIED") assert.equal(r.status,403)
}
for(type of ["text/html","application/json","text/plain","application/octet-stream"]) await check(valid,"BYPASS")
type="audio/mpeg"
await check(valid,"MISS")
await check(valid,"HIT")
valid="kiwi_" + "b".repeat(48)
await check("kiwi_" + "a".repeat(48),"DENIED")
await check(valid,"HIT")
await check(valid,"BYPASS",{Range:"bytes=0-5"})
saved=undefined
binary=true
type="application/octet-stream"
await check(valid,"MISS")
assert.equal(saved.headers.get("content-type"),"audio/mpeg")
await check(valid,"HIT")
await check("invalid","DENIED",{"X-Internal-Secret":"test"})
globalThis.fetch = async () => new Response(null,{status:503})
const outage = await worker.fetch(new Request("https://music.kiwiapi.net/stream/example",{
  headers:{"X-API-Key":valid}
}),{}, {})
assert.equal(outage.status,503)
assert.equal(outage.headers.get("X-Kiwi-Cache"),"DENIED")
saved = undefined
globalThis.fetch = async () => new Response("<html>not a song</html>",{headers:{"Content-Type":"audio/mpeg"}})
await check(valid,"BYPASS")
assert.equal(saved,undefined)
console.log("14 passed")
