import {createHash, randomUUID} from 'node:crypto';
import {copyFile, link, mkdir, readFile, rename, stat, statfs, writeFile} from 'node:fs/promises';
import {constants} from 'node:fs';
import {homedir} from 'node:os';
import {join, resolve} from 'node:path';
import {fileURLToPath, pathToFileURL} from 'node:url';
import {parseArgs} from 'node:util';

export const manifestSha256 = '18889600c80a136f3fc54ce32e39c4151d37d20e89d4ffb3ae6c7dc9330320d6';
const prefix = '/kitchen/badas/' + manifestSha256;
const site = 'https://frankenrobotics.com';
const root = fileURLToPath(new URL('../../', import.meta.url));
const chunkBytes = 24 * 1024 * 1024;
const graphNames = ['stem.onnx', ...Array.from({length:40}, (_, i) => `layer-${i}.onnx`), 'heads.onnx'];
const runtimeScripts = {
  'ort.webgpu.min.mjs':'329cd956772397a1aedd668e911195d39afefb182f6fc14aafa4f08ac8d8f379',
  'ort-wasm-simd-threaded.asyncify.mjs':'59cf781530e1a16df2a291d78798e3ec1152467edaec402d6f9599d85047c302',
};
const ortNotices = {
  LICENSE:'2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c',
  'ThirdPartyNotices.txt':'143764b952fdb1a7c69ce653bfba74a7744d6a8a573bfb73e235fba356c83de3',
};
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

/** Retry a filesystem call that macOS external volumes may interrupt with EINTR. */
export async function retryEintr(op, attempts = 8) {
  for (let i = 0; ; i++) {
    try {
      return await op();
    } catch (error) {
      if (error?.code !== 'EINTR' || i >= attempts - 1) throw error;
    }
  }
}

const cacheRoot = () => process.env.FROB_BROWSER_CHECKPOINT_CACHE || join(process.env.BIG_SCRATCH || process.env.XDG_CACHE_HOME || join(homedir(), '.cache'), 'franken-robotics', 'browser-checkpoint', manifestSha256);

// The 208 pinned model files (including the manifest and licenses), plus the two
// ORT notices. This is known before the first network request, even on a cold cache.
export const packageBytes = 4_114_133_913 + 1_073 + 338_088;
const runtimeBudget = 30 * 1024 ** 2; // 28,747,738 bytes of WASM, JS, bundler output and licenses

function checkedBytes(value) {
  if (!Number.isSafeInteger(value) || value < 0) throw new RangeError('Invalid or overflowing checkpoint byte count');
  return value;
}

// Available space already excludes the old site, corrupt files and partial downloads.
// A replacement .partial becomes the final inode by rename, so charge its full size once.
export function checkpointBudget({cache, output, reusable, siteBytes = 0, runtimeBytes = runtimeBudget,
  reserveBytes = 0, published = 0, hardLinks = true, totalBytes = packageBytes}) {
  for (const n of [cache.available, output.available, reusable, published, siteBytes, runtimeBytes, reserveBytes])
    checkedBytes(n);
  const same = cache.device === output.device;
  const cacheBytes = checkedBytes(checkedBytes(totalBytes) - reusable);
  const remaining = checkedBytes(totalBytes - published);
  const copyBytes = same && hardLinks ? 0 : remaining;
  const site = checkedBytes(siteBytes + runtimeBytes + copyBytes);
  const volumes = same
    ? [{role: 'cache and site', required: checkedBytes(cacheBytes + site + reserveBytes),
        available: Math.min(cache.available, output.available)}]
    : [{role: 'cache', required: checkedBytes(cacheBytes + reserveBytes), available: cache.available},
       {role: 'site', required: checkedBytes(site + reserveBytes), available: output.available}];
  return {cacheBytes, reusable, copyBytes, runtimeBytes, siteBytes, reserveBytes, volumes};
}

export function requireCapacity(plan) {
  for (const v of plan.volumes) {
    if (v.available < v.required) {
      throw new Error(`BADAS ${v.role} needs ${v.required} bytes, ${v.available} bytes available. ` +
        'Use --site-root with an existing build, or select volumes with enough free space using FROB_BROWSER_CHECKPOINT_CACHE and BIG_SCRATCH.');
    }
  }
  return plan;
}

async function volume(dir) {
  const [info, fs] = await Promise.all([stat(dir), statfs(dir, {bigint:true})]);
  return {device:info.dev, available:checkedBytes(Number(fs.bavail * fs.bsize))};
}

export async function packageIndex() {
  const text = await readFile(new URL('./badas_browser_parts.sha256', import.meta.url), 'utf8');
  const index = new Map(text.trim().split('\n').map(line => {
    const [hash, name] = line.split('  ');
    if (!/^[0-9a-f]{64}$/.test(hash) || !/^[\w.-]+$/.test(name) || name.startsWith('.'))
      throw new Error('Invalid BADAS release index');
    return [name, hash];
  }));
  if (index.size !== 208 || index.get('manifest.json') !== manifestSha256) throw new Error('Incomplete BADAS release index');
  for (const [name, hash] of Object.entries(ortNotices)) index.set('ONNX-Runtime-' + name, hash);
  return index;
}

export async function checkpointPreflight({cacheDir = cacheRoot(), siteRoot, siteBytes = 0}) {
  await Promise.all([cacheDir, siteRoot].map(dir => mkdir(dir, {recursive:true})));
  let reusable = 0;
  for (const [name, digest] of await packageIndex()) {
    const bytes = await verified(join(cacheDir, name), chunkBytes, digest);
    if (bytes) reusable += bytes.length;
  }
  const reserveBytes = checkedBytes(Number(process.env.FROB_CHECKPOINT_RESERVE_BYTES ?? 0));
  const [cache, output] = await Promise.all([volume(cacheDir), volume(siteRoot)]);
  const plan = checkpointBudget({cache, output, reusable, siteBytes, reserveBytes});
  console.log(JSON.stringify({step:'checkpoint-space', ...plan}));
  return requireCapacity(plan);
}

async function local(path, max) {
  try {
    if ((await retryEintr(() => stat(path))).size > max) throw new Error('Oversize asset: ' + path);
    return await retryEintr(() => readFile(path));
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
  }
}

async function verified(path, bytes, digest) {
  const entry = await retryEintr(() => stat(path)).catch(e => { if (e.code !== 'ENOENT') throw e; });
  if (!entry || !entry.isFile() || entry.size > bytes) return;
  const data = await retryEintr(() => readFile(path));
  return sha256(data) === digest ? data : undefined;
}

async function download(url, max) {
  const res = await fetch(url, {signal:AbortSignal.timeout(90_000), redirect:'error'});
  if (!res.ok || !res.body) throw new Error(`Could not fetch ${url} (HTTP ${res.status}). Set FROB_BROWSER_CHECKPOINT_DIR to a verified local export for offline builds.`);
  const parts = [];
  let size = 0;
  for await (const part of res.body) {
    size += part.byteLength;
    if (size > max) throw new Error('Oversize asset: ' + url);
    parts.push(part);
  }
  return Buffer.concat(parts, size);
}

async function atomicBytes(path, data) {
  const temp = path + '.' + randomUUID() + '.partial';
  await retryEintr(() => writeFile(temp, data, {flag:'wx'}));
  await retryEintr(() => rename(temp, path));
}

async function publishFile(source, dest, beforeCopy) {
  if (resolve(source) === resolve(dest)) return 'existing';
  const existing = await retryEintr(() => stat(dest)).catch(e => { if (e.code !== 'ENOENT') throw e; });
  const original = await retryEintr(() => stat(source));
  if (existing && original.dev === existing.dev && original.ino === existing.ino) return 'existing';
  const temp = dest + '.' + randomUUID() + '.partial';
  let method = 'links';
  try { await retryEintr(() => link(source, temp)); } catch (e) {
    if (!['EXDEV', 'ENOTSUP', 'EOPNOTSUPP', 'EPERM', 'EMLINK', 'ENOSYS'].includes(e.code)) throw e;
    await beforeCopy();
    await retryEintr(() => copyFile(source, temp, constants.COPYFILE_FICLONE));
    method = 'copies';
  }
  await retryEintr(() => rename(temp, dest));
  return method;
}

export async function installBrowserCheckpoint({siteRoot, sourceDir = process.env.FROB_BROWSER_CHECKPOINT_DIR,
  runtimeDir = join(root, 'web/node_modules/onnxruntime-web'), nobleDir = join(root, 'web/node_modules/@noble/hashes'),
  noticesDir = process.env.FROB_ORT_NOTICES_DIR, cacheDir = cacheRoot(), siteBytes = 0} = {}) {
  if (!siteRoot) throw new Error('A built website directory is required');
  const output = join(siteRoot, 'kitchen/badas', manifestSha256), runtime = join(siteRoot, 'kitchen/badas-runtime');
  const plan = await checkpointPreflight({cacheDir, siteRoot, siteBytes});
  const index = await packageIndex();
  const files = new Map();
  let acquiredBytes = 0;
  // Each physical piece has a checked-in digest in addition to the release
  // manifest's digest of the assembled graph. Retry only a missing/bad piece.
  async function acquire(name, size, notice = false) {
    const digest = index.get(name);
    if (!digest || !/^[0-9a-f]{64}$/.test(digest)) throw new Error('Unregistered BADAS asset: ' + name);
    const path = join(cacheDir, name);
    let data = await verified(path, size, digest);
    if (!data) {
      if (notice) {
        const file = name.slice('ONNX-Runtime-'.length);
        data = noticesDir ? await local(join(noticesDir, file), size)
          : await download('https://raw.githubusercontent.com/microsoft/onnxruntime/6af1a932e2286d5c58166085d24c68783033edee/' + file, size);
      } else {
        data = sourceDir ? await local(join(sourceDir, name), size) : await download(site + prefix + '/' + name, size);
      }
      if (!data || sha256(data) !== digest) throw new Error('BADAS part checksum mismatch: ' + name);
      await atomicBytes(path, data);
      acquiredBytes += data.length;
    }
    files.set(name, {length:data.length, dest:join(notice ? runtime : output, name)});
    return data;
  }
  const manifest = await acquire('manifest.json', 64 * 1024);
  if (sha256(manifest) !== manifestSha256) throw new Error('BADAS graph manifest checksum mismatch');
  const {graphs} = JSON.parse(manifest);
  let totalBytes = 0, parts = 0;
  for (const name of graphNames) {
    const graph = graphs[name], hash = createHash('sha256');
    let bytes = 0;
    for (const part of graph.parts) {
      if (part.bytes < 1 || part.bytes > chunkBytes) throw new Error('Invalid model piece size');
      const data = await acquire(part.url, part.bytes);
      if (data.length !== part.bytes) throw new Error('Incomplete model piece: ' + part.url);
      hash.update(data); bytes += data.length; parts++;
    }
    if (bytes !== graph.bytes || hash.digest('hex') !== graph.sha256) throw new Error('Bad assembled graph: ' + name);
    totalBytes += bytes;
  }
  for (const name of ['LICENSE', 'LICENSE-WEIGHTS', 'NOTICE']) await acquire(name, 128 * 1024);
  for (const name of Object.keys(ortNotices)) await acquire('ONNX-Runtime-' + name, 1024 ** 2, true);
  if (files.size !== index.size || [...files.values()].reduce((n, f) => n + f.length, 0) !== packageBytes)
    throw new Error('BADAS release byte count mismatch');
  await Promise.all([output, runtime].map(dir => mkdir(dir, {recursive:true})));
  const pkg = async dir => JSON.parse(await readFile(join(dir, 'package.json'), 'utf8'));
  const ortPkg = await pkg(runtimeDir), noblePkg = await pkg(nobleDir);
  if (ortPkg.name !== 'onnxruntime-web' || ortPkg.version !== '1.31.1' || noblePkg.name !== '@noble/hashes' || noblePkg.version !== '2.0.1') {
    throw new Error('Install onnxruntime-web@1.31.1 and @noble/hashes@2.0.1');
  }
  for (const [name, digest] of Object.entries(runtimeScripts)) {
    const data = await verified(join(runtimeDir, 'dist', name), chunkBytes, digest);
    if (!data) throw new Error('Wrong ORT runtime: ' + name);
    await atomicBytes(join(runtime, name), data);
  }
  const wasm = await verified(join(runtimeDir, 'dist/ort-wasm-simd-threaded.asyncify.wasm'), 28_747_738,
    'ca319e9539cd0f1e291cf56074760121eaf39650f5dbf84b6e52c07f4b2944ec');
  if (!wasm) throw new Error('ORT WebGPU binary checksum mismatch');
  for (let i = 0; i < wasm.length; i += chunkBytes) {
    const slice = wasm.subarray(i, i + chunkBytes);
    await atomicBytes(join(runtime, sha256(slice) + '.bin'), slice);
  }
  const noble = await Bun.build({entrypoints:[join(nobleDir, 'blake3.js')], format:'esm', target:'browser', minify:true, sourcemap:'none'});
  if (!noble.success || noble.outputs.length !== 1) throw new Error('Could not bundle the BLAKE3 browser module: ' + noble.logs.join('\n'));
  await atomicBytes(join(runtime, 'blake3.mjs'), new Uint8Array(await noble.outputs[0].arrayBuffer()));
  await atomicBytes(join(runtime, 'noble-hashes-LICENSE'), await readFile(join(nobleDir, 'LICENSE')));
  await atomicBytes(join(runtime, 'load-wasm.mjs'), await readFile(join(root, 'web/static/kitchen/badas-runtime/load-wasm.mjs')));
  const counts = {links:0, copies:0, existing:0};
  let published = 0;
  // On a filesystem without hard links, charge all remaining copies against
  // current free space. Both the verified cache and runtime are now allocated.
  const beforeCopy = async () => {
    const [cache, dest] = await Promise.all([volume(cacheDir), volume(output)]);
    requireCapacity(checkpointBudget({cache, output:dest, reusable:packageBytes, siteBytes,
      runtimeBytes:0, published, hardLinks:false, reserveBytes:plan.reserveBytes}));
  };
  // Make the manifest visible only after all its pieces and notices are in place.
  for (const name of [...files.keys()].filter(n => n !== 'manifest.json').concat('manifest.json')) {
    const file = files.get(name);
    counts[await publishFile(join(cacheDir, name), file.dest, beforeCopy)]++;
    published += file.length;
  }
  return {manifestUrl:prefix + '/manifest.json', manifestSha256, graphs:graphNames.length, parts, totalBytes,
    acquiredBytes, published, ...counts};
}

/** Derive the compact model from the site's verified reference installation.
 * Keep it under a different digest, so rebuilding can never alter the reference
 * or replace files a running preview has already opened. */
export async function installQuantizedCheckpoint({siteRoot, cacheDir = cacheRoot(), siteBytes = 0, model}) {
  const schema = model.schema ?? 'frob.badas.webgpu/2';
  const {bits, block, digest, bytes} = model;
  const validSpec = schema === 'frob.badas.webgpu/3'
    ? (((bits === 6 || bits === 7) && block === 128) || ((bits === 4 || bits === 5) && block === 64))
    : (schema === 'frob.badas.webgpu/2' && [4, 6, 7, 8].includes(bits) && [64, 128].includes(block));
  if (!/^[0-9a-f]{64}$/.test(digest) || digest === manifestSha256 || !validSpec ||
      !Number.isSafeInteger(bytes) || bytes < 1)
    throw Error('Invalid compact BADAS pin');
  const expectedPrecision = schema === 'frob.badas.webgpu/3' ? `wgsl-q${bits}a${block}-f32` : 'q' + bits;
  const source = join(siteRoot, 'kitchen/badas', manifestSha256);
  const output = join(siteRoot, 'kitchen/badas', digest);
  const cache = join(cacheDir, digest);
  await mkdir(cache, {recursive:true});
  const index = await packageIndex();
  const notices = ['LICENSE', 'LICENSE-WEIGHTS', 'NOTICE'];
  async function inspect() {
    const manifest = await verified(join(cache, 'manifest.json'), 64 * 1024, digest);
    if (!manifest) return;
    const {schema: foundSchema, graphs, precision, block: group, source_sha256} = JSON.parse(manifest);
    if (foundSchema !== schema || precision !== expectedPrecision || group !== block || source_sha256 !== manifestSha256)
      throw Error('Wrong compact BADAS source');
    const files = new Map();
    for (const graph of Object.values(graphs)) {
      const hash = createHash('sha256');
      for (const part of graph.parts) {
        const data = await verifiedPart(part);
        if (!data) return;
        hash.update(data);
        files.set(part.url, data.length);
      }
      if (hash.digest('hex') !== graph.sha256) return;
    }
    for (const name of notices) {
      const data = await verified(join(cache, name), 128 * 1024, index.get(name));
      if (!data) return;
      files.set(name, data.length);
    }
    files.set('manifest.json', manifest.length);
    if ([...files.values()].reduce((n, size) => n + size, 0) !== bytes) throw Error('Wrong compact BADAS size');
    return files;
  }
  async function verifiedPart(part) {
    if (!/^[\w-][\w.-]*$/.test(part.url) || part.bytes > chunkBytes) throw Error('Invalid compact BADAS part');
    const path = join(cache, part.url);
    const info = await retryEintr(() => stat(path)).catch(e => { if (e.code !== 'ENOENT') throw e; });
    if (info?.isFile() && info.size === part.bytes) return local(path, part.bytes);
  }
  async function preflight(reusable, published = 0, hardLinks = true) {
    const [cached, dest] = await Promise.all([volume(cache), volume(siteRoot)]);
    requireCapacity(checkpointBudget({cache:cached, output:dest, siteBytes, runtimeBytes:0,
      reserveBytes:Number(process.env.FROB_CHECKPOINT_RESERVE_BYTES ?? 0), totalBytes:bytes,
      reusable, published, hardLinks}));
  }
  let files = await inspect();
  const reused = Boolean(files);
  await preflight(reused ? bytes : 0);
  if (!files) {
    const {quantizeCheckpoint} = await import('./quantize_browser_badas.mjs');
    const packed = await quantizeCheckpoint(source, cache, {
      schema, bits, block, async write(path, data) {
        if (!await verified(path, data.length, sha256(data))) await atomicBytes(path, data);
      },
    });
    if (packed.manifestSha256 !== digest || !(files = await inspect()))
      throw Error('Compact BADAS failed verification');
  }
  await mkdir(output, {recursive:true});
  let published = 0;
  // inspect() inserts the manifest last.
  for (const [name, length] of files) {
    await publishFile(join(cache, name), join(output, name), () => preflight(bytes, published, false));
    published += length;
  }
  return {manifestSha256:digest, bits, published, reused, parts:files.size - notices.length - 1};
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const {values:v} = parseArgs({options:Object.fromEntries(['site-root','source-dir','runtime-dir','noble-dir','notices-dir','cache-dir'].map(n=>[n,{type:'string'}]))});
  console.log(JSON.stringify(await installBrowserCheckpoint({siteRoot:v['site-root'],sourceDir:v['source-dir'],runtimeDir:v['runtime-dir'],
    nobleDir:v['noble-dir'],noticesDir:v['notices-dir'],cacheDir:v['cache-dir']})));
}
