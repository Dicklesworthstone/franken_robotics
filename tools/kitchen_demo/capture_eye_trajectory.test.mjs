import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { EyeTrajectoryWindows, replayReference, writeCalibratedRecording } from './capture_eye_trajectory.mjs';

const frame = Buffer.alloc(256 * 256 * 3, 12).toString('base64');
function sample(index, props = {}) {
  return {
    robot_id: 'optimus-01',
    generation: 1,
    exposure_tick: index * 4,
    capture_time_s: index / 8,
    x_m: 1,
    y_m: 2,
    yaw_rad: Math.PI / 2,
    sensor_speed_mps: 0,
    width: 256,
    height: 256,
    rgb_base64: frame,
    ...props,
  };
}
function start(w) {
  for (let i = 0; i < 16; i++) assert.equal(w.add(sample(i)), undefined);
}
function near(n, v) {
  assert(Math.abs(n - v) < 1e-10);
}

test('the 16 input images end at the reference pose and the first label is strictly later', () => {
  const windows = new EyeTrajectoryWindows(2);
  start(windows);
  assert.equal(windows.add(sample(16, { x_m: 0, y_m: 2, yaw_rad: Math.PI / 2 })), undefined);
  const clip = windows.add(sample(17, { x_m: 0, y_m: 4, yaw_rad: Math.PI }));
  assert.equal(clip.input.frames.length, 16);
  assert.equal(clip.input.frames[15].exposure_tick, 60);
  assert.equal(clip.label.origin.capture_time_s, 15 / 8);
  assert.equal(clip.input.frames[0].rgb_base64, frame);
  const [side, forward] = clip.label.future;
  assert.equal(side.dt_s, 1 / 8);
  near(side.forward_m, 0);
  near(side.left_m, 1);
  near(side.yaw_rad, 0);
  near(forward.forward_m, 2);
  near(forward.left_m, 1);
  near(forward.yaw_rad, Math.PI / 2);
  assert(!('rgb_base64' in forward));
  assert(!('x_m' in clip.input.frames[15]));
});

test('in-place yaw remains continuous through the angle boundary without fictitious travel', () => {
  const windows = new EyeTrajectoryWindows(2);
  for (let i = 0; i < 16; i++) windows.add(sample(i, { yaw_rad: Math.PI - .1 }));
  windows.add(sample(16, { yaw_rad: -Math.PI + .1 }));
  const clip = windows.add(sample(17, { yaw_rad: -Math.PI + .3 }));
  const [a, b] = clip.label.future;
  near(a.yaw_rad, .2);
  near(b.yaw_rad, .4);
  near(b.forward_m, 0);
  near(b.left_m, 0);
});

test('a missing tick, duplicate sample, other robot and stale generation never fill a clip', () => {
  const windows = new EyeTrajectoryWindows(1);
  start(windows);
  assert.equal(windows.add(sample(15)), undefined);
  assert.equal(windows.add(sample(16, { robot_id: 'quad-arm-01' })), undefined);
  assert.equal(windows.add(sample(17)), undefined);
  for (let i = 18; i < 31; i++) assert.equal(windows.add(sample(i)), undefined);
  assert.equal(windows.add(sample(31, { generation: 2 })), undefined);
  assert.equal(windows.add(sample(32, { generation: 1 })), undefined);
  for (let i = 32; i < 47; i++) assert.equal(windows.add(sample(i, { generation: 2 })), undefined);
  const a = windows.add(sample(47, { generation: 2 }));
  assert.equal(a.generation, 2);
  assert.equal(a.input.frames[0].exposure_tick, 31 * 4);
});

test('invalid dimensions, malformed bytes, clock, pose and horizon fail closed', () => {
  const windows = new EyeTrajectoryWindows(1);
  for (
    const f of [
      sample(0, { height: 3 }),
      sample(0, { rgb_base64: '@'.repeat(frame.length) }),
      sample(0, { yaw_rad: NaN }),
      sample(0, { capture_time_s: -1 }),
    ]
  ) assert.throws(() => windows.add(f));
  assert.throws(() => new EyeTrajectoryWindows(0));
});

test('safety observations follow their own sampled future exposure and stay outside the RGB inputs', () => {
  const w = new EyeTrajectoryWindows(1);
  start(w);
  const clip = w.add(
    sample(16, { shield_active: true, clearance_m: .02, bumper_force_n: 4, applied_frame_seq: 7 }),
  );
  assert.deepEqual(clip.label.future[0].sampled_safety, {
    shield_active: true,
    clearance_m: .02,
    bumper_force_n: 4,
    applied_frame_seq: 7,
  });
  assert(!('sampled_safety' in clip.input.frames[15]));
  assert.equal(clip.label.origin.sampled_safety, undefined);
  assert.throws(() => w.add(sample(17, { bumper_force_n: 4 })));
});

function cameraClip() {
  const w = new EyeTrajectoryWindows(1, true);
  let clip;
  for (let i = 0; i < 17; i++) {
    const q = i / 100;
    const rgb = Buffer.alloc(256 * 256 * 3, i);
    clip = w.add(sample(i, {rgb_base64: rgb.toString('base64'), calibration: {
      intrinsics: [170, 170, 127.5, 127.5], world_from_body: [i, 2, 1, 0, 0, 0, 1],
      body_from_camera: [.15, 0, 1.55, 0, Math.sin(q), 0, Math.cos(q)],
    }}));
  }
  return clip;
}

test('the private recording binds one set of 16 measured poses to its exact ordered NumPy RGB bytes', t => {
  const dir = mkdtempSync(join(tmpdir(), 'calibrated-camera-'));
  t.after(() => rmSync(dir, {recursive: true}));
  const {calibrations, ...clip} = cameraClip();
  const path = writeCalibratedRecording(dir, clip, calibrations, 'measured-room');
  const m = JSON.parse(readFileSync(path));
  assert.equal(m.source, 'simulation-camera');
  assert.equal(m.replay_of_sha256, undefined);
  assert.equal(m.world_frame, 'measured-room');
  assert.equal(m.body_frame, 'base_link');
  assert.equal(m.speed_source, 'simulator-odometry');
  assert.equal(m.robot_id, 'optimus-01');
  assert.equal(m.exposures.length, 16);
  const rgbPath = join(dir, m.rgb.path), bytes = readFileSync(rgbPath);
  assert.equal(statSync(rgbPath).mode & 0o777, 0o600);
  assert.equal(statSync(path).mode & 0o777, 0o600);
  assert.equal(createHash('sha256').update(bytes).digest('hex'), m.rgb.sha256);
  assert.deepEqual([...bytes.subarray(0, 8)], [147, 78, 85, 77, 80, 89, 1, 0]);
  const start = 10 + bytes.readUInt16LE(8);
  assert.equal(start % 64, 0);
  assert.match(bytes.subarray(10, start).toString(), /'shape': \(16, 256, 256, 3\)/);
  for (const [i, row] of m.exposures.entries()) {
    assert.equal(row.time_s, i / 8);
    assert.deepEqual(row.body_from_camera, calibrations[i].body_from_camera);
    assert.equal(row.world_from_body[0], i);
    const size = 256 * 256 * 3;
    assert.deepEqual(bytes.subarray(start + i * size, start + (i + 1) * size), Buffer.from(clip.input.frames[i].rgb_base64, 'base64'));
  }
  assert.equal(bytes.length, start + 16 * 256 * 256 * 3);
  const replay = JSON.parse(readFileSync(writeCalibratedRecording(dir, clip, calibrations, 'measured-room', replayReference(path))));
  assert.equal(replay.source, 'simulation-replay');
  assert.notEqual(m.capture_id, replay.capture_id);
  assert.equal(replay.replay_of_sha256, createHash('sha256').update(readFileSync(path)).digest('hex'));
});

test('missing mount, invalid rotation, or mid-clip lens change refuses the calibrated export', () => {
  const {calibrations, ...clip} = cameraClip();
  for (const change of [
    c => { c[7] = undefined; },
    c => { c[7].world_from_body[6] = .5; },
    c => { c[7].intrinsics[0] *= 1.1; },
  ]) {
    const copy = structuredClone(calibrations);
    change(copy);
    assert.throws(() => writeCalibratedRecording('', clip, copy, 'room'), /calibration|odometry/);
  }
  const legacy = new EyeTrajectoryWindows(1);
  start(legacy);
  assert(!('calibrations' in legacy.add(sample(16))));
});
