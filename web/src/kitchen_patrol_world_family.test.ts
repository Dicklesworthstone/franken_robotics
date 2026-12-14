import {expect, test} from 'bun:test';
import {createHash} from 'node:crypto';
import {CommissaryFleetController, manifestFromKitchenFiles} from './kitchen/lie_fleet';
import {parsePatrolSeed, PATROL_FAMILY, PATROL_FAMILY_SHA256, patrolDraw, patrolRecord, patrolRobot, patrolWorld} from './kitchen/patrol_world_family';
import {ARCHETYPE_CATALOG, surfaceFrictionAt} from './kitchen/frankensim_physics';
import {dockedChassisFootprint} from './kitchen/meal_navigation';
import {initKitchenWasm} from './kitchen/badas_edge';
import type {KitchenWorldBindings} from './kitchen/frankensim_world';
import {WorldFleet} from './kitchen/world_fleet';
import {worldRobotModels} from './kitchen/world_models';

const asset = '../static/kitchen/assets/commissary_catering_3200';
const map = manifestFromKitchenFiles(await Bun.file(new URL(asset+'.site_metadata.json', import.meta.url)).json(),
  await Bun.file(new URL(asset+'.scene3d.v1.json', import.meta.url)).json());
function fleet(seed?: number) {
  const f = new CommissaryFleetController(map,'patrol',undefined,false,'fixed-map',seed === undefined ? undefined : patrolWorld(seed));
  f.addRobot('optimus');
  return f;
}
const digest = (f: CommissaryFleetController) => createHash('sha256').update(JSON.stringify(f.snapshot())).digest('hex');
test('patrol factors are counter-addressed, within the declared synthetic family, and reproducible', () => {
  expect(parsePatrolSeed(null)).toBeUndefined();
  expect(patrolRecord()).toEqual({seed: null, family_sha256: PATROL_FAMILY_SHA256, active_hazards: []});
  for(const bad of ['','-1','3.5','4294967296','1e3']) expect(() => parsePatrolSeed(bad)).toThrow();
  expect(parsePatrolSeed('4294967295')).toBe(4294967295);
  expect(patrolDraw(0,'rack.x')).toBe(0.700460801133886);
  expect(PATROL_FAMILY_SHA256).toBe(createHash('sha256').update(JSON.stringify(PATROL_FAMILY)).digest('hex'));
  const routes = ['a','b','c'], doors = new Set<string>(), goals = new Set<string>();
  for(let seed=0;seed<100;seed++) {
    const member=patrolWorld(seed), r=patrolRobot(seed,'g1',[0,0,0],0,routes);
    doors.add(member.door); goals.add(r.route[0]!);
    expect(Math.abs(r.position[0])).toBeLessThanOrEqual(PATROL_FAMILY.start.xM);
    expect(Math.abs(r.position[1])).toBeLessThanOrEqual(PATROL_FAMILY.start.yM);
    expect(Math.abs(r.yaw)).toBeLessThanOrEqual(PATROL_FAMILY.start.yawRad);
    expect(r.delayS).toBeGreaterThanOrEqual(0); expect(r.delayS).toBeLessThan(PATROL_FAMILY.peerDelayS[1]);
    for(const [c,spec] of [[member.rackCenterM,PATROL_FAMILY.rack],[member.wetCenterM,PATROL_FAMILY.wet]] as const) {
      for(const axis of [0,1] as const) expect(Math.abs(c[axis]-spec.centerM[axis])).toBeLessThanOrEqual(spec.jitterM[axis]);
    }
  }
  expect(doors.size).toBe(2);expect(goals.size).toBe(3);
});
test('the original physical patrol digest survives, the seeded members differ, and a real blocked start is refused', () => {
  expect(digest(fleet())).toBe('88275e00838f12a5a5220c4b7ad1e29540491695cd980b89b87272a44bfdb341');
  expect(digest(fleet(0))).toBe(digest(fleet(0)));
  expect(new Set([0,1,3,7,8].map(s => digest(fleet(s)))).size).toBe(5);
  expect(() => fleet(6)).toThrow('Excluded patrol seed 6: mobile-manip-01 obstructed at tick zero');
});
test('a seeded start is refused when its turned chassis overlaps, not when only its axis-aligned bounds do', () => {
  // An independent separating-axis test of each seeded robot's turned chassis rectangle (with the 8 mm placement
  // margin) against every surveyed fixture box it shares height with, and against each peer's chassis.
  const rect = (archetype: string, x: number, y: number, yaw: number) => {
    const spec = ARCHETYPE_CATALOG[archetype]!, m = .008;
    const hl = Math.max(.16, spec.hull_half_len_m, .48 * spec.wheelbase_m) + m, hw = Math.max(.14, spec.hull_half_wid_m, .52 * spec.track_width_m) + m;
    const c = Math.cos(yaw), s = Math.sin(yaw);
    return {height: spec.height_m + .04, axes: [[c, s], [-s, c]] as [number, number][],
      corners: [[hl, hw], [hl, -hw], [-hl, hw], [-hl, -hw]].map(([u, v]) => [x + u! * c - v! * s, y + u! * s + v! * c] as [number, number])};
  };
  const apart = (a: [number, number][], b: [number, number][], axes: [number, number][]) => axes.some(([nx, ny]) => {
    const pa = a.map(([x, y]) => x * nx + y * ny), pb = b.map(([x, y]) => x * nx + y * ny);
    return Math.max(...pa) < Math.min(...pb) || Math.max(...pb) < Math.min(...pa);
  });
  const base = fleet();
  let refused = 0, onlyBounds = 0;
  for (let seed = 0; seed <= 60; seed++) {
    const bodies = base.robots.map(r => {
      const m = patrolRobot(seed, r.id, r.pose.t, r.yaw_rad, r.patrol_route);
      return {id: r.id, archetype: r.archetype_id, x: m.position[0], y: m.position[1], yaw: m.yaw,
        ...rect(r.archetype_id, m.position[0], m.position[1], m.yaw)};
    });
    let blocked = false, boundsBlocked = false;
    for (const b of bodies) {
      for (const box of map.static_aabbs) {
        if (box.min_m[2] >= b.height) continue;
        const corners: [number, number][] = [[box.min_m[0], box.min_m[1]], [box.max_m[0], box.min_m[1]],
          [box.min_m[0], box.max_m[1]], [box.max_m[0], box.max_m[1]]];
        if (!apart(b.corners, corners, [...b.axes, [1, 0], [0, 1]])) blocked = true;
        // The rule as it was: the docked footprint's axis-aligned bounds (turning and placement margins included).
        const {halfX, halfY} = dockedChassisFootprint(b.yaw, ARCHETYPE_CATALOG[b.archetype]!);
        if (!(b.x + halfX < box.min_m[0] || b.x - halfX > box.max_m[0] ||
          b.y + halfY < box.min_m[1] || b.y - halfY > box.max_m[1])) boundsBlocked = true;
      }
      if (b.corners.some(([x, y]) => x < 0 || y < 0 || x > map.room_width_m || y > map.room_depth_m)) blocked = true;
      for (const o of bodies) if (o.id !== b.id && !apart(b.corners, o.corners, [...b.axes, ...o.axes])) blocked = true;
    }
    let threw = false;
    try { fleet(seed); } catch (e) { threw = true; expect(String(e)).toMatch(new RegExp(`Excluded patrol seed ${seed}: \\S+ obstructed at tick zero`)); }
    expect(threw).toBe(blocked);
    if (blocked) refused++;
    if (boundsBlocked && !blocked) onlyBounds++;
  }
  // Seeds 0-60: a chassis overlaps something in 13; the old axis-aligned bounds also refused 13 more whose chassis
  // touched nothing (26 refusals in all, every one mobile-manip-01 between prep tables 2 and 4).
  expect({refused, onlyBounds}).toEqual({refused: 13, onlyBounds: 13});
  // Seed 2, the old refused control: its bounds reach prep table 2, its chassis does not.
  expect(() => fleet(2)).not.toThrow();
});
test('seed moves the actual rack collider and grease traction while leaving freezer frost in its surveyed position', () => {
  const f = fleet(8), m = f.patrolWorld!;
  const clear = patrolRecord(m, f.hazards);
  f.toggleHazard('speedrack_aisle',true);
  expect(clear.active_hazards).toEqual([]);
  expect(patrolRecord(m, f.hazards)).toEqual({...clear, active_hazards:['speedrack_aisle']});
  const rack=f.activeObstacles().find(b=>b.id==='hazard-speedrack-aisle')!;
  for(const i of [0,1] as const) expect((rack.min_m[i]+rack.max_m[i])/2).toBeCloseTo(m.rackCenterM[i],12);
  expect(surfaceFrictionAt(7.35,10.1,true,m.wetCenterM)).toBeGreaterThan(surfaceFrictionAt(7.35,10.1,true));
  expect(surfaceFrictionAt(4.4,6,true,m.wetCenterM)).toBe(surfaceFrictionAt(4.4,6,true));
});
test('the first exposure sees the seeded material at a newly staged robot before either motor turns', () => {
  const f = fleet(8), position: [number,number,number] = [7.35,10.1,0];
  const id = f.addRobot('omni-3','staged-omni',{position,yaw:0});
  const material = () => f.snapshot().robots.find(r => r.id === id)!.mechanics.contact.fl_mu;
  const pose = f.snapshot().robots.find(r => r.id === id)!.pose_blender_m;
  expect([pose.x, pose.y, pose.z]).toEqual(position);
  const spec = ARCHETYPE_CATALOG['omni-3']!, x = position[0]+Math.max(.24,spec.wheelbase_m)/2;
  const y = position[1]+Math.max(.22,spec.track_width_m)/2;
  const dry = material(), wet = surfaceFrictionAt(x,y,true,f.patrolWorld!.wetCenterM);
  f.toggleHazard('wet_floor',true);
  expect(f.tick).toBe(0);
  expect(material()).toBeCloseTo(wet,12);
  expect(Math.abs(wet-surfaceFrictionAt(x,y,true))).toBeGreaterThan(.03);
  f.toggleHazard('wet_floor',false);
  expect(material()).toBe(dry);
});
test('seeded peers begin physical travel at different times in the native drive', async () => {
  await initKitchenWasm();
  const f = new CommissaryFleetController(map,'patrol',undefined,true,'fixed-map',patrolWorld(0));
  expect(f.initializeNativeMechanics()).toBe(true);
  const pose = (id: string) => f.robots.find(r => r.id === id)!.pose.t.slice(0,2);
  const tug = 'ackermann-tug-01', courier = 'omni-courier-01', tugStart = pose(tug), courierStart = pose(courier);
  const travel = (id: string, start: number[]) => Math.hypot(...pose(id).map((value,i) => value-start[i]!));
  const until = (tick: number) => {
    while (f.tick < tick) f.step(1/32,{collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:.72,source:'neutral',frame_seq:0,latency_ms:0});
  };
  until(10);
  expect(travel(tug,tugStart)).toBeLessThan(1e-9);
  until(20);
  expect(travel(tug,tugStart)).toBeGreaterThan(.001);
  expect(travel(courier,courierStart)).toBeLessThan(1e-9);
  until(36);
  expect(travel(courier,courierStart)).toBeGreaterThan(.001);
});
test('native four-corner tires report the shifted grease under the actual contact coordinates', async () => {
  const bindings = await initKitchenWasm();
  if (!bindings) throw Error('Missing native kitchen drive');
  const member = patrolWorld(8), [x,y] = member.wetCenterM;
  const body = Float64Array.of(1,7.35,10.1,0,0,0,0,.32,.23,30,2,.52,.36,.4,7.35,11,0,1,0,0,2);
  const sample = (offset?: [number,number]) => {
    const drive = new bindings.WasmKitchenPhysics();
    try {
      if (offset) drive.set_spill_offset(...offset);
      return Array.from(drive.step_fleet(18,20,1/32,true,body)).slice(15,19);
    } finally { drive.free?.(); }
  };
  expect(sample()).toEqual(sample([0,0]));
  const shifted = sample([x-7.35,y-8.70]);
  expect(Math.max(...shifted)).toBeGreaterThan(Math.max(...sample())+.1);
  const expected = [[.26,.18],[.26,-.18],[-.26,.18],[-.26,-.18]].map(([dx,dy]) =>
    surfaceFrictionAt(body[1]!+dx!,body[2]!+dy!,true,member.wetCenterM));
  for (let i=0;i<4;i++) expect(shifted[i]!).toBeCloseTo(expected[i]!,12);
});
async function worldBindings() {
  const url = new URL('../static/kitchen/world/', import.meta.url);
  const mod = await import(new URL('frob_kitchen_world.js',url).href);
  mod.initSync({module: new WebAssembly.Module(await Bun.file(new URL('frob_kitchen_world_bg.wasm',url)).arrayBuffer())});
  return mod as KitchenWorldBindings;
}
test('an unseeded patrol preserves 128 physical ticks of both the drive and the articulated G1', async () => {
  // Reference traces measured on the original deployed a41fabf5 binaries, before either spill API existed (the G1's
  // without its bumper, whose per-tick fields came later, on the same FrankenSim 37ec624 module). The world module has since
  // moved to crate df72957a on FrankenSim b446d333: the controller's sole re-seat, docking and trot changes, and the
  // FrankenSim speed bundle's rounding. They move this 4 s walk's last tick 0.13 mm in the plane, 5 urad in yaw and 5 um
  // in height from the archived trace. The G1's digest is the new module's; the archived last tick, checked below with
  // ten times that change as its bound, keeps a larger change of physics from passing as a re-pin.
  await initKitchenWasm();
  const f = new CommissaryFleetController(map,'patrol',undefined,true,'fixed-map');
  f.addRobot('optimus');
  expect(f.initializeNativeMechanics()).toBe(true);
  const drive = createHash('sha256'), world = createHash('sha256');
  // The drive archived at dcc74446 (e6afc9d9…) projected the courier's forward speed through
  // the inverse rotation. Correcting its lateral sign first changes the native input at tick 2.
  // Keep the old positions at peak separation (1.516 mm for the courier, 0.055 mm for its
  // nearby peer) as independent bounds on the new trace. The other three robots replay exactly.
  for (let tick=1;tick<=128;tick++) {
    const state = f.step(1/32,{collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:.72,source:'neutral',frame_seq:0,latency_ms:0});
    drive.update(JSON.stringify(state));
    for (const robot of state.robots) expect(robot.mechanics.contact.bumper_force_n).toBe(0);
    if (tick === 66) {
      const courier = state.robots.find(r => r.id === 'omni-courier-01')!.pose_blender_m;
      const dx = courier.x - 7.157950328817131;
      expect(dx).toBeGreaterThan(0); // the corrected approach passes east of the old one
      expect(Math.hypot(dx, courier.y - 9.592669397717286)).toBeLessThan(.002);
    }
    if (tick === 128) {
      const peer = state.robots.find(r => r.id === 'optimus-01')!.pose_blender_m;
      expect(Math.hypot(peer.x - 7.133145713075949, peer.y - 6.985353587118766)).toBeLessThan(.0001);
    }
  }
  expect(drive.digest('hex')).toBe('ee8fd57f35830d96ebf6f7f3b0a843675be1d290825ba7e97027bab7805bd081');
  // Replay the exact pre-hull collider input that produced the archived physical trace.
  const urdf = await Bun.file(new URL('../../apps/kitchen_world_wasm/tests/fixtures/g1-boxes.urdf',import.meta.url)).text();
  expect(createHash('sha256').update(urdf).digest('hex')).toBe('7fc370339a8b7d74735961c8f54d5bf5156ff3166c3b7d2325ff069b4022170f');
  const native = new WorldFleet(await worldBindings(), {g1:{...worldRobotModels().g1!,urdf,hullNames:[],hullCounts:[],hullPoints:[]}});
  let last: Omit<NonNullable<ReturnType<typeof native.read>>,'bumper'> | undefined;
  try {
    native.sync([{id:'g1-01',archetype:'g1',x:7.32,y:3.2,yaw:.6}],[]);
    native.command('g1-01',.22,0,.05);
    for (let tick=0;tick<128;tick++) {
      native.step(1/32);
      // The physical trace: the reading less its bumper, which reads contacts over each tick's substeps (its fields
      // and per-tick maximum were added after this reference; the motion is unchanged).
      const {bumper: _, ...physical} = native.read('g1-01')!;
      world.update(JSON.stringify(physical));
      last = physical;
    }
  } finally { native.dispose(); }
  expect(world.digest('hex')).toBe('26a112e725855e114f7b2389d3bb0ca239b0aa8f004dc8cdd425f6319b41c074');
  // The archived trace's last tick, 4 s in (digest a8083d3a..., FrankenSim 37ec624).
  const archived = {t:[7.9307201688556574,3.751591440451494,.7075738496714294],
    yaw:.8100508321700853,roll:-.0011444628540601225,pitch:.007949394386926984,heave:-.07662833224390198};
  expect(Math.hypot(last!.t[0]!-archived.t[0]!,last!.t[1]!-archived.t[1]!)).toBeLessThan(.0013);
  expect(Math.abs(last!.t[2]!-archived.t[2]!)).toBeLessThan(5e-5);
  for (const key of ['yaw','roll','pitch'] as const) expect(Math.abs(last![key]-archived[key])).toBeLessThan(5e-5);
  expect(Math.abs(last!.heave-archived.heave)).toBeLessThan(5e-5);
});
test('the current patrol G1 matches the native hull fixture at every one of 128 physical ticks', async () => {
  const fixtures = new URL('../../apps/kitchen_world_wasm/tests/fixtures/',import.meta.url);
  const urdf = await Bun.file(new URL('g1.urdf',fixtures)).text();
  const hulls: Record<string,number[][]> = await Bun.file(new URL('g1.hulls.json',fixtures)).json();
  const hullNames = Object.keys(hulls);
  expect(hullNames.length).toBeGreaterThan(0);
  const bindings = await worldBindings();
  const reference = new WorldFleet(bindings, {g1:{...worldRobotModels().g1!,urdf,hullNames,
    hullCounts:hullNames.map(n => hulls[n]!.length),hullPoints:hullNames.flatMap(n => hulls[n]!.flat())}});
  const live = new WorldFleet(bindings,worldRobotModels());
  try {
    for (const fleet of [reference,live]) {
      fleet.sync([{id:'g1-01',archetype:'g1',x:7.32,y:3.2,yaw:.6}],[]);
      fleet.command('g1-01',.22,0,.05);
    }
    for (let tick=0;tick<128;tick++) {
      reference.step(1/32);
      live.step(1/32);
      expect(reference.read('g1-01')).toBeDefined();
      expect(live.read('g1-01')).toEqual(reference.read('g1-01'));
      expect(live.timeS).toBe(reference.timeS);
    }
  } finally { reference.dispose(); live.dispose(); }
});
test('the same sideways load slides a grippy body on seeded grease, while an adjacent dry contact holds', async () => {
  const bindings = await worldBindings();
  const [x,y] = patrolWorld(3).wetCenterM;
  const run = (startY: number, withSpill: boolean) => {
    const w = new bindings.KitchenWorld(.0025,3.4,0,-9.81);
    try {
      w.add_floor(0,.78);
      if (withSpill) w.set_floor_spill(x-.8,y-1.5,x+.8,y+1.5,.14);
      w.add_prop_box('loaded-crate',8,.10,.10,.08,x,startY,.081,1,0,0,0,.78);
      for(let i=0;i<120;i++) w.step(.005);
      return w.body_q('loaded-crate')[0]!-x;
    } finally { w.free(); }
  };
  const wet = run(y,true), dry = run(y,false), outside = run(y+2.4,true);
  expect(wet).toBeGreaterThan(.12);
  expect(Math.abs(dry)).toBeLessThan(.03);
  expect(Math.abs(outside-dry)).toBeLessThan(1e-5);
});

test('the patrol hazard reaches the G1 feet through the fleet controller and changes the executed walk', async () => {
  const bindings = await worldBindings(), models = worldRobotModels();
  const member = patrolWorld(3), [x,y] = member.wetCenterM;
  await initKitchenWasm();
  function walk(wet: boolean) {
    const f = new CommissaryFleetController(map,'patrol',undefined,true,'fixed-map',member);
    expect(f.initializeNativeMechanics()).toBe(true);
    const id = f.addRobot('g1','g1-probe',{position:[x,y,0],yaw:Math.PI/2});
    f.setGoalPosition(id,[x,y+1.6,0]);
    f.toggleHazard('wet_floor',wet);
    f.checkPatrolStart();
    expect(f.robots.find(r => r.id === id)!.pose.t).toEqual([x,y,0]);
    const world = new WorldFleet(bindings,models);
    f.useWorldPhysics(world);
    let fallTick: number | null = null;
    const progress: number[] = [];
    try {
      for (let tick=1;tick<=96;tick++) {
        f.step(1/32,{collision_risk:0,steering_rad:0,accel_mps2:0,speed_mps:.72,source:'neutral',frame_seq:0,latency_ms:0});
        const body = world.read(id)!;
        if (body.fallen && fallTick === null) fallTick = tick;
        progress.push(body.station[1]-y);
      }
      return {progress,fallTick};
    } finally { world.dispose(); }
  }
  const dry = walk(false), wet = walk(true);
  console.log('G1 at seed 3 spill, 96 ticks', {dryM:dry.progress.at(-1), wetM:wet.progress.at(-1),
    dryFall:dry.fallTick, wetFall:wet.fallTick});
  expect(dry.fallTick).toBeNull();
  expect(dry.progress.at(-1)!).toBeGreaterThan(.4);
  // A better future controller may retain balance. The changed material must still reach the physical feet.
  expect(wet.progress.every(Number.isFinite)).toBe(true);
  expect(Math.max(...dry.progress.map((d,i) => Math.abs(d-wet.progress[i]!)))).toBeGreaterThan(.001);
}, 30000);
