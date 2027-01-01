import {beforeAll, describe, expect, test} from 'bun:test';
import {Box3, Group, Mesh, Scene, SphereGeometry, Vector3} from 'three';
import {GLTFLoader} from 'three/examples/jsm/loaders/GLTFLoader.js';
import {MeshoptDecoder} from 'three/examples/jsm/libs/meshopt_decoder.module.js';
import {addPack, meshesReady} from './figures/three-kit';
import * as thermal from '../static/kitchen/thermal/fs_kitchen_engine.js';
import {initKitchenWasm} from './kitchen/badas_edge';
import {KitchenCadFleet} from './kitchen/body_mesh';
import {kitchenRobotBody} from './kitchen/contact_footprints';
import {ARCHETYPE_CATALOG} from './kitchen/frankensim_physics';
import {KitchenStaffCrew, parseStaffManifest, type StaffFrame, type StaffMotionProposal, type StaffPreset, type StaffRigManifest} from './kitchen/kitchen_staff';
import {CommissaryFleetController, manifestFromKitchenFiles, quatFromRpy} from './kitchen/lie_fleet';
import {fittedStaffRetreatClear, ServiceContacts, visibleSolids} from './kitchen/meal_contacts';
import {MealProps} from './kitchen/meal_props';
import {KitchenWalkMap} from './kitchen/meal_navigation';
import {KitchenMealService, mealStations, minestroneIngredients, type FloorPoint} from './kitchen/meal_service';
import {measureKitchenLab, withColdChain, withRangeBurners} from './kitchen/meal_thermal';
import {MealWorkcell} from './kitchen/meal_workcell';
import {
  MealTraffic,
  SEPARATION_DOCK_M,
  convexHull,
  hullDistance,
  solidsFootprint,
  staffFootprint,
  staffTrafficAgent,
  TRAFFIC_MARGIN_M,
  TRAFFIC_STALL_S,
  trafficBlockers,
  trafficDispatch,
  type TrafficAgent,
  type TrafficBlocker,
  type TrafficPlan,
} from './kitchen/meal_traffic';
import {SpatialContactWorld, bodyLinkShapes, composePose, interpolatePose, invertPose, planarPose, poseFromThreeMatrix, robotEnvelopeAgent, solidGap, staffAgentDef, staffProposal, transformPoint, vesselAgentDef, type FrameResolution, type RigidPose, type SolidShape, type Vec3} from './kitchen/spatial_contacts';
import {handModel} from './kitchen/staff_hand_contacts';

// The real commissary: its fixtures as contact solids, its walk map, the staff rigs. People only (robots enter as
// measured footprints in the decision-level cases).
const asset = '../static/kitchen/assets/commissary_catering_3200';
let room: ReturnType<typeof manifestFromKitchenFiles>;
let rigs: StaffRigManifest;
let glbScene: import('three').Group;

beforeAll(async () => {
  const scene = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
  const metadata = await Bun.file(new URL(`${asset}.site_metadata.json`, import.meta.url)).json();
  room = manifestFromKitchenFiles(metadata, scene);
  rigs = parseStaffManifest(await Bun.file(new URL('../static/kitchen/staff/staff_rig_manifest.json', import.meta.url)).json());
  glbScene = (await new GLTFLoader().parseAsync(await Bun.file(new URL(`${asset}.glb`, import.meta.url)).arrayBuffer(), '')).scene;
});

const walkMap = () => new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.30, 1.85);

// Start contact replays from a real dispatch, then seed the observed traffic state.
function plannedTrack(traffic: MealTraffic, id: string) {
  const track = traffic['tracks'].get(id);
  if (!track?.plan) throw new Error('No route for ' + id);
  return track as typeof track & {plan: TrafficPlan};
}

interface Person {
  id: string;
  preset: StaffPreset;
  at: {x: number; y: number; yaw: number};
  load?: {id: string; mass_kg: number; size_m: [number, number, number]};
}

/** People walking the real kitchen with their solids in contact, each dispatched from its traffic plan (or, without traffic, straight down the walk map). */
class Floor {
  readonly dt = 1 / 30;
  readonly world = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0});
  readonly crew = new KitchenStaffCrew(rigs);
  readonly walk = walkMap();
  readonly traffic: MealTraffic | null;
  readonly goals = new Map<string, {goal: FloorPoint; yaw?: number; revision: number; seq: number; arrivedAt: number | null; load?: Person['load']}>();
  readonly registered = new Set<string>();
  frames: StaffFrame[] = [];
  last: FrameResolution | null = null;
  time = 0;
  agentContacts = 0;
  penetrating = 0;

  constructor(people: Person[], useTraffic: boolean) {
    this.world.addFixturesFromGltf(glbScene);
    this.traffic = useTraffic ? new MealTraffic(this.walk, room.room_width_m, room.room_depth_m) : null;
    for (const p of people) {
      this.crew.dispatch({staff_id: p.id, seq: 1, preset: p.preset, at: p.at, goal: p.at, activity: p.load ? 'carry' : 'walk', load: p.load});
      this.goals.set(p.id, {goal: [p.at.x, p.at.y], revision: -1, seq: 1, arrivedAt: null, load: p.load});
    }
    this.frames = this.crew.frames();
  }

  send(id: string, goal: FloorPoint, yaw?: number) {
    const g = this.goals.get(id)!;
    Object.assign(g, {goal, yaw, revision: -1, arrivedAt: null});
  }

  step() {
    const pending: StaffMotionProposal[] = this.crew.propose(this.dt);
    for (const s of pending) {
      if (this.registered.has(s.staff_id)) continue;
      this.world.registerAgent(staffAgentDef(s.staff_id, s.volumes_from));
      this.registered.add(s.staff_id);
    }
    const r = this.world.resolve(pending.map(staffProposal));
    this.last = r;
    for (const c of r.contacts) {
      if (c.penetrating) this.penetrating++;
      const owner = (x: string) => x.split('/load/')[0]!;
      if (c.a.agent && c.b.agent && owner(c.a.agent) !== owner(c.b.agent)) this.agentContacts++;
    }
    for (const s of pending) this.crew.commitFraction(s.staff_id, r.agents.get(s.staff_id)?.fraction ?? 0);
    this.frames = this.crew.frames();
    this.time += this.dt;
    const crossing = (f: StaffFrame) => this.goals.get(f.staff_id)!.arrivedAt === null;
    this.traffic?.observe(this.dt, this.frames.map(f => staffTrafficAgent(f, crossing(f) ? 'crossing' : 'idle')), trafficBlockers(r));
    for (const f of this.frames) this.direct(f);
  }

  private direct(f: StaffFrame) {
    const g = this.goals.get(f.staff_id)!;
    const at: FloorPoint = [f.root.x, f.root.y];
    if (g.arrivedAt === null && Math.hypot(at[0] - g.goal[0], at[1] - g.goal[1]) < 0.08) g.arrivedAt = this.time;
    let plan: TrafficPlan;
    if (this.traffic) {
      plan = this.traffic.plan(f.staff_id, at, g.goal, g.yaw);
      if (plan.revision === g.revision) return;
      g.revision = plan.revision;
    } else {
      if (g.revision === 0) return;
      g.revision = 0;
      plan = {id: f.staff_id, state: 'go', route: this.walk.route(at, g.goal), goal: g.goal, goalYaw: g.yaw, waitFor: null, reason: 'walk map', revision: 0};
    }
    const d = trafficDispatch(plan, at);
    this.crew.dispatch({
      staff_id: f.staff_id, seq: ++g.seq, goal: {x: d.stand[0], y: d.stand[1], yaw: d.yaw}, via: d.via.map(([x, y]) => ({x, y})),
      activity: g.load ? 'carry' : 'walk', load: g.load, walk_facing_rad: d.facing,
    });
  }

  run(seconds: number) {
    for (let k = 0; k < seconds / this.dt; k++) {
      this.step();
      if ([...this.goals.values()].every(g => g.arrivedAt !== null)) break;
    }
    return Object.fromEntries([...this.goals].map(([id, g]) => [id, g.arrivedAt]));
  }
}

// The blind aisle on the east side: chef-line (p95) brings a 12 kg stockpot south while chef-prep (p50) takes a sheet
// pan north; neither sees the other until the corner. Outside: chef-prep starts below the aisle; inside: already in it.
const LINE: Person = {id: 'chef-line', preset: 'p95', at: {x: 14.5, y: 13.6, yaw: -Math.PI / 2}, load: {id: 'stockpot', mass_kg: 12, size_m: [0.36, 0.36, 0.3]}};
const prepAt = (variant: 'outside' | 'inside'): Person => ({
  id: 'chef-prep', preset: 'p50', at: variant === 'inside' ? {x: 13.82, y: 10.6, yaw: Math.PI / 2} : {x: 12.95, y: 7.9, yaw: Math.PI / 2},
  load: {id: 'sheet-pan', mass_kg: 2.5, size_m: [0.33, 0.46, 0.06]},
});
const blindAisle = (variant: 'outside' | 'inside', useTraffic: boolean) => {
  const floor = new Floor([LINE, prepAt(variant)], useTraffic);
  floor.send('chef-line', [13.85, 8.7]);
  floor.send('chef-prep', [13.4, 14.0]);
  return {floor, arrived: floor.run(45)};
};

describe('meal traffic on the real kitchen floor', () => {
  test('a robot holding a hotel pan retreats from the fitted rack before turning down its aisle', async () => {
    const dir = new URL('../static/kitchen/', import.meta.url), loader = new GLTFLoader();
    const load = async (name: string) => (await loader.parseAsync(await Bun.file(new URL(name, dir)).arrayBuffer(), '')).scene;
    const manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
    const {installEquipmentContacts} = await import(new URL('equipment.mjs', dir).href);
    const fitted = glbScene.clone(true);
    installEquipmentContacts(fitted, manifest, await load('fixtures/equipment_contacts.glb'));
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.addFixturesFromGltf(fitted);
    const props = await MealProps.load(mealStations(manifest.fixtures), id => load('meal/' + id + '.glb'));
    const hotel = visibleSolids(props.cargo.get('pasta-pan')!);
    const robot = 'optimus-01', fixture = 'fx_speedrack_8', yaw = 2.2376564666437133;
    const base = planarPose(11.731719857841675, 9.447635711742453, yaw);
    const pan: RigidPose = {p: [11.184051141413725, 9.909729435149083, .959417710153604],
      q: [-.005805345036306822, .007748046034075029, .879250457983482, .47626137559905113]};
    const proposal: RigidPose = {p: [11.198416588983822, 9.928608996362811, .894548117392149],
      q: [-.047962075555994785, .02209100430000988, .870591739582028, .4891642360280604]};
    const grip = composePose(invertPose(base), pan);
    world.registerAgent({id: robot, kind: 'robot', links: []});
    world.setAgentPose(robot, base);
    world.registerAgent(vesselAgentDef('pasta-pan', [0, 0, 0], hotel));
    const g1 = planarPose(11.817148031483526, 8.518001727213731, 2.737975600682857);
    const stay = {from: g1, to: g1};
    world.registerAgent(robotEnvelopeAgent('g1-01', ARCHETYPE_CATALOG.g1!));
    world.setAgentPose('g1-01', g1, {base: g1});
    const sweep = (a: RigidPose, b: RigidPose, from: RigidPose, to: RigidPose) =>
      world.resolve([{id: robot, root: {from: a, to: b}, links: {}, carried: {'pasta-pan': {from, to}}},
        {id: 'g1-01', root: stay, links: {base: stay}}]);
    const stopped = sweep(base, base, pan, proposal), contact = stopped.contacts[0]!;
    expect(stopped.agents.get(robot)!.fraction).toBe(0);
    expect([contact.a.agent, contact.a.shape, contact.b.fixture, contact.b.shape, contact.toi])
      .toEqual(['pasta-pan', 8, fixture, 188, 0]);
    expect(contact.gap_m).toBeCloseTo(.0004452938064502772, 10);
    const blockers = trafficBlockers(stopped), blocker = blockers.get(robot)!;
    expect(blocker.agents).toHaveLength(0);
    expect(blocker.cargoFixture!.id).toBe(fixture);
    for (const i of [0, 1]) expect(blocker.cargoFixture!.away[i]).toBeCloseTo(contact.normal[i]!, 10);
    const position: FloorPoint = [base.p[0], base.p[1]];
    const body = ARCHETYPE_CATALOG.optimus!, cs = Math.cos(yaw), sn = Math.sin(yaw);
    const corners: FloorPoint[] = [];
    for (const x of [-body.hull_half_len_m, body.hull_half_len_m])
      for (const y of [-body.hull_half_wid_m, body.hull_half_wid_m])
        corners.push([position[0] + cs * x - sn * y, position[1] + sn * x + cs * y]);
    const mesh = props.cargo.get('pasta-pan')!.clone();
    mesh.position.set(pan.p[0], pan.p[2], -pan.p[1]);
    mesh.quaternion.set(pan.q[0], pan.q[2], -pan.q[1], pan.q[3]);
    const box = new Box3().setFromObject(mesh);
    for (const x of [box.min.x, box.max.x]) for (const z of [box.min.z, box.max.z]) corners.push([x, -z]);
    const carrier: TrafficAgent = {id: robot, kind: 'robot', activity: 'crossing', yaw, position,
      carrying_kg: 2.04040829140626, footprint: convexHull(corners)};
    const parked: TrafficAgent = {id: 'g1-01', kind: 'robot', activity: 'idle', position: [g1.p[0], g1.p[1]],
      yaw: 2.737975600682857, footprint: [[11.36532307184689, 8.390420552175243], [12.03742283387878, 8.10339135372486],
        [12.268972991120163, 8.645582902252219], [11.596873229088272, 8.932612100702602]]};
    for (const hz of [30, 32]) {
      const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
      traffic.observe(0, [carrier, parked]);
      traffic.plan(parked.id, parked.position, parked.position, parked.yaw);
      traffic.plan(robot, position, [5.891, 13.221500005960465]);
      const dt = Math.ceil(.16 * hz) / hz;
      for (let t = 0; t < 3 && traffic.current(robot)!.state !== 'yield'; t += dt) traffic.observe(dt, [carrier, parked], blockers);
      const retreat = traffic.current(robot)!;
      expect(retreat.state).toBe('yield');
      expect(retreat.waitFor).toBe(fixture);
      expect(retreat.facing).toBe(yaw);
      const q = retreat.route[0]!;
      expect((q[0] - position[0]) * contact.normal[0] + (q[1] - position[1]) * contact.normal[1]).toBeGreaterThan(.09);
      const subgoal: FloorPoint = [11.7, 11.3];
      const heading = Math.atan2(subgoal[1] - q[1], subgoal[0] - q[0]);
      const route = [planarPose(q[0], q[1], yaw), planarPose(q[0], q[1], heading), planarPose(...subgoal, heading)];
      let from = base;
      for (const to of route) {
        for (let tick = 0; tick < hz; tick++) {
          const a = interpolatePose({from, to}, tick / hz), b = interpolatePose({from, to}, (tick + 1) / hz);
          const held = composePose(b, grip), r = sweep(a, b, composePose(a, grip), held).agents.get(robot)!;
          expect(r.fraction).toBe(1);
          expect(r.carried['pasta-pan']).toEqual(held);
        }
        from = to;
      }
    }
  });
  for (const hz of [30, 32]) {
    test(`a queued cook clears the drain worker's reaching arm at ${hz} Hz`, () => {
      const crew = new KitchenStaffCrew(rigs);
      const world = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0});
      world.addFixturesFromGltf(glbScene);
      const prep = 'chef-prep', line = 'chef-line', dt = 1 / hz;
      const at = {x: 13.76809372068, y: 8.89440727652, yaw: 0};
      const dock = {x: 13.74228, y: 8.8944, yaw: 0};
      const raised = {x: 13.94228, y: 8.8944, z: 1.478};
      // The observed P50 grip and drain stand. Replay the walking P95 to
      // within 5 mm of its stopped root, retaining its articulated gait pose.
      crew.dispatch({staff_id: prep, seq: 1, preset: 'p50', at, goal: at, activity: 'prep', gesture: 'touch',
        work_point: {x: 13.738155293274907, y: 8.716310880981704, z: 0.8533542240858142}});
      for (let i = 0; i < 48; i++) crew.step(1 / 30);
      const entry = {x: 13.90492414438642, y: 5.876213992272275, yaw: 1.81166542053};
      crew.dispatch({staff_id: line, seq: 1, preset: 'p95', at: entry, activity: 'walk',
        goal: {x: entry.x + 5 * Math.cos(entry.yaw), y: entry.y + 5 * Math.sin(entry.yaw), yaw: entry.yaw}});
      for (let i = 0; i < 93; i++) crew.step(1 / 30);
      for (const p of crew.propose(1 / 30)) {
        world.registerAgent(staffAgentDef(p.staff_id, p.volumes_from));
        const pose = staffProposal(p);
        world.setAgentPose(p.staff_id, pose.root.from, Object.fromEntries(Object.entries(pose.links).map(([id, link]) => [id, link.from])));
        crew.commitFraction(p.staff_id, 0);
      }
      const frame = (id: string) => crew.frames().find(f => f.staff_id === id)!;
      const positions = () => [staffTrafficAgent(frame(prep), 'working'), staffTrafficAgent(frame(line), 'idle')];
      const [worker, waiter] = positions() as [TrafficAgent, TrafficAgent];
      expect(Math.hypot(waiter.position[0] - 13.211946, waiter.position[1] - 8.693222)).toBeLessThan(0.005);
      const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
      traffic.observe(0, [worker, waiter]);
      const workingPlan = traffic.plan(prep, worker.position, [dock.x, dock.y], dock.yaw);
      const queued = traffic.plan(line, waiter.position, worker.position);
      expect(queued.state).toBe('queue');
      expect(queued.waitFor).toBe(prep);

      crew.dispatch({staff_id: prep, seq: 2, goal: dock, activity: 'prep', gesture: 'touch', work_point: raised});
      const initial = crew.propose(dt);
      const blocked = world.resolve(initial.map(staffProposal));
      for (const p of initial) crew.commitFraction(p.staff_id, blocked.agents.get(p.staff_id)!.fraction);
      const hit = blocked.contacts.find(c => c.a.agent === prep && c.b.agent === line)!;
      expect([hit.a.link, hit.b.link, hit.toi]).toEqual(['upper_arm_R', 'forearm_R', 0]);
      expect(hit.gap_m).toBeCloseTo(0.0005855, 5);
      expect(Math.hypot(hit.point[0] - 13.504292, hit.point[1] - 8.657555, hit.point[2] - 1.151154)).toBeLessThan(0.005);

      // Replay the two fitted contact shapes as separate rigid robot links. The full human rigs stay in the floor world.
      const robotArms = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0});
      for (const p of initial) {
        const link = p.staff_id === prep ? hit.a.link : hit.b.link;
        const volumes = p.volumes_from.filter(v => v.capsule_id === link);
        expect(volumes).toHaveLength(1);
        robotArms.registerAgent({...staffAgentDef(p.staff_id, volumes), kind: 'robot'});
      }
      const closing = robotArms.resolve(initial.map(staffProposal));
      expect(closing.contacts).toContainEqual(expect.objectContaining({a: hit.a, b: hit.b, toi: 0, gap_m: hit.gap_m}));
      expect(closing.agents.get(prep)?.fraction).toBe(0);

      const blockers = trafficBlockers(blocked);
      expect(blockers.get(prep)?.fraction).toBe(0);
      traffic.observe(dt, [worker, waiter]);
      expect(traffic.current(line)).toBe(queued);
      traffic.observe(dt, [worker, {...waiter, activity: 'working'}], blockers);
      expect(traffic.current(line)).toBe(queued);
      expect(traffic.waitingForSeparation(prep)).toBe(false);

      traffic.observe(dt, [worker, waiter], blockers);
      const retreat = traffic.current(line)!;
      expect(retreat.state).toBe('make-way');
      expect(retreat.facing).toBe(waiter.yaw);
      expect(traffic.current(prep)).toBe(workingPlan);
      expect(traffic.waitingForSeparation(prep)).toBe(true);
      const step = trafficDispatch(retreat, waiter.position);
      const away = blockers.get(prep)!.away![line]!;
      expect((waiter.position[0] - step.stand[0]) * away[0] + (waiter.position[1] - step.stand[1]) * away[1]).toBeGreaterThan(0.2);
      crew.dispatch({staff_id: line, seq: 2, activity: 'walk', walk_facing_rad: step.facing,
        goal: {x: step.stand[0], y: step.stand[1], yaw: step.facing}, via: step.via.map(([x, y]) => ({x, y}))});
      const start = world.gapsBetween(hit.a, hit.b, 0.01);
      expect(start).toHaveLength(1);
      const startingGap = start[0]!.gap_m;
      expect(startingGap).toBeCloseTo(hit.gap_m, 5);
      let minimumGap = startingGap, minimumAdmission = 1, waitFrames = 0, elapsed = 0;
      for (let i = 0; i < 2.75 * hz; i++) {
        const hold = traffic.waitingForSeparation(prep);
        if (hold) waitFrames++;
        const proposals = crew.propose(dt).map(p => hold && p.staff_id === prep ? crew.previewFraction(prep, 0) : p);
        if (i === 0) {
          const opening = robotArms.resolve(proposals.map(staffProposal));
          expect(opening.agents.get(line)?.fraction).toBe(1);
          expect(opening.contacts).toHaveLength(0);
          const [separated] = robotArms.gapsBetween(hit.a, hit.b, room.room_width_m);
          expect(separated?.gap_m).toBeGreaterThan(hit.gap_m);
        }
        const accepted = world.resolve(proposals.map(staffProposal));
        if (i === 0) {
          const [opened] = world.gapsBetween(hit.a, hit.b, room.room_width_m);
          expect(opened?.gap_m).toBeGreaterThan(startingGap);
        }
        for (const p of proposals) {
          const share = accepted.agents.get(p.staff_id)!.fraction;
          minimumAdmission = Math.min(minimumAdmission, share);
          crew.commitFraction(p.staff_id, p.dt_s === 0 ? 0 : share);
        }
        const close = world.gapsBetween({agent: prep}, {agent: line}, 0.01);
        for (const c of close) minimumGap = Math.min(minimumGap, c.gap_m);
        elapsed += dt;
        if (elapsed >= 0.16) { traffic.observe(elapsed, positions(), trafficBlockers(accepted)); elapsed = 0; }
      }
      expect(minimumAdmission).toBe(1);
      expect(minimumGap).toBeGreaterThan(0);
      expect(minimumGap).toBeLessThan(0.01);
      expect(waitFrames).toBeGreaterThan(0);
      expect(traffic.waitingForSeparation(prep)).toBe(false);
      const end = frame(line).root, hand = frame(prep).sockets.pinch_grip_R;
      expect(Math.hypot(end.x - waiter.position[0], end.y - waiter.position[1])).toBeGreaterThan(0.25);
      expect(end.yaw).toBeCloseTo(waiter.yaw, 8);
      expect(Math.hypot(hand[0] - raised.x, hand[1] - raised.y, hand[2] - raised.z)).toBeLessThan(0.012);
    });
  }
  test('the idle line cook clears a loaded withdrawal stopped by its forearm at the pasta range', () => {
    // Original P50 torso–P95 forearm contact while backing the full hotel
    // away from the range. Neither planner had an outstanding walking goal.
    const crew = new KitchenStaffCrew(rigs);
    for (const [id, preset, at] of [
      ['chef-prep', 'p50', {x:13.590016, y:8.841762, yaw:0}],
      ['chef-line', 'p95', {x:13.024987, y:8.857253, yaw:1.684462}],
    ] as const) crew.dispatch({staff_id:id,preset,at,goal:at,activity:'walk',seq:1});
    const frame = (id: string) => crew.frames().find(f => f.staff_id === id)!;
    const carrier = staffTrafficAgent(frame('chef-prep'), 'withdrawing');
    const run = (activity: TrafficAgent['activity'], fraction: number) => {
      const peer = staffTrafficAgent(frame('chef-line'), activity);
      const map = walkMap(), traffic = new MealTraffic(map, room.room_width_m, room.room_depth_m);
      traffic.plan(carrier.id, carrier.position, carrier.position, carrier.yaw);
      const prior = traffic.plan(peer.id, peer.position, peer.position, peer.yaw);
      const norm = Math.hypot(.966142508, -.249785441);
      const away: FloorPoint = [.966142508 / norm, -.249785441 / norm];
      traffic.observe(.2, [carrier, peer], new Map([[carrier.id, {fraction, agents: [peer.id], away: {[peer.id]: away}}]]));
      return {map, peer, away, traffic, plan: traffic.current(peer.id)!, prior};
    };
    const blocked = run('idle',0), end = blocked.plan.route.at(-1)!;
    expect(blocked.plan.state).toBe('make-way');
    expect(blocked.plan.waitFor).toBe(carrier.id);
    expect(blocked.traffic.waitingForSeparation(carrier.id)).toBe(true);
    expect(blocked.traffic.waitingForSeparation(blocked.peer.id)).toBe(false);
    expect(blocked.plan.facing).toBe(blocked.peer.yaw);
    expect(blocked.map.clear(blocked.peer.position,end)).toBe(true);
    expect((end[0]-blocked.peer.position[0])*-blocked.away[0] +
      (end[1]-blocked.peer.position[1])*-blocked.away[1]).toBeGreaterThan(.15);
    blocked.traffic.observe(.2, [carrier, {...blocked.peer, position:end}], new Map());
    expect(blocked.traffic.waitingForSeparation(carrier.id)).toBe(false);
    for (const control of [run('idle',1),run('working',0)]) {
      expect(control.plan).toEqual(control.prior);
      expect(control.traffic.waitingForSeparation(carrier.id)).toBe(false);
    }
  });
  test('a laden carrier backs off a cook whose commanded sidestep is physically blocked', async () => {
    const loader = new GLTFLoader(), manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
    const props = await MealProps.load(mealStations(manifest.fixtures), async id =>
      (await loader.parseAsync(await Bun.file(new URL(`../static/kitchen/meal/${id}.glb`, import.meta.url)).arrayBuffer(), '')).scene);
    const solids = visibleSolids(props.cargo.get('pasta-pan')!);
    // The trained shift stopped here on hotel solid 8. The largest ball tangent
    // to this patch inside the fitted capsule reproduces its exact surface witness.
    const midpoint: Vec3 = [11.19114074190402, 9.15501745210846, 1.0479700059161992];
    const normal: Vec3 = [.9491060642922741, -.297724817232733, -.10275024052217738];
    const gap = .0007012453709565047;
    const radius = rigs.rigs.p95.collision_capsules.find(v => v.capsule_id === 'forearm_L')!.radius_m;
    const center = midpoint.map((v, i) => v - normal[i]! * (gap / 2 + radius)) as Vec3;
    const armPose: RigidPose = {p: center, q: [0, 0, 0, 1]};
    const patch = {kind: 'sphere' as const, c: [0, 0, 0] as Vec3, r: radius};
    const pan: RigidPose = {p: [11.36406838471884, 9.15014677814482, .953884074589521],
      q: [-.018181632554231095, .0049647360736619905, .9883368917183395, .15111243529873036]};
    const lift: RigidPose = {p: [11.364522540072752, 9.155814858331095, .9798275147957989],
      q: [.0017583295071331158, -.0006073491222305243, .9881313392372223, .15360011660686185]};
    const base = planarPose(12.072488331372325, 9.136852445239317, 0);
    const baseXY: FloorPoint = [base.p[0], base.p[1]], cookXY: FloorPoint = [11.035776189929795, 9.423897224222731];
    const cook: TrafficAgent = {id: 'chef-line', kind: 'person', activity: 'idle', position: cookXY, yaw: 3.141042167952957,
      footprint: convexHull([cookXY, ...solidsFootprint([{shape: patch, pose: armPose}])])};
    const robot: TrafficAgent = {id: 'optimus-01', kind: 'robot', activity: 'crossing', carrying_kg: 1.7904082914062602 + .25,
      position: baseXY, yaw: 0, footprint: convexHull([baseXY, ...solidsFootprint(solids.map(shape => ({shape, pose: pan})))])};
    for (const hz of [30, 32]) {
      const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
      world.registerAgent({id: robot.id, kind: 'robot', links: []});
      world.setAgentPose(robot.id, base);
      world.registerAgent(vesselAgentDef('pasta-pan', [0, 0, 0], solids));
      world.attachVessel('pasta-pan', robot.id);
      world.registerAgent({id: cook.id, kind: 'human', links: [{id: 'forearm_L', shapes: [patch]}]});
      world.setAgentPose(cook.id, armPose);
      const sweep = (chassis: RigidPose, hotel: RigidPose) => world.resolve([
        {id: robot.id, root: {from: base, to: chassis}, links: {}, carried: {'pasta-pan': {from: pan, to: hotel}}},
        {id: cook.id, root: {from: armPose, to: armPose}, links: {forearm_L: {from: armPose, to: armPose}}},
      ]);
      const frozen = sweep(base, lift), hit = frozen.contacts[0]!;
      expect(frozen.agents.get(robot.id)!.fraction).toBe(0);
      expect([hit.a.agent, hit.a.shape, hit.b.link, hit.toi]).toEqual(['pasta-pan', 8, 'forearm_L', 0]);
      expect(hit.gap_m).toBeCloseTo(gap, 10);
      for (let i = 0; i < 3; i++) {
        expect(hit.point[i]).toBeCloseTo(midpoint[i]!, 10);
        expect(hit.normal[i]).toBeCloseTo(normal[i]!, 10);
      }
      const blockers = trafficBlockers(frozen);
      const walk = walkMap(), traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
      traffic.observe(0, [cook, robot]);
      traffic.plan(cook.id, cook.position, cook.position, cook.yaw);
      traffic.plan(robot.id, robot.position, [5.891, 13.221500005960465]);
      // The workcell observes after the first whole physics tick beyond 160 ms.
      const sense = Math.ceil(.16 * hz) / hz;
      for (let i = 0; i < Math.floor(1 / sense); i++) traffic.observe(sense, [cook, robot], blockers);
      expect(traffic.current(robot.id)!.state).toBe('hold');
      expect(traffic.current(cook.id)!.state).toBe('make-way');
      for (let i = 0; i < Math.ceil(2 / sense) && traffic.current(robot.id)!.state !== 'make-way'; i++) {
        traffic.observe(sense, [cook, robot], blockers);
      }
      const retreat = traffic.current(robot.id)!;
      expect(retreat.state).toBe('make-way');
      expect(retreat.waitFor).toBe(cook.id);
      expect(retreat.facing).toBe(robot.yaw);
      expect(traffic.current(cook.id)!.state).toBe('hold');
      traffic.observe(sense, [cook, robot], blockers);
      expect(traffic.current(robot.id)).toBe(retreat);
      const target = retreat.route[0]!, dx = target[0] - base.p[0], dy = target[1] - base.p[1];
      expect(walk.clear(baseXY, target)).toBe(true);
      const scale = .012 / Math.hypot(dx, dy);
      const step = (p: RigidPose): RigidPose => ({p: [p.p[0] + dx * scale, p.p[1] + dy * scale, p.p[2]], q: p.q});
      const opening = sweep(step(base), step(pan));
      expect(opening.contacts).toHaveLength(0);
      expect(opening.agents.get(robot.id)!.fraction).toBe(1);
      expect(opening.agents.get(robot.id)!.carried['pasta-pan']).toEqual(step(pan));
      expect(solidGap(solids[8]!, step(pan), patch, armPose).gap).toBeGreaterThan(.01);
    }
  });
  for (const variant of ['outside', 'inside'] as const) {
    test(`blind aisle (${variant}): opposing loaded cooks pass without touching; one gives way, as the rules rank them`, () => {
      const {floor, arrived} = blindAisle(variant, true);
      expect(arrived['chef-line']).not.toBeNull();
      expect(arrived['chef-prep']).not.toBeNull();
      expect(arrived['chef-line']!).toBeLessThan(20);
      expect(arrived['chef-prep']!).toBeLessThan(25);
      expect(floor.agentContacts).toBe(0);
      expect(floor.penetrating).toBe(0);
      // Outside, the lighter sheet pan waits off the aisle for the stockpot; inside, chef-prep already in the
      // single-file stretch has the way and the stockpot waits at its head.
      const waits = variant === 'outside' ? 'chef-prep' : 'chef-line';
      const gaveWay = floor.traffic!.events.filter(e => ['yield', 'make-way', 'detour', 'hold', 'queue', 'blocked'].includes(e.state));
      expect(gaveWay.map(e => `${e.id} ${e.state} ${e.waitFor}`)).toEqual([`${waits} yield ${waits === 'chef-prep' ? 'chef-line' : 'chef-prep'}`]);
    });
  }

  test('blind aisle without traffic: the same walk-map routes lock the two cooks together', () => {
    const {floor, arrived} = blindAisle('inside', false);
    expect(arrived['chef-line'] === null || arrived['chef-prep'] === null).toBe(true);
    expect(floor.agentContacts).toBeGreaterThan(500);
  });

  test('deterministic: the same floor gives the same decisions at the same times', () => {
    const a = blindAisle('inside', true).floor.traffic!.events;
    const b = blindAisle('inside', true).floor.traffic!.events;
    expect(JSON.stringify(b)).toBe(JSON.stringify(a));
  });

  test('a stand on the clearance edge of a counter is reachable (svc-mech-44: "no route" to the prep board)', () => {
    // chef-prep was held "no route" 5.58 m from the board: the stance cell's centre lies inside the counter
    // clearance. The goal now ends on the open cells within GOAL_APRON_M that see it.
    const floor = new Floor([{id: 'chef-prep', preset: 'p50', at: {x: 7.135, y: 13.631, yaw: 0.909}}], true);
    floor.send('chef-prep', [1.5597, 13.4136], Math.PI / 2);
    floor.step();
    const plan = floor.traffic!.current('chef-prep')!;
    expect(plan.state).toBe('go');
    expect(plan.route.at(-1)).toEqual([1.5597, 13.4136]);
    const arrived = floor.run(20);
    expect(arrived['chef-prep']).not.toBeNull();
    expect(arrived['chef-prep']!).toBeLessThan(10);
    expect(floor.traffic!.events.some(e => e.reason === 'no route')).toBe(false);
  });
});

describe('meal traffic decisions with a robot', () => {
  const shoulderCase = 'a carried produce tray meeting the G1 shoulder gives both owners opposite measured separation directions with %s geometry';
  const shoulderTimeoutMs = 60_000;
  test.each(['startup', 'loaded'] as const)(shoulderCase, async geometry => {
    const body = kitchenRobotBody('g1'), loaded = geometry === 'loaded';
    // The figure mesh registry is process-wide. Preserve the caller's actual cache in either suite order.
    const cacheWasLoaded = meshesReady(body);
    if (cacheWasLoaded !== loaded && process.env.FROB_G1_TRAY_TEST !== geometry) {
      // Bun's repository-wide discovery can leave new pipe descriptors above Darwin's posix_spawn limit.
      const child = Bun.spawn([process.execPath, 'test', import.meta.path, '-t', shoulderCase.replace('%s', geometry)], {
        env: {...process.env, FROB_G1_TRAY_TEST: geometry},
        stdio: ['inherit', 'inherit', 'inherit'], timeout: shoulderTimeoutMs,
      });
      expect(await child.exited).toBe(0);
      expect(meshesReady(body)).toBe(cacheWasLoaded);
      return;
    }
    if (loaded && !meshesReady(body)) {
      await MeshoptDecoder.ready;
      addPack('g1', new Uint8Array(await Bun.file(new URL('../static/figures/g1.bin', import.meta.url)).arrayBuffer()), MeshoptDecoder);
    }
    expect(meshesReady(body)).toBe(loaded);
    const fleet = new CommissaryFleetController(room, 'service');
    const robot = fleet.robots.find(r => r.id === 'g1-01')!;
    const robotId = robot.id, cookId = 'chef-prep', yaw = 2.8214140009239728;
    robot.pose = {t: [11.8241857926, 8.4508544144, 0], q: quatFromRpy(0, 0, yaw)};
    robot.yaw_rad = yaw;
    const packet = fleet.snapshot(), cad = new KitchenCadFleet();
    cad.sync(packet.robots.filter(r => r.id === robotId), robotId, null, false);
    cad.group.updateMatrixWorld(true);
    const joint = cad.visuals.get(robotId)!.posed.find(p => p.link.name === 'right.shoulder.pitch')!;
    const shoulder = poseFromThreeMatrix(joint.node.matrixWorld);
    const loader = new GLTFLoader();
    const manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
    const props = await MealProps.load(mealStations(manifest.fixtures), async id => {
      const asset = Bun.file(new URL(`../static/kitchen/meal/${id}.glb`, import.meta.url));
      return (await loader.parseAsync(await asset.arrayBuffer(), '')).scene;
    });
    const produce = props.cargo.get('produce')!, tray = visibleSolids(produce), shoulderShapes = bodyLinkShapes(joint.link);
    const at = {x: 12.2545901322, y: 9.1340590587, yaw: -1.9931995446};
    const crew = new KitchenStaffCrew(rigs);
    crew.dispatch({staff_id: cookId, seq: 1, preset: 'p50', at, goal: at, activity: 'walk'});
    const cook = crew.frames()[0]!, root = planarPose(at.x, at.y, at.yaw);
    const newWorld = () => {
      const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
      world.registerAgent({id: robotId, kind: 'robot', links: [{id: joint.link.name, shapes: shoulderShapes}]});
      world.setAgentPose(robotId, shoulder);
      world.registerAgent(staffAgentDef(cookId, cook.volumes));
      world.registerAgent(vesselAgentDef('produce', [0, 0, 0], tray));
      return world;
    };
    const proposal = staffProposal(crew.propose(1 / 30)[0]!);
    // Replay the level tray trajectory recorded against the startup shoulder.
    const from: RigidPose = {p: [12.105, 8.846, 1.09264], q: [0, 0, -.8142710057601152, .5804849086569007]};
    const to: RigidPose = {p: [11.985, 8.493, 1.09264], q: from.q};
    const holdShoulder = {from: shoulder, to: shoulder};
    const parked = {id: robotId, root: holdShoulder, links: {[joint.link.name]: holdShoulder}};
    if (loaded) {
      const clear = newWorld().resolve([parked, {...proposal, carried: {produce: {from, to}}}]);
      expect(clear.agents.get(cookId)!.fraction).toBe(1);
      expect(clear.contacts).toHaveLength(0);
      expect(trafficBlockers(clear).get(cookId)?.agents ?? []).toHaveLength(0);

      // In the render geometry the level tray stays above the OEM shoulder for the whole segment.
      const upright = produce.clone();
      upright.position.set(0, 0, 0);
      upright.quaternion.identity();
      upright.scale.set(1, 1, 1);
      upright.updateMatrixWorld(true);
      const base = new Box3();
      upright.traverseVisible(node => {
        if (!(node instanceof Mesh) || node.geometry.type !== 'BoxGeometry') return;
        const bounds = new Box3().setFromObject(node, true);
        if (bounds.min.y < base.min.y) base.copy(bounds);
      });
      expect(base.isEmpty()).toBe(false);
      const vertices: Vector3[] = [];
      for (const mesh of joint.node.children) if (mesh instanceof Mesh) {
        const positions = mesh.geometry.getAttribute('position');
        for (let i = 0; i < positions.count; i++) vertices.push(new Vector3().fromBufferAttribute(positions, i).applyMatrix4(mesh.matrixWorld));
      }
      expect(vertices.length).toBeGreaterThan(0);
      const verticalGap = from.p[2] + new Box3().setFromObject(upright, true).min.y - new Box3().setFromPoints(vertices).max.y;
      expect(verticalGap).toBeGreaterThan(.004);
      expect(verticalGap).toBeLessThan(.005);

      // Lower only the endpoint by 15 mm. A drawn shoulder vertex must enter the rectangular steel bottom.
      to.p[2] -= .015;
      const local = invertPose(to), interior = base.expandByScalar(-.00001);
      expect(vertices.some(p => {
        const [x, y, z] = transformPoint(local, [p.x, -p.z, p.y]);
        return interior.containsPoint(new Vector3(x, z, -y));
      })).toBe(true);
    }
    expect(solidGap(tray[0]!, to, shoulderShapes[0]!, shoulder).gap).toBeLessThan(-.001);
    proposal.carried = {produce: {from, to}};
    const world = newWorld();
    const hit = world.resolve([parked, proposal]), accepted = hit.agents.get(cookId)!;
    const touch = accepted.contacts.find(c => c.a.agent === 'produce' && c.b.link === joint.link.name)!;
    expect(touch).toBeDefined();
    expect(touch.a.shape).toBe(0);
    expect(accepted.fraction).toBeGreaterThan(0);
    expect(accepted.fraction).toBeLessThan(1);
    const blockers = trafficBlockers(hit);
    expect(blockers.get(cookId)!.agents).toEqual([robotId]);
    expect(blockers.get(robotId)!.agents).toEqual([cookId]);
    const away = blockers.get(cookId)!.away![robotId]!, opposite = blockers.get(robotId)!.away![cookId]!;
    const floorLength = Math.hypot(touch.normal[0], touch.normal[1]);
    expect(floorLength).toBeGreaterThan(0);
    expect(away[0]).toBeCloseTo(touch.normal[0] / floorLength, 10);
    expect(away[1]).toBeCloseTo(touch.normal[1] / floorLength, 10);
    expect(away[0] * opposite[0] + away[1] * opposite[1]).toBeCloseTo(-1, 8);
    const pos = accepted.carried.produce!;
    const person = staffTrafficAgent(cook, 'crossing');
    person.footprint = convexHull([...person.footprint, ...solidsFootprint(tray.map(shape => ({shape, pose: pos})))]);
    const recipe = minestroneIngredients;
    person.carrying_kg = recipe.carrotKg + recipe.cabbageKg + recipe.celeryKg + recipe.onionKg
      + recipe.spinachKg + recipe.zucchiniKg + .25;
    const robotGeometry = cad.visuals.get(robotId)!.posed.flatMap(({link, node}) =>
      bodyLinkShapes(link).map(shape => ({shape, pose: poseFromThreeMatrix(node.matrixWorld)})));
    const counterpart: TrafficAgent = {
      id: robotId, kind: 'robot', activity: 'idle', yaw,
      position: [robot.pose.t[0], robot.pose.t[1]], footprint: solidsFootprint(robotGeometry),
    };
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    const participants = [person, counterpart];
    traffic.observe(0, participants);
    traffic.plan(robotId, counterpart.position, counterpart.position, yaw);
    traffic.plan(cookId, person.position, [12.99565, 8.30559]);
    traffic.observe(1 / 6, participants, blockers);
    const plan = traffic.current(cookId)!;
    expect(plan.waitFor).toBe(robotId);
    expect(plan.facing).toBe(at.yaw);
    const waypoint = plan.route[0]!, dx = waypoint[0] - at.x, dy = waypoint[1] - at.y;
    expect((dx * away[0] + dy * away[1]) / Math.hypot(dx, dy)).toBeGreaterThan(.99);
    const back = planarPose(waypoint[0], waypoint[1], plan.facing!);
    const shifted: RigidPose = {p: [pos.p[0] + dx, pos.p[1] + dy, pos.p[2]], q: pos.q};
    const reverse = world.resolve([parked, {
      id: cookId, root: {from: root, to: back}, links: {}, carried: {produce: {from: pos, to: shifted}},
    }]);
    const retreat = reverse.agents.get(cookId)!;
    expect(retreat.fraction).toBe(1);
    expect(retreat.root.p[0]).toBeCloseTo(waypoint[0], 10);
    expect(retreat.root.p[1]).toBeCloseTo(waypoint[1], 10);
    const finalRotation = retreat.carried.produce!.q;
    expect(Math.abs(finalRotation.reduce((dot, value, i) => dot + value * pos.q[i]!, 0))).toBeCloseTo(1, 12);
  }, shoulderTimeoutMs);

  const probeCollision = 'the parked G1 wrist stops the real soup-probe approach until the cook has room';
  test(probeCollision, async () => {
    const body = kitchenRobotBody('g1');
    if (!meshesReady(body)) {
      if (!process.env.FROB_G1_PROBE_MESH) {
        const child = Bun.spawn([process.execPath, 'test', import.meta.path, '-t', probeCollision], {
          env: {...process.env, FROB_G1_PROBE_MESH: '1'}, stdio: ['inherit', 'inherit', 'inherit'], timeout: shoulderTimeoutMs,
        });
        expect(await child.exited).toBe(0);
        expect(meshesReady(body)).toBe(false);
        return;
      }
      await MeshoptDecoder.ready;
      addPack('g1', new Uint8Array(await Bun.file(new URL('../static/figures/g1.bin', import.meta.url)).arrayBuffer()), MeshoptDecoder);
    }
    const digit = 'index_03_R', wrist = 'right.wrist.roll';
    const finger: SolidShape = {kind:'hull',points:handModel('p95').bones.find(b => b.name === digit)!.vertices};
    const steel = bodyLinkShapes(body.links.find(l => l.name === wrist)!)[0]!;
    expect(finger.points.length).toBeGreaterThan(100);
    expect(steel.kind === 'hull' && steel.points.length > 40).toBe(true);
    // Accepted service tick 22585. The walking chef tries to withdraw from the G1.
    // Its distal phalanx swings into the wrist during that step even as the feet go back.
    const original = planarPose(11.814463384824,8.516736644715,2.737485910653);
    const metal: RigidPose = {p:[11.827186240230,8.744746109101,.779014979583],q:[-.235610212427,.578762777058,.554663790623,.549426569310]};
    const from: RigidPose = {p:[11.787168993329,8.724659198195,.777304816044],q:[-.084425625237,-.161411407626,.545562505787,.818034365764]};
    const to: RigidPose = {p:[11.792537433422,8.728991089819,.781458946955],q:[-.097445375498,-.160687634004,.547292836593,.815570005632]};
    const cook = {from:planarPose(11.906526313201,9.083490884087,-.993497252076),
      to:planarPose(11.906001327863,9.096813878051,-.993497252076)};
    const step = (chassis: RigidPose) => {
      const w = composePose(chassis,composePose(invertPose(original),metal));
      const world = new SpatialContactWorld({skin_m:.0015, slideIterations:0});
      world.registerAgent({id:'chef-line',kind:'human',links:[{id:digit,shapes:[finger]}]});
      world.registerAgent({id:'g1-01',kind:'robot',links:[{id:wrist,shapes:[steel]}]});
      world.setAgentPose('chef-line',cook.from,{[digit]:from});
      world.setAgentPose('g1-01',chassis,{[wrist]:w});
      const result=world.resolve([{id:'g1-01',root:{from:chassis,to:chassis},links:{[wrist]:{from:w,to:w}}},
        {id:'chef-line',root:cook,links:{[digit]:{from,to}}}]);
      return {before:solidGap(finger,from,steel,w).gap,after:solidGap(finger,to,steel,w).gap,
        fraction:result.agents.get('chef-line')!.fraction,contacts:result.contacts};
    };
    const blocked = step(original);
    expect(blocked.before).toBeGreaterThan(0);
    expect(blocked.after).toBeLessThan(-.005);
    expect(blocked.fraction).toBeLessThan(.01);
    expect(blocked.contacts.some(c => [c.a.link,c.b.link].includes(wrist) && [c.a.link,c.b.link].includes(digit))).toBe(true);
    // Isolate the change in floor placement with identical joint angles. The
    // normal service reached this chassis pose under its own actuators after making way.
    const open = step(planarPose(11.875821679761,6.733607972029,-1.524787019060));
    expect(open.before).toBeGreaterThan(2);
    expect(open.after).toBeGreaterThan(2);
    expect(open.fraction).toBe(1);
    expect(open.contacts).toHaveLength(0);
  }, shoulderTimeoutMs + 5000);
  const robotAgent = (id: string, archetype: string, x: number, y: number, yaw: number, activity: TrafficAgent['activity']): TrafficAgent => {
    const def = robotEnvelopeAgent(id, ARCHETYPE_CATALOG[archetype]!);
    const pose = planarPose(x, y, yaw);
    return {id, kind: 'robot', position: [x, y], yaw, activity, footprint: solidsFootprint(def.links[0]!.shapes.map(shape => ({shape, pose})))};
  };
  test('an idle P95 cook leaves the G1 approach clear even when stopping short of the bay', () => {
    // Seed 9 at the soup valve. The fixed tipping rest bounds the north side
    // of the aisle. A cook can finish the facing-held sidestep 6 cm early.
    const at = {x: 14.040407, y: 7.604546, yaw: -1.396715};
    // P95 standing hull measured at 170.19 s. A fresh walk pose puts
    // the hands elsewhere and changes which of the two bays is nearer.
    const cook: TrafficAgent = {
      id: 'chef-line', kind: 'person', activity: 'idle', position: [at.x, at.y], yaw: at.yaw,
      footprint: [
        [13.722621, 7.626450], [13.740840, 7.485362], [13.754727, 7.451838], [13.918797, 7.371142],
        [13.963188, 7.352755], [14.040407, 7.350184], [14.184268, 7.351837], [14.228659, 7.370225],
        [14.351621, 7.545017], [14.365508, 7.578541], [14.335352, 7.712528], [14.317300, 7.756110],
        [14.273719, 7.774162], [14.040407, 7.858909], [13.860546, 7.784408], [13.740673, 7.670032],
      ],
    };
    const robot = robotAgent('g1-01', 'g1', 11.767585, 8.333293, -2.351372, 'idle');
    const goal: FloorPoint = [13.751, 7.583];
    const radius = Math.max(...robot.footprint.map(([x, y]) => Math.hypot(x - robot.position[0], y - robot.position[1])));
    const clearance = (stop_m?: number) => {
      const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m, {
        yieldObstacles: () => [{id: 'vessel:soup-tipping-rest',
          footprint: [[14.303, 8.108], [14.487, 8.108], [14.487, 8.278], [14.303, 8.278]]}],
      });
      traffic.observe(0, [{...cook, stop_m}, robot]);
      traffic.plan(cook.id, cook.position, cook.position);
      traffic.plan(robot.id, robot.position, goal, Math.PI / 2);
      const plan = traffic.current(cook.id)!;
      expect(plan).toMatchObject({state: 'make-way', waitFor: robot.id, facing: cook.yaw});
      const [x, y] = plan.route.at(-1)!;
      const dx = x - at.x, dy = y - at.y;
      // The north bay clears G1 but occupies the next tray's swept path.
      expect(y).toBeLessThan(goal[1]);
      const hull = cook.footprint.map(([u, v]): FloorPoint => [u + dx, v + dy]);
      return hullDistance(goal, hull) - radius - TRAFFIC_MARGIN_M;
    };
    const exact = clearance(0);
    expect(exact).toBeGreaterThanOrEqual(0);
    expect(exact).toBeLessThan(.06);
    expect(clearance()).toBeGreaterThanOrEqual(.06);
  });
  test('a yielding Optimus leaves room to turn clear of the fitted speed racks', () => {
    // The roots before chef-prep crossed the parked robot after the raw vegetable transfer.
    const robot = robotAgent('optimus-01', 'optimus', 9.075173481, 5.886431975, -2.973178505, 'idle');
    const at = {x: 13.712366649, y: 8.206041475, yaw: Math.atan2(robot.position[1] - 8.206041475, robot.position[0] - 13.712366649)};
    const crew = new KitchenStaffCrew(rigs);
    crew.dispatch({staff_id: 'chef-prep', seq: 1, preset: 'p50', at, goal: at, activity: 'walk'});
    const cook = staffTrafficAgent(crew.frames()[0]!, 'crossing');
    const walk = walkMap(), body = ARCHETYPE_CATALOG.optimus!;
    const radius = Math.hypot(body.hull_half_len_m, body.hull_half_wid_m);
    const turn = {halfX: radius, halfY: radius};
    // The old raw shift sent its chassis to this bay and stopped the left toe on caster_0.
    const old: FloorPoint = [8.95, 4.85];
    expect(walk.clear(old, old)).toBe(true);
    expect(walk.clear(old, old, turn)).toBe(false);
    const planBay = () => {
      const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
      traffic.observe(0, [robot, cook]);
      traffic.plan(robot.id, robot.position, robot.position);
      traffic.plan(cook.id, cook.position, robot.position);
      traffic.observe(.17, [robot, cook]);
      const bay = traffic.current(robot.id)!;
      expect(bay.state).toBe('make-way');
      expect(bay.waitFor).toBe(cook.id);
      const end = bay.route.at(-1)!;
      expect(walk.clear(end, end, turn)).toBe(true);
      return end;
    };
    expect(planBay()).toEqual(planBay());
  });
  const personAgent = (id: string, x: number, y: number, yaw: number, activity: TrafficAgent['activity']): TrafficAgent => {
    const crew = new KitchenStaffCrew(rigs);
    crew.dispatch({staff_id: id, seq: 1, preset: 'p50', at: {x, y, yaw}, goal: {x, y, yaw}, activity: 'walk'});
    return staffTrafficAgent(crew.frames()[0]!, activity);
  };

  function passTraffic(robot: TrafficAgent, cook: TrafficAgent, route: FloorPoint[]) {
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    const agents = [cook, robot];
    traffic.observe(0, agents);
    traffic.plan(cook.id, cook.position, cook.position, cook.yaw);
    traffic.plan(robot.id, robot.position, route.at(-1)!, Math.PI / 2);
    traffic.dispatchedWalk(robot.id, route);
    traffic.observe(.17, agents);
    return {cook: traffic.current(cook.id)!, carrier: traffic.current(robot.id)!};
  }

  // Measured camera-clock dispatch from the range around the speed rack.
  const rangeToPass: FloorPoint[] = [[12.37, 9.028], [12.077, 9.192], [11.868, 9.413],
    [11.742, 9.69], [11.7, 10.023], [11.7, 11.3], [9.9, 12.9], [5.891, 13.048], [5.891, 13.2215]];

  test('a loaded turning aisle stays reserved for the pan while a cook clears it', () => {
    // The service-clock approach from the range. The shorter route around
    // chef-line fits the chassis but sweeps the pan across the holding cabinet.
    const robot = robotAgent('optimus-01', 'optimus', 13.37337, 8.59507, .733, 'crossing');
    robot.carrying_kg = 2.61;
    robot.footprint = convexHull([...robot.footprint, [14.45, 8.60], [14.45, 9]]);
    const goal: FloorPoint = [5.891, 13.2215];
    const route: FloorPoint[] = [[11.7, 9.3], [11.7, 11.3], [9.9, 12.9], [5.891, 13.048], goal];
    const walk = walkMap();
    const meet = (activity: 'idle' | 'working', loadedTurnM?: number) => {
      const cook = personAgent('chef-line', 12.09281, 9.62853, 2.81806, activity);
      return passTraffic({...robot, loadedTurnM}, cook, route);
    };
    const shortcut = meet('idle').carrier;
    expect(shortcut.state).toBe('detour');
    const radius = 1.17;
    expect(shortcut.route.some((p, i, path) =>
      !walk.clear(path[i - 1] ?? robot.position, p, {halfX: radius, halfY: radius}))).toBe(true);
    const idle = meet('idle', radius);
    expect(idle.cook).toMatchObject({state: 'make-way', waitFor: robot.id});
    expect(idle.carrier).toMatchObject({state: 'hold', waitFor: 'chef-line'});
    const working = meet('working', radius);
    expect(working.cook.waitFor).toBeNull();
    expect(working.carrier).toMatchObject({state: 'hold', waitFor: 'chef-line'});
  });

  test('the loaded turning aisle includes the sweep beside the carrier before its first step', () => {
    // Camera clock at the range. The path leads away from chef-line, but
    // the pan crossed the cook's upper torso for 11 ticks as the base turned.
    const robot = robotAgent('optimus-01', 'optimus', 13.348, 8.632, 0, 'crossing');
    robot.carrying_kg = 2.61;
    robot.footprint = convexHull([...robot.footprint, [14.26, 8.76], [14.2, 8.38]]);
    const at = {x: 13.807, y: 9.759, yaw: .998};
    const crew = new KitchenStaffCrew(rigs);
    crew.dispatch({staff_id: 'chef-line', seq: 1, preset: 'p95', at, goal: at, activity: 'walk'});
    const meet = (activity: 'idle' | 'working') => passTraffic(robot, staffTrafficAgent(crew.frames()[0]!, activity), rangeToPass);
    expect(meet('idle').carrier.state).toBe('go');
    robot.loadedTurnM = .964602;
    const idle = meet('idle');
    expect(idle.cook).toMatchObject({state: 'make-way', waitFor: robot.id});
    expect(idle.carrier).toMatchObject({state: 'hold', waitFor: 'chef-line'});
    const working = meet('working');
    expect(working.cook.waitFor).toBeNull();
    expect(working.carrier).toMatchObject({state: 'hold', waitFor: 'chef-line'});
    // After a half-turn the same load is pointing down the aisle. The
    // carrier can leave without sending a bystander across the route.
    robot.yaw = Math.PI;
    robot.footprint = robot.footprint.map(([x, y]) => [2 * robot.position[0] - x, 2 * robot.position[1] - y]);
    const aligned = meet('idle');
    expect(aligned.carrier.state).toBe('go');
    expect(aligned.cook.waitFor).toBeNull();
  });

  test('the loaded turning aisle stays clear when a yielding G1 stops short of its bay', () => {
    const robot = robotAgent('optimus-01', 'optimus', 13.38, 8.78, 2.688, 'crossing');
    robot.carrying_kg = 2.61;
    robot.loadedTurnM = .964602;
    const g1 = robotAgent('g1-01', 'g1', 11.59, 8.87, 1.86, 'idle');
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    traffic.observe(0, [robot, g1]);
    traffic.plan(g1.id, g1.position, g1.position);
    traffic.plan(robot.id, robot.position, rangeToPass.at(-1)!, Math.PI / 2);
    traffic.dispatchedWalk(robot.id, rangeToPass);
    // The G1 has reached its navigation tolerance, but its shoulder is
    // still in the way. A chassis-only replan would lead into it.
    traffic['setPlan'](plannedTrack(traffic, g1.id), 'make-way', [[11.55, 8.70]], robot.id, 'clear the aisle');
    traffic.observe(.17, [robot, g1]);
    expect(traffic.current(robot.id)).toMatchObject({state: 'hold', waitFor: g1.id});
    const next = traffic.current(g1.id)!;
    expect(next).toMatchObject({state: 'make-way', waitFor: robot.id});
    const bay = next.route.at(-1)!;
    expect(Math.hypot(bay[0] - g1.position[0], bay[1] - g1.position[1])).toBeGreaterThan(.25);
    const clear = robotAgent(g1.id, 'g1', ...bay, g1.yaw, 'idle');
    traffic.observe(.17, [robot, clear]);
    expect(traffic.current(robot.id)?.state).toBe('hold');
    traffic.observe(.17, [robot, clear]); // Past the quarter-second hold recheck.
    expect(traffic.current(robot.id)).toMatchObject({state: 'go', waitFor: null});
  });

  test('a loaded dog brakes before a sidestep takes it inside the holding cabinet clearance', () => {
    // Seed 124, world 30 Hz. The route goes around the end of the cabinet,
    // but the loaded gait drifts west of its first turn while stepping north.
    const from: FloorPoint = [13.445, 9.595], at: FloorPoint = [13.43, 9.609], dock: FloorPoint = [13.547, 9.533];
    const escape: FloorPoint[] = [[13.65, 9.65], [13.65, 13.15], [13.45, 13.35]];
    const walk = walkMap();
    expect(walk.clear(at, dock)).toBe(true);
    expect(walk.clear(at, [13.39, 9.645])).toBe(false);
    const dogAt = ([x, y]: FloorPoint) => ({
      ...robotAgent('quad-arm-01', 'quad-arm', x, y, 0, 'crossing'), carrying_kg: 1.19351,
    });
    const decide = (start: FloorPoint, facing?: number, blocked = false) => {
      const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
      const dog = dogAt(start);
      traffic.observe(0, [dog]);
      traffic.plan(dog.id, start, dock, 0);
      traffic['setPlan'](plannedTrack(traffic, dog.id), 'make-way', escape, 'chef-line', 'clear the burner', facing);
      const pin = new Map([[dog.id, {fraction: 0, agents: ['chef-line']}]]);
      traffic.observe(5 / 30, [dogAt(at)], blocked ? pin : undefined);
      return traffic;
    };
    const traffic = decide(from);
    expect(traffic.current('quad-arm-01')).toMatchObject({state: 'hold', route: [at], waitFor: 'chef-line'});
    traffic.observe(.3, [dogAt(at)]);
    expect(traffic.current('quad-arm-01')).toMatchObject({state: 'go', waitFor: null});
    expect(traffic.current('quad-arm-01')!.route.at(-1)).toEqual(dock);
    expect(decide(at).current('quad-arm-01')!.state).toBe('make-way');
    expect(decide(from, 0).current('quad-arm-01')!.state).toBe('make-way');
    expect(decide(from, undefined, true).current('quad-arm-01')!.state).toBe('make-way');
  });

  test.each(['idle', 'withdrawing'] as const)('a cook parking after beans cannot restart a loaded dog while last observed %s', activity => {
    // D1 at 252.19 s. The parking goal was dispatched one observation
    // before the empty cook changed from withdrawing to idle.
    const dog = robotAgent('quad-arm-01', 'quad-arm', 13.45203, 9.62571, .003, 'crossing');
    dog.carrying_kg = 1.159738078125;
    const cook = personAgent('chef-line', 13.55294, 8.58291, 0, activity);
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    const dock: FloorPoint = [13.547, 9.533];
    traffic.observe(0, [dog, cook]);
    traffic.plan(dog.id, dog.position, dock, 0);
    const carrier = plannedTrack(traffic, dog.id);
    traffic['setPlan'](carrier, 'hold', [dog.position], cook.id, 'stop before the fixture');
    const revision = traffic.revision(dog.id);
    traffic.plan(cook.id, cook.position, [13.82, 9.78]);
    expect(traffic.current(cook.id)).toMatchObject({state: 'queue', waitFor: dog.id});
    const peer = plannedTrack(traffic, cook.id);
    expect(traffic['routeZones'](peer).firm.some(z => z.owner === dog.id)).toBe(true);
    expect(traffic['giveWay'](carrier, peer, 'make-way', 'clear parking')).toBe(false);
    expect(traffic.current(dog.id)).toMatchObject({state: 'hold', revision, route: [dog.position]});
    traffic.observe(.3, [dog, {...cook, activity: 'idle'}]);
    expect(traffic.current(dog.id)).toMatchObject({state: 'go', waitFor: null});
    expect(traffic.current(dog.id)?.route.at(-1)).toEqual(dock);
    // The same cook can request the space from an unladen robot.
    const empty = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    empty.observe(0, [{...dog, carrying_kg: 0}, cook]);
    empty.plan(dog.id, dog.position, dock, 0);
    empty.plan(cook.id, cook.position, cook.position);
    expect(empty['routeZones'](plannedTrack(empty, cook.id)).movable.some(z => z.owner === dog.id)).toBe(true);
  });

  test('an empty walker keeps the route around a parked arm-dog on the way to the soup valve', () => {
    const walker = robotAgent('g1-01', 'g1', 11.56, 8.212, -1.056, 'crossing');
    const dog = robotAgent('quad-arm-01', 'quad-arm', 12.356, 8.061, .802, 'idle');
    const goal: FloorPoint = [13.751, 6.933];
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    traffic.observe(0, [walker, dog]);
    traffic.plan(dog.id, dog.position, dog.position, dog.yaw);
    traffic.plan(walker.id, walker.position, goal);
    traffic['resolve'](plannedTrack(traffic, walker.id), plannedTrack(traffic, dog.id), new Set(), undefined, new Map());
    const around = traffic.current(walker.id)!;
    expect(around).toMatchObject({state: 'detour', waitFor: null, reason: 'around quad-arm-01'});
    const dispatch = trafficDispatch(around, walker.position);
    expect(dispatch.toGoal).toBe(true);
    expect(dispatch.stand).toEqual(goal);
    expect(dispatch.via.length).toBeGreaterThan(0);
    expect(dispatch.via).toEqual(around.route.slice(0, -1));
  });

  test('a loaded board carrier waits in place when the cook clearing its aisle stops on the goal', () => {
    // D2 at 432 s. Sending the tray four metres down the aisle to
    // another queue point meant braking again on the very next step.
    const robot = robotAgent('optimus-01', 'optimus', 6.19305, 13.11858, -3.105, 'crossing');
    robot.carrying_kg = 2.165518;
    robot.loadedTurnM = .932;
    const cook = personAgent('chef-prep', 1.37064, 13.04977, Math.PI, 'idle');
    const goal: FloorPoint = [1.895, 13.24354];
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    traffic.observe(0, [robot, cook]);
    traffic.plan(cook.id, cook.position, [3.85564, 13.04883]);
    traffic.plan(robot.id, robot.position, goal, Math.PI / 2);
    const carrier = plannedTrack(traffic, robot.id), peer = plannedTrack(traffic, cook.id);
    traffic['setPlan'](carrier, 'hold', [robot.position], cook.id, 'chef-prep making way');
    traffic['setPlan'](peer, 'make-way', [cook.position], robot.id, 'clear the aisle');
    traffic['release'](carrier);
    expect(traffic.current(robot.id)).toMatchObject({state: 'queue', waitFor: cook.id, route: [robot.position]});
    traffic['release'](carrier);
    expect(traffic.current(cook.id)).toMatchObject({state: 'make-way', waitFor: robot.id});
    expect(traffic.current(cook.id)!.route.at(-1)).not.toEqual(cook.position);
    traffic.observe(.3, [robot, personAgent(cook.id, .674, 13.05, Math.PI, 'idle')]);
    expect(traffic.current(robot.id)).toMatchObject({state: 'go', goal, waitFor: null});
  });

  test('a loaded carrier gets its route as soon as the cook who stepped aside stands in a bay that shuts it out', () => {
    // Washed tray with two ticks of readback delay, 125 s after the pickup starts. The cook stood in the bay until the
    // carrier had passed, the carrier found no route past the bay, and only the 20 s limit parted them.
    const robot: TrafficAgent = {id: 'optimus-01', kind: 'robot', position: [6.268251, 13.121808], yaw: -3.0919,
      activity: 'crossing', carrying_kg: 2.217387,
      footprint: [[5.437, 12.711], [5.659, 12.711], [6.755, 12.803], [6.721, 13.488], [5.781, 13.441], [5.437, 13.141]]};
    const cook: TrafficAgent = {id: 'chef-prep', kind: 'person', position: [.773543, 12.950752], yaw: -3.109655,
      activity: 'idle', carrying_kg: 0, footprint: [
        [0.52, 13.041], [0.547, 12.849], [0.563, 12.809], [0.684, 12.678], [0.714, 12.666], [0.84, 12.676], [0.88, 12.692], [0.93, 12.794],
        [0.995, 12.951], [0.93, 13.108], [0.866, 13.213], [0.826, 13.23], [0.699, 13.232], [0.668, 13.219], [0.537, 13.081]]};
    const goal: FloorPoint = [1.895, 13.243539], home: FloorPoint = [3.88, 13.05];
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    traffic.observe(0, [robot, cook]);
    traffic.plan(cook.id, cook.position, home);
    traffic.plan(robot.id, robot.position, goal, Math.PI / 2);
    traffic['setPlan'](plannedTrack(traffic, robot.id), 'hold', [robot.position], cook.id, 'chef-prep making way');
    traffic['setPlan'](plannedTrack(traffic, cook.id), 'make-way', [cook.position], robot.id, "clear optimus-01's way");
    const carrier = plannedTrack(traffic, robot.id), {firm, movable} = traffic['routeZones'](carrier);
    expect(firm.map(z => z.owner)).toEqual([cook.id]);
    expect(traffic['search'](carrier, goal, firm, movable)).toBeNull();
    let waited = 0;
    for (; waited < 25 && traffic.current(robot.id)!.state !== 'go'; waited += .1) traffic.observe(.1, [robot, cook]);
    expect(waited).toBeLessThan(1);
    expect(traffic.current(robot.id)).toMatchObject({state: 'go', goal, waitFor: null});
  });

  async function macaroniCarton() {
    const manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
    const loader = new GLTFLoader(), props = await MealProps.load(mealStations(manifest.fixtures), async id => {
      const file = Bun.file(new URL(`../static/kitchen/meal/${id}.glb`, import.meta.url));
      return (await loader.parseAsync(await file.arrayBuffer(), '')).scene;
    });
    return visibleSolids(props.cargo.get('dry-pasta')!);
  }

  test.each([30, 32])('a stopped pantry cook can yield the separation step to the loaded dog at %i Hz (m98lu)', async hz => {
    const carton = await macaroniCarton();
    // The two held roots and carton from the three-camera pantry stop.
    const from: RigidPose = {p: [12.48187443665,1.42828042989,.95120009143],
      q: [-.00040042204,.00301257653,.13019077697,.99148430428]};
    const at = {x: 12.70003590893, y: 1.77151953753, yaw: -2.52124706998};
    const crew = new KitchenStaffCrew(rigs), dt = 1 / hz;
    expect(crew.dispatch({staff_id: 'chef-line', seq: 1, preset: 'p95', at, goal: at, activity: 'walk'})).toBe(true);
    const cook = staffTrafficAgent(crew.frames()[0]!, 'crossing');
    const person = crew.propose(dt)[0]!, torso = staffProposal(person).links.torso_lower?.from;
    const torsoShape = staffAgentDef(cook.id, person.volumes_from).links.find(l => l.id === 'torso_lower')?.shapes;
    if (!torso || !torsoShape?.length) throw new Error('Missing P95 lower torso in pantry replay');
    const dog = robotAgent('quad-arm-01', 'quad-arm', 11.90537061879, 1.29057867935, .261, 'crossing');
    dog.carrying_kg = 1.159738078125;
    dog.footprint = convexHull([...dog.footprint, ...solidsFootprint(carton.map(shape => ({shape, pose: from})))]);
    // A freshly dispatched P95 torso differs slightly from the walking pose.
    // Advance to the first hard stop using the fitted carton and capsule.
    const gap = solidGap(carton[1]!, from, torsoShape[0]!, torso);
    expect(gap.gap).toBeCloseTo(.001672, 6);
    const shift = (r: RigidPose, x: number, y: number): RigidPose =>
      ({p: [r.p[0] + x, r.p[1] + y, r.p[2]], q: r.q});
    // The traffic map uses the whole chassis footprint. Isolate the actual
    // two contacting parts here, with the carton attached to its carrier.
    let base = planarPose(dog.position[0], dog.position[1], dog.yaw), load = from;
    const contactWorld = () => {
      const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
      world.registerAgent({id: dog.id, kind: 'robot', links: []});
      world.setAgentPose(dog.id, base);
      world.registerAgent(vesselAgentDef('dry-pasta', [0,0,0], carton));
      world.attachVessel('dry-pasta', dog.id);
      world.registerAgent({id: cook.id, kind: 'human', links: [{id: 'torso_lower', shapes: torsoShape}]});
      world.setAgentPose(cook.id, torso);
      return world;
    };
    const world = contactWorld();
    const sweep = (x: number, y: number, scene = world) => {
      const root = {from: base, to: shift(base, x, y)};
      return scene.resolve([
        {id: dog.id, root, links: {}, carried: {'dry-pasta': {from: load, to: shift(load, x, y)}}},
        {id: cook.id, root: {from: torso, to: torso}, links: {torso_lower: {from: torso, to: torso}}},
      ]);
    };
    const inward = () => sweep(-.003 * gap.n[0], -.003 * gap.n[1]);
    let stopped = inward();
    for (let i = 0; i < 8; i++) {
      const motion = stopped.agents.get(dog.id)!;
      if (!motion.fraction) break;
      base = motion.root;
      load = motion.carried['dry-pasta']!;
      stopped = inward();
    }
    expect(stopped.agents.get(dog.id)?.fraction).toBe(0);
    const hit = stopped.contacts[0]!;
    expect([hit.a.agent, hit.a.shape, hit.b.link, hit.toi]).toEqual(['dry-pasta', 1, 'torso_lower', 0]);
    expect(hit.gap_m).toBeGreaterThan(0);
    expect(hit.gap_m).toBeLessThan(world.skin);
    const stop = trafficBlockers(stopped), away = stop.get(dog.id)?.away?.[cook.id];
    if (!away) throw new Error('Carton strike did not reach the carrier’s traffic plan');
    expect(stop.get(cook.id)?.agents).toEqual([dog.id]);
    expect(stop.get(cook.id)?.fraction).toBe(0);
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    const pair = [cook, dog];
    traffic.observe(0, pair);
    traffic.plan(dog.id, dog.position, [13.547,9.533], 0);
    traffic.plan(cook.id, cook.position, [11.2495,1.115], Math.PI / 2);
    const held = plannedTrack(traffic, dog.id), clearing = plannedTrack(traffic, cook.id);
    held.plan = {...held.plan, state: 'hold', waitFor: cook.id, route: [dog.position], facing: dog.yaw};
    clearing.plan = {...clearing.plan, state: 'make-way', waitFor: dog.id, facing: cook.yaw,
      route: [[at.x - .42 * away[0], at.y - .42 * away[1]]]};
    const sense = Math.ceil(.16 * hz) * dt;
    for (let t = 0; t < TRAFFIC_STALL_S + .65; t += sense) {
      traffic.observe(sense, pair, stop);
      if (t < TRAFFIC_STALL_S) expect(held.plan.state).toBe('hold');
    }
    expect(held.plan).toMatchObject({state: 'make-way', waitFor: cook.id, facing: dog.yaw, goal: [13.547,9.533]});
    expect(clearing.plan).toMatchObject({state: 'hold', waitFor: dog.id});
    const target = held.plan.route[0]!, dx = target[0] - dog.position[0], dy = target[1] - dog.position[1];
    expect(dx * away[0] + dy * away[1]).toBeGreaterThan(.1);
    expect(walkMap().clear(dog.position, target)).toBe(true);
    const open = sweep(dx, dy);
    expect(open.contacts).toHaveLength(0);
    expect(open.agents.get(dog.id)?.fraction).toBe(1);
    expect(open.agents.get(dog.id)?.carried['dry-pasta']).toEqual(shift(load, dx, dy));
    expect(solidGap(carton[1]!, shift(load, dx, dy), torsoShape[0]!, torso).gap).toBeGreaterThan(.1);
    // An additional obstruction behind the load must still clip the same retreat.
    const blocked = contactWorld();
    const hull = solidsFootprint(carton.map(shape => ({shape, pose: load})));
    const south = Math.min(...hull.map(p => p[1]));
    blocked.addFixture('blocked-exit', [{shape: {kind: 'box', c: [load.p[0],south-.04,load.p[2]], half: [.6,.01,.5]}}]);
    const closed = sweep(dx, dy, blocked).agents.get(dog.id)!;
    expect(closed.fraction).toBeGreaterThan(0);
    expect(closed.fraction).toBeLessThan(1);
    expect(closed.contacts.some(c => c.b.fixture === 'blocked-exit')).toBe(true);
    expect(closed.carried['dry-pasta']).toBeDefined();
  });

  test('the loaded dog routes its macaroni carton around the cook on its actual driven aisle', async () => {
    // The cold 32 Hz shift at tick 3620. The chassis, extended wrist and held
    // carton formed this measured floor hull while the drive aimed at (13.3, 6.1).
    const goal: FloorPoint = [13.547, 9.533], dog: TrafficAgent = {
      id: 'quad-arm-01', kind: 'robot', activity: 'crossing', carrying_kg: 1.159738078125,
      position: [12.571836, 5.685271], yaw: .517613459,
      footprint: [[11.757334,5.508880],[12.004478,5.074835],[13.329460,5.816063],
        [13.386337,5.861662],[13.329460,6.179195],[13.139194,6.295707]],
    };
    const cook = personAgent('chef-prep', 13.530781424, 6.164032943, -2.586885251, 'idle');
    const decision = (drivenRoute?: FloorPoint[], carrier = dog) => {
      const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
      traffic.observe(0, [cook, carrier]);
      traffic.plan(carrier.id, carrier.position, goal);
      traffic.plan(cook.id, cook.position, cook.position, cook.yaw);
      traffic.observe(6 / 32, [cook, {...carrier, drivenRoute}]);
      return traffic.current(carrier.id)!;
    };
    const route: FloorPoint[] = [[13.3, 6.1], [13.227, 9.053], goal];
    expect(decision().state).toBe('go');
    const revised = decision(route);
    expect(revised.state).toBe('detour');
    expect(revised.reason).toBe('around chef-prep');
    expect(revised.route.at(-1)).toEqual(goal);
    // A stale command for a different destination cannot replace the new one.
    expect(decision(route.slice(0, -1)).state).toBe('go');
    // Move the same loaded footprint back along its approach: neither worker
    // presently needs to abandon their route while the footprints are clear.
    const clearOfCook = ([x, y]: FloorPoint): FloorPoint => [x - .26, y - .15];
    const farther = {...dog, position: clearOfCook(dog.position), footprint: dog.footprint.map(clearOfCook)};
    expect(decision(route, farther).state).toBe('go');

    const carton = await macaroniCarton();
    const crew = new KitchenStaffCrew(rigs);
    const at = {x: cook.position[0], y: cook.position[1], yaw: cook.yaw};
    crew.dispatch({staff_id: cook.id, seq: 1, preset: 'p50', at, goal: at, activity: 'walk'});
    const person = crew.propose(1 / 32)[0]!, torso = staffProposal(person).links.torso_lower!.from;
    const torsoShape = staffAgentDef(cook.id, person.volumes_from).links.find(l => l.id === 'torso_lower')!.shapes;
    const from: RigidPose = {p: [13.193330741, 6.040613785, .947311169], q: [.001075007,.013448219,.261884683,.965004872]};
    const into: RigidPose = {p: [13.221013532, 6.057373114, .946361383], q: [.001789960,.016326268,.263598597,.964492628]};
    const sweep = (to: RigidPose, wall = false) => {
      const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
      world.registerAgent(vesselAgentDef('dry-pasta', [0,0,0], carton));
      world.registerAgent({id: cook.id, kind: 'human', links: [{id: 'torso_lower', shapes: torsoShape}]});
      world.setAgentPose(cook.id, torso);
      if (wall) {
        const hull = solidsFootprint(carton.map(shape => ({shape, pose: from})));
        const minX = Math.min(...hull.map(p => p[0]));
        world.addFixture('blocked-exit', [{shape: {kind: 'box', c: [minX-.014, from.p[1], from.p[2]], half: [.01,.5,.5]}}]);
      }
      const motion = {from, to};
      return world.resolve([{id: 'dry-pasta', root: motion, links: {body: motion}}]).agents.get('dry-pasta')!;
    };
    const stopped = sweep(into);
    expect(solidGap(carton[4]!, from, torsoShape[0]!, torso).gap).toBeCloseTo(.009583, 5);
    expect(solidGap(carton[4]!, into, torsoShape[0]!, torso).gap).toBeCloseTo(-.023249, 5);
    expect(stopped.fraction).toBeGreaterThan(.23);
    expect(stopped.fraction).toBeLessThan(.26);
    expect(stopped.contacts.some(c => c.a.agent === 'dry-pasta' && c.a.shape === 4 && c.b.link === 'torso_lower')).toBe(true);
    const [x,y] = revised.route[0]!, dx = x - dog.position[0], dy = y - dog.position[1];
    const firstLeg = Math.hypot(dx, dy);
    expect(firstLeg).toBeGreaterThan(.1);
    const scale = Math.hypot(into.p[0]-from.p[0], into.p[1]-from.p[1]) / firstLeg;
    const around: RigidPose = {p: [from.p[0]+scale*dx, from.p[1]+scale*dy, from.p[2]], q: from.q};
    expect(sweep(around).fraction).toBe(1);
    const closed = sweep(around, true);
    expect(closed.fraction).toBeGreaterThan(0);
    expect(closed.fraction).toBeLessThan(1);
    expect(closed.contacts.some(c => c.b.fixture === 'blocked-exit')).toBe(true);
  });

  test('a cook whose give-way detour ended on the dog\'s dock makes way for the dog queued behind it (walk 0.95 deadlock)', () => {
    // Morris run t1p0 of the planar factor screen (cook walk 0.95 m/s, robot speed cap 0.8, start offset 29 ticks),
    // frozen 753e9d6c: chef-line detoured to its own bay for the oncoming arm dog and stopped there, on the dog's
    // pasta dock. A worker giving way is firm, so the dog queued for it; an arrived detour is never looked at again,
    // so both waited from about 117 s until the 300 s stall limit ended the shift. Recorded roots at 540 s.
    const goal: FloorPoint = [13.547, 9.533];
    const dog: TrafficAgent = {...robotAgent('quad-arm-01', 'quad-arm', 13.176819, 8.713926, Math.PI / 2, 'crossing'), carrying_kg: 1.16};
    const cookAt = (x: number, y: number, yaw: number) => {
      const crew = new KitchenStaffCrew(rigs);
      crew.dispatch({staff_id: 'chef-line', seq: 1, preset: 'p95', at: {x, y, yaw}, goal: {x, y, yaw}, activity: 'walk'});
      return staffTrafficAgent(crew.frames()[0]!, 'idle');
    };
    const cook = cookAt(13.807117, 9.759685, 1.005644);
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    traffic.observe(0, [cook, dog]);
    traffic.plan('chef-line', cook.position, cook.position, cook.yaw);
    // The recorded plans: the cook still giving way on a detour it has finished at its bay, the dog queued for it.
    const tracks = (traffic as unknown as {tracks: Map<string, unknown>}).tracks;
    (traffic as unknown as {setPlan: (...a: unknown[]) => void}).setPlan(
      tracks.get('chef-line'), 'detour', [cook.position], 'quad-arm-01', 'oncoming quad-arm-01: detour');
    traffic.plan('quad-arm-01', dog.position, goal);
    expect(traffic.current('quad-arm-01')).toMatchObject({state: 'queue', waitFor: 'chef-line'});
    for (let i = 0; i < 6; i++) traffic.observe(0.16, [cook, dog]);
    const asked = traffic.current('chef-line')!;
    expect(asked).toMatchObject({state: 'make-way', waitFor: 'quad-arm-01'});
    // Where it is sent, the cook clears the dog's stand on the dock.
    const end = asked.route.at(-1)!;
    const moved = cookAt(end[0], end[1], cook.yaw);
    const dx = goal[0] - dog.position[0], dy = goal[1] - dog.position[1];
    const stand = convexHull(dog.footprint.map(([x, y]) => [x + dx, y + dy] as FloorPoint));
    expect(Math.min(...moved.footprint.map(q => hullDistance(q, stand)))).toBeGreaterThan(0);
    // With the cook there, the dog's queue clears and it drives to the dock.
    for (let i = 0; i < 6; i++) traffic.observe(0.16, [moved, dog]);
    expect(traffic.current('quad-arm-01')).toMatchObject({state: 'go', waitFor: null});
    expect(traffic.current('quad-arm-01')!.route.at(-1)).toEqual(goal);
  });

  test('a cook who keeps their path walks straight at a robot, which steps aside; by default the cook gives way (14lrs)', () => {
    const start: FloorPoint = [11.7, 9.3], goal: FloorPoint = [11.7, 11.3];
    const crew = new KitchenStaffCrew(rigs);
    crew.dispatch({staff_id: 'chef-prep', seq: 1, preset: 'p50', at: {x: start[0], y: start[1], yaw: Math.PI / 2},
      goal: {x: start[0], y: start[1], yaw: Math.PI / 2}, activity: 'walk'});
    const cook = staffTrafficAgent(crew.frames()[0]!, 'crossing');
    // A loaded Optimus comes the other way down the same aisle. A load outranks an empty-handed cook.
    const oncoming: TrafficAgent = {...robotAgent('optimus-01', 'optimus', 11.7, 11.0, -Math.PI / 2, 'crossing'), carrying_kg: 4};
    // An idle G1 stands in it.
    const parked = robotAgent('g1-01', 'g1', 11.7, 10.4, -Math.PI / 2, 'idle');
    const meet = (cooksKeepPath: boolean | undefined, robot: TrafficAgent, to: FloorPoint) => {
      const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m, {cooksKeepPath});
      traffic.observe(0, [cook, robot]);
      traffic.plan('chef-prep', start, goal, Math.PI / 2);
      traffic.plan(robot.id, robot.position, to);
      for (let i = 0; i < 3; i++) traffic.observe(0.16, [cook, robot]);
      return {cook: traffic.current('chef-prep')!, robot: traffic.current(robot.id)!, events: traffic.events};
    };
    const polite = meet(undefined, oncoming, [11.7, 8.9]);
    expect(polite.cook.waitFor).toBe('optimus-01');
    expect(polite.events).toEqual(meet(false, oncoming, [11.7, 8.9]).events);
    for (const [robot, to] of [[oncoming, [11.7, 8.9]], [parked, parked.position]] as [TrafficAgent, FloorPoint][]) {
      const {cook: kept, robot: gave, events} = meet(true, robot, to);
      expect(kept).toMatchObject({state: 'go', waitFor: null, revision: 1});
      expect(kept.route.at(-1)).toEqual(goal);
      for (const [x] of kept.route) expect(Math.abs(x - start[0])).toBeLessThan(0.15);
      expect(gave.waitFor).toBe('chef-prep');
      expect(['yield', 'make-way', 'detour']).toContain(gave.state);
      expect(events.filter(e => e.id === 'chef-prep')).toHaveLength(1);
    }
  });

  test('a cook progressing down the dispatched northern aisle keeps the knife route and still yields to an occupied leg', () => {
    const id = 'chef-line';
    const at = {x: 8.942319679480772, y: 14.475267032744263, yaw: 1.6053367935975744};
    const goal: FloorPoint = [1.518364100183149, 13.048];
    // Measured physical dispatch at 198.033 s. The narrow traffic route turns south.
    const walk: FloorPoint[] = [[8.9, 15.7], [6.9, 17.3], [.5, 17.3], [.7, 13.1], goal];
    const floor = new Floor([{id, at, preset: 'p95'}], false);
    const crew = floor.crew;
    const observations = () => [staffTrafficAgent(crew.frames()[0]!, 'crossing')];
    const original = new MealTraffic(floor.walk, room.room_width_m, room.room_depth_m);
    const dispatched = new MealTraffic(floor.walk, room.room_width_m, room.room_depth_m);
    for (const traffic of [original, dispatched]) {
      traffic.observe(0, observations());
      const plan = traffic.plan(id, [at.x, at.y], goal);
      expect(plan.route[0]![1]).toBeLessThan(at.y);
    }
    dispatched.dispatchedWalk(id, walk);
    const rev = dispatched.revision(id);
    const staffGoal = {x: goal[0], y: goal[1], yaw: Math.PI / 2};
    crew.dispatch({staff_id: id, seq: 2, goal: staffGoal, activity: 'prep',
      via: walk.slice(0,-1).map(([x, y]) => ({x, y}))});
    // Keep Floor.step from replacing this observed command with its bare walk-map route.
    Object.assign(floor.goals.get(id)!, {revision: 0, goal});
    for (let tick = 0; tick < 150; tick++) {
      floor.step();
      expect(floor.last!.agents.get(id)!.fraction).toBe(1);
      for (const traffic of [original, dispatched]) traffic.observe(floor.dt, observations());
    }
    const worker = observations()[0]!;
    expect(worker.position[1]).toBeGreaterThan(17);
    expect(original.events.some(e => e.id === id && e.reason === 'stalled')).toBe(true);
    expect(dispatched.revision(id)).toBe(rev);
    // Once the walk really stops, the same watchdog must replan.
    for (let t = 0; t < 2 * TRAFFIC_STALL_S; t += floor.dt) dispatched.observe(floor.dt, [worker]);
    expect(dispatched.events.some(e => e.id === id && e.reason === 'stalled')).toBe(true);

    const occupied = new MealTraffic(floor.walk, room.room_width_m, room.room_depth_m);
    const peerAt = {x: worker.position[0] - .80, y: 17.3, yaw: Math.PI / 2};
    const peerId = 'chef-prep';
    const workPoint = {x: peerAt.x, y: peerAt.y + .45, z: 1.1};
    crew.dispatch({staff_id: peerId, seq: 1, preset: 'p50', at: peerAt, goal: peerAt, activity: 'prep', work_point: workPoint});
    // Settle the protected cook's actual working arm while retaining the approaching cook's gait.
    for (let tick = 0; tick < 48; tick++) {
      for (const proposal of crew.propose(floor.dt)) crew.commitFraction(proposal.staff_id, proposal.staff_id === peerId ? 1 : 0);
    }
    const peer = staffTrafficAgent(crew.frames().find(f => f.staff_id === peerId)!, 'working', [[workPoint.x, workPoint.y]]);
    occupied.observe(0, [worker, peer]);
    const planned = occupied.plan(id, worker.position, goal);
    occupied.dispatchedWalk(id, walk.slice(2));
    occupied.observe(.17, [worker, peer]);
    expect(occupied.revision(id)).toBeGreaterThan(planned.revision);
    const alternate = occupied.current(id)!;
    expect(alternate.reason).toContain(peer.id);
    expect(alternate.state).toBe('detour');
    const step = trafficDispatch(alternate, worker.position);
    crew.dispatch({staff_id: id, seq: 3, activity: 'walk', goal: {x: step.stand[0], y: step.stand[1]},
      via: step.via.map(([x, y]) => ({x, y}))});
    floor.goals.set(peer.id, {goal: peer.position, revision: 0, seq: 1, arrivedAt: floor.time});
    for (let tick = 0; tick < 60; tick++) {
      floor.step();
      expect(floor.last!.agents.get(id)!.fraction).toBe(1);
    }
    const after = floor.frames.find(f => f.staff_id === id)!.root;
    expect(Math.hypot(after.x - worker.position[0], after.y - worker.position[1])).toBeGreaterThan(1);
    expect(floor.agentContacts).toBe(0);
  });

  test('a parked Optimus gives a cook room when the cook cannot disengage their touching fingers', () => {
    const at = {x: 7.074813, y: 14.905614, yaw: -1.939985};
    const crew = new KitchenStaffCrew(rigs);
    crew.dispatch({staff_id:'chef-line',seq:1,preset:'p95',at,goal:at,activity:'walk'});
    const cook = staffTrafficAgent(crew.frames()[0]!, 'crossing');
    const robot = robotAgent('optimus-01','optimus',7.275702,14.436081,-1.619048,'idle');
    const traffic = new MealTraffic(walkMap(),room.room_width_m,room.room_depth_m);
    const workers = [cook,robot];
    traffic.observe(0,workers);
    traffic.plan(robot.id,robot.position,robot.position);
    traffic.plan(cook.id,cook.position,[4.573,13.0406]);
    // Fixed-clock pass approach: the cook's index finger met the humanoid's ring finger at 0.8014 m.
    const normal: FloorPoint = [.167219,-.968889];
    const blockers = new Map([
      [cook.id,{fraction:0,agents:[robot.id],away:{[robot.id]:[-normal[0],-normal[1]] as FloorPoint}}],
      [robot.id,{fraction:1,agents:[cook.id],away:{[cook.id]:normal}}],
    ]);
    let backed = false;
    for (let frame=0; frame<70; frame++) {
      traffic.observe(1/6,workers,blockers);
      const plan=traffic.current(robot.id)!;
      if (plan.state !== 'make-way' || plan.waitFor !== cook.id) continue;
      const end=plan.route.at(-1)!;
      expect((end[0]-robot.position[0])*normal[0]+(end[1]-robot.position[1])*normal[1]).toBeGreaterThan(.1);
      expect(plan.facing).toBe(robot.yaw);
      expect(traffic.current(cook.id)!.state).toBe('hold');
      backed=true;
      break;
    }
    expect(backed).toBe(true);
  });

  test('the cook carrying the empty tray holds while the parked cook steps off their measured contact', () => {
    // Posed hulls and contact normal at 494.527 s in the cold minestrone shift, on the way to the dish table.
    const carrier: TrafficAgent = {id: 'chef-prep', kind: 'person', activity: 'crossing', carrying_kg: .25,
      position: [12.00273, 9.07668], yaw: 2.50601, footprint: [
        [11.46593,9.04622], [11.90716,8.80590], [11.94696,8.78941], [11.98675,8.80590],
        [12.15963,8.91978], [12.22462,9.07668], [12.17609,9.22110], [12.15961,9.26090],
        [11.86142,9.56599], [11.69628,9.68781], [11.46593,9.42543],
      ]};
    const cook: TrafficAgent = {id: 'chef-line', kind: 'person', activity: 'idle',
      position: [11.27243, 9.25657], yaw: -3.12890, footprint: [
        [10.99631,9.36267], [10.99907,9.14510], [11.01746,9.10071], [11.16861,8.95315],
        [11.20214,8.93926], [11.34151,8.94731], [11.38510,8.96536], [11.45229,9.07671],
        [11.52679,9.25657], [11.45229,9.43644], [11.37879,9.54946], [11.33521,9.56751],
        [11.19531,9.57202], [11.16179,9.55813], [11.01470,9.40706],
      ]};
    const away: FloorPoint = [-.98705255, .16039720];
    const blockers = new Map<string, TrafficBlocker>([
      [carrier.id, {fraction: .01616787, agents: [cook.id], away: {[cook.id]: [-away[0], -away[1]]}}],
      [cook.id, {fraction: .01616787, agents: [carrier.id], away: {[carrier.id]: away}}],
    ]);
    function plans(activity: TrafficAgent['activity'], contact: Map<string, TrafficBlocker>) {
      const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
      const people = [carrier, {...cook, activity}];
      traffic.observe(0, people);
      traffic.plan(cook.id, cook.position, cook.position);
      traffic.plan(carrier.id, carrier.position, [10.008, 17.793], Math.PI / 2);
      traffic.observe(1 / 6, people, contact);
      return {carrier: traffic.current(carrier.id)!, cook: traffic.current(cook.id)!};
    }
    const touching = plans('idle', blockers);
    expect([touching.carrier.state, touching.carrier.waitFor]).toEqual(['hold', cook.id]);
    expect(touching.carrier.route).toEqual([carrier.position]);
    expect([touching.cook.state, touching.cook.waitFor]).toEqual(['make-way', carrier.id]);
    const move = trafficDispatch(touching.cook, cook.position);
    expect(move.facing).toBe(cook.yaw);
    expect((move.stand[0] - cook.position[0]) * away[0] + (move.stand[1] - cook.position[1]) * away[1]).toBeGreaterThan(.13);
    expect(plans('working', blockers).cook.state).not.toBe('make-way');
    expect(plans('idle', new Map()).carrier.state).toBe('go');
  });

  test('a frozen hotel pan meeting a parked cook at chest height clears the route while the arm dog holds its load', async () => {
    const dog = robotAgent('quad-arm-01', 'quad-arm', 11.67891, 10.42980, -1.51109, 'crossing');
    const at = {x: 12.18061, y: 9.52696, yaw: 1.83658}, cook = 'chef-line', id = 'broccoli-stock';
    const crew = new KitchenStaffCrew(rigs);
    crew.dispatch({staff_id: cook, seq: 1, preset: 'p95', at, goal: at, activity: 'walk'});
    const person = staffTrafficAgent(crew.frames()[0]!, 'idle');
    const manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
    const loader = new GLTFLoader(), props = await MealProps.load(mealStations(manifest.fixtures), async name =>
      (await loader.parseAsync(await Bun.file(new URL(`../static/kitchen/meal/${name}.glb`, import.meta.url)).arrayBuffer(), '')).scene);
    const shapes = visibleSolids(props.cargo.get(id)!);
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.addFixturesFromGltf(glbScene);
    world.registerAgent(robotEnvelopeAgent(dog.id, ARCHETYPE_CATALOG['quad-arm']!));
    world.registerAgent(staffAgentDef(cook, crew.frames()[0]!.volumes));
    world.registerAgent(vesselAgentDef(id, [0, 0, 0], shapes));
    const root = planarPose(dog.position[0], dog.position[1], dog.yaw), planted = {from:root, to:root};
    // The measured pan pose and cabinet approach, sweeping the front flange towards the P95 torso.
    const from: RigidPose = {p:[11.696, 9.829, 1.24154], q:[.01470366,.00816109,-.67882523,.73410728]};
    const to: RigidPose = {p:[11.755, 9.703, 1.24154], q:from.q};
    const hit = world.resolve([staffProposal(crew.propose(1/30)[0]!),
      {id:dog.id, root:planted, links:{}, carried:{[id]:{from,to}}}]);
    const panHit = hit.contacts.find(c => c.a.agent === id && c.b.agent === cook || c.b.agent === id && c.a.agent === cook);
    expect(panHit?.point[2]).toBeGreaterThan(1.1);
    const stopped = hit.agents.get(dog.id)!;
    expect(stopped.fraction).toBeLessThan(.98);
    const held = stopped.carried[id]!;
    dog.carrying_kg = 2.5;
    dog.footprint = convexHull([...dog.footprint, ...solidsFootprint(shapes.map(shape => ({shape, pose:held})))]);
    const traffic = new MealTraffic(walkMap(),room.room_width_m,room.room_depth_m);
    traffic.observe(0,[dog,person]);
    traffic.plan(cook,person.position,person.position,at.yaw);
    traffic.plan(dog.id,dog.position,[13.839,10.3355]);
    const blockers = trafficBlockers(hit);
    traffic.observe(1/6,[dog,person],blockers);
    const bay = traffic.current(cook)!;
    expect(bay.state).toBe('make-way');
    expect(bay.waitFor).toBe(dog.id);
    expect(bay.facing).toBe(at.yaw);
    expect(traffic.current(dog.id)!.state).toBe('hold');
    const move = trafficDispatch(bay,person.position), away = blockers.get(cook)!.away![dog.id]!;
    crew.dispatch({staff_id:cook,seq:2,activity:'walk',goal:{x:move.stand[0],y:move.stand[1],yaw:at.yaw},
      via:move.via.map(([x,y])=>({x,y})),walk_facing_rad:move.facing});
    for (let tick=0; tick<90; tick++) {
      const result = world.resolve([staffProposal(crew.propose(1/30)[0]!),
        {id:dog.id,root:planted,links:{},carried:{[id]:{from:held,to:held}}}]);
      crew.commitFraction(cook,result.agents.get(cook)!.fraction);
    }
    const end = crew.frames()[0]!.root;
    expect((end.x-at.x)*away[0]+(end.y-at.y)*away[1]).toBeGreaterThan(.13);
    expect(Math.hypot(end.x-move.stand[0],end.y-move.stand[1])).toBeLessThan(.05);
  });

  test('the taller cook yields to the arm dog around the empty produce tray overhanging the range', async () => {
    const manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
    const stations = mealStations(manifest.fixtures), loader = new GLTFLoader();
    const props = await MealProps.load(stations, async id => {
      const file = Bun.file(new URL(`../static/kitchen/meal/${id}.glb`, import.meta.url));
      return (await loader.parseAsync(await file.arrayBuffer(), '')).scene;
    });
    const wasm = await Bun.file(new URL('../static/kitchen/thermal/fs_kitchen_engine_bg.wasm', import.meta.url)).arrayBuffer();
    thermal.initSync({module: wasm});
    props.update(new KitchenMealService(stations, measureKitchenLab(thermal), 'hybrid', 'soup-and-broccoli', 'pass'));
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.addFixturesFromGltf(glbScene);
    const tray = props.cargo.get('produce')!;
    world.registerAgent(vesselAgentDef('produce', [0, 0, 0], visibleSolids(tray)));
    const parked = props.vegetablePour.parkedPose();
    world.detachVessel('produce', parked);
    const id = 'vessel:produce', solids = world.fixtureSolids(id);
    const footprint = solidsFootprint(solids.map(s => ({shape: s.solid, pose: null})));
    const cook = 'chef-line';
    const dog = robotAgent('quad-arm-01', 'quad-arm', 11.935, 9.633, -1.06, 'crossing');
    const target: FloorPoint = [13.839, 8.804];
    type Stance = {x: number; y: number; yaw: number};
    function tallerCook(at: Stance) {
      const crew = new KitchenStaffCrew(rigs);
      crew.dispatch({staff_id: cook, preset: 'p95', seq: 1, at, goal: at, activity: 'walk'});
      world.registerAgent(staffAgentDef(cook, crew.frames()[0]!.volumes));
      return crew;
    }
    function walk(crew: KitchenStaffCrew, goal: {x: number; y: number; yaw?: number}, facing?: number,
      via: {x: number; y: number}[] = []) {
      crew.dispatch({staff_id: cook, seq: 2, activity: 'walk', goal, via, walk_facing_rad: facing});
      const hits = new Set<string>();
      let firstTrayContact: FrameResolution['contacts'][number] | undefined;
      let contactHeightM = 0;
      for (let tick = 0; tick < 150; tick++) {
        const proposal = crew.propose(1 / 30)[0]!, resolved = world.resolve([staffProposal(proposal)]);
        crew.commitFraction(cook, resolved.agents.get(cook)!.fraction);
        for (const contact of resolved.contacts) {
          hits.add(contact.a.link + '/' + contact.b.fixture);
          if (contact.b.fixture === id) {
            firstTrayContact ??= contact;
            contactHeightM = Math.max(contactHeightM, contact.point[2]);
          }
        }
      }
      const root = crew.frames()[0]!.root;
      return {hits, firstTrayContact, contactHeightM, distance: Math.hypot(root.x - goal.x, root.y - goal.y)};
    }
    function makeWay(at: Stance, aware: boolean) {
      const crew = tallerCook(at), chef = staffTrafficAgent(crew.frames()[0]!, 'idle');
      const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m, {
        yieldObstacles: () => aware ? [{id, footprint}] : [],
      });
      traffic.observe(0, [chef, dog]);
      traffic.plan(cook, chef.position, chef.position);
      traffic.plan(dog.id, dog.position, target);
      traffic.observe(1 / 6, [chef, dog]);
      const plan = traffic.current(cook)!;
      expect(plan.state).toBe('make-way');
      expect(plan.waitFor).toBe(dog.id);
      const d = trafficDispatch(plan, chef.position);
      return walk(crew, {x:d.stand[0], y:d.stand[1], yaw:d.yaw}, d.facing, d.via.map(([x,y]) => ({x,y})));
    }
    // The centred GN clears the P95 at the earlier, wider carrier's obstruction.
    const previous = makeWay({x: 13.87, y: 9.76, yaw: 1.06}, false);
    expect(previous.hits.size).toBe(0);
    expect(previous.distance).toBeLessThan(.03);
    // A cook standing closer to the range still strikes the elevated overhanging tray (rear cook grip at ~1.275 m).
    const near = {x: 13.95, y: 9.58, yaw: .85};
    const direct = makeWay(near, false), around = makeWay(near, true);
    expect(direct.hits.has('upper_arm_L/' + id)).toBe(true);
    expect(direct.contactHeightM).toBeGreaterThan(1.25);
    expect(direct.distance).toBeGreaterThan(.5);
    expect(around.hits.size).toBe(0);
    expect(around.distance).toBeLessThan(.03);
    const contact = direct.firstTrayContact!;
    expect(contact.a.link).toBe('upper_arm_L');
    const knob = tray.getObjectByName('rear cook grip');
    if (!(knob instanceof Mesh) || !(knob.geometry instanceof SphereGeometry)) throw Error('Missing rear cook grip');
    const {x, y, z} = knob.position, center = transformPoint(parked, [x, -z, y]);
    const radius = knob.geometry.parameters.radius;
    const bounds = solids.find(s => s.shape === contact.b.shape)!.aabb;
    for (let axis = 0; axis < 3; axis++) {
      expect(bounds[axis]).toBeCloseTo(center[axis]! - radius, 5);
      expect(bounds[axis + 3]).toBeCloseTo(center[axis]! + radius, 5);
    }
    expect(Math.abs(Math.hypot(...contact.point.map((v,i) => v - center[i]!)) - radius)).toBeLessThan(world.skin);

    // From the south the cook can reach the original upper rim before either handhold.
    const south = {x: 14.05, y: 7.84, yaw: 1.55};
    const rim = walk(tallerCook(south), {...south, y: south.y + .8}, south.yaw).firstTrayContact!;
    expect(rim.a.link).toBe('upper_arm_R');
    expect(rim.toi).toBeGreaterThan(0);
    expect(rim.point[2]).toBeGreaterThan(1.3);
    const rimTop = solids.find(s => s.shape === rim.b.shape)!.aabb[5]!;
    expect(Math.abs(rim.point[2] - rimTop)).toBeLessThan(world.skin);
  });

  test('an idle robot parked at the board stand makes way off a footprint that really clears it (svc-mech-44)', () => {
    const optimus = Object.keys(ARCHETYPE_CATALOG).find(k => k.includes('optimus'))!;
    expect(optimus).toBeDefined();
    const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    const goal: FloorPoint = [1.5597, 13.4136];
    let robot = robotAgent('optimus-01', optimus, 1.65, 13.05, Math.PI / 2, 'idle');
    const chef = personAgent('chef-prep', 4.2, 13.2, Math.PI, 'crossing');
    traffic.observe(0, [chef, robot]);
    const plan = traffic.plan('chef-prep', chef.position, goal, Math.PI / 2);
    const asked = traffic.current('optimus-01');
    expect(asked?.state).toBe('make-way');
    expect(asked?.waitFor).toBe('chef-prep');
    expect(['go', 'hold']).toContain(plan.state);
    // Where it is sent, its hull clears the chef's stand (the chef's footprint moved onto the goal) by its stop radius.
    const end = asked!.route.at(-1)!;
    robot = robotAgent('optimus-01', optimus, end[0], end[1], Math.PI / 2, 'idle');
    const dx = goal[0] - chef.position[0], dy = goal[1] - chef.position[1];
    const stand = convexHull(chef.footprint.map(([x, y]) => [x + dx, y + dy] as FloorPoint));
    const gap = Math.min(...stand.map(q => hullDistance(q, convexHull(robot.footprint))));
    expect(gap).toBeGreaterThan(0.25);
    // Deterministic: the same floor asks the same.
    const again = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
    again.observe(0, [chef, robotAgent('optimus-01', optimus, 1.65, 13.05, Math.PI / 2, 'idle')]);
    again.plan('chef-prep', chef.position, goal, Math.PI / 2);
    expect(again.current('optimus-01')).toEqual(asked);
  });

  test('a robot pressed into a standing chef while detouring steps back along the contact normal, holding its heading (svc-mech-50)', () => {
    // svc-mech-50: Optimus detoured east along y ~ 13.0 round chef-prep walking west to the board; the chef stopped
    // for it, Optimus ran its hip into the chef's hand and stayed pressed there, the chef holding for it, 90 s and
    // more. Kinematic floor: each walks its plan; a move that makes the footprints touch is refused, as the contacts
    // layer does, and reported as a blocker with the direction away from the other.
    type Mover = {id: string; kind: 'person' | 'robot'; x: number; y: number; yaw: number; goal: FloorPoint; speed: number; arrived: number | null};
    const run = () => {
      const traffic = new MealTraffic(walkMap(), room.room_width_m, room.room_depth_m);
      const crew = new KitchenStaffCrew(rigs);
      crew.dispatch({staff_id: 'chef-prep', seq: 1, preset: 'p50', at: {x: 0, y: 0, yaw: 0}, goal: {x: 0, y: 0, yaw: 0}, activity: 'walk'});
      const chefShape = staffFootprint(crew.frames()[0]!);
      const envelope = robotEnvelopeAgent('optimus-01', ARCHETYPE_CATALOG['optimus']!);
      const movers: Mover[] = [
        {id: 'chef-prep', kind: 'person', x: 6.9, y: 13.42, yaw: Math.PI, goal: [1.5597, 13.4136], speed: 1.0, arrived: null},
        {id: 'optimus-01', kind: 'robot', x: 4.2, y: 13.05, yaw: 0, goal: [7.6, 12.9], speed: 0.7, arrived: null},
      ];
      const footprint = (m: Mover): FloorPoint[] => m.kind === 'person'
        ? chefShape.map(([a, b]) => [m.x + a * Math.cos(m.yaw) - b * Math.sin(m.yaw), m.y + a * Math.sin(m.yaw) + b * Math.cos(m.yaw)])
        : solidsFootprint(envelope.links[0]!.shapes.map(shape => ({shape, pose: planarPose(m.x, m.y, m.yaw)})));
      const touching = (p: FloorPoint[], q: FloorPoint[]) => {
        const hp = convexHull(p), hq = convexHull(q);
        return p.some(v => hullDistance(v, hq) < 0.01) || q.some(v => hullDistance(v, hp) < 0.01);
      };
      const dt = 1 / 6; // the workcell observes traffic about every 0.16 s
      let blockers = new Map<string, {fraction: number; agents: string[]; away: Record<string, FloorPoint>}>();
      let pinned = 0;
      const steps: Array<{facing?: number; yaw: number; route: FloorPoint[]; away: FloorPoint}> = [];
      for (let k = 0, time = dt; k < 60 / dt && movers.some(m => m.arrived === null); k++, time += dt) {
        traffic.observe(dt, movers.map(m => ({id: m.id, kind: m.kind, position: [m.x, m.y] as FloorPoint, yaw: m.yaw, footprint: footprint(m), activity: m.arrived === null ? 'crossing' as const : 'idle' as const})), blockers);
        const was = blockers;
        blockers = new Map();
        const next = movers.map(m => {
          const plan = traffic.plan(m.id, [m.x, m.y], m.goal);
          if (m.id === 'optimus-01' && plan.reason === 'step back from chef-prep' && !steps.some(s => s.route === plan.route)) {
            steps.push({facing: plan.facing, yaw: m.yaw, route: plan.route, away: was.get(m.id)?.away['chef-prep'] ?? [0, 0]});
          }
          let budget = m.speed * dt, x = m.x, y = m.y, yaw = m.yaw;
          for (const w of plan.route) {
            const d = Math.hypot(w[0] - x, w[1] - y);
            if (d < 1e-6) continue;
            const s = Math.min(budget, d);
            if (plan.facing === undefined) yaw = Math.atan2(w[1] - y, w[0] - x);
            x += ((w[0] - x) / d) * s;
            y += ((w[1] - y) / d) * s;
            budget -= s;
            if (budget <= 1e-9) break;
          }
          return {...m, x, y, yaw: plan.facing ?? yaw};
        });
        next.forEach((n, i) => {
          const m = movers[i]!, o = movers[1 - i]!;
          const into = touching(footprint(n), footprint(next[1 - i]!)) || touching(footprint(n), footprint(o));
          const apart = touching(footprint(m), footprint(o)) && Math.hypot(n.x - o.x, n.y - o.y) > Math.hypot(m.x - o.x, m.y - o.y);
          if (!into || apart) return Object.assign(m, {x: n.x, y: n.y, yaw: n.yaw});
          const l = Math.hypot(m.x - o.x, m.y - o.y);
          blockers.set(m.id, {fraction: 0, agents: [o.id], away: {[o.id]: [(m.x - o.x) / l, (m.y - o.y) / l]}});
          if (m.id === 'optimus-01') pinned++;
        });
        for (const m of movers) if (m.arrived === null && Math.hypot(m.x - m.goal[0], m.y - m.goal[1]) < (m.kind === 'robot' ? 0.25 : 0.12)) m.arrived = time;
      }
      return {movers, pinned, steps, events: traffic.events};
    };
    const {movers, pinned, steps, events} = run();
    // The detour that pressed into the standing chef, as logged.
    expect(events.some(e => e.id === 'optimus-01' && e.state === 'detour' && e.waitFor === 'chef-prep')).toBe(true);
    expect(events.some(e => e.id === 'chef-prep' && e.state === 'hold' && e.reason === 'optimus-01 giving way')).toBe(true);
    // One short step straight back out of contact, along the contact's away direction, the heading held.
    expect(steps.length).toBe(1);
    const [step] = steps;
    expect(step!.facing).toBe(step!.yaw);
    expect(step!.route.length).toBe(1);
    const at = events.find(e => e.id === 'optimus-01' && e.reason === 'step back from chef-prep')!.at;
    const dx = step!.route[0]![0] - at[0], dy = step!.route[0]![1] - at[1];
    expect(Math.hypot(dx, dy)).toBeLessThan(1.2);
    expect((dx * step!.away[0] + dy * step!.away[1]) / Math.hypot(dx, dy)).toBeGreaterThan(0.99);
    // Pressed for a few frames (half a second), not for good; both get where they are going.
    expect(pinned).toBeLessThan(6);
    for (const m of movers) expect(m.arrived, m.id).not.toBeNull();
    expect(movers.find(m => m.id === 'optimus-01')!.arrived!).toBeLessThan(15);
    expect(movers.find(m => m.id === 'chef-prep')!.arrived!).toBeLessThan(25);
    // Deterministic.
    expect(JSON.stringify(run().events)).toBe(JSON.stringify(events));
  });

  test('P95 cook steps off the holding cabinet door along the contact normal before leaving for the knife', async () => {
    const dir = new URL('../static/kitchen/', import.meta.url), loader = new GLTFLoader();
    const load = async (name: string) => (await loader.parseAsync(await Bun.file(new URL(name, dir)).arrayBuffer(), '')).scene;
    const manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
    const {installEquipmentContacts} = await import(new URL('equipment.mjs', dir).href);
    const fitted = glbScene.clone(true);
    installEquipmentContacts(fitted, manifest, await load('fixtures/equipment_contacts.glb'));

    const fixture = 'fx_holding_cab_3', doorNode = 'asset_nsf_holding_cabinet_door_mesh';
    const witness = {x: 12.19229665261002, y: 12.549986900471614, yaw: -2.39424072128673};
    const witnessNormal: FloorPoint = [-0.24135437327282697, 0.9704370492216798];
    const boardGoal: FloorPoint = [1.5185553844264021, 13.048];
    const start = {
      x: witness.x - 0.65 * Math.cos(witness.yaw),
      y: witness.y - 0.65 * Math.sin(witness.yaw),
      yaw: witness.yaw,
    };
    const pastCorner = {
      x: witness.x + 1.0 * Math.cos(witness.yaw),
      y: witness.y + 1.0 * Math.sin(witness.yaw),
    };
    const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs ?? room.static_aabbs, 0.30, 1.85);
    // Archived witness lies inside the 0.30 m square corner inflation of holding-cab-3, so direct routing fails.
    expect(walk.clear([witness.x, witness.y], [witness.x, witness.y])).toBe(false);
    expect(walk.route([witness.x, witness.y], boardGoal)).toEqual([]);

    // 1. Exact archived corner-margin witness in hold state: traffic steps off fx_holding_cab_3 along door normal,
    //    preserves the active retreat if the knife goal arrives mid-step, and refuses to step into a blocking peer.
    {
      const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
      const id = 'chef-line';
      const crew = new KitchenStaffCrew(rigs);
      crew.dispatch({staff_id: id, seq: 1, preset: 'p95', at: witness, goal: witness, activity: 'walk'});
      const agent = staffTrafficAgent(crew.frames()[0]!, 'idle');
      const quad: TrafficAgent = {
        id: 'quad-arm-01', kind: 'robot', activity: 'crossing', position: [12.9, 10.1], yaw: 1.57,
        footprint: [[12.6, 9.8], [13.2, 9.8], [13.2, 10.4], [12.6, 10.4]],
      };
      traffic.observe(0, [agent, quad]);
      const held = traffic.plan(id, agent.position, boardGoal);
      expect(held.state).toBe('hold');
      const pin = new Map<string, TrafficBlocker>([
        [id, {fraction: 0, agents: [], bodyFixture: {id: fixture, away: witnessNormal, arm: 'L'}}],
      ]);
      for (let t = 0; t < TRAFFIC_STALL_S + 0.4; t += 0.2) traffic.observe(0.2, [agent, quad], pin);
      const retreat = traffic.current(id)!;
      expect(retreat.state).toBe('yield');
      expect(retreat.waitFor).toBe(fixture);
      expect(retreat.facing).toBe(witness.yaw);
      expect(retreat.braceArm).toBe('L');
      const q = retreat.route[0]!;
      const stepLen = Math.hypot(q[0] - witness.x, q[1] - witness.y);
      const arrivedFloor: FloorPoint = [
        q[0] - ((q[0] - witness.x) / stepLen) * SEPARATION_DOCK_M,
        q[1] - ((q[1] - witness.y) / stepLen) * SEPARATION_DOCK_M,
      ];
      expect(walk.clear(q, q)).toBe(true);
      expect(walk.clear(arrivedFloor, q)).toBe(true);
      expect(walk.route(q, boardGoal).length).toBeGreaterThan(0);
      expect(walk.route(arrivedFloor, boardGoal).length).toBeGreaterThan(0);
      expect((q[0] - witness.x) * witnessNormal[0] + (q[1] - witness.y) * witnessNormal[1]).toBeGreaterThan(0.09);
      // Assigning a new board goal mid-retreat must not cancel the active fixture step-off.
      const midRetreat = traffic.plan(id, agent.position, [boardGoal[0] + 0.5, boardGoal[1]]);
      expect(midRetreat.state).toBe('yield');
      expect(midRetreat.waitFor).toBe(fixture);
      expect(midRetreat.route[0]).toEqual(q);

      // Obstructed negative control: a peer parked directly across the exit floor prevents stepping into it.
      const blockedTraffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
      const blockerRobot: TrafficAgent = {
        id: 'optimus-01', kind: 'robot', activity: 'working', position: [witness.x - 0.10, witness.y + 0.40], yaw: 0,
        footprint: [[witness.x - 0.70, witness.y + 0.12], [witness.x + 0.60, witness.y + 0.12],
          [witness.x + 0.60, witness.y + 0.90], [witness.x - 0.70, witness.y + 0.90]],
      };
      blockedTraffic.observe(0, [agent, blockerRobot]);
      blockedTraffic.plan(id, agent.position, boardGoal);
      for (let t = 0; t < TRAFFIC_STALL_S + 0.4; t += 0.2) blockedTraffic.observe(0.2, [agent, blockerRobot], pin);
      expect(blockedTraffic.current(id)!.state).toBe('hold');
    }

    const toProp = (person: StaffMotionProposal) => {
      const {staff_id, from, to, volumes_from, volumes_to} = person;
      const body = staffProposal({staff_id, from, to, volumes_from, volumes_to});
      if (person.hands) {
        for (const [name, pose] of Object.entries(person.hands.to)) {
          body.links[name] = {from: person.hands.from[name]!, to: pose};
        }
      }
      return body;
    };

    // 2. Full 30 Hz and 32 Hz articulated P95 + fitted hand hulls + solid fx_holding_cab_3 door mesh.
    for (const hz of [30, 32] as const) {
      const dt = 1 / hz, id = 'chef-line';
      const setupHit = () => {
        const world = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0});
        world.addFixturesFromGltf(fitted, {skip: n => n.parent === fitted && n.name !== fixture});
        const crew = new KitchenStaffCrew(rigs);
        let seq = 1;
        crew.dispatch({staff_id: id, seq, preset: 'p95', at: start, goal: pastCorner, activity: 'walk'});
        const p0 = crew.propose(0)[0]!;
        const def = staffAgentDef(id, p0.volumes_from);
        def.links = def.links.filter(l => l.id !== 'hand_R' && l.id !== 'hand_L');
        for (const bone of handModel('p95').bones) def.links.push({id: bone.name, shapes: [{kind: 'hull', points: bone.vertices}]});
        world.registerAgent(def);
        world.resolve([toProp(p0)]);
        crew.commitFraction(id, 1);
        let lastRes: FrameResolution | null = null;
        for (let k = 0; k < Math.round(3 * hz); k++) {
          const prop = crew.propose(dt)[0]!;
          lastRes = world.resolve([toProp(prop)]);
          const r = lastRes.agents.get(id)!;
          crew.commitFraction(id, r.fraction);
          if (r.fraction < 1 && r.contacts.some(c => c.b.fixture === fixture)) break;
        }
        return {world, crew, lastRes: lastRes!, nextSeq: () => ++seq};
      };

      // Same-pose negative control: holding in place and then commanding the board stays blocked on door shape 5.
      {
        const {world, crew, lastRes, nextSeq} = setupHit();
        const hit = lastRes.agents.get(id)!.contacts.find(c => c.b.fixture === fixture)!;
        expect(hit.b.node).toBe(doorNode);
        expect(hit.b.shape).toBe(5);
        expect(handModel('p95').bones.some(b => b.name === hit.a.link && b.name.endsWith('_L'))).toBe(true);
        const atHit = crew.frames()[0]!.root;
        crew.dispatch({staff_id: id, seq: nextSeq(), goal: {x: atHit.x, y: atHit.y}, activity: 'walk'});
        for (let k = 0; k < Math.round(1.5 * hz); k++) {
          const r = world.resolve([toProp(crew.propose(dt)[0]!)]).agents.get(id)!;
          crew.commitFraction(id, r.fraction);
        }
        const heldRoot = crew.frames()[0]!.root;
        crew.dispatch({staff_id: id, seq: nextSeq(), goal: {x: boardGoal[0], y: boardGoal[1]}, activity: 'walk'});
        let blocked = 0;
        for (let k = 0; k < Math.round(1.5 * hz); k++) {
          const r = world.resolve([toProp(crew.propose(dt)[0]!)]).agents.get(id)!;
          if (r.fraction < 1 && r.contacts.some(c => c.b.fixture === fixture && c.b.shape === 5)) blocked++;
          crew.commitFraction(id, r.fraction);
        }
        expect(blocked).toBe(Math.round(1.5 * hz));
        const endRoot = crew.frames()[0]!.root;
        expect(Math.hypot(endRoot.x - heldRoot.x, endRoot.y - heldRoot.y)).toBeLessThan(0.005);
      }

      // Positive recovery via MealTraffic: facing-held step off fx_holding_cab_3, then clear departure toward board.
      {
        const {world, crew, lastRes, nextSeq} = setupHit();
        const atHit = crew.frames()[0]!;
        const hit = lastRes.agents.get(id)!.contacts.find(c => c.b.fixture === fixture)!;
        const b0 = trafficBlockers(lastRes).get(id)!;
        expect(b0.agents).toEqual([]);
        expect(b0.bodyFixture?.id).toBe(fixture);
        expect(b0.bodyFixture?.arm).toBe('L');
        const nLen = Math.hypot(hit.normal[0], hit.normal[1]);
        expect(b0.bodyFixture!.away[0] * (hit.normal[0] / nLen) + b0.bodyFixture!.away[1] * (hit.normal[1] / nLen)).toBeGreaterThan(0.999);

        const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
        traffic.observe(0, [staffTrafficAgent(atHit, 'crossing')], trafficBlockers(lastRes));
        // Hold in place first (matching the frozen queue/hold window in the hybrid shift), then assign knife.
        crew.dispatch({staff_id: id, seq: nextSeq(), goal: {x: atHit.root.x, y: atHit.root.y}, activity: 'walk'});
        traffic.plan(id, [atHit.root.x, atHit.root.y], boardGoal);
        let lastRev = -1, sawStepOff = false, sawDeparture = false, stepOffBlocked = 0, departBlocked = 0;
        let elapsed = 0;
        for (let k = 0; k < Math.round(6 * hz); k++) {
          let prop = crew.propose(dt)[0]!;
          const cur = traffic.current(id)!;
          if (cur.state === 'yield' && cur.facing !== undefined && cur.braceArm && cur.waitFor?.startsWith('fx_')) {
            prop = crew.steadyFreeArm(id, cur.braceArm);
          }
          const res = world.resolve([toProp(prop)]);
          const r = res.agents.get(id)!;
          crew.commitFraction(id, r.fraction);
          const f = crew.frames()[0]!;
          if (cur.state === 'yield' && cur.waitFor === fixture && r.fraction < 1) stepOffBlocked++;
          if (sawStepOff && cur.state === 'go' && r.fraction < 1) departBlocked++;
          elapsed += dt;
          if (elapsed >= 0.16) {
            traffic.observe(elapsed, [staffTrafficAgent(f, 'crossing')], trafficBlockers(res));
            elapsed = 0;
            const plan = traffic.plan(id, [f.root.x, f.root.y], boardGoal);
            if (plan.state === 'yield' && plan.waitFor === fixture) sawStepOff = true;
            if (sawStepOff && plan.state === 'go') sawDeparture = true;
            if (plan.revision !== lastRev) {
              lastRev = plan.revision;
              const d = trafficDispatch(plan, [f.root.x, f.root.y]);
              crew.dispatch({
                staff_id: id, seq: nextSeq(),
                goal: {x: d.stand[0], y: d.stand[1], yaw: d.facing ?? d.yaw},
                via: d.via.map(([x, y]) => ({x, y})),
                walk_facing_rad: d.facing,
                activity: 'walk',
              });
            }
          }
        }
        const finalRoot = crew.frames()[0]!.root;
        expect(sawStepOff).toBe(true);
        expect(sawDeparture).toBe(true);
        expect(stepOffBlocked).toBe(0);
        expect(departBlocked).toBe(0);
        expect(Math.hypot(finalRoot.x - boardGoal[0], finalRoot.y - boardGoal[1]))
          .toBeLessThan(Math.hypot(atHit.root.x - boardGoal[0], atHit.root.y - boardGoal[1]) - 1.5);
      }
    }
  });

  test('standalone make-way stall with tiny creep hands off to peer separation and multi-entry blockers keep earliest fixture TOI', () => {
    const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs ?? room.static_aabbs, 0.30, 1.85);
    const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    const cookAt: FloorPoint = [7.0, 13.0];
    const robotAt: FloorPoint = [6.3, 13.0];
    const cookAgent = (pos: FloorPoint): TrafficAgent => ({
      id: 'chef-line', kind: 'person', activity: 'crossing', position: pos, yaw: Math.PI,
      footprint: [[pos[0] - .2, pos[1] - .2], [pos[0] + .2, pos[1] - .2], [pos[0] + .2, pos[1] + .2], [pos[0] - .2, pos[1] + .2]],
    });
    const robotAgent: TrafficAgent = {
      id: 'optimus-01', kind: 'robot', activity: 'idle', position: robotAt, yaw: 0,
      footprint: [[robotAt[0] - .25, robotAt[1] - .25], [robotAt[0] + .25, robotAt[1] - .25], [robotAt[0] + .25, robotAt[1] + .25], [robotAt[0] - .25, robotAt[1] + .25]],
    };
    traffic.observe(0, [cookAgent(cookAt), robotAgent]);
    traffic.plan('chef-line', cookAt, [1.5, 13.4]);
    traffic.plan('optimus-01', robotAt, [6.2, 3.55]);
    // Seed both into cook=yield, robot=yield -> mutual stop sets cook=make-way, robot=hold.
    const tCook = plannedTrack(traffic, 'chef-line');
    const tRob = plannedTrack(traffic, 'optimus-01');
    tCook.plan = {...tCook.plan, state: 'yield', waitFor: 'optimus-01', route: [[7.4, 13.0]], facing: Math.PI};
    tRob.plan = {...tRob.plan, state: 'yield', waitFor: 'chef-line', route: [[5.8, 13.0]]};
    const bothPin = new Map<string, TrafficBlocker>([
      ['chef-line', {fraction: 0, agents: ['optimus-01'], away: {'optimus-01': [1, 0]}}],
      ['optimus-01', {fraction: 0, agents: ['chef-line'], away: {'chef-line': [-1, 0]}}],
    ]);
    traffic.observe(0.1, [cookAgent(cookAt), robotAgent], bothPin);
    expect(traffic.current('chef-line')!.state).toBe('make-way');
    expect(traffic.current('optimus-01')!.state).toBe('hold');
    // Creep 2 mm while still blocked for > TRAFFIC_STALL_S without admitStaffRetreat:
    // must NOT loop-reissue the same make-way direction; stalled() must hand off to separateWaitingPeer.
    const creptCook = cookAgent([cookAt[0] + 0.002, cookAt[1]]);
    for (let t = 0; t < TRAFFIC_STALL_S + 0.5; t += 0.2) {
      traffic.observe(0.2, [creptCook, robotAgent], bothPin);
    }
    expect(traffic.current('chef-line')!.state).toBe('hold');
    expect(traffic.current('optimus-01')!.state).toBe('make-way');

    // Multi-entry same-owner resolution must retain the earliest-TOI bodyFixture.
    const identityPose = {p: [0, 0, 0] as [number, number, number], q: [0, 0, 0, 1] as [number, number, number, number]};
    const mkContact = (fixture: string, toi: number, nx: number) => ({
      a: {agent: 'chef-line', link: 'pinky_01_L', shape: 0},
      b: {fixture, node: fixture, shape: 0},
      toi, pass: 0, point: [0, 0, 0.8] as [number, number, number],
      normal: [nx, 0, 0] as [number, number, number], gap_m: 0.0005,
    });
    const fakeRes = {
      agents: new Map([
        ['chef-line', {id: 'chef-line', fraction: 0, root: identityPose, links: {}, carried: {}, slide: [0, 0, 0] as [number, number, number], slid: false, contacts: [mkContact('fx_first', 0.1, 1)], touches: []}],
        ['chef-line/sub', {id: 'chef-line/sub', fraction: 0.5, root: identityPose, links: {}, carried: {}, slide: [0, 0, 0] as [number, number, number], slid: false, contacts: [mkContact('fx_later', 0.6, -1)], touches: []}],
      ]),
      contacts: [],
      stats: {staticSolids: 0, bodies: 0, staticPairs: 0, dynamicPairs: 0, gjkCalls: 0, events: 0, passes: 0, maxLinkRotation_rad: 0, ms: 0},
    };
    const merged = trafficBlockers(fakeRes).get('chef-line')!;
    expect(merged.bodyFixture?.id).toBe('fx_first');
    expect(merged.bodyFixture?.away).toEqual([1, 0]);
  });

  test('pinned idle robot clears queued/idle cook before third-party detour and hands off to peer separation when stalled', () => {
    const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs ?? room.static_aabbs, 0.30, 1.85);
    const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    const g1At: FloorPoint = [13.56, 7.83];
    const g1Yaw = 2.12;
    const prepAt: FloorPoint = [14.03, 8.45];
    const prepYaw = 3.05;
    const lineAt: FloorPoint = [12.87, 8.66];
    const lineYaw = -1.22;
    const g1Agent = (pos: FloorPoint): TrafficAgent => robotAgent('g1-01', 'g1', pos[0], pos[1], g1Yaw, 'idle');
    const prepAgent = (pos: FloorPoint): TrafficAgent => ({
      id: 'chef-prep', kind: 'person', activity: 'idle', position: pos, yaw: prepYaw,
      footprint: [[pos[0] - .2, pos[1] - .2], [pos[0] + .2, pos[1] - .2], [pos[0] + .2, pos[1] + .2], [pos[0] - .2, pos[1] + .2]],
    });
    const lineAgent: TrafficAgent = {
      id: 'chef-line', kind: 'person', activity: 'crossing', carrying_kg: 1.4, position: lineAt, yaw: lineYaw,
      footprint: [[lineAt[0] - .24, lineAt[1] - .24], [lineAt[0] + .24, lineAt[1] - .24], [lineAt[0] + .24, lineAt[1] + .24], [lineAt[0] - .24, lineAt[1] + .24]],
    };
    const agents = [g1Agent(g1At), prepAgent(prepAt), lineAgent];
    traffic.observe(0, agents);
    traffic.plan('g1-01', g1At, [11.6, 8.48]);
    traffic.plan('chef-prep', prepAt, prepAt);
    traffic.plan('chef-line', lineAt, [13.15, 8.14]);

    // Case 1: Reproduce the captured three-party deadlock state (g1 detouring for chef-line,
    // chef-prep queued for g1-01, chef-line queued for g1-01) while g1 is pinned against chef-prep.
    const tG1 = plannedTrack(traffic, 'g1-01');
    const tPrep = plannedTrack(traffic, 'chef-prep');
    const tLine = plannedTrack(traffic, 'chef-line');
    tG1.plan = {...tG1.plan, state: 'detour', waitFor: 'chef-line', route: [[12.6, 7.6], [11.6, 8.48]], facing: undefined};
    tPrep.plan = {...tPrep.plan, state: 'queue', waitFor: 'g1-01', route: [prepAt]};
    tLine.plan = {...tLine.plan, state: 'queue', waitFor: 'g1-01', route: [lineAt]};
    const pinBlock = new Map<string, TrafficBlocker>([
      ['g1-01', {fraction: 0, agents: ['chef-prep'], away: {'chef-prep': [0.49, -0.87]}}],
    ]);
    traffic.observe(0.16, agents, pinBlock);
    const stepPlan = traffic.current('g1-01')!;
    expect(stepPlan.state).toBe('yield');
    expect(stepPlan.waitFor).toBe('chef-prep');
    expect(stepPlan.facing).toBe(g1Yaw);
    expect(stepPlan.route).toHaveLength(1);
    const stepDx = stepPlan.route[0]![0] - g1At[0], stepDy = stepPlan.route[0]![1] - g1At[1];
    expect(stepDx * 0.49 + stepDy * -0.87).toBeGreaterThan(0);

    // Case 2: If g1 stays pinned on its facing-held step-back against idle/queued chef-prep,
    // stalled() hands off to separateWaitingPeer so chef-prep steps clear while g1 holds heading.
    for (let t = 0; t < TRAFFIC_STALL_S + 0.4; t += 0.16) {
      traffic.observe(0.16, agents, pinBlock);
    }
    expect(traffic.current('g1-01')!.state).toBe('hold');
    expect(traffic.current('g1-01')!.waitFor).toBe('chef-prep');
    expect(traffic.current('g1-01')!.facing).toBe(g1Yaw);
    const prepStep = traffic.current('chef-prep')!;
    expect(prepStep.state).toBe('make-way');
    expect(prepStep.waitFor).toBe('g1-01');
    expect(prepStep.facing).toBe(prepYaw);
    expect(traffic.waitingForSeparation('g1-01')).toBe(true);

    // Case 3: Once g1 arrives at a step-back bay while an idle chef-prep is queueing on g1,
    // release() does not park g1 beside the idle cook; g1 resumes toward its waiting bay.
    const arrivedG1: FloorPoint = [...stepPlan.route[0]!];
    tG1.plan = {...stepPlan, state: 'yield', waitFor: 'chef-prep', route: [arrivedG1], facing: g1Yaw};
    tPrep.plan = {...tPrep.plan, state: 'queue', waitFor: 'g1-01', route: [prepAt], facing: undefined};
    traffic.observe(0.5, [g1Agent(arrivedG1), prepAgent(prepAt), lineAgent], new Map());
    expect(traffic.current('g1-01')!.state).toBe('go');
    expect(traffic.current('g1-01')!.waitFor).toBeNull();
  });

  test('standing cook backs off a stalled idle robot with braced arm fallback and holds separation until 6 cm arrival (uq8xi)', () => {
    const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs ?? room.static_aabbs, 0.30, 1.85);
    const cookAt: FloorPoint = [6.958, 13.081];
    const cookYaw = 2.155;
    const robAt: FloorPoint = [6.445, 12.874];
    const robYaw = -0.132;
    const cookAgent = (pos: FloorPoint): TrafficAgent => ({
      id: 'chef-line', kind: 'person', activity: 'crossing', position: pos, yaw: cookYaw,
      footprint: [[pos[0] - .22, pos[1] - .22], [pos[0] + .22, pos[1] - .22], [pos[0] + .22, pos[1] + .22], [pos[0] - .22, pos[1] + .22]],
    });
    const robAgent = (pos: FloorPoint): TrafficAgent => robotAgent('optimus-01', 'optimus', pos[0], pos[1], robYaw, 'idle');

    // Only braced left-arm steps clear; unbraced steps fail (simulating free-arm swing into the robot wrist).
    const seenBraces: Array<string | undefined> = [];
    const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m, {
      admitStaffRetreat: (_cookId, _peerId, _goal, _facing, braceArm) => {
        seenBraces.push(braceArm);
        return braceArm === 'L';
      },
    });
    const agents = [cookAgent(cookAt), robAgent(robAt)];
    traffic.observe(0, agents);
    traffic.plan('chef-line', cookAt, [1.52, 13.42], Math.PI / 2);
    traffic.plan('optimus-01', robAt, [6.2, 3.55]);

    // Case 1: Standing cook in hold:optimus-01 has fraction 1 (stationary), while idle optimus-01
    // in make-way:chef-line is blocked at fraction 0 against chef-line.
    const tCook = plannedTrack(traffic, 'chef-line');
    const tRob = plannedTrack(traffic, 'optimus-01');
    tCook.plan = {...tCook.plan, state: 'hold', waitFor: 'optimus-01', route: [cookAt], facing: undefined};
    tRob.plan = {...tRob.plan, state: 'make-way', waitFor: 'chef-line', route: [[6.2, 13.85]], facing: undefined};
    const robotOnlyBlock = new Map<string, TrafficBlocker>([
      ['chef-line', {fraction: 1, agents: [], away: {}}],
      ['optimus-01', {fraction: 0, agents: ['chef-line'], away: {'chef-line': [-0.783, 0.622]}}],
    ]);
    // Negative control: while robot makes > 5 cm chassis progress, cook stays in hold.
    traffic.observe(0.2, [cookAgent(cookAt), robAgent([robAt[0] - 0.08, robAt[1]])], robotOnlyBlock);
    expect(traffic.current('chef-line')!.state).toBe('hold');

    // Once robot stays stalled for TRAFFIC_STALL_S, cook gets a fitted make-way with braceArm 'L' and robot holds.
    const stalledAgents = [cookAgent(cookAt), robAgent(robAt)];
    for (let t = 0; t <= TRAFFIC_STALL_S + 0.4; t += 0.2) {
      traffic.observe(0.2, stalledAgents, robotOnlyBlock);
    }
    const plan = traffic.current('chef-line')!;
    expect(plan.state).toBe('make-way');
    expect(plan.waitFor).toBe('optimus-01');
    expect(plan.facing).toBe(cookYaw);
    expect(plan.braceArm).toBe('L');
    expect(seenBraces).toContain(undefined);
    expect(seenBraces).toContain('L');
    expect(traffic.current('optimus-01')!).toMatchObject({state: 'hold', waitFor: 'chef-line', facing: robYaw});
    expect(traffic.waitingForSeparation('optimus-01')).toBe(true);

    // Case 2: waitingForSeparation stays true at 9 cm remaining (would have dropped early at 12 cm ARRIVE_M),
    // and clears once the cook arrives within 6 cm of the separation target.
    const target = plan.route[0]!;
    const dx = target[0] - cookAt[0], dy = target[1] - cookAt[1], dist = Math.hypot(dx, dy);
    const nineCmShort: FloorPoint = [target[0] - (dx / dist) * 0.09, target[1] - (dy / dist) * 0.09];
    traffic.observe(0.2, [cookAgent(nineCmShort), robAgent(robAt)], new Map());
    expect(traffic.waitingForSeparation('optimus-01')).toBe(true);
    const fourCmShort: FloorPoint = [target[0] - (dx / dist) * 0.04, target[1] - (dy / dist) * 0.04];
    traffic.observe(0.2, [cookAgent(fourCmShort), robAgent(robAt)], new Map());
    expect(traffic.waitingForSeparation('optimus-01')).toBe(false);
  });

  test.each([30, 32])('a measured P95 index stop on the burner knob opens under a braced retreat at %i Hz (5gpop)', async hz => {
    const dir = new URL('../static/kitchen/', import.meta.url), loader = new GLTFLoader();
    const {installEquipmentContacts} = await import(new URL('equipment.mjs', dir).href);
    const manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
    const fitted = glbScene.clone(true);
    installEquipmentContacts(fitted, manifest,
      (await loader.parseAsync(await Bun.file(new URL('fixtures/equipment_contacts.glb', dir)).arrayBuffer(), '')).scene);
    const contacts = new ServiceContacts(fitted), world = contacts.world;
    const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs ?? room.static_aabbs, 0.30, 1.85);
    const dt = 1 / hz, crew = new KitchenStaffCrew(rigs), id = 'chef-line';
    // The old recording has a root and a contact, but no arm joints. Walk
    // into the same knob from the aisle so the solver supplies both poses.
    const yaw = 0.4770861106418078;
    const at = {x: 13.95487167532601, y: 8.943330562978686, yaw};
    const goal = {x: 14.13685167532601, y: 8.435190562978686, yaw};
    crew.dispatch({staff_id: id, seq: 1, preset: 'p95', at, goal, activity: 'walk', walk_facing_rad: yaw});
    const fleet = new CommissaryFleetController(room, 'service'), cad = new KitchenCadFleet(), opt = 'optimus-01';
    fleet.startServiceShift('hybrid');
    for (const peer of [...fleet.robots]) if (peer.id !== opt) fleet.removeRobot(peer.id);
    const body = fleet.robots[0]!;
    const saved = await Bun.file(new URL('./kitchen/testdata/recorded-thumb-thigh.json', import.meta.url)).json();
    // Hold the retained left arm through the gait refits. The approach angle
    // puts the thumb MCP, rather than its tip, against the lower torso.
    const heading = -.30, cue: FloorPoint = [13.885539443026424, 8.633000000100596];
    const dock = {yaw: heading, toleranceM: SEPARATION_DOCK_M, faceDockOnApproach: 'throughout'} as const;
    body.pose = {t: [13.5, 8.4, 0], q: quatFromRpy(0, 0, heading)};
    body.yaw_rad = heading;
    fleet.setTaskPath(opt, [body.pose.t], 'Wait for the range');
    let current: StaffMotionProposal;
    fleet.setMotionAcceptance((from, to) => contacts.resolve(cad, from, to, [current], frame => {
      cad.sync(frame.robots, opt, null, false);
      expect(cad.restoreWorkGrip(opt, {...cad.saveWorkGrip(opt)!, ...saved.tick10320.robot.startGrip, activeMask: 2})).toBe(true);
      cad.sync(frame.robots, opt, null, false);
    }, [], new Map(), dt, [], undefined, {pose: (who, f) => crew.previewFraction(who, f), physical: () => []}),
    {coldRoomDoors: true, articulatedRobots: true});
    const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m, {
      admitStaffRetreat: (cookId, _peerId, target, facing, braceArm) =>
        fittedStaffRetreatClear(world, crew, cookId, target, facing, dt, undefined, braceArm),
    });
    const actor = () => staffTrafficAgent(crew.frames()[0]!, 'crossing');
    const robot = () => robotAgent(opt, 'optimus', body.pose.t[0], body.pose.t[1], body.yaw_rad, 'crossing');
    traffic.observe(0, [actor(), robot()]);
    traffic.plan(id, actor().position, [13.375999999826275, 7.8030000002051025]);
    const step = (p: StaffMotionProposal) => {
      current = p;
      fleet.step(dt, {source: 'idle', frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0});
      crew.commitFraction(id, contacts.last!.agents.get(id)!.fraction);
      return contacts.last!;
    };
    const gap = () => Math.min(.4, ...world.gapsBetween({agent: id, link: 'index_02_R'},
      {fixture: 'fx_range_6b_1', node: 'fx_range_6b_1_burner_knobs'}, .40).map(c => c.gap_m));
    const thumb = () => Math.min(.5, ...world.gapsBetween({agent: opt, link: 'left.hand.thumb.mcp'},
      {agent: id, link: 'torso_lower'}, .5).map(c => c.gap_m));
    let stopped = 0, started = false, pinned = 0;
    for (let i = 0; i < (TRAFFIC_STALL_S + 8) * hz; i++) {
      const frame = step(crew.propose(dt)[0]!);
      const motion = frame.agents.get(id)!;
      if (motion.fraction < .02) {
        stopped++;
        if (stopped === 1) expect(motion.contacts[0]).toMatchObject({
          a: {agent: id, link: 'index_02_R'}, b: {node: 'fx_range_6b_1_burner_knobs'},
        });
      }
      const blockers = trafficBlockers(frame);
      if (stopped === 3) {
        traffic.plan(opt, robot().position, cue);
        fleet.setTaskPath(opt, [[...cue, 0]], 'Collect pasta', dock);
      }
      traffic.observe(dt, [actor(), robot()], blockers);
      const motionOpt = frame.agents.get(opt)!;
      if (!started && motion.fraction < .02 && motionOpt.fraction < .02 && blockers.get(opt)?.agents.includes(id)) {
        expect(motionOpt.contacts[0]).toMatchObject({
          a: {agent: opt, link: 'left.hand.thumb.mcp'}, b: {agent: id, link: 'torso_lower'},
        });
        for (const distance of [gap(), thumb()]) {
          expect(distance).toBeGreaterThanOrEqual(0);
          expect(distance).toBeLessThan(.001);
        }
        pinned++;
      }
      const back = traffic.current(opt);
      if (!started && back?.reason === 'step back from chef-line') {
        expect(back.state).toBe('yield');
        fleet.setTaskPath(opt, back.route.map(q => [q[0], q[1], 0]), 'Clear pinned cook', dock);
        started = true;
      }
      if (traffic.current(id)?.waitFor === 'fx_range_6b_1') break;
    }
    const escape = traffic.current(id)!;
    expect(pinned).toBeGreaterThan(0);
    expect(started).toBe(true);
    expect(escape.waitFor).toBe('fx_range_6b_1');
    expect(escape.braceArm).toBe('R');
    const target = escape.route[0]!;
    crew.dispatch({staff_id: id, seq: 2, goal: {x: target[0], y: target[1], yaw}, activity: 'walk', walk_facing_rad: yaw});
    for (let i = 0; i < 2.5 * hz; i++) {
      crew.propose(dt);
      const motion = step(crew.steadyFreeArm(id, 'R')).agents.get(id)!;
      expect(motion.fraction).toBe(1);
      expect(motion.contacts).toHaveLength(0);
      const f = crew.frames()[0]!;
      expect(f.audit.rom_violations).toEqual([]);
      expect(f.audit.com_inside_support).toBe(true);
      if (Math.hypot(f.root.x - target[0], f.root.y - target[1]) <= .06) break;
    }
    expect(gap()).toBeGreaterThan(.25);
    expect(thumb()).toBeGreaterThan(.25);
    const dist = () => Math.hypot(body.pose.t[0] - cue[0], body.pose.t[1] - cue[1]);
    const before = dist();
    fleet.setTaskPath(opt, [[...cue, 0]], 'Resume pasta pickup', dock);
    for (let tick = 0; tick < 2 * hz; tick++) {
      crew.propose(dt);
      step(crew.steadyFreeArm(id, 'R'));
      expect(thumb()).toBeGreaterThan(0);
      expect(gap()).toBeGreaterThan(0);
      if (dist() < .06) break;
    }
    expect(before - dist()).toBeGreaterThan(.35);
  }, 25_000);

  test('empty pasta pickup Optimus steps back from range-knob-pinned P95 cook and P95 escapes via 3D-admitted braced retreat (5gpop)', async () => {
    const dir = new URL('../static/kitchen/', import.meta.url), loader = new GLTFLoader();
    const load = async (name: string) => (await loader.parseAsync(await Bun.file(new URL(name, dir)).arrayBuffer(), '')).scene;
    const manifest = await Bun.file(new URL(`${asset}.scene3d.v1.json`, import.meta.url)).json();
    const {installEquipmentContacts} = await import(new URL('equipment.mjs', dir).href);
    const fitted = glbScene.clone(true);
    installEquipmentContacts(fitted, manifest, await load('fixtures/equipment_contacts.glb'));

    const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs ?? room.static_aabbs, 0.30, 1.85);
    // Recorded cook root, normal and pickup cue. The robot start is approximate.
    const cookPose = {x: 14.02564167532601, y: 8.675720562978686, yaw: 0.4770861106418078};
    const knobNormal: FloorPoint = [0.3368962691541778, -0.941348303200108];
    const robAt: FloorPoint = [13.50, 8.40];
    const robYaw = 0.56;
    const pastaGoal: FloorPoint = [13.885539443026424, 8.633000000100596];
    const cookGoal: FloorPoint = [13.375999999826275, 7.8030000002051025];
    const thumbAway: FloorPoint = [-0.768609584513248, -0.5008234222256347];

    // Part 1: Empty crossing Optimus in queue or unbraced yield for a fixture-pinned P95 cook
    // must immediately take a facing-held step-back instead of alternating queue/yield forever.
    for (const startState of ['queue', 'yield'] as const) {
      const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
      const crew = new KitchenStaffCrew(rigs);
      crew.dispatch({staff_id: 'chef-line', seq: 1, preset: 'p95', at: cookPose, goal: cookPose, activity: 'walk'});
      const cookAgent = staffTrafficAgent(crew.frames()[0]!, 'crossing');
      const optAgent = robotAgent('optimus-01', 'optimus', robAt[0], robAt[1], robYaw, 'crossing');
      traffic.observe(0, [cookAgent, optAgent]);
      traffic.plan('chef-line', cookAgent.position, cookGoal);
      traffic.plan('optimus-01', optAgent.position, pastaGoal);

      const tCook = plannedTrack(traffic, 'chef-line');
      const tOpt = plannedTrack(traffic, 'optimus-01');
      tCook.plan = {...tCook.plan, state: 'go', waitFor: null, route: [cookGoal], facing: undefined};
      tOpt.plan = {...tOpt.plan, state: startState, waitFor: 'chef-line', route: [pastaGoal], facing: undefined};

      // Negative control: when Optimus is not in physical contact (fraction=1), it takes ordinary yield/detour without a spurious step-back.
      const unpinned = new Map<string, TrafficBlocker>([
        ['chef-line', {fraction: 1, agents: [], away: {}}],
        ['optimus-01', {fraction: 1, agents: [], away: {}}],
      ]);
      traffic.observe(0.16, [cookAgent, optAgent], unpinned);
      expect(traffic.current('optimus-01')!.reason).not.toBe('step back from chef-line');

      // Re-arm the exact state and pin chef-line against fx_range_6b_1_burner_knobs (fraction=0).
      tCook.plan = {...tCook.plan, state: 'go', waitFor: null, route: [cookGoal], facing: undefined};
      tOpt.plan = {...tOpt.plan, state: startState, waitFor: 'chef-line', route: [pastaGoal], facing: undefined};
      const bothPinned = new Map<string, TrafficBlocker>([
        ['chef-line', {fraction: 0, agents: [], bodyFixture: {id: 'fx_range_6b_1', away: knobNormal, arm: 'R'}}],
        ['optimus-01', {fraction: 0, agents: ['chef-line'], away: {'chef-line': thumbAway}}],
      ]);
      traffic.observe(0.16, [cookAgent, optAgent], bothPinned);
      const stepPlan = traffic.current('optimus-01')!;
      expect(stepPlan.state).toBe('yield');
      expect(stepPlan.waitFor).toBe('chef-line');
      expect(stepPlan.facing).toBe(robYaw);
      expect(stepPlan.reason).toBe('step back from chef-line');
      expect(stepPlan.route).toHaveLength(1);
      const stepDx = stepPlan.route[0]![0] - robAt[0], stepDy = stepPlan.route[0]![1] - robAt[1];
      expect(stepDx * thumbAway[0] + stepDy * thumbAway[1]).toBeGreaterThan(0.1);
    }

    // Part 2: Real 3D GLB + fittedStaffRetreatClear for P95 pinned against fx_range_6b_1_burner_knobs
    // whose local normal points into the range/southwest Optimus: P95 escapes via 3D-admitted braced step at 30 & 32 Hz.
    for (const hz of [30, 32] as const) {
      const dt = 1 / hz;
      const world = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0});
      world.addFixturesFromGltf(fitted);
      const crew = new KitchenStaffCrew(rigs);
      crew.dispatch({staff_id: 'chef-line', seq: 1, preset: 'p95', at: cookPose, goal: cookPose, activity: 'walk'});
      const initProp = crew.propose(dt)[0]!;
      const def = staffAgentDef('chef-line', initProp.volumes_from);
      def.links = def.links.filter(l => l.id !== 'hand_R' && l.id !== 'hand_L');
      for (const bone of handModel('p95').bones) def.links.push({id: bone.name, shapes: [{kind: 'hull', points: bone.vertices}]});
      world.registerAgent(def);
      const seedProp = staffProposal({
        staff_id: 'chef-line',
        from: initProp.from,
        to: initProp.from,
        volumes_from: initProp.volumes_from,
        volumes_to: initProp.volumes_from,
      });
      if (initProp.hands) for (const [k, v] of Object.entries(initProp.hands.from)) seedProp.links[k] = {from: v, to: v};
      expect(world.resolve([seedProp]).agents.get('chef-line')!.fraction).toBe(1);
      crew.commitFraction('chef-line', 1);

      const cookAgent = staffTrafficAgent(crew.frames()[0]!, 'crossing');
      const optAgent = robotAgent('optimus-01', 'optimus', robAt[0], robAt[1], robYaw, 'crossing');
      const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m, {
        admitStaffRetreat: (cookId, _peerId, goal, facing, braceArm) =>
          fittedStaffRetreatClear(world, crew, cookId, goal, facing, dt, undefined, braceArm),
      });
      traffic.observe(0, [cookAgent, optAgent]);
      traffic.plan('chef-line', cookAgent.position, cookGoal);
      const knobPin = new Map<string, TrafficBlocker>([
        ['chef-line', {fraction: 0, agents: [], bodyFixture: {id: 'fx_range_6b_1', away: knobNormal, arm: 'R'}}],
      ]);
      for (let t = 0; t < TRAFFIC_STALL_S + 0.4; t += 0.2) traffic.observe(0.2, [cookAgent, optAgent], knobPin);
      const escape = traffic.current('chef-line')!;
      expect(escape.state).toBe('yield');
      expect(escape.waitFor).toBe('fx_range_6b_1');
      expect(escape.facing).toBe(cookPose.yaw);
      expect(escape.braceArm).toBe('R');
      expect(escape.route).toHaveLength(1);
      const escapeGoal = escape.route[0]!;

      // Physically execute the admitted retreat step in the real 3D SpatialContactWorld.
      crew.dispatch({
        staff_id: 'chef-line',
        seq: 2,
        goal: {x: escapeGoal[0], y: escapeGoal[1], yaw: cookPose.yaw},
        via: [],
        activity: 'walk',
        walk_facing_rad: cookPose.yaw,
      });
      let movedM = 0;
      for (let tick = 0; tick < Math.ceil(2.5 * hz); tick++) {
        crew.propose(dt);
        const step = crew.steadyFreeArm('chef-line', 'R');
        const pr = staffProposal(step);
        if (step.hands) for (const [k, v] of Object.entries(step.hands.to)) pr.links[k] = {from: step.hands.from[k]!, to: v};
        const res = world.resolve([pr]).agents.get('chef-line')!;
        expect(res.fraction).toBe(1);
        expect(res.contacts).toHaveLength(0);
        crew.commitFraction('chef-line', res.fraction);
        const fr = crew.frames()[0]!;
        expect(fr.audit.rom_violations).toEqual([]);
        expect(fr.audit.com_inside_support).toBe(true);
        movedM = Math.hypot(fr.root.x - cookPose.x, fr.root.y - cookPose.y);
        if (Math.hypot(fr.root.x - escapeGoal[0], fr.root.y - escapeGoal[1]) <= 0.06) break;
      }
      expect(movedM).toBeGreaterThan(0.15);

      // Obstructed 3D negative control: boxing the aisle around chef-line causes admitStaffRetreat to refuse every step.
      const boxedWorld = new SpatialContactWorld({skin_m: 0.0015, slideIterations: 0});
      boxedWorld.addFixturesFromGltf(fitted);
      boxedWorld.addFixture('test-aisle-cage', [
        {shape: {kind: 'box', c: [cookPose.x - 0.32, cookPose.y, 1.0], half: [0.05, 0.9, 0.9]}},
        {shape: {kind: 'box', c: [cookPose.x, cookPose.y + 0.34, 1.0], half: [0.4, 0.05, 0.9]}},
        {shape: {kind: 'box', c: [cookPose.x, cookPose.y - 0.34, 1.0], half: [0.4, 0.05, 0.9]}},
      ]);
      const boxedCrew = new KitchenStaffCrew(rigs);
      boxedCrew.dispatch({staff_id: 'chef-line', seq: 1, preset: 'p95', at: cookPose, goal: cookPose, activity: 'walk'});
      const bp = boxedCrew.propose(dt)[0]!;
      boxedWorld.registerAgent(def);
      const bSeed = staffProposal({staff_id: 'chef-line', from: bp.from, to: bp.from, volumes_from: bp.volumes_from, volumes_to: bp.volumes_from});
      if (bp.hands) for (const [k, v] of Object.entries(bp.hands.from)) bSeed.links[k] = {from: v, to: v};
      boxedWorld.resolve([bSeed]);
      boxedCrew.commitFraction('chef-line', 1);
      const boxedTraffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m, {
        admitStaffRetreat: (cookId, _peerId, goal, facing, braceArm) =>
          fittedStaffRetreatClear(boxedWorld, boxedCrew, cookId, goal, facing, dt, undefined, braceArm),
      });
      const bAgent = staffTrafficAgent(boxedCrew.frames()[0]!, 'crossing');
      boxedTraffic.observe(0, [bAgent, optAgent]);
      boxedTraffic.plan('chef-line', bAgent.position, cookGoal);
      for (let t = 0; t < TRAFFIC_STALL_S + 0.4; t += 0.2) boxedTraffic.observe(0.2, [bAgent, optAgent], knobPin);
      expect(boxedTraffic.current('chef-line')!.waitFor).not.toBe('fx_range_6b_1');
    }
  });

  test('unladen crossing robot backs off slanted fx_speedrack_8 toe contact while laden and working robots hold (frob-o32eg)', () => {
    const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.24, 1.85);
    const id = 'optimus-01';
    const pose: FloorPoint = [9.923703084, 10.523215030];
    const yaw = -0.502693443238158;
    const goal: FloorPoint = [13.8855, 8.633];
    // 1. trafficBlockers extracts horizontal escape [-1, 0] from slanted toe/caster normal [-0.3918, 0, +0.9200]
    //    and ignores purely vertical floor normals [0, 0, 1].
    const toeRes: FrameResolution = {
      agents: new Map([[id, {
        id, fraction: 0, root: planarPose(pose[0], pose[1], yaw), links: {}, carried: {},
        slide: [0, 0, 0], slid: false,
        contacts: [{
          a: {agent: id, link: 'right.toe', shape: 0},
          b: {fixture: 'fx_speedrack_8', node: 'fx_speedrack_8', shape: 1669},
          toi: 0, pass: 0,
          point: [10.5236857974, 10.2939139185, 0.2147681518],
          normal: [-0.391827915, 0, 0.920038524],
          gap_m: 0.000582924859,
        }],
        touches: [],
      }]]),
      contacts: [],
      stats: {staticSolids: 0, bodies: 1, staticPairs: 0, dynamicPairs: 0, gjkCalls: 0, events: 0, passes: 1, ms: 0, maxLinkRotation_rad: 0},
    };
    const blockers = trafficBlockers(toeRes);
    expect(blockers.get(id)?.bodyFixture?.id).toBe('fx_speedrack_8');
    expect(blockers.get(id)?.bodyFixture?.away[0]).toBeCloseTo(-1, 6);
    expect(blockers.get(id)?.bodyFixture?.away[1]).toBeCloseTo(0, 6);

    const floorRes: FrameResolution = {
      ...toeRes,
      agents: new Map([[id, {
        id, fraction: 0, root: planarPose(pose[0], pose[1], yaw), links: {}, carried: {},
        slide: [0, 0, 0], slid: false,
        contacts: [{
          a: {agent: id, link: 'right.toe', shape: 0},
          b: {fixture: 'fx_speedrack_8', node: 'fx_speedrack_8', shape: 1669},
          toi: 0, pass: 0,
          point: [10.5236857974, 10.2939139185, 0.2147681518],
          normal: [-0.05, 0, 0.9987],
          gap_m: 0.0005,
        }],
        touches: [],
      }]]),
    };
    expect(trafficBlockers(floorRes).get(id)?.bodyFixture).toBeUndefined();

    // 2. Unladen crossing robot gets a facing-held backstep west into the clear aisle after TRAFFIC_STALL_S.
    const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    const robotAgent: TrafficAgent = {
      id, kind: 'robot', position: pose, yaw, activity: 'crossing', carrying_kg: 0,
      footprint: [[pose[0] - 0.30, pose[1] - 0.28], [pose[0] + 0.30, pose[1] - 0.28],
        [pose[0] + 0.30, pose[1] + 0.28], [pose[0] - 0.30, pose[1] + 0.28]],
    };
    traffic.observe(0, [robotAgent]);
    traffic.plan(id, pose, goal);
    for (let t = 0; t < TRAFFIC_STALL_S + 0.4; t += 0.2) traffic.observe(0.2, [robotAgent], blockers);
    const plan = traffic.current(id)!;
    expect(plan.state).toBe('yield');
    expect(plan.waitFor).toBe('fx_speedrack_8');
    expect(plan.facing).toBeCloseTo(yaw, 6);
    expect(plan.route[0]![0]).toBeLessThan(pose[0] - 0.15);

    // 3. Negative controls: a laden robot or working robot never triggers unladen bodyFixture step-off.
    for (const variant of [
      {...robotAgent, carrying_kg: 2.1},
      {...robotAgent, activity: 'working' as const},
    ]) {
      const guarded = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
      guarded.observe(0, [variant]);
      guarded.plan(id, pose, goal);
      for (let t = 0; t < TRAFFIC_STALL_S + 0.4; t += 0.2) guarded.observe(0.2, [variant], blockers);
      expect(guarded.current(id)!.waitFor).not.toBe('fx_speedrack_8');
    }

    // 4. Recorded freezer threshold bevel contact (horizontal normal 0.098 >= 0.08 at fraction 0):
    // Optimus stepping onto the 10.2 cm insulated freezer sill extracts an east backstep instead of stalling.
    const sillPose: FloorPoint = [4.6535315175, 7.0152330848];
    const sillYaw = 3.1026032606;
    const sillGoal: FloorPoint = [4.6164, 6.8645];
    const sillRes: FrameResolution = {
      ...toeRes,
      agents: new Map([[id, {
        id, fraction: 0, root: planarPose(sillPose[0], sillPose[1], sillYaw), links: {}, carried: {},
        slide: [0, 0, 0], slid: false,
        contacts: [{
          a: {agent: id, link: 'right.toe', shape: 0},
          b: {fixture: 'fx_walkin_freezer_10x14', node: 'asset_nsf_walkin_freezer_10x14_mesh', shape: 1},
          toi: 0, pass: 0,
          point: [4.1920207906, 7.1907776286, 0.102212289],
          normal: [0.0980573315, 1.31736843e-8, 0.9951807674],
          gap_m: 0.0004266379,
        }],
        touches: [],
      }]]),
    };
    const sillBlockers = trafficBlockers(sillRes);
    expect(sillBlockers.get(id)?.bodyFixture?.id).toBe('fx_walkin_freezer_10x14');
    expect(sillBlockers.get(id)?.bodyFixture?.away[0]).toBeCloseTo(1, 5);
    expect(sillBlockers.get(id)?.bodyFixture?.away[1]).toBeCloseTo(0, 5);
    const sillTraffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    const sillRobot: TrafficAgent = {
      id, kind: 'robot', position: sillPose, yaw: sillYaw, activity: 'crossing', carrying_kg: 0,
      footprint: [[sillPose[0] - 0.30, sillPose[1] - 0.28], [sillPose[0] + 0.30, sillPose[1] - 0.28],
        [sillPose[0] + 0.30, sillPose[1] + 0.28], [sillPose[0] - 0.30, sillPose[1] + 0.28]],
    };
    sillTraffic.observe(0, [sillRobot]);
    sillTraffic.plan(id, sillPose, sillGoal);
    for (let t = 0; t < TRAFFIC_STALL_S + 0.4; t += 0.2) sillTraffic.observe(0.2, [sillRobot], sillBlockers);
    const sillPlan = sillTraffic.current(id)!;
    expect(sillPlan.state).toBe('yield');
    expect(sillPlan.waitFor).toBe('fx_walkin_freezer_10x14');
    expect(sillPlan.route[0]![0]).toBeGreaterThan(sillPose[0] + 0.15);
  });

  test('loaded prep cook carrying produce asks idle Optimus to clear the board aisle instead of flip-flopping detour/go (frob-kitchen-loaded-prep-optimus-toe-5xr8v)', () => {
    const walk = walkMap();
    const cookAt = {x: 1.738, y: 12.859, yaw: Math.PI / 2};
    const soupApron: FloorPoint = [13.152, 8.145];
    // Wide loaded aisle dispatched by MealWorkcell around the center islands (~15.8 m, so the
    // ~17.3 m west-end detour around the prep table falls within DETOUR_SLACK_M = 3 m).
    const eastAisle: FloorPoint[] = [[7.4, 12.8], [7.4, 9.5], [12.3, 9.5], soupApron];
    const crew = new KitchenStaffCrew(rigs);
    crew.dispatch({staff_id: 'chef-prep', seq: 1, preset: 'p50', at: cookAt, goal: cookAt, activity: 'walk'});
    const baseCook = staffTrafficAgent(crew.frames()[0]!, 'crossing');
    const loadedCook: TrafficAgent = {
      ...baseCook,
      carrying_kg: 3.31,
      footprint: convexHull([...baseCook.footprint, [1.58, 13.30], [1.90, 13.30], [1.58, 13.02], [1.90, 13.02]]),
    };
    const radius = 0.84763;

    // 1. Without loadedTurnM, the grid finds the narrow west-end detour past the prep table,
    // which cannot clear the 0.85 m loaded turn radius — and once chosen, state stays 'detour'
    // across subsequent observe() frames instead of oscillating detour <-> go.
    for (const optPos of [[2.481, 13.042], [2.7954, 12.9151]] as FloorPoint[]) {
      const opt = robotAgent('optimus-01', 'optimus', optPos[0], optPos[1], -3.10, 'idle');
      const unguarded = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
      unguarded.observe(0, [loadedCook, opt]);
      unguarded.plan(opt.id, opt.position, opt.position, opt.yaw);
      unguarded.plan(loadedCook.id, loadedCook.position, soupApron, 0);
      unguarded.dispatchedWalk(loadedCook.id, eastAisle);
      unguarded.observe(0.1875, [loadedCook, opt]);
      const first = unguarded.current(loadedCook.id)!;
      expect(first.state).toBe('detour');
      expect(first.route.some((p, i, path) =>
        !walk.clear(path[i - 1] ?? loadedCook.position, p, {halfX: radius, halfY: radius}))).toBe(true);
      unguarded.observe(0.1875, [loadedCook, opt]);
      expect(unguarded.current(loadedCook.id)!.state).toBe('detour');
      expect(unguarded.revision(loadedCook.id)).toBe(first.revision);
    }

    // 2. With loadedTurnM published for produce carry, idle Optimus makes way out of the board aisle
    // while chef-prep holds, then chef-prep resumes 'go' down the wide aisle once Optimus clears.
    for (const optPos of [[2.481, 13.042], [2.7954, 12.9151]] as FloorPoint[]) {
      const opt = robotAgent('optimus-01', 'optimus', optPos[0], optPos[1], -3.10, 'idle');
      const cook: TrafficAgent = {...loadedCook, loadedTurnM: radius};
      const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
      traffic.observe(0, [cook, opt]);
      traffic.plan(opt.id, opt.position, opt.position, opt.yaw);
      traffic.plan(cook.id, cook.position, soupApron, 0);
      traffic.dispatchedWalk(cook.id, eastAisle);
      traffic.observe(0.1875, [cook, opt]);
      expect(traffic.current(cook.id)).toMatchObject({state: 'hold', waitFor: 'optimus-01'});
      const yieldPlan = traffic.current(opt.id)!;
      expect(yieldPlan).toMatchObject({state: 'make-way', waitFor: 'chef-prep'});
      const bay = yieldPlan.route.at(-1)!;
      const clearedOpt = robotAgent('optimus-01', 'optimus', bay[0], bay[1], opt.yaw, 'idle');
      traffic.observe(0.1875, [cook, clearedOpt]);
      traffic.observe(0.30, [cook, clearedOpt]);
      expect(traffic.current(cook.id)).toMatchObject({state: 'go', waitFor: null});
    }

    // 3. Working-robot negative control: a working Optimus is never asked to make way.
    const workingOpt = robotAgent('optimus-01', 'optimus', 2.481, 13.042, -3.10, 'working');
    const guardedWorking = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    const cookWithTurn: TrafficAgent = {...loadedCook, loadedTurnM: radius};
    guardedWorking.observe(0, [cookWithTurn, workingOpt]);
    guardedWorking.plan(workingOpt.id, workingOpt.position, workingOpt.position, workingOpt.yaw);
    guardedWorking.plan(cookWithTurn.id, cookWithTurn.position, soupApron, 0);
    guardedWorking.dispatchedWalk(cookWithTurn.id, eastAisle);
    guardedWorking.observe(0.1875, [cookWithTurn, workingOpt]);
    expect(guardedWorking.current(workingOpt.id)!.waitFor).toBeNull();
    expect(guardedWorking.current(cookWithTurn.id)).toMatchObject({state: 'hold', waitFor: 'optimus-01'});

    // 4. Goal-occupancy check: when Optimus stands inside chef-prep's board pickup goal margin,
    // resolve() refuses a bogus start-cell stub and asks idle Optimus to make way.
    const approachCrew = new KitchenStaffCrew(rigs);
    approachCrew.dispatch({
      staff_id: 'chef-prep', seq: 1, preset: 'p50', activity: 'walk',
      at: {x: 1.54, y: 13.237, yaw: 0.65}, goal: {x: 1.76, y: 13.41, yaw: Math.PI / 2},
    });
    const approaching = staffTrafficAgent(approachCrew.frames()[0]!, 'crossing');
    const boardOpt = robotAgent('optimus-01', 'optimus', 2.481, 13.042, -3.10, 'idle');
    const approachTraffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    approachTraffic.observe(0, [approaching, boardOpt]);
    approachTraffic.plan(boardOpt.id, boardOpt.position, boardOpt.position, boardOpt.yaw);
    approachTraffic.plan(approaching.id, approaching.position, [1.76, 13.41], Math.PI / 2);
    approachTraffic.observe(0.1875, [approaching, boardOpt]);
    expect(approachTraffic.current(boardOpt.id)).toMatchObject({state: 'make-way', waitFor: 'chef-prep'});
    expect(approachTraffic.current(approaching.id)).toMatchObject({state: 'hold', waitFor: 'optimus-01'});
  });

  test('previously failing prep shoe-to-Optimus-toe board-aisle stride is still physically rejected by ServiceContacts (frob-kitchen-loaded-prep-optimus-toe-5xr8v)', async () => {
    expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
    const fleet = new CommissaryFleetController(room, 'service');
    fleet.startServiceShift('hybrid');
    const opt = fleet.robots.find(r => r.id === 'optimus-01')!;
    fleet.robots = [opt];
    const ox = 2.481, oy = 13.042, oyaw = -3.10;
    opt.pose = {t: [ox, oy, 0], q: quatFromRpy(0, 0, oyaw)};
    opt.yaw_rad = oyaw;
    fleet.setTaskPath(opt.id, [[ox, oy, 0]], 'Stand by', {yaw: oyaw, toleranceM: 0.025});

    const cad = new KitchenCadFleet(), rootScene = new Scene();
    rootScene.add(glbScene.clone(true), cad.group);
    const contacts = new ServiceContacts(glbScene);
    const idle = {source: 'idle', frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0} as const;
    const crew = new KitchenStaffCrew(rigs);
    const start = {x: ox - 0.78, y: oy - 0.02, yaw: 0};
    crew.dispatch({staff_id: 'chef-prep', seq: 1, preset: 'p50', activity: 'carry', at: start, goal: {x: ox + 1.0, y: oy - 0.02, yaw: 0}});

    let clearSteps = 0, toeRejection = false, rejectedFraction = 1;
    for (let tick = 0; tick < 30; tick++) {
      const proposals = crew.propose(1 / 30);
      const from = fleet.snapshot();
      const to = fleet.step(1 / 30, idle);
      const accepted = contacts.resolve(cad, from, to, proposals, f => cad.sync(f.robots, opt.id, null, false), [], new Map(), 1 / 30, [], undefined, {
        pose: (id, frac) => crew.previewFraction(id, frac), physical: () => [],
      });
      const frac = accepted.get('chef-prep') ?? 1;
      crew.commitFraction('chef-prep', frac);
      if (frac === 1) {
        clearSteps++;
        continue;
      }
      rejectedFraction = frac;
      const cs = contacts.last?.agents.get('chef-prep')?.contacts.filter(c => !c.compliant) ?? [];
      toeRejection = cs.some(c =>
        (c.a.agent === 'chef-prep' && /^foot_[LR]$/.test(c.a.link ?? '') && c.b.agent === 'optimus-01' && /^(left|right)\.toe$/.test(c.b.link ?? '')) ||
        (c.b.agent === 'chef-prep' && /^foot_[LR]$/.test(c.b.link ?? '') && c.a.agent === 'optimus-01' && /^(left|right)\.toe$/.test(c.a.link ?? '')),
      );
      break;
    }
    expect(clearSteps).toBeGreaterThan(0);
    expect(rejectedFraction).toBeLessThan(1);
    expect(toeRejection).toBe(true);
  }, 30000);

  test.each([
    {label: 'board-aisle 2.481 at 30 Hz', optPose: [2.481, 13.042, -3.10] as [number, number, number], hz: 30},
    {label: 'board-aisle 2.481 at 32 Hz', optPose: [2.481, 13.042, -3.10] as [number, number, number], hz: 32},
    {label: 'working-control 2.795 at 30 Hz', optPose: [2.7954, 12.9151, -3.10] as [number, number, number], hz: 30},
  ])('live loaded prep cook clears parked Optimus ($label), pours all produce, and returns the tray (frob-kitchen-loaded-prep-optimus-toe-5xr8v)', async ({optPose, hz}) => {
    const dir = new URL('../static/kitchen/', import.meta.url);
    const bytes = (p: string) => Bun.file(new URL(p, dir)).arrayBuffer();
    const loader = new GLTFLoader();
    const readGltf = async (p: string) => (await loader.parseAsync(await bytes(p), '')).scene;
    await MeshoptDecoder.ready;
    addPack('g1', new Uint8Array(await Bun.file(new URL('../static/figures/g1.bin', import.meta.url)).arrayBuffer()), MeshoptDecoder);
    expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
    thermal.initSync({module: await bytes('thermal/fs_kitchen_engine_bg.wasm')});
    const sceneJson = await Bun.file(new URL('assets/commissary_catering_3200.scene3d.v1.json', dir)).json();
    const [kitchen, equip] = await Promise.all([readGltf('assets/commissary_catering_3200.glb'), readGltf('fixtures/equipment_contacts.glb')]);
    const {installEquipmentContacts} = await import(new URL('equipment.mjs', dir).href);
    const {createKitchenMovers, addRichKitchenProps} = await import(new URL('kitchen_scene.mjs', dir).href);
    const twin = await import(new URL('twin/frob_kitchen_twin.js', dir).href);
    twin.initSync({module: await bytes('twin/frob_kitchen_twin_bg.wasm')});
    const cold = await import(new URL('twin/frob_kitchen_cold.js', dir).href);
    cold.initSync({module: await bytes('twin/frob_kitchen_cold_bg.wasm')});
    const fullLab = withColdChain(withRangeBurners(measureKitchenLab(thermal), twin), cold);
    const stations = mealStations(sceneJson.fixtures);
    const props = await MealProps.load(stations, id => readGltf('meal/' + id + '.glb'));
    installEquipmentContacts(kitchen, sceneJson, equip);

    const rootScene = new Scene();
    rootScene.add(kitchen);
    const movers = createKitchenMovers(kitchen, sceneJson) as {rack: Group} & NonNullable<ConstructorParameters<typeof ServiceContacts>[1]>;
    rootScene.add(movers.rack);
    const equipment = addRichKitchenProps(rootScene, sceneJson.room_shell.width_m, sceneJson.room_shell.depth_m, sceneJson.room_shell.ceiling_height_m);
    const contacts = new ServiceContacts(kitchen, movers, equipment, sceneJson.fixtures);
    const cadFleet = new KitchenCadFleet();
    rootScene.add(cadFleet.group);
    const controller = new CommissaryFleetController(room, 'service');
    const cell = new MealWorkcell({scene: rootScene, controller, cadFleet, contacts, manifest: sceneJson, prepPreset: 'p50'}, stations, rigs, fullLab, props);
    const batch = new KitchenMealService(stations, fullLab, 'prep-relief-supply', 'minestrone', 'storage');
    for (const done of ['board-setup', 'base', 'water', 'produce', 'beans', 'dry', 'wash', 'board', 'soup-water', 'knife'] as const) {
      batch.completed.add(done);
    }
    batch.lots.base.at = 'soup';
    batch.lots.beans.at = 'soup';
    batch.lots['dry-pasta'].at = 'pasta';
    batch.lots.produce.at = 'board';
    cell.start('prep-relief-supply', 'minestrone', batch);

    const [ox, oy, oyaw] = optPose;
    const opt = controller.robots.find(r => r.archetype_id === 'optimus')!;
    opt.pose = {t: [ox, oy, 0], q: quatFromRpy(0, 0, oyaw)};
    opt.yaw_rad = oyaw;
    controller.setTaskPath(opt.id, [[ox, oy, 0]], 'Stand by', {yaw: oyaw, toleranceM: 0.025});
    (cell as unknown as {waiting: Map<string, FloorPoint>}).waiting.set(opt.id, [ox, oy]);

    const quad = controller.robots.find(r => r.archetype_id === 'quad-arm')!;
    quad.pose = {t: [12.24, 6.49, 0], q: quatFromRpy(0, 0, -1.59)};
    quad.yaw_rad = -1.59;
    controller.setTaskPath(quad.id, [[12.24, 6.49, 0]], 'Stand by', {yaw: -1.59, toleranceM: 0.025});

    const internal = cell as unknown as {
      crew: {release(id: string): void; dispatch(cmd: unknown): void; frames(): StaffFrame[]};
      people: StaffFrame[];
      commandSeq: number;
      traffic?: MealTraffic;
    };
    internal.crew.release('chef-line');
    internal.crew.release('chef-prep');
    internal.crew.dispatch({
      staff_id: 'chef-line', seq: ++internal.commandSeq, preset: 'p95', activity: 'walk',
      at: {x: 13.82, y: 9.76, yaw: 1.49}, goal: {x: 13.82, y: 9.76, yaw: 1.49},
    });
    internal.crew.dispatch({
      staff_id: 'chef-prep', seq: ++internal.commandSeq, preset: 'p50', activity: 'walk',
      at: {x: 1.517276, y: 13.217885, yaw: Math.PI / 2}, goal: {x: 1.517276, y: 13.217885, yaw: Math.PI / 2},
    });
    internal.people = internal.crew.frames();

    const dt = 1 / hz;
    const idle = {source: 'idle', frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0} as const;
    let packet = controller.snapshot();
    let optMadeWay = false, shoeToeHits = 0, detourGoFlips = 0, lastState = '';
    for (let tick = 0; tick < hz * 160 && !batch.completed.has('return-veg-tray'); tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idle);
      cell.afterStep(packet);
      const trO = internal.traffic?.current('optimus-01');
      if (trO?.state === 'make-way' && trO.waitFor === 'chef-prep') optMadeWay = true;
      const trP = internal.traffic?.current('chef-prep');
      if (trP) {
        if (lastState === 'detour' && trP.state === 'go' && trP.reason === 'around optimus-01') detourGoFlips++;
        lastState = trP.state;
      }
      const pRes = contacts.last?.agents.get('chef-prep');
      if (pRes?.contacts.some(c => !c.compliant && (c.a.agent === 'optimus-01' || c.b.agent === 'optimus-01'))) {
        shoeToeHits++;
      }
    }
    const snap = cell.snapshot()!;
    cell.dispose();
    expect(optMadeWay).toBe(true);
    expect(shoeToeHits).toBe(0);
    expect(detourGoFlips).toBe(0);
    expect(batch.completed.has('load-veg')).toBe(true);
    expect(batch.completed.has('return-veg-tray')).toBe(true);
    expect(snap.vegetableTransfer?.complete).toBe(true);
    expect(snap.vegetableTransfer?.receivedKg).toBeCloseTo(0.8646604553125, 5);
    expect(snap.vegetableTransfer?.spilledTotalKg).toBe(0);
    expect(snap.vegetableTransfer?.wrench?.refusedSteps).toBe(0);
  }, 420000);

  test('a goal-less idle bystander returns to movable rest after making way instead of staying permanently firm', () => {
    const map = walkMap();
    const traffic = new MealTraffic(map, room.room_width_m, room.room_depth_m);
    const startA: FloorPoint = [11.7, 11.3];
    const bystanderPos: FloorPoint = [11.7, 10.4];
    expect(map.clear(startA, bystanderPos)).toBe(true);

    const mover1 = robotAgent('g1-01', 'g1', startA[0], startA[1], -Math.PI / 2, 'crossing');
    // Never call traffic.plan() on bystander: it has no goal of its own.
    const bystander = robotAgent('optimus-01', 'optimus', bystanderPos[0], bystanderPos[1], 0, 'idle');
    traffic.observe(0, [mover1, bystander]);
    traffic.plan(mover1.id, mover1.position, bystanderPos);
    traffic.observe(0.2, [mover1, bystander]);

    const initial = traffic.current(bystander.id);
    expect(initial?.state).toBe('make-way');
    expect(initial?.waitFor).toBe(mover1.id);

    // Bystander reaches its bay and mover1 leaves the floor: release() must clear make-way back to go/rest.
    const bay = initial!.route.at(-1)!;
    const bystanderAtBay = robotAgent(bystander.id, 'optimus', bay[0], bay[1], initial!.facing ?? 0, 'idle');
    traffic.forget(mover1.id);
    traffic.observe(0.2, [bystanderAtBay]);

    const rested = traffic.current(bystander.id);
    expect(rested?.state).toBe('go');
    expect(rested?.waitFor).toBeNull();

    // Because bystander is no longer stuck in givingWay(), a second mover targeting its new bay can make it step aside.
    const mover2 = robotAgent('quad-arm-01', 'quad-arm', startA[0], startA[1], -Math.PI / 2, 'crossing');
    traffic.observe(0.2, [mover2, bystanderAtBay]);
    const secondPlan = traffic.plan(mover2.id, mover2.position, bay);
    traffic.observe(0.2, [mover2, bystanderAtBay]);

    expect(secondPlan.state).not.toBe('queue');
    const secondGiveWay = traffic.current(bystander.id);
    expect(secondGiveWay?.state).toBe('make-way');
    expect(secondGiveWay?.waitFor).toBe(mover2.id);
  });

  test('stalled() falls through to resolve() when giveWay() fails instead of pre-marking the blocker handled', () => {
    // Open room with cooksKeepPath: cook ("by") parked in yield for robot ("t") refuses giveWay(),
    // so stalled() must leave "by" unhandled for resolve() to hold/step back "t".
    const openWalk = new KitchenWalkMap(6, 6, [], 0.30, 1.85);
    const traffic = new MealTraffic(openWalk, 6, 6, {cooksKeepPath: true});
    const mover = robotAgent('optimus-01', 'optimus', 2.0, 3.0, 0, 'crossing');
    const cook: TrafficAgent = {
      id: 'chef-line', kind: 'person', activity: 'idle', position: [2.75, 3.0], yaw: Math.PI,
      footprint: [[2.55, 2.8], [2.95, 2.8], [2.95, 3.2], [2.55, 3.2]],
    };
    traffic.observe(0, [mover, cook]);
    traffic.plan(mover.id, mover.position, [4.5, 3.0]);
    const cookTrack = traffic['tracks'].get(cook.id)!;
    // Seed cook as parked (arrived) in a yield waiting for mover.
    cookTrack.plan = {
      id: cook.id, state: 'yield', route: [cook.position], goal: cook.position,
      waitFor: mover.id, reason: 'parked yield', revision: 1,
    };
    const revBefore = traffic.current(mover.id)!.revision;
    const blockers = new Map<string, TrafficBlocker>([[mover.id, {fraction: 0, agents: [cook.id], away: {[cook.id]: [-1, 0]}}]]);
    traffic.observe(TRAFFIC_STALL_S + 0.1, [mover, cook], blockers);
    const after = traffic.current(mover.id)!;
    expect(after.revision).toBeGreaterThan(revBefore);
    expect(after.state === 'yield' || after.state === 'hold' || after.state === 'detour').toBe(true);
  });

  test('arrived() enforces STAFF_SEPARATION_ARRIVE_M (6 cm) on facing-held person yield retreats', () => {
    const openWalk = new KitchenWalkMap(6, 6, [], 0.30, 1.85);
    const traffic = new MealTraffic(openWalk, 6, 6);
    const person = (x: number): TrafficAgent => ({
      id: 'chef-prep', kind: 'person', activity: 'crossing', position: [x, 3.0], yaw: 0,
      footprint: [[x - 0.18, 2.8], [x + 0.18, 2.8], [x + 0.18, 3.2], [x - 0.18, 3.2]],
    });
    const peer = robotAgent('optimus-01', 'optimus', 2.0, 3.0, 0, 'crossing');
    traffic.observe(0, [person(3.0), peer]);
    const track = traffic['tracks'].get('chef-prep')!;
    // 10 cm facing-held yield retreat (between 6 cm STAFF_SEPARATION_ARRIVE_M and 12 cm ARRIVE_M).
    track.plan = {
      id: 'chef-prep', state: 'yield', route: [[3.10, 3.0]], goal: [4.5, 3.0],
      waitFor: peer.id, facing: 0, reason: 'step off peer', revision: 1,
    };
    expect((traffic as unknown as {arrived(t: unknown): boolean}).arrived(track)).toBe(false);
    expect((traffic as unknown as {moving(t: unknown): boolean}).moving(track)).toBe(true);
    // Once within 6 cm of target (5 cm left), arrived() becomes true.
    track.agent = person(3.05);
    expect((traffic as unknown as {arrived(t: unknown): boolean}).arrived(track)).toBe(true);
  });

  test('goalCells() and dijkstra() require clear segment from grid cell center to endpoint around intruding corners', () => {
    // Box [1.32, 2.0] x [1.36, 2.0] inflated by 0.30 becomes [1.02, 2.30] x [1.06, 2.30]:
    // cell (1.05, 1.05) and endpoint (1.01, 1.09) are both open, but the segment between them crosses the corner.
    const box = {id: 'corner', min_m: [1.32, 1.36, 0] as [number, number, number], max_m: [2.0, 2.0, 1.5] as [number, number, number]};
    const walk = new KitchenWalkMap(4, 4, [box], 0.30, 1.85);
    const pt: FloorPoint = [1.01, 1.09];
    expect(walk.clear([1.05, 1.05], [1.05, 1.05])).toBe(true);
    expect(walk.clear(pt, pt)).toBe(true);
    expect(walk.clear([1.05, 1.05], pt)).toBe(false);

    const traffic = new MealTraffic(walk, 4, 4);
    const toCorner = robotAgent('g1-01', 'g1', 0.5, 0.5, 0, 'crossing');
    traffic.observe(0, [toCorner]);
    const planTo = traffic.plan(toCorner.id, toCorner.position, pt);
    expect(planTo.state).toBe('go');
    const legsTo = [toCorner.position, ...planTo.route];
    for (let i = 0; i + 1 < legsTo.length; i++) {
      expect(walk.clear(legsTo[i]!, legsTo[i + 1]!)).toBe(true);
    }

    const fromCorner = robotAgent('g1-02', 'g1', pt[0], pt[1], 0, 'crossing');
    traffic.observe(0, [fromCorner]);
    const planFrom = traffic.plan(fromCorner.id, fromCorner.position, [0.5, 0.5]);
    expect(planFrom.state).toBe('go');
    const legsFrom = [fromCorner.position, ...planFrom.route];
    for (let i = 0; i + 1 < legsFrom.length; i++) {
      expect(walk.clear(legsFrom[i]!, legsFrom[i + 1]!)).toBe(true);
    }
  });

  test('stalled() escalates toe-pin recovery to turnToeClear() even after whole-body yaw sway', () => {
    const openWalk = new KitchenWalkMap(6, 6, [], 0.30, 1.85);
    const traffic = new MealTraffic(openWalk, 6, 6);
    const bot0 = robotAgent('optimus-01', 'optimus', 3.0, 3.0, 0, 'crossing');
    traffic.observe(0, [bot0]);
    traffic.plan(bot0.id, bot0.position, [5.0, 3.0]);
    const track = traffic['tracks'].get(bot0.id)!;
    track.plan = {
      id: bot0.id, state: 'yield', route: [[3.0, 3.30]], goal: [5.0, 3.0],
      waitFor: 'fx_post', facing: 0, reason: 'step off fx_post', revision: 2,
    };
    track.progressAt = 0;
    // Introduce realistic 0.002 rad whole-body yaw sway so prior.facing !== t.agent.yaw.
    const swayed = robotAgent('optimus-01', 'optimus', 3.0, 3.0, 0.002, 'crossing');
    const blockers = new Map<string, TrafficBlocker>([[bot0.id, {
      fraction: 0,
      agents: [],
      bodyFixture: {id: 'fx_post', away: [0, 1], toe: [3.14, 2.95]},
    }]]);
    traffic.observe(0.1, [swayed], blockers);
    traffic.observe(0.1 + TRAFFIC_STALL_S + 0.1, [swayed], blockers);
    expect(traffic.current(bot0.id)?.reason).toBe('turn toe clear of fx_post');
  });

  test('setPlan() absorbs small yaw sway on standing hold plans without revision churn or timer resets', () => {
    const openWalk = new KitchenWalkMap(6, 6, [], 0.30, 1.85);
    const traffic = new MealTraffic(openWalk, 6, 6);
    const bot = robotAgent('optimus-01', 'optimus', 3.0, 3.0, 0, 'crossing');
    traffic.observe(0, [bot]);
    const track = traffic['tracks'].get(bot.id)!;
    const setPlan = (traffic as unknown as {
      setPlan(t: unknown, s: string, r: FloorPoint[], w: string | null, reason: string, facing?: number): void;
    }).setPlan.bind(traffic);
    setPlan(track, 'hold', [[3.0, 3.0]], 'chef-line', 'chef-line stepping clear', 0);
    const rev0 = track.revision, since0 = track.since, events0 = traffic.snapshot().events;
    (traffic as unknown as {time: number}).time = 0.5;
    setPlan(track, 'hold', [[3.005, 3.002]], 'chef-line', 'chef-line stepping clear', 0.006);
    expect(track.revision).toBe(rev0);
    expect(track.since).toBe(since0);
    expect(traffic.snapshot().events).toBe(events0);
    // A genuine large heading turn (> 0.05 rad) still updates the plan.
    setPlan(track, 'hold', [[3.0, 3.0]], 'chef-line', 'chef-line stepping clear', 0.25);
    expect(track.revision).toBe(rev0 + 1);
  });

  test('occupant() detects an enclosed smaller zone consistently with standable()', () => {
    const openWalk = new KitchenWalkMap(6, 6, [], 0.30, 1.85);
    const traffic = new MealTraffic(openWalk, 6, 6);
    const big: TrafficAgent = {
      id: 'big-carrier', kind: 'robot', activity: 'crossing', position: [3.0, 3.0], yaw: 0,
      footprint: [[2.2, 2.2], [3.8, 2.2], [3.8, 3.8], [2.2, 3.8]],
    };
    const small: TrafficAgent = {
      id: 'small-peer', kind: 'person', activity: 'working', position: [3.0, 3.0], yaw: 0,
      footprint: [[2.95, 2.95], [3.05, 2.95], [3.05, 3.05], [2.95, 3.05]],
    };
    traffic.observe(0, [big, small]);
    const bigTrack = traffic['tracks'].get(big.id)!;
    const priv = traffic as unknown as {
      zonesFor(t: unknown): unknown[];
      standable(t: unknown, p: FloorPoint, hard: unknown[]): boolean;
      occupant(t: unknown, p: FloorPoint, hard: unknown[]): string | null;
    };
    const hard = priv.zonesFor(bigTrack);
    expect(priv.standable(bigTrack, [3.0, 3.0], hard)).toBe(false);
    expect(priv.occupant(bigTrack, [3.0, 3.0], hard)).toBe(small.id);
  });

  test('escape() does not short-circuit in place when a yielding robot lacks pivot turn clearance at a wall', () => {
    // Wall at x = 0..1.0; with 0.30 m walk radius, x = 1.32 is walk-clear at body radius
    // but lacks robot turn clearance (turnRadius + SEPARATION_DOCK_M > 0.32 m).
    const wall = {id: 'wall', min_m: [0, 0, 0] as [number, number, number], max_m: [1.0, 6.0, 2.0] as [number, number, number]};
    const walk = new KitchenWalkMap(6, 6, [wall], 0.30, 1.85);
    const traffic = new MealTraffic(walk, 6, 6);
    const bot = robotAgent('optimus-01', 'optimus', 1.32, 3.0, 0, 'idle');
    const peer = robotAgent('g1-01', 'g1', 3.5, 3.0, Math.PI, 'crossing');
    traffic.observe(0, [bot, peer]);
    const botTrack = traffic['tracks'].get(bot.id)!;
    const peerTrack = traffic['tracks'].get(peer.id)!;
    const priv = traffic as unknown as {
      bodyZones(t: unknown): unknown[];
      escape(t: unknown, avoid: unknown[], hard: unknown[]): FloorPoint[] | null;
    };
    const bay = priv.escape(botTrack, priv.bodyZones(peerTrack), []);
    expect(bay).not.toBeNull();
    const dest = bay!.at(-1)!;
    // Must move off x = 1.32 into a bay with full pivot turn clearance from the wall.
    expect(dest[0]).toBeGreaterThan(1.40);
  });

  test('escape() falls back beyond 9 m when a fallen robot closes the east exit of the sink aisle', () => {
    const walk = walkMap();
    const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    const dog: TrafficAgent = {
      id: 'quad-arm-01', kind: 'robot', activity: 'idle', position: [2.01, 17.22], yaw: -2.65,
      footprint: [[1.19, 17.07], [1.42, 16.63], [2.82, 17.38], [2.59, 17.82]],
    };
    const cook: TrafficAgent = {
      id: 'chef-prep', kind: 'person', activity: 'crossing', position: [2.41, 17.87], yaw: -0.12,
      carrying_kg: 2.5,
      footprint: [[2.16, 17.55], [2.66, 17.55], [2.66, 18.18], [2.16, 18.18]],
    };
    const optimusDown: TrafficAgent = {
      id: 'optimus-01', kind: 'robot', activity: 'down', position: [3.46, 16.89], yaw: 0,
      footprint: [[2.90, 16.65], [4.10, 16.65], [4.10, 18.70], [2.90, 18.70]],
    };
    traffic.observe(0, [dog, cook, optimusDown]);
    traffic.plan(cook.id, cook.position, [1.80, 12.77], Math.PI / 2);
    const dogTrack = traffic['tracks'].get(dog.id)!;
    const cookTrack = traffic['tracks'].get(cook.id)!;
    const priv = traffic as unknown as {
      corridorOf(t: unknown): unknown;
      zonesFor(t: unknown): unknown[];
      escape(t: unknown, avoid: unknown[], hard: unknown[]): FloorPoint[] | null;
    };
    const escapeRoute = priv.escape(dogTrack, [priv.corridorOf(cookTrack)], priv.zonesFor(dogTrack));
    expect(escapeRoute).not.toBeNull();
    const bay = escapeRoute!.at(-1)!;
    // Must leave the sink pocket via the west aisle to open turn-clear floor without entering Optimus's lying box.
    expect(bay[1]).toBeLessThan(16.0);
    for (const [x, y] of escapeRoute!) {
      expect(x > 2.90 && x < 4.10 && y > 16.65 && y < 18.70).toBe(false);
    }
    // canPark rejects an occupied bay on/beside Optimus; clearParkingBay moves off the sink pocket.
    expect(traffic.canPark(dog.id, [3.46, 16.89])).toBe(false);
    expect(traffic.canPark(dog.id, [7.5, 15.2])).toBe(true);
    expect(traffic.parkBlockedByDown(dog.id, [3.46, 16.89])).toBe(true);
    const relocated = traffic.clearParkingBay(dog.id, [[2.10, 18.30], [1.80, 13.05]]);
    expect(relocated).not.toBeNull();
    expect(Math.hypot(relocated![0] - 2.10, relocated![1] - 18.30)).toBeGreaterThan(1.5);
  });

  test('replan() emits detour when a fallen robot bends a route, and go when the direct path is clear of it', () => {
    const walk = walkMap();
    const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    const dog = robotAgent('quad-arm-01', 'quad-arm', 2.0, 17.5, 0, 'idle');
    const optimusDown: TrafficAgent = {
      id: 'optimus-01', kind: 'robot', activity: 'down', position: [3.46, 16.89], yaw: 0,
      footprint: [[2.90, 16.65], [4.10, 16.65], [4.10, 18.70], [2.90, 18.70]],
    };
    traffic.observe(0, [dog, optimusDown]);
    const bent = traffic.plan(dog.id, dog.position, [6.95, 1.55]);
    expect(bent.state).toBe('detour');
    expect(bent.route.length).toBeGreaterThan(1);
    // Negative control: a short unobstructed move clear of the fallen robot remains a direct go.
    const clearTraffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    const dogSouth = robotAgent('quad-arm-01', 'quad-arm', 7.0, 4.0, 0, 'idle');
    clearTraffic.observe(0, [dogSouth, optimusDown]);
    const direct = clearTraffic.plan(dogSouth.id, dogSouth.position, [6.95, 1.55]);
    expect(direct.state).toBe('go');
    expect(clearTraffic.parkBlockedByDown(dogSouth.id, [6.95, 1.55])).toBe(false);
  });

  test('loaded cook pinned thigh-to-thigh against a stationary unladen robot holds while the robot steps clear, but never moves a down robot', () => {
    const openWalk = new KitchenWalkMap(8, 8, [], 0.30, 1.85);
    const traffic = new MealTraffic(openWalk, 8, 8);
    // Box the loaded cook into the NW corner behind a fallen robot on the east and a queued arm-dog on the south,
    // mirroring the sink pocket where she cannot step back without backing into the fixture.
    const cook: TrafficAgent = {
      id: 'chef-prep', kind: 'person', activity: 'crossing', position: [0.35, 7.65], yaw: -Math.PI / 2, carrying_kg: 2.5,
      footprint: [[0.15, 7.45], [0.55, 7.45], [0.55, 7.85], [0.15, 7.85]],
    };
    const fallen: TrafficAgent = {
      id: 'optimus-01', kind: 'robot', activity: 'down', position: [1.50, 7.40], yaw: 0,
      footprint: [[1.10, 6.75], [2.20, 6.75], [2.20, 7.95], [1.10, 7.95]],
    };
    const dogInit = robotAgent('quad-arm-01', 'quad-arm', 0.65, 6.60, 0, 'crossing');
    traffic.observe(0, [cook, dogInit, fallen]);
    const dogPlan = traffic.plan(dogInit.id, dogInit.position, [1.50, 7.40]);
    expect(dogPlan.state).toBe('queue');
    // Place the arm-dog already arrived at its queue bay so !moving(dog), and pin the cook against it.
    const q = dogPlan.route.at(-1)!;
    const dog = robotAgent('quad-arm-01', 'quad-arm', q[0], q[1], 0, 'crossing');
    traffic.observe(0.1, [cook, dog, fallen]);
    traffic.plan(cook.id, cook.position, [1.0, 2.0]);
    const blockers = new Map<string, TrafficBlocker>([
      [cook.id, {fraction: 0, agents: [dog.id], away: {[dog.id]: [0, 1]}}],
    ]);
    // Advance past TRAFFIC_STALL_S if the cook initially yields, or verify immediate peer separation when boxed in.
    for (let step = 1; step <= 12; step++) {
      traffic.observe(0.2, [cook, dog, fallen], blockers);
      if (traffic.current(dog.id)?.state === 'make-way') break;
    }
    expect(traffic.current(dog.id)?.state).toBe('make-way');
    expect(traffic.current(dog.id)?.reason).toBe('separate from chef-prep');
    expect(traffic.current(cook.id)?.state).toBe('hold');
    expect(traffic.current(cook.id)?.facing).toBe(cook.yaw);

    // Negative control: if the pinned robot is down, traffic must never ask it to make way.
    const downTraffic = new MealTraffic(openWalk, 8, 8);
    const downDog: TrafficAgent = {...dog, activity: 'down'};
    downTraffic.observe(0, [cook, downDog, fallen]);
    downTraffic.plan(cook.id, cook.position, [1.0, 2.0]);
    for (let step = 1; step <= 12; step++) {
      downTraffic.observe(0.2, [cook, downDog, fallen], blockers);
    }
    expect(downTraffic.current(downDog.id)).toBeUndefined();
  });

  test('MealTraffic.plan and observe hold a down robot in place without evicting an idle peer on its old parking bay', () => {
    const walk = walkMap();
    const traffic = new MealTraffic(walk, room.room_width_m, room.room_depth_m);
    const bay: FloorPoint = [7.4, 8.0];
    const start: FloorPoint = [7.4, 12.0];
    const fallen: TrafficAgent = {
      id: 'optimus-01', kind: 'robot', position: start, yaw: -Math.PI / 2,
      footprint: [[start[0] - 0.35, start[1] - 0.30], [start[0] + 0.35, start[1] - 0.30],
        [start[0] + 0.35, start[1] + 0.30], [start[0] - 0.35, start[1] + 0.30]],
      activity: 'down',
    };
    const peer = robotAgent('quad-arm-01', 'quad-arm', bay[0], bay[1], 0, 'idle');
    traffic.observe(0.16, [fallen, peer]);
    traffic.plan(peer.id, bay, bay, 0);
    const plan = traffic.plan(fallen.id, fallen.position, bay, 0);
    // Positive observable: down robot holds at its lying pose and peer is NOT evicted with make-way.
    expect(plan.state).toBe('hold');
    expect(plan.reason).toBe('down');
    expect(plan.route).toEqual([fallen.position]);
    expect(traffic.current(peer.id)?.state).not.toBe('make-way');
    // Planted negative: when optimus-01 is upright ('crossing'), planning onto peer's bay DOES ask idle peer to make way.
    traffic.observe(0.16, [{...fallen, activity: 'crossing'}, peer]);
    traffic.plan(fallen.id, fallen.position, [bay[0] + 0.05, bay[1]], 0);
    expect(traffic.current(peer.id)?.state).toBe('make-way');
    // Transitioning back to 'down' replaces the live 'go' plan with an immediate 'hold' on observe().
    traffic.observe(0.16, [fallen, peer]);
    expect(traffic.current(fallen.id)).toMatchObject({state: 'hold', reason: 'down', route: [fallen.position]});
  });
});
