import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  createCrewScheduler,
  decodeHeads,
  clipBlake3,
  validateManifest,
} from '../../web/static/kitchen/badas_webgpu_worker.mjs';
import { encodeClip } from './badas_pipe.mjs';

const rgb = Buffer.alloc(256 * 256 * 3, 37);
const b64 = rgb.toString('base64');
const track = (id, generation = 1) => ({ type: 'crew_track', robot_id: id, generation });
const frame = (id, seq, generation = 1) => ({
  type: 'crew_fpv',
  robot_id: id,
  generation,
  frame_seq: seq,
  capture_time_s: seq / 8,
  exposure_tick: seq * 4,
  sensor_speed_mps: 0.375,
  width: 256,
  height: 256,
  rgb_base64: b64,
});
const nextTurn = () => new Promise((resolve) => setTimeout(resolve, 0));

test('the digest input is byte-identical to the native replay clip including its NPY header', () => {
  const data = [];
  const testCollector = {
    create() {
      return {
        update(bytes) {
          data.push(bytes);
          return this;
        },
        digest() {
          return new Uint8Array(32);
        },
      };
    },
  };
  const frames = Array.from({ length: 16 }, () => ({ rgb }));
  clipBlake3(frames, testCollector);
  assert.deepEqual(Buffer.concat(data), encodeClip(frames.map((f) => f.rgb)));
});

test('each ready robot gets a turn and repeated track preserves its first half-window', async () => {
  const out = [],
    started = [],
    releases = [];
  const scheduler = createCrewScheduler(
    (frames) =>
      new Promise((resolve) => {
        started.push([frames[0].seq, frames.at(-1).seq]);
        releases.push(() =>
          resolve({ channels: new Float32Array(1408), clipHash: 'a'.repeat(64), prediction: {} }),
        );
      }),
    (m) => out.push(m),
    (e) => {
      throw e;
    },
  );
  for (const id of ['a', 'b', 'c']) scheduler(track(id));
  const window = (id, first) => {
    for (let i = first; i < first + 16; i++) {
      if (i === first + 8) scheduler(track(id));
      scheduler(frame(id, i));
    }
  };
  window('a', 1);
  window('a', 17);
  window('b', 1);
  window('c', 1);
  window('a', 33);
  for (let i = 0; i < 4; i++) {
    releases.shift()();
    await nextTurn();
  }
  assert.deepEqual(
    out.filter((m) => m.type === 'crew_prediction').map((m) => [m.robot_id, m.prediction.frame_seq]),
    [
      ['a', 16],
      ['b', 16],
      ['c', 16],
      ['a', 48],
    ],
  );
  assert.deepEqual(started, [
    [1, 16],
    [1, 16],
    [1, 16],
    [33, 48],
  ]);
  assert.deepEqual(
    out.filter((m) => m.type === 'crew_drop').map((m) => m.frame_seq),
    [32],
  );
});

test('replacing the camera suppresses its in-flight result; gaps, stale clocks and missing speed cannot enter a clip', async () => {
  const receipts = [],
    clips = [],
    releases = [];
  const scheduler = createCrewScheduler(
    (frames) =>
      new Promise((resolve) => {
        clips.push(frames);
        releases.push(() => resolve({ channels: [], clipHash: 'b'.repeat(64), prediction: {} }));
      }),
    (p) => receipts.push(p),
    (e) => {
      throw e;
    },
  );
  scheduler(track('g1'));
  for (let i = 1; i <= 16; i++) scheduler(frame('g1', i));
  scheduler({ ...track('g1'), type: 'crew_untrack' });
  scheduler(track('g1', 2));
  scheduler(frame('g1', 17));
  scheduler({ ...frame('g1', 1, 2), sensor_speed_mps: undefined });
  scheduler(frame('g1', 1, 2));
  scheduler({ ...frame('g1', 2, 2), exposure_tick: 4 });
  for (let i = 4; i <= 19; i++) scheduler(frame('g1', i, 2));
  releases.shift()();
  await nextTurn();
  releases.shift()();
  await nextTurn();
  assert.deepEqual(
    clips.map((f) => [f[0].seq, f.at(-1).seq]),
    [
      [1, 16],
      [4, 19],
    ],
  );
  assert.deepEqual(
    receipts.map((p) => [p.type, p.reason ?? p.generation]),
    [
      ['crew_reject', 'late'],
      ['crew_reject', 'invalid'],
      ['crew_reject', 'frozen'],
      ['crew_restart', 2],
      ['crew_prediction', 2],
    ],
  );
});

test('sensor-speed stopping integration, chosen-mode controls, latent RMS and old-latent delta', () => {
  const controls = new Float32Array(6 * 64 * 2);
  for (let i = 0; i < 64; i++) {
    controls[2 * (3 * 64 + i)] = -2;
    controls[2 * (3 * 64 + i) + 1] = 0.5;
  }
  const latent = Float32Array.from({ length: 1408 }, (_, i) => (i < 88 ? 2 : 0));
  const heads = {
    logits: Float32Array.of(0, 0, 0, 3, 0, 0),
    controls,
    risk_logit: [0],
    visual_speed: [5],
    latent,
  };
  const { prediction: p } = decodeHeads(heads, 0.1, new Float32Array(1408));
  assert.equal(p.trajectory_best_mode, 3);
  assert.equal(p.trajectory_mode_probs.length, 6);
  assert.equal(p.visual_speed_mps, 5);
  assert.equal(p.control_plan[0].target_speed_mps, 0);
  assert.equal(p.control_plan[1].steering_rad, 0);
  assert.deepEqual(p.trajectory_xy[3][0], p.trajectory_xy[3][63]);
  assert.equal(p.collision_risk, 0.5);
  assert.equal(p.latent_groups[0], 2);
  assert.equal(p.latent_groups[1], 0);
  assert.equal(p.latent_norm, p.latent_delta);
  assert.throws(() => decodeHeads({ ...heads, risk_logit: [NaN] }, 0.1), /Invalid checkpoint/);
  assert.throws(() => validateManifest({ schema: 'arbitrary' }), /released FP32/);
});
