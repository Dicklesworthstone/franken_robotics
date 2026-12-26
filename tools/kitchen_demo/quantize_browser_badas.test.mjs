import assert from 'node:assert/strict';
import {fileURLToPath} from 'node:url';
import test from 'node:test';
import {
  f16ToF32,
  f32ToF16,
  packMatrix,
  packMatrixQ4A64,
  packMatrixQ5A64,
  packMatrixQ6A128,
  packMatrixQ7A128,
  quantizeCheckpoint,
  quantizeWgslCheckpoint,
} from './quantize_browser_badas.mjs';
import {checkPatrol, compareMotion, comparePredictions} from './verify_badas_quantization.mjs';
import {checkEncoder} from '../../web/static/kitchen/badas_encoder.mjs';
import {
  WGSL_SCHEMA,
  buildRopeTables,
  checkWgslManifest,
  layerPackedBytes,
} from '../../web/static/kitchen/badas_wgsl_engine.mjs';
import {validateManifest} from '../../web/static/kitchen/badas_webgpu_worker.mjs';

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
  await assert.rejects(quantizeWgslCheckpoint(unrelated, undefined, {bits: 7}), /pinned FP32/);
});

for (const {bits, block, wordsPerGroup, pack} of [
  {bits: 4, block: 64, wordsPerGroup: 9, pack: packMatrixQ4A64},
  {bits: 5, block: 64, wordsPerGroup: 11, pack: packMatrixQ5A64},
  {bits: 6, block: 128, wordsPerGroup: 25, pack: packMatrixQ6A128},
  {bits: 7, block: 128, wordsPerGroup: 29, pack: packMatrixQ7A128},
]) {
  test(`WGSL Q${bits}A${block} K-axis asymmetric packer roundtrips within half a step`, () => {
    const K = block * 2, N = 3;
    const W = new Float32Array(K * N);
    for (let k = 0; k < K; k++) {
      W[k * N + 0] = Math.cos(k / 5) * 0.4 - 0.15;
      W[k * N + 1] = 0; // all-zero column
      W[k * N + 2] = Math.sin(k / 3) * 1.2 + 0.35;
    }
    const packed = pack(W, K, N);
    assert.equal(packed.length, N * (K / block) * wordsPerGroup * 4);
    assert.deepEqual(pack(W, K, N), packed);
    const u32 = new Uint32Array(packed.buffer, packed.byteOffset, packed.byteLength / 4);
    const mask = (1 << bits) - 1;
    const G = K / block;
    for (let n = 0; n < N; n++) {
      for (let g = 0; g < G; g++) {
        const base = (n * G + g) * wordsPerGroup;
        const header = u32[base];
        const mn = f16ToF32(header & 0xffff);
        const sc = f16ToF32(header >>> 16);
        if (n === 1) {
          assert.equal(mn, 0);
          assert.equal(sc, 0);
        }
        const rawBytes = new Uint8Array(packed.buffer, packed.byteOffset + (base + 1) * 4, (wordsPerGroup - 1) * 4);
        for (let i = 0; i < block; i++) {
          let code = 0;
          const bitStart = i * bits;
          for (let b = 0; b < bits; b++) {
            const bit = bitStart + b;
            code |= ((rawBytes[bit >>> 3] >>> (bit & 7)) & 1) << b;
          }
          assert.ok(code >= 0 && code <= mask);
          const recon = mn + code * sc;
          const orig = W[(g * block + i) * N + n];
          const tol = sc > 0 ? sc * 0.501 + 1e-4 : 1e-6;
          assert.ok(Math.abs(recon - orig) <= tol, `n=${n} g=${g} i=${i} err=${Math.abs(recon - orig)} tol=${tol}`);
        }
      }
    }
    assert.throws(() => pack(new Float32Array(K * N).fill(NaN), K, N), /Nonfinite/);
    assert.throws(() => pack(new Float32Array((K - 1) * N), K - 1, N));
  });
}

test('frob.badas.webgpu/3 manifest validation and 3D RoPE table invariants', () => {
  const layerBytes = layerPackedBytes(7);
  const sha = 'a'.repeat(64);
  const graph = bytes => ({bytes, sha256: sha, parts: [{url: 'x.0.bin', bytes}]});
  const graphs = {
    'stem.onnx': graph(2_180_000),
    'heads.onnx': graph(15_920_000),
    ...Object.fromEntries(Array.from({length: 40}, (_, i) => ['layer-' + i, graph(layerBytes)])),
  };
  const manifest = {
    schema: WGSL_SCHEMA,
    model_id: 'empiricearth/badas-3.0@3.10.0',
    checkpoint_sha256: 'ef0e12517cbea460e644e8aa6153f52923306b1cc7651fc74ed5551688c011c7',
    source_sha256: '18889600c80a136f3fc54ce32e39c4151d37d20e89d4ffb3ae6c7dc9330320d6',
    precision: 'wgsl-q7a128-f32',
    bits: 7,
    block: 128,
    graphs,
  };
  assert.deepEqual(checkWgslManifest(manifest), {bits: 7, block: 128});
  assert.equal(validateManifest(manifest).schema, WGSL_SCHEMA);
  for (const mutate of [
    m => { m.bits = 8; },
    m => { m.block = 64; },
    m => { m.precision = 'q7-f32'; },
    m => { m.graphs['layer-39'].bytes--; },
    m => { m.source_sha256 = '0'.repeat(64); },
  ]) {
    const bad = structuredClone(manifest);
    mutate(bad);
    assert.throws(() => validateManifest(bad));
  }
  assert.equal(f16ToF32(f32ToF16(0)), 0);
  assert.ok(Math.abs(f16ToF32(f32ToF16(-0.125)) + 0.125) < 1e-6);
  // Every representable finite FP16 bit pattern (all normals and subnormals, both signs)
  // must round-trip losslessly, and mantissa-carry rounding on odd exponent binades and
  // overflow saturation must carry rather than drop the exponent bit.
  for (let h = 0; h <= 0xffff; h++) {
    const exp = (h >>> 10) & 0x1f;
    const frac = h & 0x3ff;
    if (exp === 31) {
      if (frac === 0) assert.equal(f32ToF16(f16ToF32(h)), h);
      else assert.equal((f32ToF16(f16ToF32(h)) & 0x7c00), 0x7c00);
      continue;
    }
    assert.equal(f32ToF16(f16ToF32(h)), h, `fp16 roundtrip 0x${h.toString(16)}`);
  }
  assert.equal(f16ToF32(f32ToF16(1.9999)), 2);
  assert.equal(f16ToF32(f32ToF16(-0.4999)), -0.5);
  assert.equal(f16ToF32(f32ToF16(0.007812)), 0.0078125);
  assert.equal(f16ToF32(f32ToF16(65520)), 65504);
  assert.equal(f16ToF32(f32ToF16(2 ** -15)), 2 ** -15);
  assert.equal(f16ToF32(f32ToF16(2 ** -14 - 2 ** -25)), 2 ** -14);
  assert.equal(f16ToF32(f32ToF16(2 ** -25)), 2 ** -24);
  assert.equal(f16ToF32(f32ToF16(2 ** -26)), 0);
  const {cos, sin} = buildRopeTables();
  assert.equal(cos.length, 2048 * 64);
  for (let i = 0; i < 64; i++) {
    assert.equal(cos[i], 1);
    assert.equal(sin[i], 0);
  }
  for (let tok = 0; tok < 2048; tok += 137) {
    for (let d = 60; d < 64; d++) {
      assert.equal(cos[tok * 64 + d], 1);
      assert.equal(sin[tok * 64 + d], 0);
    }
    for (let d = 0; d < 60; d++) {
      const c = cos[tok * 64 + d], s = sin[tok * 64 + d];
      assert.ok(Math.abs(c * c + s * s - 1) < 1e-5);
    }
  }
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
