/** Replay two real camera predictions against an identical kitchen fleet with its model disabled. */
import assert from 'node:assert/strict';
import {initKitchenWasm, isTrainedBadasSource} from '../../web/src/kitchen/badas_edge';
import {badasControlAt, cameraCommand, CLIP_FRAMES, FRAME_PERIOD_S, OPTICAL_STEP_S as dt,
  type CameraPrediction} from '../../web/src/kitchen/weighted_camera';
import {CommissaryFleetController, manifestFromKitchenFiles, type RobotPacket, type WmStepInput} from '../../web/src/kitchen/lie_fleet';

interface Observation {
  robot: string;
  archetype: string;
  backend: string;
  preset: 'patrol';
  warmupSteps: number;
  predictions: (CameraPrediction & {received_tick: number; exposure_tick: number})[];
}

// The browser has already decoded the model heads. Check the decision inputs again at the
// JSON boundary, before either fleet advances or cameraCommand can silently fall back to idle.
function checkWindow(p: Observation['predictions'][number], untilTick: number) {
  assert(isTrainedBadasSource(p.model_source), 'Expected a trained BADAS prediction');
  assert(Number.isSafeInteger(p.generation) && p.generation > 0 && p.robot_id === observed.robot,
    'Prediction belongs to a different robot or invalid generation');
  assert(Number.isSafeInteger(p.frame_seq) && p.frame_seq >= CLIP_FRAMES &&
    Number.isSafeInteger(p.exposure_tick) && Number.isSafeInteger(p.received_tick) &&
    p.exposure_tick <= p.received_tick && p.capture_time_s === p.exposure_tick * dt &&
    p.capture_time_s === (p.frame_seq - 1) * FRAME_PERIOD_S, 'Invalid patrol exposure or receipt clock');
  assert(Number.isFinite(p.latency_ms) && p.latency_ms >= 0 &&
    Number.isFinite(p.collision_risk) && p.collision_risk >= 0 && p.collision_risk <= 1 &&
    p.speed_source === 'sensor' && Number.isFinite(p.speed_mps) && p.speed_mps >= 0,
    'Missing or invalid camera measurements');
  const plan = p.control_plan;
  assert(Array.isArray(plan) && plan.length === 64 && plan.every(c => c && Number.isFinite(c.steering_rad) &&
    Number.isFinite(c.accel_mps2) && Number.isFinite(c.curvature_inv_m) &&
    Number.isFinite(c.target_speed_mps) && c.target_speed_mps >= 0) &&
    plan[0]?.steering_rad === p.steering_rad && plan[0]?.accel_mps2 === p.accel_mps2, 'Invalid control plan');
  assert(badasControlAt(p, (untilTick - 1) * dt), 'Control plan expires before the last requested step');
  const arcs = p.candidate_trajectories, probs = p.mode_probabilities;
  assert(Array.isArray(arcs) && arcs.length === 6 && arcs.every((a, i) => a && a.id === 'mode_' + i &&
    typeof a.chosen === 'boolean' && Array.isArray(a.points) && a.points.length === 64 &&
    a.points.every(xy => Array.isArray(xy) && xy.length === 2 && xy.every(Number.isFinite))) &&
    arcs.filter(a => a.chosen).length === 1, 'Invalid candidate trajectories');
  assert(Array.isArray(probs) && probs.length === arcs.length &&
    probs.every(x => Number.isFinite(x) && x >= 0 && x <= 1) &&
    Math.abs(probs.reduce((a, b) => a + b, 0) - 1) <= 1e-4 &&
    probs[arcs.findIndex(a => a.chosen)] === Math.max(...probs), 'Invalid selected mode probabilities');
}

const observed: Observation = await Bun.stdin.json();
assert.equal(observed.preset,'patrol','The replay requires the observed patrol roster and goals');
assert(typeof observed.robot === 'string' && observed.robot.length && typeof observed.archetype === 'string' &&
  observed.archetype.length && Array.isArray(observed.predictions) && observed.predictions.length === 2,
  'Expected a patrol robot and exactly two camera windows');
const [first, second] = observed.predictions;
assert(first && second && second.model_source === first.model_source && second.generation === first.generation,
  'Mixed camera source or generation');
assert(second.frame_seq > first.frame_seq && second.received_tick > first.received_tick,
  'Camera windows must advance');
assert.equal(first.received_tick, observed.warmupSteps);
assert(Number.isSafeInteger(observed.warmupSteps) && observed.warmupSteps >= 0 && observed.warmupSteps < 4096);
const endTick = second.received_tick + CLIP_FRAMES * FRAME_PERIOD_S / dt;
checkWindow(first, second.received_tick);
checkWindow(second, endTick);

const asset = '../../web/static/kitchen/assets/commissary_catering_3200.';
const [metadata, scene] = await Promise.all(['site_metadata.json', 'scene3d.v1.json'].map(
  suffix => Bun.file(new URL(asset + suffix, import.meta.url)).json(),
));
await initKitchenWasm();
const manifest = manifestFromKitchenFiles(metadata, scene);
function createFleet() {
  const fleet = new CommissaryFleetController(manifest, 'patrol', undefined, true, 'fixed-map');
  if (fleet.robots.some(robot => robot.id === observed.robot)) {
    fleet.setRobotArchetype(observed.robot, observed.archetype);
    fleet.selectFocal(observed.robot);
  } else {
    fleet.addRobot(observed.archetype, observed.robot);
  }
  return fleet;
}

const weighted = createFleet();
const baseline = createFleet();
const idle: WmStepInput = {
  source: 'idle', collision_risk: 0, steering_rad: 0, accel_mps2: 0,
  speed_mps: 0, frame_seq: 0, latency_ms: 0,
};
// Both fleets advance on the same fixed clock, four controller ticks for each 8 Hz camera sample.
function step(fleet: CommissaryFleetController, input: WmStepInput) {
  const packet = fleet.step(dt, input);
  assert.equal(packet.engine_backend, observed.backend, 'Replay must use the same mechanics as the browser');
  const robot = packet.robots.find(r => r.id === observed.robot);
  assert(robot?.lie_control.cayley_admitted);
  assert.equal(robot.wm_fusion.navigation_basis, input.source === 'idle' ? 'fixed-map' : 'camera-and-fixed-map');
  return robot;
}
for (let i = 0; i < observed.warmupSteps; i++) {
  step(weighted, idle);
  step(baseline, idle);
}
assert.deepEqual(weighted.snapshot(), baseline.snapshot(), 'Fleets must match before the model is enabled');

function displacement(a: RobotPacket, b: RobotPacket) {
  const {x, y, yaw} = a.pose_blender_m;
  const other = b.pose_blender_m;
  const angle = yaw - other.yaw;
  return {position_m: Math.hypot(x - other.x, y - other.y), yaw_rad: Math.atan2(Math.sin(angle), Math.cos(angle))};
}
let firstDifferentTick: number | null = null;
let peakPositionM = 0;
let peakYawRad = 0;
for (const prediction of observed.predictions) {
  const untilTick = prediction === first ? second.received_tick : endTick;
  while (weighted.tick < untilTick) {
    const withModel = step(weighted, cameraCommand(prediction, weighted.sim_time_s));
    const withoutModel = step(baseline, idle);
    assert.equal(withModel.wm_fusion.frame_seq, prediction.frame_seq);
    assert(withModel.wm_fusion.used_wm);
    assert.equal(withoutModel.wm_fusion.used_wm, false);
    const {position_m, yaw_rad} = displacement(withModel, withoutModel);
    assert(Number.isFinite(position_m) && Number.isFinite(yaw_rad));
    peakPositionM = Math.max(peakPositionM, position_m);
    peakYawRad = Math.max(peakYawRad, Math.abs(yaw_rad));
    if (firstDifferentTick === null && (position_m > 1e-7 || Math.abs(yaw_rad) > 1e-7)) {
      firstDifferentTick = weighted.tick;
    }
  }
}
assert(firstDifferentTick !== null, 'The actual camera outputs must change at least one integrated physical pose');
console.log(JSON.stringify({dt, source: first.model_source, robot: observed.robot, generation: first.generation,
  windows: observed.predictions.map(({frame_seq, exposure_tick, received_tick}) => ({frame_seq, exposure_tick, received_tick})),
  secondsWithModel: (weighted.tick-observed.warmupSteps)*dt,
  warmupTicks: observed.warmupSteps, firstDifferentTick, peakPositionM, peakYawRad}));
