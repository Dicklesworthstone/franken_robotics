import {beforeAll, expect, test} from 'bun:test';
import {Vector3} from 'three';
import {MeshoptDecoder} from 'three/examples/jsm/libs/meshopt_decoder.module.js';
import {addPack, solid} from './figures/three-kit';
import {ownPlace} from './figures/envelope';
import {initKitchenWasm} from './kitchen/badas_edge';
import {KitchenCadFleet} from './kitchen/body_mesh';
import {ARCHETYPE_CATALOG} from './kitchen/frankensim_physics';
import {BUILTIN_COMMISSARY, CommissaryFleetController} from './kitchen/lie_fleet';
import {SOLE_FLOOR_MARGIN_M} from './kitchen/sole_contact';
import {planarPose, robotEnvelopeAgent, SpatialContactWorld} from './kitchen/spatial_contacts';

beforeAll(async () => {
  await MeshoptDecoder.ready;
  const bytes = await Bun.file(new URL('../static/figures/g1.bin', import.meta.url)).arrayBuffer();
  addPack('g1', new Uint8Array(bytes), MeshoptDecoder);
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
});
const idle = {source: 'idle', frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0};
type Rig = NonNullable<ReturnType<KitchenCadFleet['visuals']['get']>>;

// Independent of the renderer's merged/batched buffers. Rebuild the donor surface vertices
// from the registered parts and their individual transforms under the actual accepted links.
function donorShoe(rig: Rig, side: 'left' | 'right') {
  return rig.posed.filter(p => p.link.name === side + '.ankle.roll' || p.link.name === side + '.toe')
    .flatMap(({link, node}) => link.parts.filter(p => p.s === 'optimus-shoe' || p.s === 'optimus-toe' ||
      p.s === 'mesh:g1/' + side + '_ankle_roll_link').map(part => {
        const vertices = solid(part.s, part.d).getAttribute('position'), local = ownPlace(part);
        const points = Array.from({length: vertices.count}, (_, i) => new Vector3().fromBufferAttribute(vertices, i).applyMatrix4(local));
        return {node, points};
      }));
}
function lowest(shoe: ReturnType<typeof donorShoe>) {
  let gap = Infinity;
  const v = new Vector3();
  for (const {node, points} of shoe) {
    node.updateWorldMatrix(true, false);
    for (const p of points) gap = Math.min(gap, v.copy(p).applyMatrix4(node.matrixWorld).y);
  }
  return gap;
}

test('actual WASM patrol shows CAD single and double support independently of the four planar loads', () => {
  const fleet = new CommissaryFleetController(), cad = new KitchenCadFleet();
  const robots = fleet.robots.slice(0, 2);
  fleet.setRobotArchetype(robots[0]!.id, 'optimus');
  fleet.setRobotArchetype(robots[1]!.id, 'g1');
  let packet = fleet.snapshot();
  cad.sync(packet.robots, packet.focal_robot, null, false);
  const cases = robots.map(({id}) => {
    const rig = cad.visuals.get(id)!;
    return {id, rig, left: donorShoe(rig, 'left'), right: donorShoe(rig, 'right'), single: 0, double: 0, moving: 0};
  });
  for (const c of cases) expect(c.left.reduce((n, s) => n + s.points.length, 0)).toBeGreaterThan(1000);
  for (let i = 0; i < 120; i++) {
    packet = fleet.step(1 / 60, idle);
    expect(packet.engine_backend).toBe('rust-wasm-delassus-frob-lie');
    cad.sync(packet.robots, packet.focal_robot, null, false);
    cad.sampleAcceptedSoles(packet.tick);
    for (const c of cases) {
      const soles = c.rig.soles!.reading!, robot = packet.robots.find(r => r.id === c.id)!;
      expect(soles.tick).toBe(packet.tick);
      for (const side of ['left', 'right'] as const) {
        const gap = lowest(c[side]);
        expect(soles[side].floorGapM).toBeCloseTo(gap, 6);
        expect(soles[side].nearFloor).toBe(gap <= SOLE_FLOOR_MARGIN_M);
        if ((soles[side].stanceTravelM ?? 0) > 0.001) c.moving++;
      }
      if (soles.left.nearFloor && soles.right.nearFloor) c.double++;
      if (soles.left.nearFloor !== soles.right.nearFloor) {
        const {fl_load_n, fr_load_n, rl_load_n, rr_load_n} = robot.mechanics.contact;
        if (Math.min(fl_load_n!, fr_load_n!, rl_load_n!, rr_load_n!) > 1) c.single++;
      }
    }
  }
  for (const c of cases) {
    expect(c.single).toBeGreaterThan(45);
    expect(c.double).toBeGreaterThan(5);
    expect(c.moving).toBeGreaterThan(10);
  }
  expect(cad.visuals.get(packet.robots[2]!.id)!.soles).toBeUndefined();
  cad.sync([], '', null, false);
});

test('accepted sole material measures exact tangential translation, excludes airborne travel and forgets a skipped interval', () => {
  const fleet = new CommissaryFleetController(undefined, 'service'), cad = new KitchenCadFleet();
  const packet = fleet.snapshot(), robot = packet.robots.find(r => r.archetype_id === 'optimus')!;
  cad.sync([robot], robot.id, null, false);
  const rig = cad.visuals.get(robot.id)!, root = rig.container;
  const sample = (tick: number) => { cad.sampleAcceptedSoles(tick); return rig.soles!.reading!.left; };
  expect(sample(0).nearFloor).toBe(true);
  root.position.x += 0.03;
  root.position.z += 0.04;
  expect(sample(1).stanceTravelM).toBeCloseTo(0.05, 10);
  expect(sample(1).stanceTravelM).toBeCloseTo(0.05, 10);
  root.position.y += 0.1;
  expect(sample(2).nearFloor).toBe(false);
  root.position.z += 1.2;
  expect(sample(3).stanceTravelM).toBeCloseTo(0.05, 10);
  root.position.y -= 0.1;
  expect(sample(4)).toMatchObject({nearFloor: true, stanceTravelM: 0, partialStance: false});
  root.position.x += 0.4;
  expect(sample(8)).toMatchObject({stanceTravelM: 0, partialStance: true});
  expect(sample(0)).toMatchObject({stanceTravelM: 0, partialStance: false});
  cad.sync([], '', null, false);
});

test('an actual G1 shoe can roll from heel to toe without recording the distance between successive contact points', () => {
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, 'service'), cad = new KitchenCadFleet();
  const robot = fleet.snapshot().robots.find(r => r.archetype_id === 'g1')!;
  cad.sync([robot], robot.id, null, false);
  const rig = cad.visuals.get(robot.id)!, root = rig.container;
  root.position.set(0, 0, 0);
  root.rotation.set(0, 0, 0);
  const left = donorShoe(rig, 'left')[0]!;
  left.node.updateWorldMatrix(true, false);
  const sole = left.points.map(p => p.clone().applyMatrix4(left.node.matrixWorld));
  const lowestIndex = (a: number) => {
    let height = Infinity, index = -1;
    for (const [i, v] of sole.entries()) {
      const y = v.x * Math.sin(a) + v.y * Math.cos(a);
      if (y < height) { height = y; index = i; }
    }
    return index;
  };
  const rotatedX = (v: Vector3, a: number) => v.x * Math.cos(a) - v.y * Math.sin(a);
  const setRoll = (angle: number) => {
    root.rotation.z = angle;
    const v = sole[lowestIndex(angle)]!;
    root.position.y = -v.x * Math.sin(angle) - v.y * Math.cos(angle);
  };
  const radians = Math.PI / 180;
  setRoll(12 * radians);
  cad.sampleAcceptedSoles(0);
  for (let tick = 1; tick <= 48; tick++) {
    const a = (12.5 - 0.5 * tick) * radians, b = a - 0.5 * radians;
    // Roll the real polyhedral sole about its floor contact. Translation holds this
    // material point fixed horizontally, while the active heel/toe contact changes.
    const pivot = sole[lowestIndex((a + b) / 2)]!;
    root.position.x += rotatedX(pivot, a) - rotatedX(pivot, b);
    setRoll(b);
    cad.sampleAcceptedSoles(tick);
  }
  const first = sole[lowestIndex(12 * radians)]!, last = sole[lowestIndex(-12 * radians)]!;
  expect(Math.abs(last.x - first.x)).toBeGreaterThan(0.13);
  expect(rig.soles!.reading!.left.floorGapM).toBeCloseTo(0, 6);
  expect(rig.soles!.reading!.left.stanceTravelM).toBeLessThan(0.0005);
  cad.sync([], '', null, false);
});

test('an actual CCD stop preserves both posed G1 shoes until the next admitted motor step', () => {
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, 'service');
  const cad = new KitchenCadFleet(), id = 'g1-01';
  for (const peer of [...fleet.robots]) if (peer.id !== id) fleet.removeRobot(peer.id);
  const start = fleet.snapshot().robots[0]!.pose_blender_m;
  fleet.setTaskPath(id, [[start.x + 3, start.y, 0]], 'Walk straight along the aisle');
  let packet = fleet.snapshot();
  cad.sync(packet.robots, id, null, false);
  const rig = cad.visuals.get(id)!, shoes = [donorShoe(rig, 'left')[0]!, donorShoe(rig, 'right')[0]!];
  for (let i = 0; i < 90 && shoes.every(shoe => lowest([shoe]) < 0.04); i++) {
    packet = fleet.step(1 / 60, idle);
    cad.sync(packet.robots, id, null, false);
  }
  expect(packet.engine_backend).toBe('rust-wasm-delassus-frob-lie');
  expect(Math.max(...shoes.map(shoe => lowest([shoe])))).toBeGreaterThan(0.04);
  const world = new SpatialContactWorld(), spec = ARCHETYPE_CATALOG.g1!;
  const r = packet.robots[0]!.pose_blender_m;
  expect(Math.abs(r.yaw)).toBeLessThan(1e-8);
  world.registerAgent(robotEnvelopeAgent(id, spec));
  // Bring the actual fleet chassis flush with a stationary, vertical side of a steel workbench.
  world.addFixture('bench', [{shape: {kind: 'box', c: [r.x + spec.hull_half_len_m + 0.04, r.y, 0.65], half: [0.04, 0.6, 0.65]}}]);
  let accepted = NaN, hits = 0;
  fleet.setMotionAcceptance((from, to) => {
    const pose = (p: typeof r) => planarPose(p.x, p.y, p.yaw, p.z);
    const motion = {from: pose(from.robots[0]!.pose_blender_m), to: pose(to.robots[0]!.pose_blender_m)};
    world.setAgentPose(id, motion.from, {base: motion.from});
    const sweep = world.resolve([{id, root: motion, links: {base: motion}}]);
    hits += sweep.contacts.filter(c => c.a.fixture === 'bench' || c.b.fixture === 'bench').length;
    accepted = sweep.agents.get(id)!.fraction;
    return new Map([[id, accepted]]);
  });
  const old = shoes.map(shoe => shoe.node.matrixWorld.clone());
  for (let i = 0; i < 6; i++) {
    packet = fleet.step(1 / 60, idle);
    cad.sync(packet.robots, id, null, false);
    expect(accepted).toBe(0);
    expect(packet.robots[0]!.velocity.speed_mps).toBe(0);
    for (const [j, shoe] of shoes.entries()) {
      shoe.node.updateWorldMatrix(true, false);
      const a = new Vector3(), b = new Vector3();
      let drift = 0;
      for (const point of shoe.points) drift = Math.max(drift,
        a.copy(point).applyMatrix4(old[j]!).distanceTo(b.copy(point).applyMatrix4(shoe.node.matrixWorld)));
      expect(drift).toBeLessThan(1e-7);
    }
  }
  expect(hits).toBeGreaterThan(0);
  const held = packet.robots[0]!.joints.gait_blend!;
  const at = packet.robots[0]!.pose_blender_m;
  fleet.setMotionAcceptance(null);
  fleet.setTaskPath(id, [[at.x, at.y, 0]], 'Hold at the workbench');
  const released = fleet.step(1 / 60, idle).robots[0]!;
  expect(released.velocity.speed_mps).toBeLessThan(0.01);
  expect(released.joints.gait_blend).toBeCloseTo(held - Math.PI / (60 * rig.body.cycle!), 10);
  cad.sync([], '', null, false);
});
