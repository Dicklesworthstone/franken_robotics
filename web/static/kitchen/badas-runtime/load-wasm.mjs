// onnxruntime-web@1.31.1, asyncify WebGPU build. Cloudflare serves the
// original 28,747,738-byte binary as two immutable pieces.
const wasmDigest = 'ca319e9539cd0f1e291cf56074760121eaf39650f5dbf84b6e52c07f4b2944ec';
const parts = [
  [25_165_824, '1c44d907c7bb290cc2876b207038508fc2c94abfbb94d45c3fca6c0b580d9b09'],
  [3_581_914, '4259bf521ffe160c140f1d8746816a3dd84b7c18d0acc657cc8eb818fb84cdf6'],
];
async function digest(data) {
  return Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', data)), v => v.toString(16).padStart(2,'0')).join('');
}

async function checked(response, bytes, sha256) {
  if (!response?.ok || !response.body) throw new Error('ORT runtime piece unavailable');
  const result = new Uint8Array(bytes), reader = response.body.getReader();
  let offset = 0;
  try {
    for (;;) {
      const {done, value} = await reader.read();
      if (done) break;
      if (value.length > bytes - offset) { await reader.cancel(); throw new Error('Oversize ORT runtime piece'); }
      result.set(value, offset); offset += value.length;
    }
  } finally { reader.releaseLock(); }
  if (offset !== bytes || await digest(result) !== sha256) throw new Error('ORT runtime piece checksum mismatch');
  return result;
}

export async function loadRuntimeWasm(signal) {
  const cache = await caches.open('frob-kitchen-ort-' + wasmDigest), wasm = new Uint8Array(28_747_738);
  let offset = 0;
  for (const [size, sha] of parts) {
    const url = new URL(sha + '.bin', import.meta.url);
    const cached = await cache.match(url);
    let part;
    // Every cached piece is verified before it is handed to the runtime.
    if (cached) try { part = await checked(cached, size, sha); } catch { /* fetch a replacement */ }
    if (!part) {
      for (let attempt = 0; attempt < 2; attempt++) {
        signal?.throwIfAborted();
        try {
          part = await checked(await fetch(url, {signal, redirect:'error', credentials:'omit', cache:'no-store'}), size, sha);
          break;
        } catch (error) { if (attempt || signal?.aborted) throw error; }
      }
      await cache.put(url, new Response(part));
    }
    wasm.set(part, offset); offset += size;
  }
  if (await digest(wasm) !== wasmDigest) throw new Error('ORT WebGPU binary checksum mismatch');
  return wasm;
}
