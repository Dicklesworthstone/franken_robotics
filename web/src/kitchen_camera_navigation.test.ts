import {beforeAll, expect, test} from 'bun:test';
import {readFileSync} from 'node:fs';
import {WorldFleet} from './kitchen/world_fleet';
import {worldRobotModels} from './kitchen/world_models';
import {initKitchenWasm} from './kitchen/badas_edge';
import {BUILTIN_COMMISSARY, CommissaryFleetController, quatFromRpy, type WmStepInput} from './kitchen/lie_fleet';

beforeAll(async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
});

const input: WmStepInput = {
  source: 'badas3-mps', frame_seq: 16, speed_mps: 0.42, steering_rad: 0.1,
  accel_mps2: 0.08, collision_risk: 0.07, latency_ms: 260,
};

// The position servo can mask a reversed feedforward term. Hold the target
// fixed and vary only the requested speed, observing the actual native input.
function lateralDrive(yaw: number, turn: number, speed: number) {
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []});
  for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
  const robot = fleet.robots[0]!;
  fleet.setRobotArchetype(robot.id, 'mecanum');
  robot.pose = {t: [5, 5, 0], q: quatFromRpy(0, 0, yaw)};
  robot.yaw_rad = yaw;
  const goal = yaw + turn;
  fleet.setTaskPath(robot.id, [[5 + .55 * Math.cos(goal), 5 + .55 * Math.sin(goal), 0]], 'Free approach');
  expect(fleet.initializeNativeMechanics()).toBe(true);
  const physics = fleet['wasmPhysics']!;
  const step = physics.step_fleet.bind(physics);
  let vy: number | undefined;
  physics.step_fleet = (...args) => {
    vy ??= args[4][18]; // cmd_vy_body, before traction limits and contact
    return step(...args);
  };
  try {
    const frame = fleet.step(1 / 30, {...input, speed_mps: speed, steering_rad: 0, collision_risk: 0});
    expect(frame.engine_backend).toBe('rust-wasm-delassus-frob-lie');
    const body = frame.robots[0]!;
    expect(body.wm_fusion.shield_active).toBe(false);
    const {x, y} = body.pose_blender_m;
    expect((x - 5) * Math.cos(goal) + (y - 5) * Math.sin(goal)).toBeGreaterThan(0);
    expect(Number.isFinite(vy)).toBe(true);
    return vy!;
  } finally {
    physics.free?.();
  }
}

for (const yaw of [0, .73]) {
  test.each([-30, 0, 30])(`desired forward speed projects into body y at %i° from yaw ${yaw}`, degrees => {
    const turn = degrees * Math.PI / 180;
    const slow = lateralDrive(yaw, turn, .10);
    const fast = lateralDrive(yaw, turn, .18);
    expect((fast - slow) / .08).toBeCloseTo(.25 * Math.sin(turn), 10);
  });
}

function patrol(peerX: number, peerY: number, camera: WmStepInput, ticks = 1, startSpeed = 0, hold = false, fixedMap = false) {
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, 'patrol', undefined, true,
    fixedMap ? 'fixed-map' : 'scene');
  for (const robot of fleet.robots.slice(2)) fleet.removeRobot(robot.id);
  for (const [index, robot] of fleet.robots.entries()) {
    fleet.setRobotArchetype(robot.id, 'mecanum');
    const x = index ? peerX : 5, y = index ? peerY : 5;
    robot.pose = {t: [x, y, 0], q: quatFromRpy(0, 0, 0)};
    robot.yaw_rad = 0;
    if (!index) robot.linear_vel_mps = [startSpeed, 0, 0];
    fleet.setTaskPath(robot.id, [[index || hold ? x : 6.5, y, 0]], index || hold ? 'Hold station' : 'Traverse aisle');
  }
  fleet.selectFocal(fleet.robots[0]!.id);
  let state = fleet.snapshot();
  for (let tick = 0; tick < ticks; tick++) state = fleet.step(1 / 32, camera);
  expect(state.engine_backend).toBe('rust-wasm-delassus-frob-lie');
  return state.robots[0]!;
}

test.each(['badas3-mps', 'badas3-cpu', 'badas3-cuda', 'badas3-webgpu'])(
  '%s route is invariant to a changed off-camera peer, while simulator clearance reflects it', source => {
    const sample = {...input, source};
    const far = patrol(2, 5, sample), behind = patrol(3.98, 5.1, sample);
    expect(behind.wm_fusion.min_clearance_m).toBeLessThan(far.wm_fusion.min_clearance_m - 1);
    expect(behind.raw_subgoal_blender_m).toEqual(far.raw_subgoal_blender_m);
    expect(behind.desired_pose_blender_m).toEqual(far.desired_pose_blender_m);
    expect(behind.pose_blender_m).toEqual(far.pose_blender_m);
    expect(behind.wm_fusion).toMatchObject({navigation_basis: 'camera-and-fixed-map',
      shield_basis: 'simulator-state', collision_risk: sample.collision_risk, speed_scale: 1});
    // The identical intervention on the baseline is a positive control for the oracle's repulsion.
    const baseline = {...sample, source: 'idle'};
    expect(patrol(3.98, 5.1, baseline).desired_pose_blender_m)
      .not.toEqual(patrol(2, 5, baseline).desired_pose_blender_m);
  });

test('warmup and observe-only navigation use the same fixed map as the trained proposal', () => {
  const idle = {...input, source: 'idle', frame_seq: 0};
  const far = patrol(2, 5, idle, 1, 0, false, true), near = patrol(3.98, 5.1, idle, 1, 0, false, true);
  expect(near.wm_fusion).toMatchObject({used_wm: false, navigation_basis:'fixed-map', shield_basis:'simulator-state'});
  expect(near.wm_fusion.min_clearance_m).toBeLessThan(far.wm_fusion.min_clearance_m - 1);
  expect(near.desired_pose_blender_m).toEqual(far.desired_pose_blender_m);
  expect(near.pose_blender_m).toEqual(far.pose_blender_m);
});

test('a near physical obstacle limits the trained proposal and still produces native contact at impact', () => {
  const far = patrol(8, 5, input), ahead = patrol(6.01, 5, input);
  expect(ahead.desired_pose_blender_m).toEqual(far.desired_pose_blender_m);
  expect(ahead.wm_fusion.collision_risk).toBe(far.wm_fusion.collision_risk);
  expect(ahead.wm_fusion.speed_scale).toBe(far.wm_fusion.speed_scale);
  expect(ahead.wm_fusion.shield_speed_cap).toBeLessThan(ahead.wm_fusion.speed_scale);
  expect(ahead.wm_fusion.shield_active).toBe(true);
  expect(far.wm_fusion.shield_speed_cap).toBeUndefined();
  const impact = patrol(5.48, 5.02, input);
  expect(impact.wm_fusion.min_clearance_m).toBeLessThan(0);
  expect(impact.wm_fusion.shield_active).toBe(true);
  expect(impact.mechanics.contact.bumper_force_n).toBeGreaterThan(1);
});

test('changing the camera proposal steers the same native chassis in opposite directions', () => {
  const left = patrol(2, 5, {...input, steering_rad: 0.42}, 16);
  const right = patrol(2, 5, {...input, steering_rad: -0.42}, 16);
  expect(left.desired_pose_blender_m.y).toBeGreaterThan(right.desired_pose_blender_m.y + .3);
  expect(left.pose_blender_m.y).toBeGreaterThan(right.pose_blender_m.y + .01);
  expect(left.pose_blender_m.yaw).toBeGreaterThan(right.pose_blender_m.yaw + .02);
});

test('positive selected forward speed constrains the moving body even when the route servo wants more', () => {
  const approach = {...input, steering_rad: 0};
  const slow = patrol(2, 5, {...approach, speed_mps: .18}, 24, .7);
  const fast = patrol(2, 5, {...approach, speed_mps: .72}, 24, .7);
  expect(slow.wm_fusion.selected_forward_limit_mps).toBe(.18);
  expect(slow.velocity.speed_mps).toBeLessThan(.2);
  expect(fast.pose_blender_m.x).toBeGreaterThan(slow.pose_blender_m.x + .2);
});

test('a moving world walker tracks a low-risk camera slowdown without freezing or ignoring the model', async () => {
  const pkg = new URL('../static/kitchen/world/', import.meta.url);
  const b = await import(new URL('frob_kitchen_world.js', pkg).href);
  b.initSync({module: new WebAssembly.Module(readFileSync(new URL('frob_kitchen_world_bg.wasm', pkg)))});
  const models = worldRobotModels();
  const idle = {...input, source:'idle', frame_seq:0};
  const stop = {...input, source:'badas3-webgpu', steering_rad:0, accel_mps2:-.22, speed_mps:0,
    collision_risk:.025, sensor_speed_mps:.28, selected_mode_probability:.27};
  function walk(sample: WmStepInput, steps: number) {
    const f = new CommissaryFleetController({...BUILTIN_COMMISSARY,static_aabbs:[]},'patrol',undefined,true,'fixed-map');
    expect(f.initializeNativeMechanics()).toBe(true);
    const id = f.addRobot('optimus','walker',{position:[7.35,5,0],yaw:Math.PI/2});
    for (const r of [...f.robots]) if (r.id !== id) f.removeRobot(r.id);
    f.setGoalPosition(id,[7.35,11,0]);
    const world = new WorldFleet(b,models);
    f.useWorldPhysics(world);
    const tick = (cmd: WmStepInput) => f.step(1/32, idle, new Map([[id,cmd]])).robots[0]!;
    try {
      let r = tick(idle);
      for (let i=1;i<60;i++) r = tick(idle);
      const from = r.pose_blender_m.y;
      r = tick(sample);
      const first = r;
      for (let i=1;i<steps;i++) r = tick(sample);
      expect(first.joints.physics).toBe('frankensim-world');
      return {travel:r.pose_blender_m.y-from, fusion:first.wm_fusion};
    } finally { world.dispose(); }
  }
  const baseline = walk(idle,64), cautious = walk(stop,64);
  const halted = walk({...stop,collision_risk:.65},64);
  expect(cautious.travel).toBeGreaterThan(halted.travel + .12);
  expect(cautious.travel).toBeLessThan(baseline.travel - .02);
  expect(cautious.fusion.proposal?.speed_mps).toBe(0);
  expect(cautious.fusion.selected_forward_limit_mps).toBeGreaterThan(.04);
  expect(cautious.fusion.walk_speed_weight).toBeGreaterThan(.27);
  expect(halted.fusion.selected_forward_limit_mps).toBe(0);
  expect(halted.fusion.walk_speed_weight).toBeUndefined();
  for (const change of [{collision_risk:.35}, {accel_mps2:-.5}, {selected_mode_probability:1}]) {
    expect(walk({...stop,...change},1).fusion.selected_forward_limit_mps).toBe(0);
  }
  const rest = walk({...stop,sensor_speed_mps:0},1);
  expect(rest.fusion.startup_creep_limit_mps).toBe(.04);
  expect(rest.fusion.walk_speed_weight).toBeUndefined();
  expect(patrol(2,5,stop).wm_fusion.startup_creep_limit_mps).toBe(.04);
}, 45000);

test.each([.35, .5, .65])('a selected stop at risk %f cannot re-enable route acceleration', collision_risk => {
  const zero = {...input, source: 'badas3-webgpu', speed_mps: 0, steering_rad: 0, accel_mps2: -.6, collision_risk};
  const braking = patrol(2, 5, zero, 32, .7);
  const slow = patrol(2, 5, {...zero, speed_mps: .01}, 32, .7);
  const resting = patrol(2, 5, zero, 16);
  expect(braking.velocity.speed_mps).toBeLessThan(.02);
  expect(braking.pose_blender_m.x).toBeLessThanOrEqual(slow.pose_blender_m.x);
  expect(resting.pose_blender_m.x).toBeCloseTo(5, 4);
  expect(resting.wm_fusion.selected_forward_limit_mps).toBe(0);
  expect(resting.wm_fusion.startup_creep_limit_mps).toBeUndefined();
});

test('a high-risk braking sample stops the moving chassis through its drive, while a clear start can depart', () => {
  const stop = {...input, speed_mps: 0, accel_mps2: -0.6, steering_rad: 0, collision_risk: .82};
  const advance = {...stop, collision_risk: .05};
  const first = patrol(2, 5, stop, 1, .7), stopped = patrol(2, 5, stop, 32, .7);
  const rolling = patrol(2, 5, {...advance, speed_mps: .7}, 32, .7), starting = patrol(2, 5, advance, 16);
  expect(first.pose_blender_m.x).toBeGreaterThan(5);
  expect(first.velocity.speed_mps).toBeGreaterThan(.05);
  expect(stopped.velocity.speed_mps).toBeLessThan(.02);
  expect(stopped.pose_blender_m.x).toBeLessThan(rolling.pose_blender_m.x - .3);
  expect(stopped.wm_fusion.visual_braking_limit_mps).toBe(0);
  expect(starting.wm_fusion.visual_braking_limit_mps).toBeUndefined();
  expect(starting.wm_fusion.startup_creep_limit_mps).toBe(.04);
  expect(starting.pose_blender_m.x).toBeGreaterThan(5.005);
  expect(starting.pose_blender_m.x).toBeLessThan(5.04);
  expect(patrol(2, 5, {...stop, source: 'idle'}, 16).wm_fusion.used_wm).toBe(false);
  const parked = patrol(2, 5, advance, 16, 0, true);
  expect(parked.wm_fusion.station_frame_held).toBe(true);
  expect(parked.wm_fusion.visual_braking_limit_mps).toBeUndefined();
  expect(parked.pose_blender_m.x).toBeCloseTo(5, 3);
  const contact = patrol(5.48, 5.02, stop);
  expect(contact.wm_fusion.shield_active).toBe(true);
  expect(contact.mechanics.contact.bumper_force_n).toBeGreaterThan(1);
});
