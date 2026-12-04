#!/usr/bin/env node
/**
 * Structured E2E browser-lane driver invoked by scripts/e2e/viewer_browsers.sh (N32b-44).
 * Emits a single JSON summary line describing browser metadata, pixel verification,
 * request/console counts, and negative-control outcomes.
 */
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

import { DEFAULT_REPO_ROOT, isolatedLoopback, launch } from './browser.mjs';

const args = process.argv.slice(2);
function argVal(flag, def = '') {
  const idx = args.indexOf(flag);
  return idx >= 0 && idx + 1 < args.length ? args[idx + 1] : def;
}

const mode = argVal('--mode', 'plain');
const ndjsonPath = argVal('--ndjson', '');
const outPath = argVal('--out', '');

const FIXTURES = path.join(DEFAULT_REPO_ROOT, 'viewer', 'tests', 'fixtures');
const fixtureUrl = (f, q = '') => pathToFileURL(path.join(FIXTURES, f)).href + q;

if (mode === 'tampered-binary') {
  const scratchDir = path.join(DEFAULT_REPO_ROOT, 'target', 'browsers', 'e2e-scratch', String(Date.now()));
  fs.mkdirSync(scratchDir, { recursive: true });
  const fake = path.join(scratchDir, 'tampered-chrome');
  fs.writeFileSync(fake, '#!/bin/sh\necho "Google Chrome 158.0.8127.108"\n', { mode: 0o755 });
  await launch('chromium', { executablePathOverride: fake, ndjsonPath });
  console.error('UNEXPECTED: tampered binary was not refused');
  process.exit(1);
}

if (mode === 'fetching-page') {
  const sess = await launch('chromium', { runnerMode: 'off', ndjsonPath });
  try {
    await sess.open(fixtureUrl('fetches.html'));
    const reqs = sess.requestLog();
    if (reqs.length > 0) {
      console.error(`caught fetching-page: ${reqs.length} attempted requests (${reqs.map((r) => r.url).join(',')})`);
      process.exit(2);
    }
    process.exit(0);
  } finally {
    await sess.close();
  }
}

if (mode === 'isolation-skipped') {
  const sess = await launch('chromium', { runnerMode: 'off', skipHostIsolation: true, ndjsonPath });
  try {
    const iso = sess.meta.host_isolation;
    if (iso === 'unavailable') {
      console.log(JSON.stringify({ event: 'isolation_skipped_check', clause: 'not run', host_isolation: iso }));
      process.exit(2);
    }
    process.exit(0);
  } finally {
    await sess.close();
  }
}

// Plain pass path across both Chromium and Firefox + loopback verification.
const results = [];
for (const name of ['chromium', 'firefox']) {
  const sess = await launch(name, { runnerMode: 'off', ndjsonPath });
  try {
    await sess.open(fixtureUrl('selftest.html'));
    const ready = await sess.evaluate('window.__frobViewerTest');
    assert.equal(ready.ready, true);
    const center = Array.from(await sess.pixels({ x: 64, y: 64, width: 1, height: 1 }));
    const corner = Array.from(await sess.pixels({ x: 4, y: 4, width: 1, height: 1 }));
    assert.ok(center[0] >= 250 && corner[0] === 16 && corner[1] === 32 && corner[2] === 48);
    results.push({
      browser: sess.meta.browser,
      family: sess.meta.family,
      version: sess.meta.version,
      binary_sha256: sess.meta.binary_sha256,
      lock_digest: sess.meta.lock_digest,
      host_isolation: sess.meta.host_isolation,
      rasterizer: sess.meta.rasterizer,
      requests_attempted: sess.requestLog().length,
      console_errors: sess.consoleErrors().length,
      center_rgba: center,
      corner_rgba: corner,
    });
  } finally {
    await sess.close();
  }
}

// Fetch plant negative control check in plain mode: verify request_log catches >= 2 requests.
const fetchSess = await launch('chromium', { runnerMode: 'off', ndjsonPath });
let fetchAttempted = 0;
try {
  await fetchSess.open(fixtureUrl('fetches.html'));
  fetchAttempted = fetchSess.requestLog().length;
  assert.ok(fetchAttempted >= 2, `expected >=2 logged requests on fetches.html, got ${fetchAttempted}`);
} finally {
  await fetchSess.close();
}

// Loopback mode against isolatedLoopback daemon.
const scratchDir = path.join(DEFAULT_REPO_ROOT, 'target', 'browsers', 'e2e-scratch', String(Date.now()));
fs.mkdirSync(scratchDir, { recursive: true });
const srvScript = path.join(scratchDir, 'srv.mjs');
fs.writeFileSync(srvScript, `
import http from 'node:http';
const s = http.createServer((req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/plain', 'Access-Control-Allow-Origin': '*' });
  res.end('loopback-ok-e2e');
});
s.listen(0, '127.0.0.1', () => console.log('PORT:' + s.address().port));
setTimeout(() => process.exit(0), 20000);
`);
const srv = isolatedLoopback(process.execPath, [srvScript]);
const port = await new Promise((resolve, reject) => {
  let buf = '';
  const t = setTimeout(() => reject(new Error('loopback server timeout')), 5000);
  srv.stdout.on('data', (d) => {
    buf += d.toString();
    const m = buf.match(/PORT:(\d+)/);
    if (m) { clearTimeout(t); resolve(Number(m[1])); }
  });
});

let loopbackRes;
try {
  const sessLoop = await launch('chromium', { network: 'loopback', runnerMode: 'loopback', ndjsonPath });
  try {
    await sessLoop.open(fixtureUrl('loopback.html', `?local=${encodeURIComponent(`http://127.0.0.1:${port}/ping`)}`));
    loopbackRes = await sessLoop.evaluate('window.__loopbackDone');
    assert.equal(loopbackRes.localOk, true);
    assert.equal(loopbackRes.remoteOk, false);
  } finally {
    await sessLoop.close();
  }
} finally {
  try { srv.kill('SIGTERM'); } catch {}
}

const summary = {
  schema: 'frob.viewer-browsers.e2e/1',
  claim_status: 'no-gate-claimed',
  browsers: results,
  selftest_requests_attempted: results.reduce((acc, r) => acc + r.requests_attempted, 0),
  selftest_console_errors: results.reduce((acc, r) => acc + r.console_errors, 0),
  planted_fetch_requests_logged: fetchAttempted,
  loopback: loopbackRes,
};
if (outPath) fs.writeFileSync(outPath, `${JSON.stringify(summary, null, 2)}\n`);
console.log(JSON.stringify(summary));
