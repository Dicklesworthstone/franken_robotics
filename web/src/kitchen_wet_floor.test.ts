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

async function worldBindings() {
  const base = new URL('../static/kitchen/world/', import.meta.url);
  const wasm = await import(new URL('frob_kitchen_world.js',base).href);
  wasm.initSync({module:new WebAssembly.Module(await Bun.file(new URL('frob_kitchen_world_bg.wasm',base)).arrayBuffer())});
  return wasm;
}

test('adding a hazard preserves the moving G1, native clock, controller and contacts', async () => {
  const wasm = await worldBindings(), models = worldRobotModels();
  const start = [{id:'g1',archetype:'g1',x:0,y:0,yaw:0}];
  const w = new WorldFleet(wasm,models), control = new WorldFleet(wasm,models);
  try {
    for (const world of [w,control]) {
      world.sync(start,[]);
      world.command('g1',.2,0,.03);
      for (let j=0;j<24;j++) world.step(.032);
    }
    const hazards = [];
    for (const [i,id] of ['hazard-speedrack-aisle','hazard-walkin-door','hazard-combi-door','hazard-spill-material'].entries()) {
      const before = w.read('g1');
      hazards.unshift({id,min_m:[5+i,1,0] as const,max_m:[5.5+i,1.4,id.endsWith('material') ? 0 : 1.8] as const});
      w.sync(start,hazards);
      w.sync(start,hazards);
      expect(w.builds).toBe(1);
      expect(w.timeS).toBe(control.timeS);
      expect(w.read('g1')).toEqual(before);
      w.step(.032);
      control.step(.032);
      expect(w.read('g1')).toEqual(control.read('g1'));
    }
    // Removing a fixture still needs a rebuild. The old material must leave the world.
    w.sync(start,hazards.slice(1));
    expect(w.builds).toBe(2);
  } finally { w.dispose(); control.dispose(); }
});

test('a rack added ahead of a walking G1 actually takes a contact in the same world', async () => {
  const w = new WorldFleet(await worldBindings(),worldRobotModels());
  const start = [{id:'g1',archetype:'g1',x:0,y:0,yaw:0}];
  try {
    w.sync(start,[]);
    w.command('g1',.32,0,0);
    for (let i=0;i<20;i++) w.step(.032);
    const x = w.read('g1')!.t[0] + .36;
    w.sync(start,[{id:'hazard-speedrack-aisle',min_m:[x,-.35,0],max_m:[x+.7,.35,1.8]}]);
    let peak = 0;
    for (let i=0;i<90;i++) {
      w.step(.032);
      const body = w.read('g1')!;
      expect(body.t[0]).toBeLessThan(x);
      if (body.bumper.with === 'static') peak = Math.max(peak,body.bumper.forceN);
      if (peak >= 20) break;
    }
    expect(w.builds).toBe(1);
    expect(peak).toBeGreaterThanOrEqual(20);
  } finally { w.dispose(); }
});

test('an ordinary spill acts on G1 soles, clearing it before departure restores the dry trace', async () => {
  const wasm = await worldBindings();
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
  function step(x: number, wet: boolean, risk?: number, rack = false) {
    const fleet = new CommissaryFleetController(map,'patrol',undefined,true,'fixed-map');
    for (const peer of fleet.robots.slice(2)) fleet.removeRobot(peer.id);
    for (const [i,robot] of fleet.robots.entries()) {
      fleet.setRobotArchetype(robot.id,'mecanum');
      robot.pose = {t:[i ? x : 5,5,0],q:quatFromRpy(0,0,0)};
      robot.yaw_rad = 0;
      fleet.setTaskPath(robot.id,[[i ? x : 6.5,5,0]],'cross aisle');
    }
    fleet.toggleHazard('wet_floor',wet);
    fleet.toggleHazard('speedrack_aisle',rack);
    const request = risk === undefined ? idle :
      {...idle,source:'badas3-webgpu',frame_seq:16,collision_risk:risk,speed_mps:.55};
    return fleet.step(1/32,request).robots[0]!;
  }
  const dry = step(8,false), wet = step(8,true), blocked = step(5.48,true);
  expect(wet.pose_blender_m).toEqual(dry.pose_blender_m);
  expect(wet.wm_fusion.shield_active).toBe(false);
  expect(blocked.mechanics.contact.bumper_force_n).toBeGreaterThan(1);
  expect(blocked.wm_fusion.shield_active).toBe(true);
  const rear = step(4.125,true,.05), distant = step(2,true,.05);
  expect(rear.wm_fusion.min_clearance_m).toBeGreaterThan(.22);
  expect(rear.wm_fusion.min_clearance_m).toBeLessThan(.28);
  const rack = step(6.2,true,.82,true), alreadyBraking = step(6.2,true,.82);
  for (const [actual, control] of [[rear,distant],[rack,alreadyBraking]] as const) {
    expect(actual.desired_pose_blender_m).toEqual(control.desired_pose_blender_m);
    expect(actual.pose_blender_m).toEqual(control.pose_blender_m);
    expect(actual.velocity).toEqual(control.velocity);
    expect(actual.mechanics.contact.bumper_force_n).toBe(0);
    expect(actual.wm_fusion.shield_speed_cap).toBeUndefined();
    expect(actual.wm_fusion.shield_active).toBe(false);
  }
  const limited = step(6.2,true,.05,true);
  expect(limited.wm_fusion.shield_speed_cap).toBeLessThan(limited.wm_fusion.speed_scale);
  expect(limited.wm_fusion.shield_active).toBe(true);
});
