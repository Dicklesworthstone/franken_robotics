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

import {
  DEFAULT_LOCK_PATH,
  DEFAULT_REPO_ROOT,
  detectPlatform,
  isolatedLoopback,
  launch,
  parseBrowsersLock,
} from './browser.mjs';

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
  const plat = detectPlatform();
  const lock = parseBrowsersLock(fs.readFileSync(DEFAULT_LOCK_PATH, 'utf8'));
  const chrRow = lock.browsers.find((b) => b.name === 'chromium' && b.platform === plat);
  const scratchDir = path.join(DEFAULT_REPO_ROOT, 'target', 'browsers', 'e2e-scratch', String(Date.now()));
  fs.mkdirSync(scratchDir, { recursive: true });
  const fake = path.join(scratchDir, 'tampered-chrome');
  fs.writeFileSync(fake, `#!/bin/sh\necho "${chrRow ? chrRow.version_output : 'Google Chrome for Testing 159.0.8154.59'}"\n`, { mode: 0o755 });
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
  const sess = await launch('firefox', { runnerMode: 'off', skipHostIsolation: true, ndjsonPath });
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

// Plain pass path across both Chromium and Firefox + planted pages + loopback verification.
const results = [];
let minPlantedFetches = Infinity;
let minPlantedThrows = Infinity;
for (const name of ['chromium', 'firefox']) {
  const sess = await launch(name, { runnerMode: 'off', ndjsonPath });
  try {
    await sess.open(fixtureUrl('selftest.html'));
    const ready = await sess.evaluate('window.__frobViewerTest');
    assert.equal(ready.ready, true, `${name} selftest ready=false (profile=${sess.meta.profile_dir})`);
    const selftestReqs = sess.requestLog().length;
    const selftestErrs = sess.consoleErrors().length;
    const center = Array.from(await sess.pixels({ x: 64, y: 64, width: 1, height: 1 }));
    const corner = Array.from(await sess.pixels({ x: 4, y: 4, width: 1, height: 1 }));
    assert.ok(
      center[0] >= 250 && Math.abs(center[1] - 64) <= 2 && Math.abs(center[2] - 32) <= 2 && center[3] === 255,
      `${name} center pixel mismatch: expected ~[255,64,32,255], found ${JSON.stringify(center)} (profile=${sess.meta.profile_dir})`
    );
    assert.ok(
      corner[0] === 16 && corner[1] === 32 && corner[2] === 48 && corner[3] === 255,
      `${name} corner pixel mismatch: expected [16,32,48,255], found ${JSON.stringify(corner)} (profile=${sess.meta.profile_dir})`
    );

    // Planted fetching page in this browser: must attempt >= 2 requests and fail them.
    await sess.open(fixtureUrl('fetches.html'));
    const fetchReqs = sess.requestLog().length;
    assert.ok(
      fetchReqs >= 2,
      `${name} expected >=2 logged requests on fetches.html, got ${fetchReqs} (profile=${sess.meta.profile_dir})`
    );
    minPlantedFetches = Math.min(minPlantedFetches, fetchReqs);

    // Planted throwing page in this browser: must record >= 1 console error.
    await sess.open(fixtureUrl('throws.html'));
    const throwErrs = sess.consoleErrors();
    assert.ok(
      throwErrs.some((e) => e.includes('planted-console-error-n32b-44')),
      `${name} expected planted console error on throws.html, got ${JSON.stringify(throwErrs)} (profile=${sess.meta.profile_dir})`
    );
    minPlantedThrows = Math.min(minPlantedThrows, throwErrs.length);

    results.push({
      browser: sess.meta.browser,
      family: sess.meta.family,
      version: sess.meta.version,
      binary_sha256: sess.meta.binary_sha256,
      lock_digest: sess.meta.lock_digest,
      host_isolation: sess.meta.host_isolation,
      rasterizer: sess.meta.rasterizer,
      profile_dir: sess.meta.profile_dir,
      ready: ready.ready,
      requests_attempted: selftestReqs,
      console_errors: selftestErrs,
      planted_fetches_logged: fetchReqs,
      planted_throws_logged: throwErrs.length,
      center_rgba: center,
      corner_rgba: corner,
    });
  } finally {
    await sess.close();
  }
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
  const sessLoop = await launch('chromium', {
    network: 'loopback',
    runnerMode: 'loopback',
    loopbackPeer: srv,
    ndjsonPath,
  });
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
  lock_digest: results[0]?.lock_digest || '',
  browsers: results,
  selftest_requests_attempted: results.reduce((acc, r) => acc + r.requests_attempted, 0),
  selftest_console_errors: results.reduce((acc, r) => acc + r.console_errors, 0),
  planted_fetch_requests_logged: Number.isFinite(minPlantedFetches) ? minPlantedFetches : 0,
  planted_throw_errors_logged: Number.isFinite(minPlantedThrows) ? minPlantedThrows : 0,
  loopback: loopbackRes,
};
if (outPath) fs.writeFileSync(outPath, `${JSON.stringify(summary, null, 2)}\n`);
console.log(JSON.stringify(summary));
