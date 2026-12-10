/** Replay two real camera predictions against an identical kitchen fleet with its model disabled. */
import assert from 'node:assert/strict';
import {initKitchenWasm} from '../../web/src/kitchen/badas_edge';
import type {WmPrediction} from '../../web/src/kitchen/badas_edge';
import {cameraCommand} from '../../web/src/kitchen/weighted_camera';
import {CommissaryFleetController, manifestFromKitchenFiles, type RobotPacket, type WmStepInput} from '../../web/src/kitchen/lie_fleet';

interface Observation {
  robot: string;
  archetype: string;
  backend: string;
  preset: 'patrol';
  warmupSteps: number;
  predictions: (WmPrediction & {received_tick: number})[];
}

const observed: Observation = await Bun.stdin.json();
assert.equal(observed.preset,'patrol','The replay requires the observed patrol roster and goals');
const [first, second] = observed.predictions;
assert(first && second && first.model_source === 'badas3-mps' && second.model_source === first.model_source);
assert(second.frame_seq > first.frame_seq && second.received_tick > first.received_tick);
assert.equal(first.received_tick, observed.warmupSteps);
assert(Number.isSafeInteger(observed.warmupSteps) && observed.warmupSteps >= 0 && observed.warmupSteps < 4096);

const asset = '../../web/static/kitchen/assets/commissary_catering_3200.';
const [metadata, scene] = await Promise.all(['site_metadata.json', 'scene3d.v1.json'].map(
  suffix => Bun.file(new URL(asset + suffix, import.meta.url)).json(),
));
await initKitchenWasm();
const manifest = manifestFromKitchenFiles(metadata, scene);
function createFleet() {
  const fleet = new CommissaryFleetController(manifest);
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
const dt = 1 / 32;
function step(fleet: CommissaryFleetController, input: WmStepInput) {
  const packet = fleet.step(dt, input);
  assert.equal(packet.engine_backend, observed.backend, 'Replay must use the same mechanics as the browser');
  const robot = packet.robots.find(r => r.id === observed.robot);
  assert(robot?.lie_control.cayley_admitted);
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
  const untilTick = prediction === first ? second.received_tick : second.received_tick + 64;
  while (weighted.tick < untilTick) {
    const withModel = step(weighted, cameraCommand(prediction, weighted.sim_time_s));
    const withoutModel = step(baseline, idle);
    assert.equal(withModel.wm_fusion.frame_seq, prediction.frame_seq);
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
console.log(JSON.stringify({dt, secondsWithModel: (weighted.tick-observed.warmupSteps)*dt,
  warmupTicks: observed.warmupSteps, firstDifferentTick, peakPositionM, peakYawRad}));
