import assert from 'node:assert/strict';
import {fileURLToPath} from 'node:url';
import test from 'node:test';
import {packMatrix, quantizeCheckpoint} from './quantize_browser_badas.mjs';
import {checkPatrol, compareMotion, comparePredictions} from './verify_badas_quantization.mjs';
import {checkEncoder} from '../../web/static/kitchen/badas_encoder.mjs';

// An independent bit-at-a-time reader also covers codes spanning byte
// and word boundaries. Include an all-zero block between nonzero blocks.
for (const bits of [4, 6, 7, 8]) for (const block of [64, 128]) {
  test(`q${bits} groups of ${block} reconstruct signed weights within half a step using independent scales`, () => {
    const x = Float32Array.from({length: block * 3}, (_, i) =>
      i < block ? Math.cos(i / 3) : i < 2 * block ? 0 : Math.sin(i) * 72);
    const bytes = packMatrix(x, bits, block);
    const stride = 4 + block * bits / 8;
    assert.equal(bytes.length, 3 * stride);
    for (let i = 0; i < x.length; i++) {
      const offset = Math.floor(i / block) * stride;
      const scale = bytes.readFloatLE(offset);
      const start = (i % block) * bits;
      let code = 0;
      for (let j = 0; j < bits; j++) {
        const bit = start + j;
        code += ((bytes[offset + 4 + Math.floor(bit / 8)] >> (bit % 8)) & 1) << j;
      }
      const q = code - (1 << (bits - 1));
      assert.ok(Math.abs(q * scale - x[i]) <= scale * 0.50001, 'weight ' + i);
      if (offset === stride) {
        assert.equal(scale, 0);
        assert.equal(q, 0);
      }
    }
    assert.deepEqual(packMatrix(x, bits, block), bytes);
  });
}

test('reject bad encoder weights and an unknown source before writing output', async () => {
  for (const values of [[], new Float32Array(63), new Float32Array(64).fill(Infinity), new Float32Array(64).fill(NaN)])
    assert.throws(() => packMatrix(values, 6));
  assert.throws(() => packMatrix(new Float32Array(64), 5));
  assert.throws(() => checkEncoder({block: 64, layout: [], precision: 'q8'}), /layout/);
  const unrelated = fileURLToPath(new URL('../../web/media/share/', import.meta.url));
  await assert.rejects(quantizeCheckpoint(unrelated, undefined, {bits: 6}), /pinned FP32/);
});

function prediction() {
  return {
    model_id: 'empiricearth/badas-3.0@3.10.0', model_source: 'badas3-webgpu',
    clip_blake3: 'a'.repeat(64), speed_source: 'sensor', speed_mps: 1, capture_time_s: 1.875,
    trajectory_best_mode: 0, trajectory_mode_probs: [0.6, 0.4, 0, 0, 0, 0],
    trajectory_xy: Array.from({length: 6}, (_, i) => Array.from({length: 64}, (_, j) => [i, j])),
    control_dt_s: 0.1,
    control_plan: Array.from({length: 64}, () => ({accel_mps2: 0, steering_rad: 0, target_speed_mps: 1})),
    collision_risk: 0.1, visual_speed_mps: 0.5,
  };
}

test('the patrol score requires every planned window once on the same world', () => {
  const plan = {arms: [{name: 'observe', windows_per_robot: 2}], robots: [{robot_id: 'eye'}],
    seeds: [3, 7], stride_s: 8.5};
  const runs = plan.seeds.map(seed => [0, 1].map(i => ({
    rgb: seed + '/' + i,
    identity: {robot_id: 'eye', generation: 1, world_build: 1, patrol_seed: seed, capture_time_s: 3.875 + i * 8.5,
      active_hazards: [], world_sha256: 'a'.repeat(64), patrol_family_sha256: 'b'.repeat(64), fixture_geometry: 'cad-twins'},
  })));
  checkPatrol(plan, runs);
  assert.throws(() => checkPatrol(plan, [runs[0]]));
  assert.throws(() => checkPatrol(plan, [runs[0], runs[0]]), /Repeated or unplanned/);
  assert.throws(() => checkPatrol(plan, [runs[0], runs[1].slice(1)]));
  assert.throws(() => checkPatrol(plan, [runs[0], runs[1].slice().reverse()]), /stride/);
  for (const change of [{world_sha256: 'c'.repeat(64)}, {patrol_family_sha256: 'd'.repeat(64)},
    {active_hazards: ['wet_floor']}, {world_build: 2}, {generation: 2}, {robot_id: 'other'}, {patrol_seed: 9}]) {
    const altered = structuredClone(runs);
    Object.assign(altered[1][1].identity, change);
    assert.throws(() => checkPatrol(plan, altered));
  }
  runs[0][0].rgb = runs[1][1].rgb;
  assert.throws(() => checkPatrol(plan, runs), /Repeated patrol pixels/);
});

test('motion error uses the selected 64-step path, including a zero-error reference', () => {
  const r = prediction(), p = prediction();
  const truth = [{xy: structuredClone(r.trajectory_xy[0]), twist: r.trajectory_xy[2], stratum: 'straight'}];
  const compare = () => compareMotion([r], [p], truth);
  assert.equal(compare().withinFivePercent, true);
  assert.deepEqual(compare().constantBodyTwist, {meanErrorM: 2, finalErrorM: 2});
  assert.deepEqual(compare().motionCounts, {straight: 1});
  p.trajectory_best_mode = 1;
  assert.equal(compare().withinFivePercent, false);
  assert.deepEqual(compare().compact, {meanErrorM: 1, finalErrorM: 1});
  r.trajectory_best_mode = 1;
  p.trajectory_xy[1][63][0] += 3.2;
  assert.equal(compare().compact.meanErrorM, 1.05);
  assert.equal(compare().withinFivePercent, true);
  p.trajectory_xy[1][0][0] += 0.1;
  assert.equal(compare().withinFivePercent, false);
  truth[0].xy.pop();
  assert.throws(compare);
});

test('the comparison requires both decisions on each identical clip and reports path drift', () => {
  const reference = Array.from({length: 20}, prediction);
  const results = structuredClone(reference);
  assert.equal(comparePredictions(reference, results).decisionAgreement, 1);
  for (const invalid of [{precision: 'q7-f32'}, {precision: 'fp32', manifest_sha256: 'c'.repeat(64)}])
    assert.throws(() => comparePredictions([{...prediction(), ...invalid}], [prediction()]));
  results[0].trajectory_best_mode = 1;
  results[0].trajectory_mode_probs = [0.4, 0.6, 0, 0, 0, 0];
  assert.equal(comparePredictions(reference, results).decisionAgreement, 0.95);
  results[1].collision_risk = 0.35;
  results[2].control_plan[63] = {accel_mps2: -1, steering_rad: 0.125, target_speed_mps: 0.5};
  const summary = comparePredictions(reference, results);
  assert.equal(summary.modeAgreement, 0.95);
  assert.equal(summary.riskDecisionAgreement, 0.95);
  assert.equal(summary.decisionAgreement, 0.9);
  assert.equal(summary.selectedPathMeanDistanceM, 0.05);
  assert.equal(summary.worstClipMeanDistanceM, 1);
  assert.equal(summary.accelerationMAE_mps2, 1 / 1280);
  assert.equal(summary.steeringMAE_rad, 0.125 / 1280);
  assert.equal(summary.targetSpeedMAE_mps, 0.5 / 1280);
  assert.equal(summary.slowdownAgreement, 1279 / 1280);
  for (const broken of [{clip_blake3: 'b'.repeat(64)}, {speed_mps: 2}, {capture_time_s: 0},
      {control_dt_s: 0.2}, {control_plan: []},
      {visual_speed_mps: NaN}, {trajectory_best_mode: 5}, {trajectory_xy: []}, {model_source: 'synthetic'}]) {
    assert.throws(() => comparePredictions([prediction()], [{...prediction(), ...broken}]));
  }
});

test('high risk visual braking can change even when both models select the same path and risk band', () => {
  const reference = {...prediction(), collision_risk: 0.7};
  const compact = structuredClone(reference);
  compact.control_plan[63].accel_mps2 = 0.01;
  const summary = comparePredictions([reference], [compact]);
  assert.equal(summary.decisionAgreement, 1);
  assert.equal(summary.slowdownAgreement, 1);
  assert.equal(summary.referenceBrakeSteps, 64);
  assert.equal(summary.visualBrakeAgreement, 63 / 64);
  assert.deepEqual(summary.brakeChanges, [{clip: 1, step: 63, change: 'missed',
    referenceAccel: 0, compactAccel: 0.01, referenceRisk: 0.7, compactRisk: 0.7}]);
  const reverse = comparePredictions([compact], [reference]);
  assert.equal(reverse.referenceBrakeSteps, 63);
  assert.equal(reverse.brakeChanges[0].change, 'added');
  compact.collision_risk = reference.collision_risk = 0.65;
  assert.equal(comparePredictions([reference], [compact]).referenceBrakeSteps, 0);
  assert.deepEqual(comparePredictions([reference], [compact]).brakeChanges, []);
});
