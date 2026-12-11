import {beforeAll, expect, test} from 'bun:test';
import {initKitchenWasm} from './kitchen/badas_edge';
import {BUILTIN_COMMISSARY, CommissaryFleetController, quatFromRpy} from './kitchen/lie_fleet';
import {PATROL_FAMILY} from './kitchen/patrol_world_family';
import {WorldFleet} from './kitchen/world_fleet';
import {worldRobotModels} from './kitchen/world_models';

const idle = {source:'idle',frame_seq:0,speed_mps:0,accel_mps2:0,steering_rad:0,collision_risk:0,latency_ms:0};
const map = {...BUILTIN_COMMISSARY,static_aabbs:[]};

beforeAll(async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
});

test('an ordinary spill acts on G1 soles, clearing it before departure restores the dry trace', async () => {
  const base = new URL('../static/kitchen/world/', import.meta.url);
  const wasm = await import(new URL('frob_kitchen_world.js',base).href);
  wasm.initSync({module:new WebAssembly.Module(await Bun.file(new URL('frob_kitchen_world_bg.wasm',base)).arrayBuffer())});
  const models = worldRobotModels();
  const [x,y] = PATROL_FAMILY.wet.centerM;
  function run(mode: 'dry'|'wet'|'cleared') {
    const fleet = new CommissaryFleetController(map,'patrol',undefined,true,'fixed-map');
    expect(fleet.initializeNativeMechanics()).toBe(true);
    const id = fleet.addRobot('g1','test-g1',{position:[x,y,0],yaw:Math.PI/2});
    for (const peer of [...fleet.robots]) if (peer.id !== id) fleet.removeRobot(peer.id);
    fleet.setGoalPosition(id,[x,y+1.6,0]);
    const friction = () => fleet.snapshot().robots[0]!.mechanics.contact.mu_floor;
    const dry = friction();
    if (mode !== 'dry') {
      fleet.toggleHazard('wet_floor',true);
      expect(friction()).toBeCloseTo(PATROL_FAMILY.wet.friction, 8);
      if (mode === 'cleared') {
        fleet.toggleHazard('wet_floor',false);
        expect(friction()).toBe(dry);
      }
    }
    const world = new WorldFleet(wasm,models);
    fleet.useWorldPhysics(world);
    const trace: number[][] = [];
    let loadedSlipM = 0;
    try {
      let previous;
      for (let tick = 0; tick < 80; tick++) {
        fleet.step(1/32,idle);
        const state = world.read(id)!;
        if (state.fallen) break;
        trace.push([...state.station,state.roll,state.pitch]);
        const feet = state.controller.feet;
        if (previous) {
          for (let i=0; i<feet.length; i++) {
            const a = previous[i]!, b = feet[i]!;
            if (Math.min(a.fz,b.fz) > 80 && a.stance && b.stance) {
              loadedSlipM += Math.hypot(a.at[0]-b.at[0],a.at[1]-b.at[1]);
            }
          }
        }
        previous = feet;
      }
      console.log('G1 loaded foot travel', {mode,loadedSlipM,samples:trace.length});
      return {trace,loadedSlipM};
    } finally { world.dispose(); }
  }
  const dry = run('dry'), wet = run('wet');
  expect(run('cleared')).toEqual(dry);
  expect(dry.trace).toHaveLength(80);
  expect(wet.trace.length).toBeGreaterThan(10);
  expect(wet.loadedSlipM).toBeGreaterThan(dry.loadedSlipM + .02);
}, 30000);

test('wet-floor labels distinguish an unobstructed aisle from a real shield intervention', () => {
  function step(x: number, wet: boolean) {
    const fleet = new CommissaryFleetController(map,'patrol',undefined,true,'fixed-map');
    for (const peer of fleet.robots.slice(2)) fleet.removeRobot(peer.id);
    for (const [i,robot] of fleet.robots.entries()) {
      fleet.setRobotArchetype(robot.id,'mecanum');
      robot.pose = {t:[i ? x : 5,5,0],q:quatFromRpy(0,0,0)};
      robot.yaw_rad = 0;
      fleet.setTaskPath(robot.id,[[i ? x : 6.5,5,0]],'cross aisle');
    }
    fleet.toggleHazard('wet_floor',wet);
    return fleet.step(1/32,idle).robots[0]!;
  }
  const dry = step(8,false), wet = step(8,true), blocked = step(5.48,true);
  expect(wet.pose_blender_m).toEqual(dry.pose_blender_m);
  expect(wet.wm_fusion.shield_active).toBe(false);
  expect(blocked.mechanics.contact.bumper_force_n).toBeGreaterThan(1);
  expect(blocked.wm_fusion.shield_active).toBe(true);
});
