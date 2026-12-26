import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdtempSync, readFileSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {fileURLToPath} from 'node:url';
import {ADOPT_AT, bin, gate, nearMiss, tally, windows} from './capsule_clearance_gate.mjs';

const model = (clearance, ttc = null, speed = null) => ({clearance_m: clearance, ttc_s: ttc, ttc_speed_mps: speed});
const reading = (i, disc, posed) => ({t: i * 0.125, disc, posed});

test('bins and the near-miss rule follow the label spec', () => {
  assert.deepEqual([0.149, 0.15, 0.299, 0.3, 0.599, 0.6].map(bin), [0, 1, 1, 2, 2, 3]);
  assert.equal(nearMiss(model(0.1, 0.4, 0.2)), true);
  assert.equal(nearMiss(model(0.1, 0.4, 0.1)), false); // docking speed
  assert.equal(nearMiss(model(0.1, 0.6, 0.5)), false); // too far in time
  assert.equal(nearMiss(model(0.1, 0, 0.5)), false); // already touching: not above 0 s
  assert.equal(nearMiss(model(0.1)), false);
});

test('a label window takes the least clearance and any near miss over its 6.4 s horizon', () => {
  // 120 readings: the disc always 0.5 m away; the posed body reaches to 0.25 m from reading 60 on.
  const readings = Array.from({length: 120}, (_, i) => reading(i, model(0.5), model(i < 60 ? 0.5 : 0.25)));
  const w = windows(readings);
  assert.equal(w.length, 120 - 51);
  // Windows starting at reading 9 or later see reading 60 within 51 readings.
  assert.equal(w.filter(x => x.bin_changed).length, 69 - 9);
  assert.equal(w.filter(x => x.near_miss_changed).length, 0);
  // A gap in the readings breaks every horizon across it.
  const gapped = readings.map((r, i) => (i >= 70 ? {...r, t: r.t + 1} : r));
  assert(windows(gapped).length < w.length);
});

test('the gate adopts posed solids only when at least 10 % of windows change', () => {
  const steady = Array.from({length: 200}, (_, i) => reading(i, model(0.5), model(0.45)));
  const keep = gate([{source: 's', scenario: 'patrol-planar', robot: 'optimus-01', archetype: 'optimus', readings: steady}]);
  assert.equal(keep.overall.any_changed, 0);
  assert.equal(keep.decision, 'keep discs');
  assert(Math.abs(keep.overall.clearance_bias_m.median + 0.05) < 1e-12);
  // A near miss the posed arm adds in a fifth of the readings changes many windows' assignment.
  const reach = Array.from({length: 200}, (_, i) => reading(i, model(0.5), i % 40 < 8 ? model(0.2, 0.3, 0.3) : model(0.45)));
  const adopt = gate([{source: 's', scenario: 'service-world', robot: 'g1-01', archetype: 'g1', readings: reach}]);
  assert(adopt.overall.near_miss_changed >= ADOPT_AT);
  assert.equal(adopt.decision, 'adopt posed solids');
  assert.deepEqual(Object.keys(adopt.scenarios), ['service-world']);
  assert.equal(gate([]).decision, 'not evaluated');
});

test('the CLI logs exactly the scored windows across batches, gaps and robot boundaries', () => {
  const dir = mkdtempSync(join(process.env.BIG_SCRATCH || tmpdir(), 'clearance-'));
  const service = join(dir, 'service.jsonl'), log = join(dir, 'windows.jsonl'), out = join(dir, 'gate.json');
  const frames = [];
  for (let i = 0; i < 640; i++) {
    for (const id of ['a', 'b']) {
      if (id === 'b' && i === 305) continue;
      const posed = id === 'a' && i >= 563 ? model(.1, .3, .2) : model(.4);
      frames.push({id, physics: 'world', ...reading(i, model(.5), posed)});
    }
  }
  writeFileSync(service, frames.map(row => JSON.stringify(row)).join('\n') + '\n');
  execFileSync(process.execPath, [fileURLToPath(new URL('./capsule_clearance_gate.mjs', import.meta.url)),
    '--service', service, '--log', log, '--out', out], {stdio: ['ignore', 'pipe', 'inherit']});
  const lines = readFileSync(log, 'utf8').split('\n');
  assert.equal(lines.pop(), '');
  const rows = lines.map(line => JSON.parse(line)), report = JSON.parse(readFileSync(out, 'utf8'));
  assert.equal(rows.length, 589 + 537);
  assert.equal(report.overall.windows, rows.length);
  assert.deepEqual(report.per_robot.map(r => [r.robot, r.windows]), [['a', 589], ['b', 537]]);
  for (const [index, row] of rows.entries()) {
    assert.equal(row.source, service);
    assert.equal(row.scenario, 'service-world');
    const first = index < 589, offset = first ? index : index - 589;
    assert.equal(row.robot, first ? 'a' : 'b');
    assert.equal(row.t, (offset + (!first && offset >= 254 ? 52 : 0)) * .125);
    const changed = first && offset >= 512;
    assert.equal(row.bin_changed, changed);
    assert.equal(row.near_miss_changed, changed);
    assert.equal(row.posed.min_clearance_m, changed ? .1 : .4);
  }
  assert.equal(report.overall.any_changed, 77 / rows.length);
});

test('windows rejects duplicate+skip cancellations and backward resets, and tally handles 150k readings without stack overflow', () => {
  // Duplicate timestamp at index 20 paired with a 0.25 s skip at index 30 keeps endpoint span exact (51 * 0.125 s),
  // but the internal discontinuity must break every window spanning indices 20..30.
  const readings = Array.from({length: 60}, (_, i) => {
    const t = i < 20 ? i * 0.125 : i === 20 ? 19 * 0.125 : i < 30 ? (i - 1) * 0.125 : i * 0.125;
    return {t, disc: model(0.5), posed: model(0.4)};
  });
  assert.equal(windows(readings).length, 0);

  // Backward timestamp reset followed by forward jump must also produce zero windows across the reset.
  const resetReadings = Array.from({length: 60}, (_, i) => {
    const t = i < 25 ? i * 0.125 : i === 25 ? 0 : i * 0.125;
    return {t, disc: model(0.5), posed: model(0.4)};
  });
  assert.equal(windows(resetReadings).length, 0);

  // 150,000 readings would overflow V8's argument stack under Math.min(...bias).
  const many = Array.from({length: 150_000}, (_, i) => ({t: i * 0.125, disc: model(0.5), posed: model(i === 123_456 ? 0.1 : 0.45)}));
  const summary = tally([], many);
  assert.equal(summary.readings, 150_000);
  assert(Math.abs(summary.clearance_bias_m.min + 0.4) < 1e-12);
});
