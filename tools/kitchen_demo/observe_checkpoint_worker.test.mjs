import assert from 'node:assert/strict';
import test from 'node:test';
import {checkLieReference, watchTravel} from './observe_checkpoint_worker.mjs';

const room = {width_m: 16, depth_m: 12};

// Play the page's animation frames manually, without a timer or a trained-model claim.
function sample(frame = 16) {
  const exposure = (frame - 1) * 4, tick = exposure + 4;
  const applied = {robot_id: 'g1-01', source: 'badas3-webgpu', generation: 3, frame_seq: frame,
    exposure_tick: exposure, received_tick: exposure + 1, tick: exposure + 2};
  const eye = {robot: 'g1-01', generation: 3, frames: frame + 1, applied};
  const fusion = {used_wm: true, frame_seq: frame, station_frame_held: false,
    proposal: {steering_rad: 0.02}, evasion_offset_m: 0.011};
  const robot = {id: 'g1-01', wm_fusion: fusion, raw_subgoal_blender_m: {x: 4, y: 5, yaw: 0},
    desired_pose_blender_m: {x: 4, y: 5.011, yaw: 0.0084}};
  const stats = {tick, crewCameras: [eye], focalRobot: 'optimus-01'};
  return {packet: {tick, robots: [robot]}, stats, eye, applied, fusion, robot};
}

function start(first) {
  let current = first, next;
  const result = watchTravel({getStats: () => current.stats, getLatestState: () => current.packet},
    callback => { next = callback; });
  return {result, advance(frame) {
    current = frame;
    const run = next;
    next = undefined;
    run?.();
  }};
}

test('retain the first turn while the next window goes straight, including on a non-focal eye', () => {
  const first = sample(), observer = start(first);
  first.fusion.proposal.steering_rad = 0;
  first.applied.frame_seq = 32;
  first.robot.desired_pose_blender_m.yaw = 0;
  const later = sample(32);
  later.fusion.proposal.steering_rad = 0;
  observer.advance(later);
  const witness = observer.result.sample;
  assert.equal(witness.tick, 64);
  assert.equal(witness.applied.frame_seq, 16);
  assert.equal(witness.fusion.proposal.steering_rad, 0.02);
  checkLieReference(witness, room);
});

test('a later-only turn remains observable', () => {
  const first = sample();
  first.fusion.proposal.steering_rad = 0;
  const observer = start(first);
  assert.equal(observer.result.sample, null);
  observer.advance(sample(32));
  assert.equal(observer.result.sample.applied.frame_seq, 32);
  checkLieReference(observer.result.sample, room);
});

for (const [name, invalidate] of [
  ['station hold', s => { s.fusion.station_frame_held = true; }],
  ['wrong generation', s => { s.applied.generation++; }],
  ['wrong robot', s => { s.applied.robot_id = 'optimus-01'; }],
  ['stale sequence', s => { s.fusion.frame_seq++; }],
  ['expired clip', s => { s.eye.frames = 49; }],
  ['unmatched packet', s => { s.stats.tick++; }],
  ['late first application', s => { s.applied.tick++; }],
  ['zero steering', s => { s.fusion.proposal.steering_rad = 0; }],
  ['below threshold', s => { s.fusion.proposal.steering_rad = -0.00000099; }],
  ['missing eye', s => { s.eye.applied = null; s.stats.lastAppliedPrediction = s.applied; }],
  ['idle controller', s => { s.fusion.used_wm = false; }],
]) {
  test('refuse ' + name, () => {
    const first = sample();
    invalidate(first);
    assert.equal(start(first).result.sample, null);
  });
}

test('a nonzero proposal with the wrong yaw cannot verify motion', () => {
  const first = sample();
  first.robot.desired_pose_blender_m.yaw = -0.0084;
  const {result} = start(first);
  assert.throws(() => checkLieReference(result.sample, room), /rotate the actual Lie reference/);
});
