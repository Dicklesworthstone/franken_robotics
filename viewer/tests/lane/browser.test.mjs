/**
 * Unit test suite for headless pinned browser lane (N32b-44).
 * Exercises Chromium (Chrome/CDP) and Gecko (Firefox/BiDi) against local file:// fixtures.
 */
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import {
  DEFAULT_LOCK_PATH,
  DEFAULT_REPO_ROOT,
  detectPlatform,
  isolatedLoopback,
  launch,
  parseBrowsersLock,
  resolveLockedBinary,
} from '../../build/browser.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const FIXTURES_DIR = path.resolve(HERE, '..', 'fixtures');
const SCRATCH_BASE = path.join(DEFAULT_REPO_ROOT, 'target', 'browsers', 'test-scratch', String(Date.now()));
fs.mkdirSync(SCRATCH_BASE, { recursive: true });

function fixtureUrl(name, query = '') {
  return pathToFileURL(path.join(FIXTURES_DIR, name)).href + query;
}

const tests = [];
function test(name, fn) {
  tests.push({ name, fn });
}

test('lock_parses_and_is_complete', async () => {
  const lock = parseBrowsersLock(fs.readFileSync(DEFAULT_LOCK_PATH, 'utf8'));
  assert.equal(lock.meta.schema, 'frob.browsers-lock/1');
  assert.equal(lock.meta.development_only, true);
  assert.equal(lock.meta.cargo, 'never');

  const pairs = new Map();
  for (const b of lock.browsers) {
    pairs.set(`${b.family}:${b.platform}`, b);
  }
  for (const fam of ['chromium', 'gecko']) {
    for (const plat of ['macos-arm64', 'linux-x86_64']) {
      const row = pairs.get(`${fam}:${plat}`);
      assert.ok(row, `missing browser entry for ${fam}:${plat}`);
      assert.equal(row.status, 'available', `${fam}:${plat} must be available`);
      assert.match(row.archive_sha256, /^[0-9a-f]{64}$/, `${fam}:${plat} archive_sha256 must be 64 hex`);
      assert.match(row.binary_sha256, /^[0-9a-f]{64}$/, `${fam}:${plat} binary_sha256 must be 64 hex`);
      assert.match(row.driver.sha256, /^[0-9a-f]{64}$/, `${fam}:${plat} driver.sha256 must be 64 hex`);
    }
  }
  for (const plat of ['macos-arm64', 'linux-x86_64']) {
    assert.match(lock.node.sha256[plat], /^[0-9a-f]{64}$/, `node sha256 missing for ${plat}`);
    assert.match(lock.node.archive_sha256[plat], /^[0-9a-f]{64}$/, `node archive_sha256 missing for ${plat}`);
  }
});

test('fetch_refuses_tampered_archive_and_binary', async () => {
  const plat = detectPlatform();
  const lockText = fs.readFileSync(DEFAULT_LOCK_PATH, 'utf8');
  const lock = parseBrowsersLock(lockText);
  const chrRow = lock.browsers.find((b) => b.name === 'chromium' && b.platform === plat);
  assert.ok(chrRow, `missing chromium row for ${plat}`);
  const fetchSh = path.join(DEFAULT_REPO_ROOT, 'tools', 'browsers', 'fetch.sh');

  // 1. Tampered archive in a fresh cache directory: fetch.sh must exit 1, print both expected and
  //    observed hashes, and leave NOTHING unpacked in the fresh cache.
  const freshCache = path.join(SCRATCH_BASE, 'fresh-cache');
  const freshArcDir = path.join(freshCache, '_archives');
  fs.mkdirSync(freshArcDir, { recursive: true });
  const nodeArcName = lock.node.archive_name[plat];
  const nodeSubdir = lock.node.cache_subdir[plat];
  fs.writeFileSync(path.join(freshArcDir, nodeArcName), 'tampered-archive-payload');
  const freshRes = spawnSync(fetchSh, ['--offline', '--cache-dir', freshCache], { encoding: 'utf8' });
  assert.equal(freshRes.status, 1, `expected exit 1 on tampered archive file, got ${freshRes.status}`);
  assert.ok(freshRes.stderr.includes(lock.node.archive_sha256[plat]), `stderr must include expected hash: ${freshRes.stderr}`);
  assert.match(freshRes.stderr, /observed [0-9a-f]{64}/, `stderr must include observed hash: ${freshRes.stderr}`);
  assert.equal(fs.existsSync(path.join(freshCache, nodeSubdir)), false, 'nothing must be left unpacked on archive mismatch');

  // 2. Tampered browser archive_sha256 in lock against real cache: must exit 1 and print both hashes.
  const badArcHash = '0'.repeat(64);
  const badArcLock = path.join(SCRATCH_BASE, 'bad_archive.lock');
  fs.writeFileSync(badArcLock, lockText.replace(chrRow.archive_sha256, badArcHash));
  const arcRes = spawnSync(fetchSh, ['--offline', '--lock', badArcLock], { encoding: 'utf8' });
  assert.equal(arcRes.status, 1, `expected exit 1 on browser archive hash mismatch, got ${arcRes.status}`);
  assert.ok(arcRes.stderr.includes(badArcHash), `stderr must include expected hash: ${arcRes.stderr}`);
  assert.ok(arcRes.stderr.includes(chrRow.archive_sha256), `stderr must include observed hash: ${arcRes.stderr}`);

  // 3. Tampered browser binary_sha256 in --offline mode against real cache: must exit 1 and print both hashes.
  const badBinHash = 'f'.repeat(64);
  const badBinLock = path.join(SCRATCH_BASE, 'bad_binary.lock');
  fs.writeFileSync(badBinLock, lockText.replace(chrRow.binary_sha256, badBinHash));
  const binRes = spawnSync(fetchSh, ['--offline', '--lock', badBinLock], { encoding: 'utf8' });
  assert.equal(binRes.status, 1, `expected exit 1 on binary hash mismatch, got ${binRes.status}`);
  assert.ok(binRes.stderr.includes(badBinHash), `stderr must include expected hash: ${binRes.stderr}`);
  assert.ok(binRes.stderr.includes(chrRow.binary_sha256), `stderr must include observed hash: ${binRes.stderr}`);
});

test('launch_refuses_hash_mismatch', async () => {
  const plat = detectPlatform();
  const lock = parseBrowsersLock(fs.readFileSync(DEFAULT_LOCK_PATH, 'utf8'));
  const chrRow = lock.browsers.find((b) => b.name === 'chromium' && b.platform === plat);
  const fakeBin = path.join(SCRATCH_BASE, 'tampered-chrome');
  fs.writeFileSync(fakeBin, `#!/bin/sh\necho "${chrRow.version_output}"\n`, { mode: 0o755 });
  await assert.rejects(
    () => launch('chromium', { executablePathOverride: fakeBin }),
    /hash mismatch/
  );
});

test('launch_refuses_version_drift', async () => {
  const plat = detectPlatform();
  const lockText = fs.readFileSync(DEFAULT_LOCK_PATH, 'utf8');
  const lock = parseBrowsersLock(lockText);
  const chrRow = lock.browsers.find((b) => b.name === 'chromium' && b.platform === plat);
  const driftedLock = path.join(SCRATCH_BASE, 'drifted.lock');
  fs.writeFileSync(driftedLock, lockText.replaceAll(`version = "${chrRow.version}"`, 'version = "999.0.0.1"'));
  await assert.rejects(
    () => launch('chromium', { lockPath: driftedLock }),
    /version drift/
  );
});

test('launch_names_the_cause_when_the_version_query_fails', async () => {
  const lockText = fs.readFileSync(DEFAULT_LOCK_PATH, 'utf8');
  const chrRow = parseBrowsersLock(lockText).browsers.find((b) => b.name === 'chromium' && b.platform === detectPlatform());
  const cases = [
    ['slow', 'exec sleep 20', 300, /cannot read the version of chromium .*: no answer within 300 ms$/],
    ['broken', 'echo "no display" >&2\nexit 7', 20000, /cannot read the version of chromium .*: exit 7: no display$/],
    ['silent', 'exit 0', 20000, /version drift .*observed ``$/],
  ];
  for (const [label, body, versionTimeoutMs, expected] of cases) {
    const fakeBin = path.join(SCRATCH_BASE, `${label}-chrome`);
    const script = `#!/bin/sh\n${body}\n`;
    fs.writeFileSync(fakeBin, script, { mode: 0o755 });
    const lockPath = path.join(SCRATCH_BASE, `${label}.lock`);
    fs.writeFileSync(lockPath, lockText.replaceAll(chrRow.binary_sha256, createHash('sha256').update(script).digest('hex')));
    await assert.rejects(() => launch('chromium', { lockPath, executablePathOverride: fakeBin, versionTimeoutMs }), expected, label);
  }
});

test('open_accepts_file_urls_only', async () => {
  const sess = await launch('chromium', { runnerMode: 'off' });
  try {
    await assert.rejects(() => sess.open('http://example.com/'), /file:\/\/ URLs only/);
    await assert.rejects(() => sess.open('https://example.com/'), /file:\/\/ URLs only/);
  } finally {
    await sess.close();
  }
});

test('off_runner_cannot_get_loopback', async () => {
  await assert.rejects(
    () => launch('chromium', { network: 'loopback', runnerMode: 'off' }),
    /off-mode runner/
  );
});

test('isolation_skipped_reports_unavailable', async () => {
  const events = [];
  const sess = await launch('firefox', {
    runnerMode: 'off',
    skipHostIsolation: true,
    onLog: (ev) => events.push(ev),
  });
  try {
    assert.equal(sess.meta.host_isolation, 'unavailable');
    assert.equal(events[0].host_isolation, 'unavailable');
  } finally {
    await sess.close();
  }
  assert.equal(events.length, 2);
  assert.equal(events[0].event, 'browser_launch');
  assert.equal(events[1].event, 'browser_close');
  assert.match(events[0].lock_digest, /^(blake3|sha256):[0-9a-f]{64}$/);
});

test('selftest_ready_both_browsers_and_pixels', async () => {
  for (const name of ['chromium', 'firefox']) {
    const events = [];
    const sess = await launch(name, { runnerMode: 'off', onLog: (e) => events.push(e) });
    try {
      await sess.open(fixtureUrl('selftest.html'));
      const ready = await sess.evaluate('window.__frobViewerTest');
      assert.equal(ready.ready, true, `${name} selftest must set ready=true`);
      assert.deepEqual(sess.requestLog(), [], `${name} selftest must attempt zero requests`);
      assert.deepEqual(sess.consoleErrors(), [], `${name} selftest must have zero console errors`);

      // Centroid at (64, 64) inside triangle: vec4(1.0, 0.25, 0.125, 1.0) -> (255, 64, 32, 255).
      const center = await sess.pixels({ x: 64, y: 64, width: 1, height: 1 });
      assert.equal(center.length, 4);
      assert.ok(center[0] >= 250 && Math.abs(center[1] - 64) <= 2 && Math.abs(center[2] - 32) <= 2 && center[3] === 255,
        `${name} center pixel mismatch: ${Array.from(center)}`);

      // Top-left corner (4, 4) clear color: RGBA(16, 32, 48, 255).
      const corner = await sess.pixels({ x: 4, y: 4, width: 1, height: 1 });
      assert.deepEqual(Array.from(corner), [16, 32, 48, 255], `${name} corner clear pixel mismatch`);
    } finally {
      await sess.close();
    }
    assert.equal(events.length, 2, `${name} must emit launch + close NDJSON lines`);
    assert.equal(events[1].requests_attempted, 0);
    assert.equal(events[1].console_errors, 0);
  }
});

test('pixel_dump_repeatable', async () => {
  for (const name of ['chromium', 'firefox']) {
    const dumps = [];
    for (let i = 0; i < 2; i++) {
      const sess = await launch(name, { runnerMode: 'off' });
      try {
        await sess.open(fixtureUrl('selftest.html'));
        const rect = await sess.pixels({ x: 48, y: 48, width: 32, height: 32 });
        dumps.push(Buffer.from(rect));
      } finally {
        await sess.close();
      }
    }
    assert.ok(dumps[0].equals(dumps[1]), `${name}: repeated software WebGL2 pixel dumps must be byte-identical`);
  }
});

test('request_log_catches_fetch', async () => {
  for (const name of ['chromium', 'firefox']) {
    const sess = await launch(name, { runnerMode: 'off' });
    try {
      await sess.open(fixtureUrl('fetches.html'));
      const reqs = sess.requestLog().map((r) => r.url);
      assert.ok(reqs.some((u) => u.includes('telemetry-leak')), `${name} must log attempted fetch: ${JSON.stringify(reqs)}`);
      assert.ok(reqs.some((u) => u.includes('pixel.png')), `${name} must log attempted img: ${JSON.stringify(reqs)}`);
    } finally {
      await sess.close();
    }
  }
});

test('console_errors_are_read', async () => {
  for (const name of ['chromium', 'firefox']) {
    const sess = await launch(name, { runnerMode: 'off' });
    try {
      await sess.open(fixtureUrl('throws.html'));
      const errs = sess.consoleErrors();
      assert.ok(errs.some((e) => e.includes('planted-console-error-n32b-44')),
        `${name} must capture console error, got: ${JSON.stringify(errs)}`);
    } finally {
      await sess.close();
    }
  }
});

test('loopback_mode_reaches_loopback_only', async () => {
  const srvScript = path.join(SCRATCH_BASE, 'loopback_srv.mjs');
  fs.writeFileSync(srvScript, `
import http from 'node:http';
const s = http.createServer((req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/plain', 'Access-Control-Allow-Origin': '*' });
  res.end('loopback-ok-n32b-44');
});
s.listen(0, '127.0.0.1', () => {
  console.log('PORT:' + s.address().port);
});
setTimeout(() => process.exit(0), 20000);
`);

  const srvChild = isolatedLoopback(process.execPath, [srvScript]);
  const port = await new Promise((resolve, reject) => {
    let buf = '';
    const t = setTimeout(() => reject(new Error(`loopback server timeout: ${buf}`)), 5000);
    srvChild.stdout.on('data', (d) => {
      buf += d.toString();
      const m = buf.match(/PORT:(\d+)/);
      if (m) { clearTimeout(t); resolve(Number(m[1])); }
    });
    srvChild.on('error', reject);
  });

  try {
    const localUrl = `http://127.0.0.1:${port}/ping`;
    // 1. In loopback mode, loopback succeeds and remote fails.
    const sessLoop = await launch('chromium', { network: 'loopback', runnerMode: 'loopback', loopbackPeer: srvChild });
    try {
      await sessLoop.open(fixtureUrl('loopback.html', `?local=${encodeURIComponent(localUrl)}`));
      const res = await sessLoop.evaluate('window.__loopbackDone');
      assert.equal(res.localOk, true, `expected loopback fetch to succeed: ${JSON.stringify(res)}`);
      assert.equal(res.localText, 'loopback-ok-n32b-44');
      assert.equal(res.remoteOk, false);
    } finally {
      await sessLoop.close();
    }

    // 2. In off mode, even the loopback request fails.
    const sessOff = await launch('chromium', { network: 'off', runnerMode: 'off' });
    try {
      await sessOff.open(fixtureUrl('loopback.html', `?local=${encodeURIComponent(localUrl)}`));
      const resOff = await sessOff.evaluate('window.__loopbackDone');
      assert.equal(resOff.localOk, false, `expected off mode to block loopback fetch: ${JSON.stringify(resOff)}`);
      assert.equal(resOff.remoteOk, false);
    } finally {
      await sessOff.close();
    }
  } finally {
    try { srvChild.kill('SIGTERM'); } catch {}
  }
});

export async function runAll(filter = '') {
  let passed = 0;
  for (const t of tests) {
    if (filter && !t.name.includes(filter)) continue;
    const t0 = Date.now();
    await t.fn();
    passed += 1;
    console.log(`PASS ${t.name} (${Date.now() - t0}ms)`);
  }
  console.log(`viewer_tests_lane: ${passed} passed, 0 failed`);
  return passed;
}
