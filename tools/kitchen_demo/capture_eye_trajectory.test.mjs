import test from 'node:test';
import assert from 'node:assert/strict';
import { EyeTrajectoryWindows } from './capture_eye_trajectory.mjs';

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
