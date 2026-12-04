/**
 * Headless pinned browser launcher for FrankenRobotics offline viewer tests (N32b-44).
 * Zero external npm dependencies: uses Node >=20 built-in fs/crypto/child_process and WebSocket.
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { spawn, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
export const DEFAULT_REPO_ROOT = path.resolve(HERE, '..', '..');
export const DEFAULT_LOCK_PATH = path.join(DEFAULT_REPO_ROOT, 'tools', 'browsers.lock');

export function detectPlatform() {
  if (process.platform === 'darwin' && process.arch === 'arm64') return 'macos-arm64';
  if (process.platform === 'linux' && process.arch === 'x86_64') return 'linux-x86_64';
  return `${process.platform}-${process.arch}`;
}

export function sha256File(filePath) {
  const h = crypto.createHash('sha256');
  const fd = fs.openSync(filePath, 'r');
  try {
    const buf = Buffer.allocUnsafe(1024 * 1024);
    while (true) {
      const n = fs.readSync(fd, buf, 0, buf.length, null);
      if (n === 0) break;
      h.update(buf.subarray(0, n));
    }
  } finally {
    fs.closeSync(fd);
  }
  return h.digest('hex');
}

export function computeLockDigest(lockPath = DEFAULT_LOCK_PATH) {
  const b3 = spawnSync('b3sum', ['--no-names', lockPath], { encoding: 'utf8' });
  if (b3.status === 0 && b3.stdout && /^[0-9a-f]{64}$/i.test(b3.stdout.trim())) {
    return `blake3:${b3.stdout.trim().toLowerCase()}`;
  }
  return `sha256:${sha256File(lockPath)}`;
}

export function parseBrowsersLock(lockText) {
  const meta = {};
  const admission = {};
  const browsers = [];
  const node = {};
  let section = 'root';
  let curBrowser = null;
  let inArray = null;
  let arrayTarget = null;

  for (const rawLine of lockText.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    if (inArray) {
      if (line === ']') {
        arrayTarget[inArray.key] = inArray.items;
        inArray = null;
        arrayTarget = null;
      } else {
        const cleaned = line.replace(/,$/, '').trim();
        if (cleaned.startsWith('"') && cleaned.endsWith('"')) {
          inArray.items.push(cleaned.slice(1, -1));
        }
      }
      continue;
    }
    if (line === '[[browser]]') {
      if (curBrowser) browsers.push(curBrowser);
      curBrowser = {};
      section = 'browser';
      continue;
    }
    const hdr = line.match(/^\[([a-zA-Z0-9_.-]+)\]$/);
    if (hdr) {
      if (curBrowser) {
        browsers.push(curBrowser);
        curBrowser = null;
      }
      section = hdr[1];
      continue;
    }
    const kv = line.match(/^([a-zA-Z0-9_]+)\s*=\s*(.+)$/);
    if (!kv) continue;
    const [, key, rawVal] = kv;
    let val = rawVal.trim();
    const target =
      section === 'browser' ? curBrowser
        : section === 'node' ? node
          : section === 'admission' ? admission
            : meta;

    if (val === '[') {
      inArray = { key, items: [] };
      arrayTarget = target;
      continue;
    }
    if (val === 'true') val = true;
    else if (val === 'false') val = false;
    else if (val.startsWith('"') && val.endsWith('"')) val = val.slice(1, -1);
    else if (val.startsWith('{') && val.endsWith('}')) {
      const obj = {};
      for (const part of val.slice(1, -1).split(',')) {
        const m = part.trim().match(/^"?([a-zA-Z0-9_-]+)"?\s*=\s*"([^"]*)"$/);
        if (m) obj[m[1]] = m[2];
      }
      val = obj;
    }
    target[key] = val;
  }
  if (curBrowser) browsers.push(curBrowser);
  return { meta, admission, browsers, node };
}

function buildSeatbeltProfile(networkMode) {
  if (networkMode === 'off') {
    return '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))';
  }
  if (networkMode === 'loopback') {
    return '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))(allow network-outbound (remote ip "localhost:*"))';
  }
  throw new Error(`unsupported network mode: ${networkMode}`);
}

function resolveHostWrapper(networkMode, skipHostIsolation) {
  if (skipHostIsolation) {
    return { wrap: (bin, args) => ({ bin, args }), hostIsolation: 'unavailable' };
  }
  if (process.platform === 'darwin') {
    const probe = spawnSync('sandbox-exec', ['-p', buildSeatbeltProfile(networkMode), '/usr/bin/true'], {
      stdio: 'ignore',
    });
    if (probe.status === 0) {
      const profile = buildSeatbeltProfile(networkMode);
      return {
        wrap: (bin, args) => ({ bin: 'sandbox-exec', args: ['-p', profile, bin, ...args] }),
        hostIsolation: networkMode === 'off' ? 'macos-seatbelt-deny-outbound' : 'macos-seatbelt-loopback-only',
      };
    }
    return { wrap: (bin, args) => ({ bin, args }), hostIsolation: 'unavailable' };
  }
  if (process.platform === 'linux') {
    const unshare = spawnSync('unshare', ['--help'], { stdio: 'ignore' });
    if (unshare.status === 0) {
      const probe = networkMode === 'off'
        ? spawnSync('unshare', ['-r', '-n', '/bin/true'], { stdio: 'ignore' })
        : spawnSync('unshare', ['-r', '-n', 'sh', '-c', 'ip link set lo up 2>/dev/null || true'], { stdio: 'ignore' });
      if (probe.status === 0) {
        return {
          wrap: (bin, args) => networkMode === 'off'
            ? ({ bin: 'unshare', args: ['-r', '-n', bin, ...args] })
            : ({ bin: 'unshare', args: ['-r', '-n', 'sh', '-c', 'ip link set lo up 2>/dev/null || true; exec "$@"', 'frob', bin, ...args] }),
          hostIsolation: networkMode === 'off' ? 'linux-user-netns-off' : 'linux-user-netns-loopback',
        };
      }
    }
  }
  return { wrap: (bin, args) => ({ bin, args }), hostIsolation: 'unavailable' };
}

export function isolatedLoopback(command, args = [], opts = {}) {
  const { wrap, hostIsolation } = resolveHostWrapper('loopback', Boolean(opts.skipHostIsolation));
  const wrapped = wrap(command, args);
  const child = spawn(wrapped.bin, wrapped.args, {
    stdio: opts.stdio || ['ignore', 'pipe', 'pipe'],
    env: opts.env || process.env,
    cwd: opts.cwd || DEFAULT_REPO_ROOT,
  });
  child.hostIsolation = hostIsolation;
  return child;
}

function makeUniqueProfileDir(repoRoot, name) {
  const root = path.join(repoRoot, 'target', 'browsers', 'profiles');
  fs.mkdirSync(root, { recursive: true });
  return fs.mkdtempSync(path.join(root, `${name}-${Date.now()}-`));
}

function emitNdjson(options, record) {
  const line = JSON.stringify(record);
  if (typeof options.onLog === 'function') options.onLog(record);
  if (options.ndjsonPath) {
    fs.mkdirSync(path.dirname(options.ndjsonPath), { recursive: true });
    fs.appendFileSync(options.ndjsonPath, `${line}\n`);
  }
}

export async function launch(name, options = {}) {
  const lockPath = options.lockPath || DEFAULT_LOCK_PATH;
  const repoRoot = options.repoRoot || DEFAULT_REPO_ROOT;
  const platform = options.platform || detectPlatform();
  const network = options.network || 'off';
  const runnerMode = options.runnerMode || network;

  if (runnerMode === 'off' && network !== 'off') {
    throw new Error(`off-mode runner cannot launch browser with network=${network}`);
  }
  if (network !== 'off' && network !== 'loopback') {
    throw new Error(`unsupported network mode ${network}; expected off|loopback`);
  }

  const lockText = fs.readFileSync(lockPath, 'utf8');
  const lock = parseBrowsersLock(lockText);
  const lockDigest = computeLockDigest(lockPath);

  const row = lock.browsers.find((b) => b.name === name && b.platform === platform);
  if (!row) {
    throw new Error(`browser \`${name}\` on platform \`${platform}\` missing from ${lockPath}`);
  }
  if (row.status === 'unavailable') {
    throw new Error(`browser \`${name}\` unavailable on \`${platform}\`: ${row.unavailable_reason || 'unavailable'}`);
  }

  const binPath = options.executablePathOverride || row.binary_path;
  if (!binPath || !fs.existsSync(binPath)) {
    throw new Error(`browser binary missing on disk: ${binPath}`);
  }

  const actualSha = sha256File(binPath);
  if (actualSha !== row.binary_sha256) {
    throw new Error(
      `browser binary hash mismatch for ${name} (${platform}): expected ${row.binary_sha256}, observed ${actualSha}`
    );
  }

  const verProbe = spawnSync(binPath, ['--version'], { encoding: 'utf8', timeout: 8000 });
  const verActual = (verProbe.stdout || '').trim();
  if (!verActual.includes(row.version)) {
    throw new Error(
      `browser version drift for ${name} (${platform}): expected to include \`${row.version}\`, observed \`${verActual}\``
    );
  }

  const profileDir = options.profileDir || makeUniqueProfileDir(repoRoot, name);
  const { wrap, hostIsolation } = resolveHostWrapper(network, Boolean(options.skipHostIsolation));

  let session;
  if (row.family === 'chromium') {
    session = await startChromium({
      binPath,
      wrap,
      sandboxWrapped: hostIsolation !== 'unavailable',
      profileDir,
      network,
      timeoutMs: options.timeoutMs || 15000,
    });
  } else if (row.family === 'gecko') {
    session = await startFirefox({
      binPath,
      wrap,
      sandboxWrapped: hostIsolation !== 'unavailable',
      profileDir,
      network,
      timeoutMs: options.timeoutMs || 15000,
    });
  } else {
    throw new Error(`unsupported browser family: ${row.family}`);
  }

  const meta = {
    browser: row.name,
    family: row.family,
    version: row.version,
    binary_sha256: actualSha,
    driver_version: row.driver?.version || 'unknown',
    platform,
    lock_digest: lockDigest,
    network,
    host_isolation: hostIsolation,
    rasterizer: session.rasterizer,
    webgl2: session.webgl2,
    profile_dir: profileDir,
  };

  emitNdjson(options, {
    ts: new Date().toISOString(),
    event: 'browser_launch',
    ...meta,
  });

  let closed = false;
  return {
    meta,
    async open(fileUrl) {
      if (typeof fileUrl !== 'string' || !fileUrl.startsWith('file://')) {
        throw new Error(`open(fileUrl) accepts file:// URLs only; refused: ${fileUrl}`);
      }
      await session.open(fileUrl);
    },
    async evaluate(expression) {
      return await session.evaluate(expression);
    },
    requestLog() {
      return session.requestLog();
    },
    consoleErrors() {
      return session.consoleErrors();
    },
    async pixels(rect) {
      return await session.pixels(rect);
    },
    async close() {
      if (closed) return;
      closed = true;
      const reqs = session.requestLog().length;
      const errs = session.consoleErrors().length;
      await session.close();
      emitNdjson(options, {
        ts: new Date().toISOString(),
        event: 'browser_close',
        ...meta,
        requests_attempted: reqs,
        console_errors: errs,
      });
    },
  };
}

function makeRpcSocket(ws) {
  let nextId = 1;
  const pending = new Map();
  const listeners = [];

  ws.addEventListener('message', (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.id && pending.has(msg.id)) {
      const { res, rej } = pending.get(msg.id);
      pending.delete(msg.id);
      if (msg.error) {
        rej(new Error(`${msg.error.message || msg.error}: ${msg.message || ''}`.trim()));
      } else {
        res(msg.result);
      }
    } else if (msg.method) {
      for (const fn of listeners) fn(msg);
    }
  });

  return {
    call(method, params = {}) {
      return new Promise((res, rej) => {
        const id = nextId++;
        pending.set(id, { res, rej });
        ws.send(JSON.stringify({ id, method, params }));
      });
    },
    onEvent(fn) {
      listeners.push(fn);
    },
    close() {
      try { ws.close(); } catch {}
    },
  };
}

async function startChromium({ binPath, wrap, sandboxWrapped, profileDir, network, timeoutMs }) {
  const args = [
    '--headless=new',
    '--remote-debugging-port=0',
    '--remote-allow-origins=*',
    `--user-data-dir=${profileDir}`,
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-background-networking',
    '--disable-component-update',
    '--use-gl=angle',
    '--use-angle=swiftshader',
    '--enable-unsafe-swiftshader',
    '--enable-webgl',
    '--ignore-gpu-blocklist',
    '--proxy-server=http://127.0.0.1:9',
  ];
  if (sandboxWrapped) {
    // Nested macOS Seatbelt / Linux userns prevents Chrome's inner helper sandbox_init() from double-nesting.
    args.push('--no-sandbox');
  }
  if (network === 'loopback') {
    args.push('--proxy-bypass-list=127.0.0.1;[::1];localhost');
  }
  args.push('about:blank');

  const cmd = wrap(binPath, args);
  const ffEnv = sandboxWrapped
    ? {
        ...process.env,
        MOZ_DISABLE_CONTENT_SANDBOX: '1',
        MOZ_DISABLE_GMP_SANDBOX: '1',
        MOZ_DISABLE_RDD_SANDBOX: '1',
        MOZ_DISABLE_SOCKET_PROCESS_SANDBOX: '1',
      }
    : process.env;
  const child = spawn(cmd.bin, cmd.args, { stdio: ['ignore', 'pipe', 'pipe'], env: ffEnv });

  let errBuf = '';
  let started = false;
  let ws;
  let rpc;

  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      try { child.kill('SIGKILL'); } catch {}
      reject(new Error(`chromium launch timeout: ${errBuf.slice(0, 300)}`));
    }, timeoutMs);

    child.on('error', (err) => { clearTimeout(timer); reject(err); });
    child.stderr.on('data', async (chunk) => {
      errBuf += chunk.toString();
      const m = errBuf.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (!m || started) return;
      started = true;
      try {
        const base = m[1].replace('ws://', 'http://').replace(/\/devtools\/browser\/.*$/, '');
        const targets = await (await fetch(`${base}/json/list`)).json();
        const page = targets.find((t) => t.type === 'page');
        if (!page) throw new Error('chromium DevTools has no page target');
        ws = new WebSocket(page.webSocketDebuggerUrl);
        rpc = makeRpcSocket(ws);
        ws.addEventListener('open', () => {
          setTimeout(async () => {
            try {
              await rpc.call('Page.enable');
              await rpc.call('Network.enable');
              await rpc.call('Network.emulateNetworkConditions', {
                offline: network === 'off',
                latency: 0,
                downloadThroughput: network === 'off' ? 0 : -1,
                uploadThroughput: network === 'off' ? 0 : -1,
              });
              await rpc.call('Runtime.enable');
              clearTimeout(timer);
              resolve();
            } catch (e) {
              clearTimeout(timer);
              reject(e);
            }
          }, 0);
        });
        ws.addEventListener('error', (e) => { clearTimeout(timer); reject(new Error(`chromium ws error: ${e.message || 'unknown'}`)); });
      } catch (e) {
        clearTimeout(timer);
        reject(e);
      }
    });
  });

  const requests = [];
  const errors = [];
  let loadedDocUrl = '';
  const failedMap = new Map();

  rpc.onEvent((msg) => {
    if (msg.method === 'Network.requestWillBeSent') {
      const url = msg.params?.request?.url || '';
      if (url && url !== loadedDocUrl && !url.startsWith('data:')) {
        requests.push({ requestId: msg.params.requestId, url, failed: false });
      }
    } else if (msg.method === 'Network.loadingFailed') {
      const req = requests.find((r) => r.requestId === msg.params?.requestId);
      if (req) req.failed = true;
      failedMap.set(msg.params?.requestId, msg.params?.errorText || 'failed');
    } else if (msg.method === 'Runtime.exceptionThrown') {
      const ex = msg.params?.exceptionDetails;
      errors.push(ex?.exception?.description || ex?.text || 'uncaught exception');
    } else if (msg.method === 'Runtime.consoleAPICalled' && msg.params?.type === 'error') {
      const text = (msg.params.args || []).map((a) => a.value ?? a.description ?? '').join(' ');
      errors.push(text || 'console.error');
    }
  });

  const probeJson = await rpc.call('Runtime.evaluate', {
    expression: `(() => {
      const c = document.createElement('canvas');
      const gl = c.getContext('webgl2');
      if (!gl) return JSON.stringify({ webgl2: false, renderer: 'none' });
      const dbg = gl.getExtension('WEBGL_debug_renderer_info');
      const renderer = dbg ? gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER);
      return JSON.stringify({ webgl2: true, renderer: String(renderer || 'webgl2') });
    })()`,
    returnByValue: true,
  });
  const probe = JSON.parse(probeJson.result.value);
  if (!probe.webgl2) {
    try { child.kill('SIGTERM'); } catch {}
    throw new Error('WebGL 2 is unavailable under Chromium software rasterizer');
  }

  return {
    webgl2: true,
    rasterizer: probe.renderer,
    async open(fileUrl) {
      requests.length = 0;
      errors.length = 0;
      loadedDocUrl = fileUrl;
      let loadDone;
      const waitLoad = new Promise((res) => { loadDone = res; });
      rpc.onEvent((msg) => {
        if (msg.method === 'Page.loadEventFired' && loadDone) {
          const fn = loadDone;
          loadDone = null;
          fn();
        }
      });
      await rpc.call('Page.navigate', { url: fileUrl });
      await Promise.race([waitLoad, new Promise((r) => setTimeout(r, 3000))]);
      await new Promise((r) => setTimeout(r, 250));
    },
    async evaluate(expression) {
      const res = await rpc.call('Runtime.evaluate', {
        expression,
        awaitPromise: true,
        returnByValue: true,
      });
      if (res.exceptionDetails) {
        throw new Error(res.exceptionDetails.exception?.description || res.exceptionDetails.text);
      }
      return res.result?.value;
    },
    requestLog() {
      return requests.map(({ url, failed }) => ({ url, failed }));
    },
    consoleErrors() {
      return [...errors];
    },
    async pixels(rect) {
      const { x, y, width, height } = rect;
      const expr = `(() => {
        const c = document.querySelector('canvas');
        if (!c) throw new Error('no canvas element');
        const gl = c.getContext('webgl2') || c.getContext('webgl');
        if (gl) {
          const out = new Uint8Array(${width} * ${height} * 4);
          gl.readPixels(${x}, c.height - ${y} - ${height}, ${width}, ${height}, gl.RGBA, gl.UNSIGNED_BYTE, out);
          // Flip rows vertically so row 0 is top edge (y).
          const flipped = new Uint8Array(out.length);
          const rowBytes = ${width} * 4;
          for (let r = 0; r < ${height}; r++) {
            flipped.set(out.subarray((${height} - 1 - r) * rowBytes, (${height} - r) * rowBytes), r * rowBytes);
          }
          return Array.from(flipped);
        }
        const ctx = c.getContext('2d');
        if (!ctx) throw new Error('no 2d or webgl context on canvas');
        return Array.from(ctx.getImageData(${x}, ${y}, ${width}, ${height}).data);
      })()`;
      const arr = await this.evaluate(expr);
      return new Uint8Array(arr);
    },
    async close() {
      rpc.close();
      if (child.exitCode === null) {
        child.kill('SIGTERM');
        await new Promise((res) => {
          const t = setTimeout(() => { try { child.kill('SIGKILL'); } catch {} res(); }, 3000);
          child.once('exit', () => { clearTimeout(t); res(); });
        });
      }
    },
  };
}

async function startFirefox({ binPath, wrap, sandboxWrapped, profileDir, network, timeoutMs }) {
  const prefs = [
    'user_pref("app.update.enabled", false);',
    'user_pref("app.update.auto", false);',
    'user_pref("webgl.force-enabled", true);',
    'user_pref("webgl.disable-angle", true);',
    'user_pref("gfx.webrender.software", true);',
    'user_pref("network.proxy.type", 1);',
    'user_pref("network.proxy.http", "127.0.0.1");',
    'user_pref("network.proxy.http_port", 9);',
    'user_pref("network.proxy.ssl", "127.0.0.1");',
    'user_pref("network.proxy.ssl_port", 9);',
    'user_pref("network.proxy.allow_hijacking_localhost", true);',
  ];
  if (network === 'off') {
    prefs.push('user_pref("browser.offline", true);');
    prefs.push('user_pref("network.proxy.no_proxies_on", "");');
  } else {
    prefs.push('user_pref("browser.offline", false);');
    prefs.push('user_pref("network.proxy.no_proxies_on", "127.0.0.1, [::1], localhost");');
  }
  fs.writeFileSync(path.join(profileDir, 'prefs.js'), `${prefs.join('\n')}\n`);

  const args = [
    '--headless',
    '--remote-debugging-port=0',
    '--no-remote',
    '--profile',
    profileDir,
    'about:blank',
  ];
  const cmd = wrap(binPath, args);
  const ffEnv = sandboxWrapped
    ? {
        ...process.env,
        MOZ_DISABLE_CONTENT_SANDBOX: '1',
        MOZ_DISABLE_GMP_SANDBOX: '1',
        MOZ_DISABLE_RDD_SANDBOX: '1',
        MOZ_DISABLE_SOCKET_PROCESS_SANDBOX: '1',
      }
    : process.env;
  const child = spawn(cmd.bin, cmd.args, { stdio: ['ignore', 'pipe', 'pipe'], env: ffEnv });

  let outBuf = '';
  let started = false;
  let ws;
  let rpc;
  let ctxId = '';

  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      try { child.kill('SIGKILL'); } catch {}
      reject(new Error(`firefox launch timeout: ${outBuf.slice(0, 300)}`));
    }, timeoutMs);

    child.on('error', (err) => { clearTimeout(timer); reject(err); });
    const onData = (chunk) => {
      outBuf += chunk.toString();
      const m = outBuf.match(/WebDriver BiDi listening on (ws:\/\/[^\s]+)/);
      if (!m || started) return;
      started = true;
      ws = new WebSocket(`${m[1]}/session`);
      rpc = makeRpcSocket(ws);
      ws.addEventListener('open', () => {
        setTimeout(async () => {
          try {
            await rpc.call('session.new', { capabilities: { alwaysMatch: {} } });
            const tree = await rpc.call('browsingContext.getTree', {});
            ctxId = tree.contexts[0].context;
            await rpc.call('session.subscribe', {
              events: ['network.beforeRequestSent', 'network.fetchError', 'network.responseCompleted', 'log.entryAdded'],
            });
            clearTimeout(timer);
            resolve();
          } catch (e) {
            clearTimeout(timer);
            reject(e);
          }
        }, 0);
      });
      ws.addEventListener('error', (e) => { clearTimeout(timer); reject(new Error(`firefox ws error: ${e.message || 'unknown'}`)); });
    };
    child.stdout.on('data', onData);
    child.stderr.on('data', onData);
  });

  const requests = [];
  const errors = [];
  let loadedDocUrl = '';

  rpc.onEvent((msg) => {
    if (msg.method === 'network.beforeRequestSent') {
      const url = msg.params?.request?.url || '';
      if (url && url !== loadedDocUrl && !url.startsWith('data:')) {
        requests.push({ requestId: msg.params.request.request, url, failed: false });
      }
    } else if (msg.method === 'network.fetchError') {
      const req = requests.find((r) => r.requestId === msg.params?.request?.request);
      if (req) req.failed = true;
    } else if (msg.method === 'log.entryAdded') {
      const level = msg.params?.level;
      if (level === 'error') {
        errors.push(String(msg.params?.text || 'error'));
      }
    }
  });

  const probeRes = await rpc.call('script.evaluate', {
    expression: `(() => {
      const c = document.createElement('canvas');
      const gl = c.getContext('webgl2', { preserveDrawingBuffer: true });
      if (!gl) return JSON.stringify({ webgl2: false, renderer: 'none' });
      const dbg = gl.getExtension('WEBGL_debug_renderer_info');
      const renderer = dbg ? gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER);
      return JSON.stringify({ webgl2: true, renderer: String(renderer || 'webgl2') });
    })()`,
    target: { context: ctxId },
    awaitPromise: false,
  });
  const probe = JSON.parse(probeRes.result.value);
  if (!probe.webgl2) {
    try { child.kill('SIGTERM'); } catch {}
    throw new Error('WebGL 2 is unavailable under Firefox software rasterizer');
  }

  return {
    webgl2: true,
    rasterizer: probe.renderer,
    async open(fileUrl) {
      requests.length = 0;
      errors.length = 0;
      loadedDocUrl = fileUrl;
      await rpc.call('browsingContext.navigate', { context: ctxId, url: fileUrl, wait: 'complete' });
      await new Promise((r) => setTimeout(r, 300));
    },
    async evaluate(expression) {
      const res = await rpc.call('script.evaluate', {
        expression: `JSON.stringify((() => (${expression}))())`,
        target: { context: ctxId },
        awaitPromise: true,
      });
      if (res.exceptionDetails) {
        throw new Error(res.exceptionDetails.text || 'firefox script evaluation exception');
      }
      if (!res.result || res.result.value === undefined) return undefined;
      return JSON.parse(res.result.value);
    },
    requestLog() {
      return requests.map(({ url, failed }) => ({ url, failed }));
    },
    consoleErrors() {
      return [...errors];
    },
    async pixels(rect) {
      const { x, y, width, height } = rect;
      const expr = `(() => {
        const c = document.querySelector('canvas');
        if (!c) throw new Error('no canvas element');
        const gl = c.getContext('webgl2', { preserveDrawingBuffer: true }) || c.getContext('webgl');
        if (gl) {
          const out = new Uint8Array(${width} * ${height} * 4);
          gl.readPixels(${x}, c.height - ${y} - ${height}, ${width}, ${height}, gl.RGBA, gl.UNSIGNED_BYTE, out);
          const flipped = new Uint8Array(out.length);
          const rowBytes = ${width} * 4;
          for (let r = 0; r < ${height}; r++) {
            flipped.set(out.subarray((${height} - 1 - r) * rowBytes, (${height} - r) * rowBytes), r * rowBytes);
          }
          return Array.from(flipped);
        }
        const ctx = c.getContext('2d');
        if (!ctx) throw new Error('no 2d or webgl context on canvas');
        return Array.from(ctx.getImageData(${x}, ${y}, ${width}, ${height}).data);
      })()`;
      const res = await rpc.call('script.evaluate', {
        expression: `JSON.stringify(${expr})`,
        target: { context: ctxId },
        awaitPromise: false,
      });
      return new Uint8Array(JSON.parse(res.result.value));
    },
    async close() {
      try { await rpc.call('session.end', {}); } catch {}
      rpc.close();
      if (child.exitCode === null) {
        child.kill('SIGTERM');
        await new Promise((res) => {
          const t = setTimeout(() => { try { child.kill('SIGKILL'); } catch {} res(); }, 3000);
          child.once('exit', () => { clearTimeout(t); res(); });
        });
      }
    },
  };
}
