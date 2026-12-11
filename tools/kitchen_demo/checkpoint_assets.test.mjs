import assert from 'node:assert/strict';
import {once} from 'node:events';
import {createReadStream} from 'node:fs';
import {createServer} from 'node:http';
import {createRequire} from 'node:module';
import {basename, join} from 'node:path';
import test from 'node:test';
const {chromium} = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');

const site = process.env.KITCHEN_CHECKPOINT_TEST_SITE;
const eye = process.env.KITCHEN_CHECKPOINT_TEST_EYE;
const wasmSha = 'ca319e9539cd0f1e291cf56074760121eaf39650f5dbf84b6e52c07f4b2944ec';
const manifestSha = '18889600c80a136f3fc54ce32e39c4151d37d20e89d4ffb3ae6c7dc9330320d6';

test('the shipped ORT uses verified WebGPU WASM, repairs one cached piece, and runs the physical camera stem',
  {skip:(!site || !eye) && 'Supply the packaged website and calibrated camera folder', timeout:90_000}, async t => {
  const hits = [];
  const server = createServer((req, res) => {
    const path = new URL(req.url, 'http://localhost').pathname;
    if (path === '/') return res.writeHead(200, {'content-type':'text/html'}).end('<!DOCTYPE html><title>Camera runtime</title>');
    const cameraFile = path === '/eye.rgb' || path === '/reference-stem.f32';
    if (!cameraFile && !path.startsWith('/kitchen/badas-runtime/') && path !== '/kitchen/badas/' + manifestSha + '/stem.000.bin') return res.writeHead(404).end();
    if (path.startsWith('/kitchen/badas-runtime/') && path.endsWith('.bin')) hits.push(path);
    const stream = createReadStream(cameraFile ? join(eye, basename(path)) : join(site, path));
    stream.on('error', () => res.destroy());
    res.setHeader('content-type', path.endsWith('.mjs') ? 'text/javascript' : 'application/octet-stream');
    stream.pipe(res);
  });
  server.listen(0, '127.0.0.1'); await once(server, 'listening');
  t.after(() => { server.closeAllConnections(); server.close(); });
  const browser = await chromium.launch({channel:'chrome', headless:true, args:process.platform === 'darwin'
    ? ['--use-gl=angle','--use-angle=metal','--enable-unsafe-webgpu','--ignore-gpu-blocklist'] : []});
  try {
    const page = await browser.newPage();
    await page.goto('http://127.0.0.1:' + server.address().port);
    const digest = () => page.evaluate(async () => {
      const url = new URL('/kitchen/badas-runtime/load-wasm.mjs', location.href).href;
      const {loadRuntimeWasm} = await import(url);
      const bytes = await loadRuntimeWasm();
      return {length:bytes.byteLength, digest:Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)), n=>n.toString(16).padStart(2,'0')).join('')};
    });
    assert.deepEqual(await digest(), {length:28_747_738, digest:wasmSha});
    assert.equal(hits.length, 2);
    await page.reload();
    assert.equal((await digest()).digest, wasmSha);
    assert.equal(hits.length, 2);
    const corrupt = hits[1];
    await page.evaluate(async ({sha, url}) => {
      const cache = await caches.open('frob-kitchen-ort-' + sha);
      await cache.put(url, new Response(new Uint8Array(8)));
    }, {sha:wasmSha, url:corrupt});
    assert.equal((await digest()).digest, wasmSha);
    assert.deepEqual(hits.slice(2), [corrupt]);
    const result = await page.evaluate(async sha => {
      const base = new URL('/kitchen/badas-runtime/', location.href);
      const ort = await import(new URL('ort.webgpu.min.mjs', base).href);
      const {loadRuntimeWasm} = await import(new URL('load-wasm.mjs', base).href);
      const {blake3} = await import(new URL('blake3.mjs', base).href);
      ort.env.wasm.wasmPaths = base.href;
      ort.env.wasm.wasmBinary = await loadRuntimeWasm();
      ort.env.wasm.numThreads = 1;
      const pixel = new Uint8Array(await (await fetch('/eye.rgb')).arrayBuffer());
      const ref = new Float32Array(await (await fetch('/reference-stem.f32')).arrayBuffer());
      const area = 256*256, mean = [.485,.456,.406], std = [.229,.224,.225];
      if (pixel.length !== 16*area*3 || !ref.length) throw Error('Missing recorded camera or reference tensor');
      const x = new Float32Array(pixel.length);
      for (let t=0;t<16;t++) for (let i=0;i<area;i++) for(let c=0;c<3;c++) {
        x[(c*16+t)*area+i] = (pixel[(t*area+i)*3+c]/255-mean[c])/std[c];
      }
      const stem = await (await fetch('/kitchen/badas/' + sha + '/stem.000.bin')).arrayBuffer();
      const session = await ort.InferenceSession.create(new Uint8Array(stem), {executionProviders:['webgpu']});
      try {
        const {tokens} = await session.run({rgb:new ort.Tensor('float32',x,[1,3,16,256,256])});
        const data = await tokens.getData();
        let max = 0;
        for(let i=0;i<ref.length;i++) max = Math.max(max, Math.abs(data[i]-ref[i]));
        tokens.dispose();
        const abc = blake3.create().update(new TextEncoder().encode('abc')).digest();
        return {max, measured:ref.length, blake3:Array.from(abc, n=>n.toString(16).padStart(2,'0')).join('')};
      } finally { await session.release(); }
    }, manifestSha);
    assert.equal(result.measured, 2048);
    assert(result.max < .001);
    assert.equal(result.blake3, '6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85');
    assert.equal(hits.length, 3);
    t.diagnostic(JSON.stringify(result));
  } finally { await browser.close(); }
});
