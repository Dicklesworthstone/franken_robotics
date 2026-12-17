// Offline replay of the 2026-12-12 paired study. These are unmodified,
// compressed simulator inputs from the planar service and wet-floor runs.
// The reports are the inputs to --merge. No browser or checkpoint is needed.
import assert from 'node:assert/strict';
import {execFileSync, spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {existsSync, mkdtempSync, readFileSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {fileURLToPath} from 'node:url';
import {gunzipSync} from 'node:zlib';

function unpack(dir, file, sha256) {
  const input = gunzipSync(readFileSync(new URL('../../fixtures/wm/kitchen/' + file + '.gz', import.meta.url)));
  assert.equal(createHash('sha256').update(input).digest('hex'), sha256, file);
  const path = join(dir, file);
  writeFileSync(path, input, {flag: 'wx'});
  return path;
}

function refused(script, args, cause) {
  const result = spawnSync(process.execPath, [script, ...args], {encoding: 'utf8', timeout: 15000});
  assert.ifError(result.error);
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stderr, cause);
}

const lines = path => readFileSync(path, 'utf8').trimEnd().split('\n').map(line => JSON.parse(line));

test('the clearance CLI scores every recorded service window and rejects truncated input', () => {
  const dir = mkdtempSync(join(process.env.BIG_SCRATCH || tmpdir(), 'service-replay-'));
  const script = fileURLToPath(new URL('./capsule_clearance_gate.mjs', import.meta.url));
  const service = unpack(dir, 'a3-service-planar-600s.jsonl',
    'efba9cd13ee50c81b8031595ba4c058f8c88d3b7d03350787dda8d1fc991b195');
  const out = join(dir, 'gate.json'), log = join(dir, 'windows.jsonl');
  const truncated = join(dir, 'truncated.jsonl');
  writeFileSync(truncated, readFileSync(service).subarray(0, 1024));
  refused(script, ['--service', truncated, '--out', out, '--log', log], /SyntaxError/);
  assert.ok(!existsSync(out) && !existsSync(log), 'malformed input published partial evidence');

  const stdout = execFileSync(process.execPath, [script, '--service', service, '--out', out, '--log', log],
    {encoding: 'utf8', timeout: 15000});
  const report = JSON.parse(readFileSync(out, 'utf8')), rows = lines(log);
  assert.equal(report.reality, 'no-claim');
  assert.equal(report.decision, 'adopt posed solids');
  assert.deepEqual(JSON.parse(stdout).overall, report.overall);
  assert.equal(report.overall.readings, 12555);
  assert.equal(rows.length, 12402);
  assert.equal(report.overall.windows, rows.length);
  assert.deepEqual(report.per_robot.map(r => [r.robot, r.windows]),
    [['optimus-01', 4134], ['g1-01', 4134], ['quad-arm-01', 4134]]);

  // Recompute from the original 8 Hz streams, independently of the CLI.
  // This capture has no gaps. Each window spans the nearest 51 intervals.
  const readings = lines(service);
  let cursor = 0, changes = 0;
  for (const {robot, windows} of report.per_robot) {
    const stream = readings.filter(r => r.id === robot);
    assert.equal(stream.length, windows + 51, robot);
    for (let i = 0; i < windows; i++) {
      const row = rows[cursor++], where = robot + ' window ' + i;
      assert.equal(row.robot, robot, where);
      assert.equal(row.t, stream[i].t, where);
      for (const key of ['disc', 'posed']) {
        let minimum = Infinity, near = false;
        for (let j = i; j <= i + 51; j++) {
          const sample = stream[j][key];
          minimum = Math.min(minimum, sample.clearance_m);
          if (sample.ttc_s > 0 && sample.ttc_s < 0.5 && sample.ttc_speed_mps >= 0.15) near = true;
        }
        assert.equal(row[key].min_clearance_m, minimum, where + ' ' + key + ' clearance');
        assert.equal(row[key].near_miss, near, where + ' ' + key + ' near miss');
      }
      const bin = value => [0.15, 0.30, 0.60].filter(edge => value >= edge).length;
      const changed = bin(row.disc.min_clearance_m) !== bin(row.posed.min_clearance_m);
      const nearChanged = row.disc.near_miss !== row.posed.near_miss;
      assert.equal(row.bin_changed, changed, where);
      assert.equal(row.near_miss_changed, nearChanged, where);
      if (changed || nearChanged) changes++;
    }
  }
  assert.equal(changes, 2361);
  assert.equal(report.overall.any_changed, changes / rows.length);
});

test('the study CLI merges measured wet-floor batches and refuses double counting', () => {
  const dir = mkdtempSync(join(process.env.BIG_SCRATCH || tmpdir(), 'study-replay-'));
  const script = fileURLToPath(new URL('./evaluate_camera_policy.mjs', import.meta.url));
  const first = unpack(dir, 'planar-wet_floor.json',
    '3c14610afc0f83eb1ebf27f6fc83da80d25428f65c03a5023480fcf59fdfb86c');
  const rest = unpack(dir, 'planar-wet_floor-b0.json',
    '751670fe30ba94c39de8d0c38501a502009a6c92187e62fc1417afc1ab8a85dc');
  const out = join(dir, 'merged.json');
  const merge = (...files) => files.flatMap(file => ['--merge', file]).concat('--out', out);
  const stdout = execFileSync(process.execPath, [script, ...merge(rest, first)], {timeout: 15000, encoding: 'utf8'});
  const published = readFileSync(out, 'utf8'), report = JSON.parse(published);
  assert.equal(report.reality, 'no-claim');
  assert.deepEqual(report.pairs.map(p => p.seed), Array.from({length: 16}, (_, i) => i + 1));
  assert.deepEqual(report.exclusions.map(p => p.seed), [6, 12, 15, 16]);
  const summary = report.summary.wet_floor;
  assert.deepEqual([summary.pairs, summary.included, summary.excluded], [16, 12, 4]);
  const measured = [first, rest].flatMap(file => JSON.parse(readFileSync(file, 'utf8')).pairs)
    .filter(p => p.status === 'included').map(({arms}) =>
      arms.apply.metrics.min_clearance_m - arms.observe.metrics.min_clearance_m);
  const clearance = summary.contrasts.apply_minus_observe.min_clearance_m;
  assert.equal(clearance.n, measured.length);
  assert.equal(clearance.mean, measured.reduce((a, b) => a + b, 0) / measured.length);
  assert.deepEqual([clearance.sign.positive, clearance.sign.negative], [11, 1]);
  assert.equal(report.falsifier.every_group_sized, false);
  assert.equal(report.falsifier.scope, 'descriptive');
  assert.equal(report.verification.status, 'summary-only');
  assert.deepEqual(report.falsifier.required_groups, ['none', 'wet_floor', 'speedrack_aisle']);
  assert.deepEqual(report.falsifier.seen_groups, ['wet_floor']);
  assert.deepEqual(report.falsifier.first_ineligible, {hazard: 'none', seed: 1, metric: 'min_clearance_m', status: 'absent'});
  assert.deepEqual(summary.coverage.excluded_seeds, [6, 12, 15, 16]);
  assert.deepEqual(report.falsifier.detected, []);
  assert.ok(report.falsifier.descriptive.some(d => d.metric === 'min_clearance_m' && d.mean === clearance.mean));
  assert.deepEqual(JSON.parse(stdout).falsifier, report.falsifier);
  assert.deepEqual(JSON.parse(stdout).summary.wet_floor.contrasts.apply_minus_observe.min_clearance_m.ci, clearance.ci);
  const ordered = join(dir, 'ordered.json');
  execFileSync(process.execPath, [script, '--merge', first, '--merge', rest, '--out', ordered], {timeout: 15000});
  assert.deepEqual(JSON.parse(readFileSync(ordered, 'utf8')), report);
  const replay = join(dir, 'replay.json');
  execFileSync(process.execPath, [script, '--merge', ordered, '--out', replay], {timeout: 15000});
  assert.deepEqual(JSON.parse(readFileSync(replay, 'utf8')), report);
  refused(script, merge(first, rest, first), /pair wet_floor\/1 appears in two batches/);
  assert.equal(readFileSync(out, 'utf8'), published, 'failed merge changed the prior report');
});
