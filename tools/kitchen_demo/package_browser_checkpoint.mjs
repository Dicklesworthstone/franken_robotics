import {createHash, randomUUID} from 'node:crypto';
import {copyFile, link, mkdir, readFile, rename, stat, writeFile} from 'node:fs/promises';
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
const cacheRoot = () => process.env.FROB_BROWSER_CHECKPOINT_CACHE || join(process.env.BIG_SCRATCH || process.env.XDG_CACHE_HOME || join(homedir(), '.cache'), 'franken-robotics', 'browser-checkpoint', manifestSha256);

async function local(path, max) {
  try {
    if ((await stat(path)).size > max) throw new Error('Oversize asset: ' + path);
    return await readFile(path);
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
  }
}

async function verified(path, bytes, digest) {
  const entry = await stat(path).catch(e => { if (e.code !== 'ENOENT') throw e; });
  if (!entry || entry.size > bytes) return;
  const data = await readFile(path);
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
  await writeFile(temp, data, {flag:'wx'});
  await rename(temp, path);
}

async function publishFile(source, dest) {
  if (resolve(source) === resolve(dest)) return;
  const existing = await stat(dest).catch(e => { if (e.code !== 'ENOENT') throw e; });
  const original = await stat(source);
  if (existing && original.dev === existing.dev && original.ino === existing.ino) return;
  const temp = dest + '.' + randomUUID() + '.partial';
  try { await link(source, temp); } catch (e) {
    if (!['EXDEV', 'ENOTSUP', 'EPERM', 'EMLINK'].includes(e.code)) throw e;
    await copyFile(source, temp, constants.COPYFILE_FICLONE);
  }
  await rename(temp, dest);
}

export async function installBrowserCheckpoint({siteRoot, sourceDir = process.env.FROB_BROWSER_CHECKPOINT_DIR,
  runtimeDir = join(root, 'web/node_modules/onnxruntime-web'), nobleDir = join(root, 'web/node_modules/@noble/hashes'),
  noticesDir = process.env.FROB_ORT_NOTICES_DIR, cacheDir = cacheRoot()} = {}) {
  if (!siteRoot) throw new Error('A built website directory is required');
  const output = join(siteRoot, 'kitchen/badas', manifestSha256), runtime = join(siteRoot, 'kitchen/badas-runtime');
  await Promise.all([output, runtime, cacheDir].map(dir => mkdir(dir, {recursive:true})));
  const index = new Map((await readFile(new URL('./badas_browser_parts.sha256', import.meta.url), 'utf8')).trim().split('\n')
    .map(line => { const [hash, name] = line.split('  '); return [name, hash]; }));
  // Each physical piece has a checked-in digest in addition to the release
  // manifest's digest of the assembled graph. Retry only a missing/bad piece.
  async function acquire(name, size) {
    const digest = index.get(name);
    if (!digest || !/^[0-9a-f]{64}$/.test(digest)) throw new Error('Unregistered BADAS asset: ' + name);
    const path = join(cacheDir, name);
    let data = await verified(path, size, digest);
    if (!data) {
      data = sourceDir ? await local(join(sourceDir, name), size) : await download(site + prefix + '/' + name, size);
      if (!data || sha256(data) !== digest) throw new Error('BADAS part checksum mismatch: ' + name);
      await atomicBytes(path, data);
    }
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
      await publishFile(join(cacheDir, part.url), join(output, part.url));
    }
    if (bytes !== graph.bytes || hash.digest('hex') !== graph.sha256) throw new Error('Bad assembled graph: ' + name);
    totalBytes += bytes;
  }
  for (const name of ['LICENSE', 'LICENSE-WEIGHTS', 'NOTICE']) {
    await acquire(name, 128 * 1024);
    await publishFile(join(cacheDir, name), join(output, name));
  }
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
  for (const [name, digest] of Object.entries(ortNotices)) {
    const filename = 'ONNX-Runtime-' + name, cached = join(cacheDir, filename);
    const data = await verified(cached, 1024**2, digest) || (noticesDir ? await local(join(noticesDir, name), 1024**2)
      : await download('https://raw.githubusercontent.com/microsoft/onnxruntime/6af1a932e2286d5c58166085d24c68783033edee/' + name, 1024**2));
    if (!data || sha256(data) !== digest) throw new Error('Invalid ORT notice: ' + name);
    await atomicBytes(cached, data);
    await publishFile(cached, join(runtime, filename));
  }
  const noble = await Bun.build({entrypoints:[join(nobleDir, 'blake3.js')], format:'esm', target:'browser', minify:true, sourcemap:'none'});
  if (!noble.success || noble.outputs.length !== 1) throw new Error('Could not bundle the BLAKE3 browser module: ' + noble.logs.join('\n'));
  await atomicBytes(join(runtime, 'blake3.mjs'), new Uint8Array(await noble.outputs[0].arrayBuffer()));
  await atomicBytes(join(runtime, 'noble-hashes-LICENSE'), await readFile(join(nobleDir, 'LICENSE')));
  await atomicBytes(join(runtime, 'load-wasm.mjs'), await readFile(join(root, 'web/static/kitchen/badas-runtime/load-wasm.mjs')));
  await publishFile(join(cacheDir, 'manifest.json'), join(output, 'manifest.json'));
  return {manifestUrl:prefix + '/manifest.json', manifestSha256, graphs:graphNames.length, parts, totalBytes};
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const {values:v} = parseArgs({options:Object.fromEntries(['site-root','source-dir','runtime-dir','noble-dir','notices-dir','cache-dir'].map(n=>[n,{type:'string'}]))});
  console.log(JSON.stringify(await installBrowserCheckpoint({siteRoot:v['site-root'],sourceDir:v['source-dir'],runtimeDir:v['runtime-dir'],
    nobleDir:v['noble-dir'],noticesDir:v['notices-dir'],cacheDir:v['cache-dir']})));
}
