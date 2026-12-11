#!/usr/bin/env node
/**
 * Stdio NDJSON <-> local WebSocket bridge for running headless Chromium (CDP) or
 * Firefox (BiDi) inside an isolated Linux network namespace (`unshare -r -n` or
 * `nsenter -U -n`) where parent Node outside the netns cannot dial the browser's
 * isolated 127.0.0.1 loopback port directly (N32b-44).
 */
import { spawn, spawnSync } from 'node:child_process';
import readline from 'node:readline';

const [family, binPath, ...browserArgs] = process.argv.slice(2);
if (!family || !binPath) {
  process.stderr.write('usage: netns_bridge.mjs <chromium|gecko> <binPath> [args...]\n');
  process.exit(2);
}

function emit(obj) {
  process.stdout.write(`${JSON.stringify(obj)}\n`);
}

async function startHeadlessXvfbIfNeeded() {
  if (process.platform !== 'linux' || family !== 'gecko' || process.env.DISPLAY) {
    return { xvfb: null, display: process.env.DISPLAY || '' };
  }
  const hasXvfb = spawnSync('Xvfb', ['-help'], { stdio: 'ignore' });
  if (hasXvfb.error) {
    return { xvfb: null, display: '' };
  }
  const xvfb = spawn('Xvfb', ['-displayfd', '1', '-screen', '0', '1280x800x24', '-nolisten', 'tcp'], {
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let out = '';
  let err = '';
  const display = await new Promise((resolve) => {
    const timer = setTimeout(() => {
      try { xvfb.kill('SIGKILL'); } catch {}
      resolve('');
    }, 5000);
    xvfb.stdout.on('data', (c) => {
      out += c.toString();
      const m = out.match(/(\d+)\s*\n/);
      if (m) {
        clearTimeout(timer);
        resolve(`:${m[1]}`);
      }
    });
    xvfb.stderr.on('data', (c) => { err += c.toString(); });
    xvfb.once('exit', () => { clearTimeout(timer); resolve(''); });
    xvfb.once('error', () => { clearTimeout(timer); resolve(''); });
  });
  if (!display) {
    if (err.trim()) process.stderr.write(`netns_bridge Xvfb stderr: ${err.trim()}\n`);
    try { xvfb.kill('SIGKILL'); } catch {}
    return { xvfb: null, display: '' };
  }
  return { xvfb, display };
}

const { xvfb, display } = await startHeadlessXvfbIfNeeded();
const browserEnv = display ? { ...process.env, DISPLAY: display } : process.env;
const child = spawn(binPath, browserArgs, { stdio: ['ignore', 'pipe', 'pipe'], env: browserEnv });

let outBuf = '';
let connected = false;
let ws = null;
let closing = false;

function cleanupXvfb() {
  if (xvfb && xvfb.exitCode === null) {
    try { xvfb.kill('SIGTERM'); } catch {}
    setTimeout(() => {
      try { if (xvfb.exitCode === null) xvfb.kill('SIGKILL'); } catch {}
    }, 500).unref();
  }
}

function shutdown(code = 0) {
  if (closing) return;
  closing = true;
  try { if (ws) ws.close(); } catch {}
  cleanupXvfb();
  if (child.exitCode === null) {
    try { child.kill('SIGTERM'); } catch {}
    setTimeout(() => {
      try { if (child.exitCode === null) child.kill('SIGKILL'); } catch {}
      process.exit(code);
    }, 2000).unref();
  } else {
    process.exit(code);
  }
}

process.on('SIGTERM', () => shutdown(0));
process.on('SIGINT', () => shutdown(0));
process.on('exit', () => {
  try { if (xvfb && xvfb.exitCode === null) xvfb.kill('SIGKILL'); } catch {}
});

async function connectWebSocket(wsUrl) {
  ws = new WebSocket(wsUrl);
  ws.addEventListener('open', () => {
    emit({ __bridge: 'ready' });
  });
  ws.addEventListener('message', (ev) => {
    emit({ __bridge: 'msg', data: String(ev.data) });
  });
  ws.addEventListener('error', (ev) => {
    emit({ __bridge: 'error', message: String(ev.message || 'websocket error') });
  });
  ws.addEventListener('close', () => {
    if (!closing) {
      emit({ __bridge: 'closed' });
      shutdown(0);
    }
  });
}

async function onBrowserOutput(chunk) {
  const s = chunk.toString();
  outBuf += s;
  if (connected) return;
  if (family === 'chromium') {
    const m = outBuf.match(/DevTools listening on (ws:\/\/[^\s]+)/);
    if (!m) return;
    connected = true;
    try {
      const base = m[1].replace('ws://', 'http://').replace(/\/devtools\/browser\/.*$/, '');
      const targets = await (await fetch(`${base}/json/list`)).json();
      const page = targets.find((t) => t.type === 'page');
      if (!page) throw new Error('chromium DevTools has no page target');
      await connectWebSocket(page.webSocketDebuggerUrl);
    } catch (err) {
      emit({ __bridge: 'error', message: String(err?.message || err) });
      shutdown(1);
    }
  } else if (family === 'gecko') {
    const m = outBuf.match(/WebDriver BiDi listening on (ws:\/\/[^\s]+)/);
    if (!m) return;
    connected = true;
    try {
      await connectWebSocket(`${m[1]}/session`);
    } catch (err) {
      emit({ __bridge: 'error', message: String(err?.message || err) });
      shutdown(1);
    }
  }
}

child.stdout.on('data', onBrowserOutput);
child.stderr.on('data', onBrowserOutput);
child.on('error', (err) => {
  emit({ __bridge: 'error', message: `spawn error: ${err.message}` });
  shutdown(1);
});
child.on('exit', (code, sig) => {
  if (!connected && !closing) {
    emit({ __bridge: 'error', message: `browser exited early (code=${code} sig=${sig}): ${outBuf.slice(0, 400)}` });
    cleanupXvfb();
    process.exit(1);
  }
});

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', (line) => {
  if (!line.trim()) return;
  try {
    const msg = JSON.parse(line);
    if (msg.__bridge === 'close') {
      shutdown(0);
      return;
    }
    if (msg.__bridge === 'send' && ws && ws.readyState === WebSocket.OPEN) {
      ws.send(msg.data);
    }
  } catch (err) {
    emit({ __bridge: 'error', message: `stdin parse error: ${err.message}` });
  }
});
rl.on('close', () => shutdown(0));
