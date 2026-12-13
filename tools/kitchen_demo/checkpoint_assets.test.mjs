import assert from 'node:assert/strict';
import {spawn, execFile} from 'node:child_process';
import {createHash} from 'node:crypto';
import {once} from 'node:events';
import {createReadStream} from 'node:fs';
import {cp, mkdir, mkdtemp, readFile, readdir, stat, symlink, utimes, writeFile} from 'node:fs/promises';
import {createServer} from 'node:http';
import {createRequire} from 'node:module';
import {tmpdir} from 'node:os';
import {basename, join, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {promisify} from 'node:util';
import test from 'node:test';
import {checkpointBudget, packageBytes, requireCapacity, retryEintr} from './package_browser_checkpoint.mjs';
const {chromium} = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');

const site = process.env.KITCHEN_CHECKPOINT_TEST_SITE;
const eye = process.env.KITCHEN_CHECKPOINT_TEST_EYE;
const wasmSha = 'ca319e9539cd0f1e291cf56074760121eaf39650f5dbf84b6e52c07f4b2944ec';
const manifestSha = '18889600c80a136f3fc54ce32e39c4151d37d20e89d4ffb3ae6c7dc9330320d6';

test('peak storage counts replacements once and rechecks remaining copies on a hard-link refusal', () => {
  const plan = (reusable, options = {}) => checkpointBudget({
    cache:{device:1, available:packageBytes * 3}, output:{device:1, available:packageBytes * 3},
    reusable, runtimeBytes:500, siteBytes:1000, reserveBytes:10, ...options,
  });
  assert.equal(plan(0).volumes[0].required, packageBytes + 1510);
  assert.equal(plan(packageBytes).volumes[0].required, 1510);
  assert.equal(plan(packageBytes - 14129).cacheBytes, 14129);
  assert.equal(plan(0, {hardLinks:false}).volumes[0].required, packageBytes * 2 + 1510);
  const fallback = plan(packageBytes, {hardLinks:false, published:packageBytes - 1300, runtimeBytes:0});
  assert.equal(fallback.volumes[0].required, 2310);
  const split = plan(150, {output:{device:2, available:packageBytes + 1510}});
  assert.deepEqual(split.volumes.map(v => v.required), [packageBytes - 140, packageBytes + 1510]);
  for (const budget of [plan(0), plan(packageBytes), fallback, split]) {
    for (const v of budget.volumes) {
      v.available = v.required;
      assert.equal(requireCapacity(budget), budget);
      v.available--;
      assert.throws(() => requireCapacity(budget), /bytes available.*--site-root/);
      v.available++;
    }
  }
  for (const bad of [-1, NaN, Infinity, .5, Number.MAX_SAFE_INTEGER]) {
    assert.throws(() => plan(0, {siteBytes:bad}), RangeError);
  }
  assert.throws(() => plan(packageBytes + 1), RangeError);
});

test('retryEintr retries transient EINTR errors and propagates other failures immediately', async () => {
  let calls = 0;
  const result = await retryEintr(async () => {
    calls++;
    if (calls < 3) {
      const err = new Error('interrupted');
      err.code = 'EINTR';
      throw err;
    }
    return 'ok';
  }, 5);
  assert.equal(result, 'ok');
  assert.equal(calls, 3);

  let nonEintrCalls = 0;
  await assert.rejects(
    retryEintr(async () => {
      nonEintrCalls++;
      const err = new Error('missing');
      err.code = 'ENOENT';
      throw err;
    }, 5),
    /missing/,
  );
  assert.equal(nonEintrCalls, 1);

  let exhaustedCalls = 0;
  await assert.rejects(
    retryEintr(async () => {
      exhaustedCalls++;
      const err = new Error('still interrupted');
      err.code = 'EINTR';
      throw err;
    }, 3),
    /still interrupted/,
  );
  assert.equal(exhaustedCalls, 3);
});

const exec = promisify(execFile);
const repo = fileURLToPath(new URL('../../', import.meta.url));
const digest = data => createHash('sha256').update(data).digest('hex');
const stamp = (step, started, observed) => console.log(JSON.stringify({step, elapsedMs:Date.now() - started, ...observed}));

test('an offline interrupted installation preserves the old site and resumes every verified part',
  {skip:!site && 'Set KITCHEN_CHECKPOINT_TEST_SITE to the pinned site (no camera required)', timeout:540_000}, async t => {
    const started = Date.now();
    const base = process.env.BIG_SCRATCH || tmpdir();
    const envelope = join(repo, 'scripts/lib/envelope.sh');
    await exec(envelope, ['disk-preflight', base, '6']);
    const scratch = await mkdtemp(join(base, 'frob-checkpoint-test-'));
    const source = resolve(site, 'kitchen/badas', manifestSha);
    const runtime = resolve(site, 'kitchen/badas-runtime');
    const cache = join(scratch, 'cache'), notices = join(scratch, 'notices'), partial = join(scratch, 'partial');
    const app = join(scratch, 'web'), tools = join(scratch, 'tools/kitchen_demo');
    await Promise.all([app, tools, notices, partial].map(dir => mkdir(dir, {recursive:true})));
    for (const name of ['LICENSE', 'ThirdPartyNotices.txt'])
      await symlink(join(runtime, 'ONNX-Runtime-' + name), join(notices, name));
    for (const name of ['src', 'static', 'media', 'package.json', 'bun.lock'])
      await cp(join(repo, 'web', name), join(app, name), {recursive:true});
    await symlink(join(repo, 'web/node_modules'), join(app, 'node_modules'), 'dir');
    for (const name of ['COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md', 'scripts', 'registries'])
      await symlink(join(repo, name), join(scratch, name));
    for (const name of ['run_demo.sh', 'server.mjs', 'badas_pipe.mjs', 'package_browser_checkpoint.mjs', 'badas_browser_parts.sha256'])
      await cp(join(repo, 'tools/kitchen_demo', name), join(tools, name));
    const env = {...process.env, BIG_SCRATCH:scratch, FROB_BROWSER_CHECKPOINT_CACHE:cache,
      FROB_BROWSER_CHECKPOINT_DIR:source, FROB_ORT_NOTICES_DIR:notices, FROB_CHECKPOINT_RESERVE_BYTES:'0'};
    const launch = join(tools, 'run_demo.sh'), args = ['--no-open', '--port', '0', '--robot', 'optimus'];
    const excessive = {FROB_CHECKPOINT_RESERVE_BYTES:String(2 ** 52)};
    const old = join(app, 'out');
    await mkdir(join(old, 'kitchen'), {recursive:true});
    await cp(join(site, 'kitchen/index.html'), join(old, 'kitchen/index.html'));
    await utimes(join(old, 'kitchen/index.html'), 1, 1); // The launcher must rebuild this stale preview.
    const get = async (url, path) => {
      const res = await fetch(new URL(path, url), {signal:AbortSignal.timeout(30_000)});
      assert.equal(res.status, 200, path);
      return Buffer.from(await res.arrayBuffer());
    };
    const serve = async (extra, overrides) => {
      const worker = spawn(launch, [...args, ...extra], {env:{...env, ...overrides}, timeout:300_000});
      const exit = once(worker, 'exit');
      t.after(async () => {
        if (worker.exitCode === null && worker.signalCode === null) worker.kill('SIGTERM');
        await exit;
      });
      let log = '';
      worker.stderr.on('data', chunk => { log += chunk; });
      return new Promise((resolve, reject) => {
        worker.stdout.on('data', chunk => {
          log += chunk;
          const match = log.match(/Kitchen demo listening at (http:\/\/127\.0\.0\.1:\d+\/kitchen\/\?robot=optimus)/);
          if (match) resolve({url:match[1], log});
        });
        exit.then(([code]) => reject(new Error('Launcher exited ' + code + ': ' + log.slice(-1800))), reject);
      });
    };
    const prior = await serve(['--site-root', old], excessive);
    assert.doesNotMatch(prior.log, /checkpoint-installed/);
    const before = digest(await get(prior.url, prior.url));
    const build = overrides => exec('bun', [join(app, 'src/build.ts')], {env:{...env, ...overrides}, timeout:140_000});
    const refused = async (label, job, pattern) => {
      await assert.rejects(job, error => {
        assert.notEqual(error.code, 0);
        assert.match(error.stderr, pattern);
        stamp(label, started, {exit:error.code, expected:pattern.source, matched:true});
        return true;
      });
      assert.equal(digest(await get(prior.url, prior.url)), before);
    };
    await refused('launcher capacity', exec(launch, args, {env:{...env, ...excessive}, timeout:90_000}),
      /bytes available.*--site-root/);
    await refused('build capacity', build(excessive), /bytes available.*--site-root/);
    assert.deepEqual(await readdir(cache), []);
    const manifest = JSON.parse(await readFile(join(source, 'manifest.json')));
    const first = manifest.graphs['stem.onnx'].parts[0].url;
    await cp(join(source, 'manifest.json'), join(partial, 'manifest.json'));
    await writeFile(join(partial, first), new Uint8Array(12));
    await refused('short read', build({FROB_BROWSER_CHECKPOINT_DIR:partial}), /checksum mismatch: stem/);
    const retained = await stat(join(cache, 'manifest.json'));
    await writeFile(join(partial, first), new Uint8Array((await stat(join(source, first))).size));
    await refused('wrong digest', build({FROB_BROWSER_CHECKPOINT_DIR:partial}), /checksum mismatch: stem/);
    await writeFile(join(cache, first), new Uint8Array(16));
    // Missing LICENSE-WEIGHTS fails after all 204 physical pieces have been verified.
    const incomplete = join(scratch, 'missing-license');
    await mkdir(incomplete);
    for (const name of await readdir(source))
      if (name !== 'LICENSE-WEIGHTS') await symlink(join(source, name), join(incomplete, name));
    await refused('missing license', build({FROB_BROWSER_CHECKPOINT_DIR:incomplete}), /checksum mismatch: LICENSE-WEIGHTS/);
    assert.equal((await stat(join(cache, 'manifest.json'))).ino, retained.ino);
    assert.equal((await stat(join(cache, first))).size, (await stat(join(source, first))).size);
    const resumed = await exec('bun', [join(tools, 'package_browser_checkpoint.mjs'), '--site-root', join(scratch, 'resumed')],
      {env, timeout:140_000});
    const installed = JSON.parse(resumed.stdout.trim().split('\n').at(-1));
    assert.equal(installed.graphs, 42);
    assert.equal(installed.parts, 204);
    assert.equal(installed.published, packageBytes);
    assert.equal(installed.links + installed.copies, 210);
    assert.equal(installed.acquiredBytes, packageBytes - 4_114_094_731 - 14_129 - 11_358);
    const offline = {FROB_BROWSER_CHECKPOINT_DIR:join(scratch, 'no-model'), FROB_ORT_NOTICES_DIR:join(scratch, 'no-notices')};
    const [current, concurrent] = await Promise.all([serve([], offline), build(offline)]);
    for (const output of [current.log, concurrent.stdout]) {
      assert.match(output, /"cacheBytes":0/);
      assert.match(output, /"acquiredBytes":0/);
    }
    const index = await readFile(join(tools, 'badas_browser_parts.sha256'), 'utf8');
    let verified = 0, bytes = 0;
    for (const line of index.trim().split('\n')) {
      const [sha, name] = line.split('  ');
      const data = await get(current.url, '/kitchen/badas/' + manifestSha + '/' + name);
      assert.equal(digest(data), sha, 'first mismatched asset: ' + name);
      verified++;
      bytes += data.length;
    }
    assert.equal(verified, 208);
    assert.equal(bytes, 4_114_133_913);
    for (const name of await readdir(runtime)) {
      const data = await get(current.url, '/kitchen/badas-runtime/' + name);
      assert.equal(digest(data), digest(await readFile(join(runtime, name))), 'mismatched runtime: ' + name);
    }
    const after = digest(await get(current.url, current.url));
    assert.equal(after, digest(await readFile(join(old, 'kitchen/index.html'))));
    assert.equal(after, digest(await get(prior.url, prior.url)));
    stamp('served and verified', started, {verified, bytes, before, after, installed,
      budget:JSON.parse(current.log.split('\n').find(line => line.startsWith('{"step":"checkpoint-space"')))});
  });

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
