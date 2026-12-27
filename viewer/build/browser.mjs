/**
 * Headless pinned browser launcher for FrankenRobotics offline viewer tests (N32b-44).
 * Zero external npm dependencies: uses Node >=20 built-in fs/crypto/child_process and WebSocket.
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import { spawn, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const NETNS_BRIDGE_PATH = path.join(HERE, 'netns_bridge.mjs');
const activeLoopbackPeers = new Set();
export const DEFAULT_REPO_ROOT = path.resolve(HERE, '..', '..');
export const DEFAULT_LOCK_PATH = path.join(DEFAULT_REPO_ROOT, 'tools', 'browsers.lock');

export function detectPlatform() {
  if (process.platform === 'darwin' && process.arch === 'arm64') return 'macos-arm64';
  if (process.platform === 'linux' && (process.arch === 'x64' || process.arch === 'x86_64')) return 'linux-x86_64';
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
  // Deny com.apple.tccd lookups so headless browsers never trigger interactive macOS
  // TCC disclosure prompts or stall if the host user tccd daemon is busy.
  const denyTcc = '(deny mach-lookup (global-name "com.apple.tccd") (global-name "com.apple.tccd.system"))';
  if (networkMode === 'off') {
    return `(version 1)(allow default)${denyTcc}(deny network-outbound (remote ip "*:*"))`;
  }
  if (networkMode === 'loopback') {
    return `(version 1)(allow default)${denyTcc}(deny network-outbound (remote ip "*:*"))(allow network-outbound (remote ip "localhost:*"))`;
  }
  throw new Error(`unsupported network mode: ${networkMode}`);
}

function resolveHostWrapper(networkMode, skipHostIsolation, loopbackPeer = null) {
  if (skipHostIsolation) {
    return { wrap: (bin, args) => ({ bin, args }), hostIsolation: 'unavailable', useNetnsBridge: false };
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
        useNetnsBridge: false,
      };
    }
    return { wrap: (bin, args) => ({ bin, args }), hostIsolation: 'unavailable', useNetnsBridge: false };
  }
  if (process.platform === 'linux') {
    const probe = spawnSync('unshare', ['-r', '-n', 'sh', '-c', 'ip link set lo up 2>/dev/null || true'], {
      stdio: 'ignore',
    });
    if (probe.status === 0) {
      if (networkMode === 'loopback') {
        const peer = loopbackPeer || Array.from(activeLoopbackPeers).at(-1) || null;
        if (peer && peer.pid && peer.exitCode === null) {
          return {
            wrap: (bin, args) => ({
              bin: 'nsenter',
              args: ['--preserve-credentials', '-U', '-n', '-t', String(peer.pid), '--', bin, ...args],
            }),
            hostIsolation: 'linux-user-netns-loopback',
            useNetnsBridge: true,
          };
        }
      }
      return {
        wrap: (bin, args) => ({
          bin: 'unshare',
          args: ['-r', '-n', '--', 'sh', '-c', 'ip link set lo up 2>/dev/null || true; exec "$@"', 'frob', bin, ...args],
        }),
        hostIsolation: networkMode === 'off' ? 'linux-user-netns-off' : 'linux-user-netns-loopback',
        useNetnsBridge: true,
      };
    }
  }
  return { wrap: (bin, args) => ({ bin, args }), hostIsolation: 'unavailable', useNetnsBridge: false };
}

export function isolatedLoopback(command, args = [], opts = {}) {
  const { wrap, hostIsolation } = resolveHostWrapper('loopback', Boolean(opts.skipHostIsolation), null);
  const wrapped = wrap(command, args);
  const child = spawn(wrapped.bin, wrapped.args, {
    stdio: opts.stdio || ['ignore', 'pipe', 'pipe'],
    env: opts.env || process.env,
    cwd: opts.cwd || DEFAULT_REPO_ROOT,
  });
  child.hostIsolation = hostIsolation;
  if (process.platform === 'linux' && hostIsolation === 'linux-user-netns-loopback') {
    activeLoopbackPeers.add(child);
    child.once('exit', () => activeLoopbackPeers.delete(child));
  }
  return child;
}

export function resolveLockedBinary(repoRoot, row) {
  if (row.cache_subdir && row.cache_binary) {
    return path.join(repoRoot, 'target', 'browsers', row.cache_subdir, row.cache_binary);
  }
  return row.binary_path || '';
}

export function resolveLockedNode(repoRoot, lock, platform) {
  const sub = lock.node?.cache_subdir?.[platform];
  const rel = lock.node?.cache_binary?.[platform];
  if (sub && rel) {
    return path.join(repoRoot, 'target', 'browsers', sub, rel);
  }
  return lock.node?.binary_path || process.execPath;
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

  const binPath = options.executablePathOverride || resolveLockedBinary(repoRoot, row);
  if (!binPath || !fs.existsSync(binPath)) {
    throw new Error(`browser binary missing on disk: ${binPath}`);
  }

  const actualSha = sha256File(binPath);
  if (actualSha !== row.binary_sha256) {
    throw new Error(
      `browser binary hash mismatch for ${name} (${platform}): expected ${row.binary_sha256}, observed ${actualSha}`
    );
  }

  const nodeBinPath = resolveLockedNode(repoRoot, lock, platform);
  const driverPath = row.driver?.path || (fs.existsSync(nodeBinPath) ? nodeBinPath : process.execPath);
  if (row.driver?.sha256) {
    if (!fs.existsSync(driverPath)) {
      throw new Error(`driver binary missing on disk: ${driverPath}`);
    }
    const driverSha = sha256File(driverPath);
    if (driverSha !== row.driver.sha256) {
      throw new Error(
        `driver hash mismatch for ${name} (${platform}): expected ${row.driver.sha256}, observed ${driverSha}`
      );
    }
  }

  // The first start of a browser can take many seconds on a busy host.
  const versionTimeoutMs = options.versionTimeoutMs ?? 30000;
  const verProbe = spawnSync(binPath, ['--version'], { encoding: 'utf8', timeout: versionTimeoutMs });
  if (verProbe.error || verProbe.status !== 0) {
    const cause = verProbe.error?.code === 'ETIMEDOUT'
      ? `no answer within ${versionTimeoutMs} ms`
      : verProbe.error?.message ?? `exit ${verProbe.status ?? verProbe.signal}: ${verProbe.stderr.trim().slice(0, 300)}`;
    throw new Error(`cannot read the version of ${name} (${platform}): ${cause}`);
  }
  const verActual = (verProbe.stdout || '').trim();
  if (!verActual.includes(row.version)) {
    throw new Error(
      `browser version drift for ${name} (${platform}): expected to include \`${row.version}\`, observed \`${verActual}\``
    );
  }

  const profileDir = options.profileDir || makeUniqueProfileDir(repoRoot, name);
  const { wrap, hostIsolation, useNetnsBridge } = resolveHostWrapper(
    network,
    Boolean(options.skipHostIsolation),
    options.loopbackPeer || null
  );
  const bridgeNode = fs.existsSync(nodeBinPath) ? nodeBinPath : process.execPath;

  let session;
  if (row.family === 'chromium') {
    session = await startChromium({
      binPath,
      wrap,
      useNetnsBridge,
      bridgeNode,
      sandboxWrapped: hostIsolation !== 'unavailable',
      profileDir,
      network,
      timeoutMs: options.timeoutMs || 20000,
    });
  } else if (row.family === 'gecko') {
    session = await startFirefox({
      binPath,
      wrap,
      useNetnsBridge,
      bridgeNode,
      sandboxWrapped: hostIsolation !== 'unavailable',
      profileDir,
      network,
      timeoutMs: options.timeoutMs || 25000,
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
    async viewport(width, height) {
      if (![width, height].every((d) => Number.isInteger(d) && d >= 240 && d <= 4096)) {
        throw new Error('viewport dimensions must be between 240 and 4096 pixels');
      }
      await session.viewport(width, height);
    },
    async screenshot() {
      return Buffer.from(await session.screenshot(), 'base64');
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

function startBridgeSession({ bridgeCmd, env, timeoutMs, label }) {
  const child = spawn(bridgeCmd.bin, bridgeCmd.args, { stdio: ['pipe', 'pipe', 'pipe'], env });
  let nextId = 1;
  const pending = new Map();
  const listeners = [];
  let errBuf = '';

  const rl = readline.createInterface({ input: child.stdout, crlfDelay: Infinity });
  child.stderr.on('data', (c) => { errBuf += c.toString(); });

  const readyPromise = new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      try { child.kill('SIGKILL'); } catch {}
      reject(new Error(`${label} bridge launch timeout: ${errBuf.slice(0, 400)}`));
    }, timeoutMs);

    let settled = false;
    const finish = (err) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (err) reject(err);
      else resolve();
    };

    child.on('error', (err) => finish(err));
    child.on('exit', (code, sig) => {
      finish(new Error(`${label} bridge exited early (code=${code} sig=${sig}): ${errBuf.slice(0, 400)}`));
      for (const { rej } of pending.values()) rej(new Error(`${label} bridge closed`));
      pending.clear();
    });

    rl.on('line', (line) => {
      if (!line.trim()) return;
      let frame;
      try { frame = JSON.parse(line); } catch { return; }
      if (frame.__bridge === 'ready') {
        finish(null);
      } else if (frame.__bridge === 'error') {
        finish(new Error(`${label} bridge error: ${frame.message}`));
      } else if (frame.__bridge === 'msg') {
        let msg;
        try { msg = JSON.parse(frame.data); } catch { return; }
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
      }
    });
  });

  const rpc = {
    call(method, params = {}) {
      return new Promise((res, rej) => {
        const id = nextId++;
        pending.set(id, { res, rej });
        child.stdin.write(`${JSON.stringify({ __bridge: 'send', data: JSON.stringify({ id, method, params }) })}\n`);
      });
    },
    onEvent(fn) {
      listeners.push(fn);
    },
    close() {
      try { child.stdin.write(`${JSON.stringify({ __bridge: 'close' })}\n`); } catch {}
      try { child.stdin.end(); } catch {}
    },
  };

  return { child, rpc, readyPromise };
}

async function startChromium({ binPath, wrap, useNetnsBridge, bridgeNode, sandboxWrapped, profileDir, network, timeoutMs }) {
  const args = [
    '--headless=new',
    '--remote-debugging-port=0',
    '--remote-allow-origins=*',
    `--user-data-dir=${profileDir}`,
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-background-networking',
    '--disable-component-update',
    '--disable-dev-shm-usage',
    '--use-gl=angle',
    '--use-angle=swiftshader',
    '--enable-unsafe-swiftshader',
    '--enable-webgl',
    '--ignore-gpu-blocklist',
    '--proxy-server=http://127.0.0.1:9',
  ];
  const isRoot = typeof process.getuid === 'function' && process.getuid() === 0;
  if (sandboxWrapped || isRoot) {
    // Nested macOS Seatbelt / Linux userns (or UID 0 on headless Linux workers) requires --no-sandbox.
    args.push('--no-sandbox');
  }
  if (network === 'loopback') {
    args.push('--proxy-bypass-list=127.0.0.1;[::1];localhost');
  }
  args.push('about:blank');

  let child;
  let rpc;
  if (useNetnsBridge) {
    const bridgeCmd = wrap(bridgeNode, [NETNS_BRIDGE_PATH, 'chromium', binPath, ...args]);
    const bridged = startBridgeSession({ bridgeCmd, env: process.env, timeoutMs, label: 'chromium' });
    child = bridged.child;
    rpc = bridged.rpc;
    await bridged.readyPromise;
    await rpc.call('Page.enable');
    await rpc.call('Network.enable');
    await rpc.call('Network.emulateNetworkConditions', {
      offline: network === 'off',
      latency: 0,
      downloadThroughput: network === 'off' ? 0 : -1,
      uploadThroughput: network === 'off' ? 0 : -1,
    });
    await rpc.call('Runtime.enable');
  } else {
    const cmd = wrap(binPath, args);
    child = spawn(cmd.bin, cmd.args, { stdio: ['ignore', 'pipe', 'pipe'], env: process.env });

    let errBuf = '';
    let started = false;
    let settled = false;
    let ws;

    await new Promise((resolve, reject) => {
      const finish = (err) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (err) {
          try { child.kill('SIGKILL'); } catch {}
          reject(err);
        } else {
          resolve();
        }
      };
      const timer = setTimeout(() => {
        finish(new Error(`chromium launch timeout: ${errBuf.slice(0, 300)}`));
      }, timeoutMs);

      child.on('error', (err) => finish(err));
      child.once('exit', (code, sig) => {
        if (!settled) {
          finish(new Error(`chromium exited early (code=${code} sig=${sig}): ${errBuf.slice(0, 300)}`));
        }
      });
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
                finish(null);
              } catch (e) {
                finish(e);
              }
            }, 0);
          });
          ws.addEventListener('error', (e) => finish(new Error(`chromium ws error: ${e.message || 'unknown'}`)));
        } catch (e) {
          finish(e);
        }
      });
    });
  }

  const requests = [];
  const errors = [];
  let loadedDocUrl = '';
  let loadDone = null;

  rpc.onEvent((msg) => {
    if (msg.method === 'Page.loadEventFired' && loadDone) {
      const fn = loadDone;
      loadDone = null;
      fn();
    } else if (msg.method === 'Network.requestWillBeSent') {
      const url = msg.params?.request?.url || '';
      if (url && url !== loadedDocUrl && !url.startsWith('data:')) {
        requests.push({ requestId: msg.params.requestId, url, failed: false });
      }
    } else if (msg.method === 'Network.loadingFailed') {
      const req = requests.find((r) => r.requestId === msg.params?.requestId);
      if (req) req.failed = true;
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
      const waitLoad = new Promise((res) => { loadDone = res; });
      await rpc.call('Page.navigate', { url: fileUrl });
      await Promise.race([waitLoad, new Promise((r) => setTimeout(r, 3000))]);
      loadDone = null;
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
    async viewport(width, height) {
      await rpc.call('Emulation.setDeviceMetricsOverride', {
        width, height, deviceScaleFactor: 1, mobile: false,
      });
    },
    async screenshot() {
      const shot = await rpc.call('Page.captureScreenshot', { format: 'png', fromSurface: true });
      return shot.data;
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

async function startFirefox({ binPath, wrap, useNetnsBridge, bridgeNode, sandboxWrapped, profileDir, network, timeoutMs }) {
  const prefs = [
    'user_pref("app.update.enabled", false);',
    'user_pref("app.update.auto", false);',
    'user_pref("browser.startup.page", 0);',
    'user_pref("browser.startup.homepage", "about:blank");',
    'user_pref("browser.shell.checkDefaultBrowser", false);',
    'user_pref("browser.shell.skipDefaultBrowserCheckOnFirstRun", true);',
    'user_pref("browser.shell.didSkipDefaultBrowserCheckOnFirstRun", true);',
    'user_pref("browser.aboutwelcome.enabled", false);',
    'user_pref("browser.newtabpage.enabled", false);',
    'user_pref("browser.sessionstore.resume_from_crash", false);',
    // Disable background Nimbus/Normandy/Telemetry targeting probes so Firefox never blocks
    // initial-window startup on LaunchServices/default-handler queries or telemetry pings.
    'user_pref("nimbus.telemetry.targetingContextEnabled", false);',
    'user_pref("nimbus.rollouts.enabled", false);',
    'user_pref("app.normandy.enabled", false);',
    'user_pref("datareporting.healthreport.uploadEnabled", false);',
    'user_pref("datareporting.policy.dataSubmissionEnabled", false);',
    'user_pref("toolkit.telemetry.enabled", false);',
    'user_pref("toolkit.telemetry.unified", false);',
    'user_pref("widget.macos.enable-app-nap", false);',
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
  ];
  if (process.platform === 'darwin') {
    args.push('-NSAppSleepDisabled', 'YES');
  }
  const isRoot = typeof process.getuid === 'function' && process.getuid() === 0;
  const linuxSoftwareEnv = process.platform === 'linux'
    ? {
        MOZ_HEADLESS: '1',
        LIBGL_ALWAYS_SOFTWARE: '1',
        GALLIUM_DRIVER: 'llvmpipe',
      }
    : {};
  const ffEnv = (sandboxWrapped || isRoot)
    ? {
        ...process.env,
        ...linuxSoftwareEnv,
        MOZ_DISABLE_CONTENT_SANDBOX: '1',
        MOZ_DISABLE_GMP_SANDBOX: '1',
        MOZ_DISABLE_GPU_SANDBOX: '1',
        MOZ_DISABLE_RDD_SANDBOX: '1',
        MOZ_DISABLE_SOCKET_PROCESS_SANDBOX: '1',
        MOZ_DISABLE_UTILITY_SANDBOX: '1',
      }
    : { ...process.env, ...linuxSoftwareEnv };

  let child;
  let rpc;
  let ctxId = '';
  let directXvfb = null;
  const killDirectXvfb = () => {
    if (directXvfb && directXvfb.exitCode === null) {
      try { directXvfb.kill('SIGTERM'); } catch {}
    }
  };

  if (useNetnsBridge) {
    const bridgeCmd = wrap(bridgeNode, [NETNS_BRIDGE_PATH, 'gecko', binPath, ...args]);
    const bridged = startBridgeSession({ bridgeCmd, env: ffEnv, timeoutMs, label: 'firefox' });
    child = bridged.child;
    rpc = bridged.rpc;
    await bridged.readyPromise;
    await new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        try { child.kill('SIGKILL'); } catch {}
        reject(new Error('firefox bridge session.new timeout'));
      }, timeoutMs);
      (async () => {
        try {
          await rpc.call('session.new', { capabilities: { alwaysMatch: {} } });
          const tree = await rpc.call('browsingContext.getTree', {});
          ctxId = tree.contexts[0].context;
          await rpc.call('session.subscribe', {
            events: ['network.beforeRequestSent', 'network.fetchError', 'network.responseCompleted', 'log.entryAdded'],
          });
          clearTimeout(timer);
          resolve();
        } catch (err) {
          clearTimeout(timer);
          try { child.kill('SIGKILL'); } catch {}
          reject(err);
        }
      })();
    });
  } else {
    let launchEnv = ffEnv;
    if (process.platform === 'linux' && !launchEnv.DISPLAY) {
      const hasXvfb = spawnSync('Xvfb', ['-help'], { stdio: 'ignore' });
      if (!hasXvfb.error) {
        directXvfb = spawn('Xvfb', ['-displayfd', '1', '-screen', '0', '1280x800x24', '-nolisten', 'tcp'], {
          stdio: ['ignore', 'pipe', 'pipe'],
        });
        let xOut = '';
        const disp = await new Promise((resolve) => {
          const t = setTimeout(() => resolve(''), 5000);
          directXvfb.stdout.on('data', (c) => {
            xOut += c.toString();
            const m = xOut.match(/(\d+)\s*\n/);
            if (m) { clearTimeout(t); resolve(`:${m[1]}`); }
          });
          directXvfb.once('exit', () => { clearTimeout(t); resolve(''); });
          directXvfb.once('error', () => { clearTimeout(t); resolve(''); });
        });
        if (disp) {
          launchEnv = { ...launchEnv, DISPLAY: disp };
        } else {
          try { directXvfb.kill('SIGKILL'); } catch {}
          directXvfb = null;
        }
      }
    }
    const cmd = wrap(binPath, args);
    child = spawn(cmd.bin, cmd.args, { stdio: ['ignore', 'pipe', 'pipe'], env: launchEnv });

    let outBuf = '';
    let started = false;
    let settled = false;
    let ws;

    await new Promise((resolve, reject) => {
      const finish = (err) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (err) {
          try { child.kill('SIGKILL'); } catch {}
          killDirectXvfb();
          reject(err);
        } else {
          resolve();
        }
      };
      const timer = setTimeout(() => {
        finish(new Error(`firefox launch timeout: ${outBuf.slice(0, 300)}`));
      }, timeoutMs);

      child.on('error', (err) => finish(err));
      child.once('exit', (code, sig) => {
        if (!settled) {
          finish(new Error(`firefox exited early (code=${code} sig=${sig}): ${outBuf.slice(0, 300)}`));
        }
      });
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
              finish(null);
            } catch (e) {
              finish(e);
            }
          }, 0);
        });
        ws.addEventListener('error', (e) => finish(new Error(`firefox ws error: ${e.message || 'unknown'}`)));
      };
      child.stdout.on('data', onData);
      child.stderr.on('data', onData);
    });
  }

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
    killDirectXvfb();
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
    async viewport(width, height) {
      await rpc.call('browsingContext.setViewport', {
        context: ctxId, viewport: { width, height }, devicePixelRatio: 1,
      });
    },
    async screenshot() {
      const shot = await rpc.call('browsingContext.captureScreenshot', {
        context: ctxId, origin: 'viewport',
      });
      return shot.data;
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
      if (directXvfb && directXvfb.exitCode === null) {
        try { directXvfb.kill('SIGTERM'); } catch {}
      }
    },
  };
}
