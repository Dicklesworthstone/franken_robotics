import assert from 'node:assert/strict';
import test from 'node:test';
import {ADOPT_AT, bin, gate, nearMiss, windows} from './capsule_clearance_gate.mjs';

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
