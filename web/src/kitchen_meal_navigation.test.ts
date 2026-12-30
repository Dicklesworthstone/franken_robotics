import { expect, test } from "bun:test";
import { BoxGeometry, CylinderGeometry, Mesh, ObjectLoader, Quaternion, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import { addPack } from "./figures/three-kit";
import { makers } from "./figures/bodies";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { CommissaryFleetController, type KitchenAabb, manifestFromKitchenFiles, quatFromRpy } from "./kitchen/lie_fleet";
import { KitchenStaffCrew, parseStaffManifest, setScenarioWalkSpeed, STAFF_FACING_WALK_MAX_M, type StaffRoot } from "./kitchen/kitchen_staff";
import { combiDepartureRoute } from "./kitchen/meal_combi";
import { ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { backOutWithLoad, clearDockTurn, clearLadleExit, COOK_SWING_CLEARANCE_M, crossesCookware, dockedChassisFootprint, KitchenWalkMap, loadedAisleEntry, loadedRangeExit, rangeTurnApron, robotDockApron, servingPassAisles, trafficChassisFootprint } from "./kitchen/meal_navigation";
import { MealProps } from "./kitchen/meal_props";
import { type FloorPoint, KitchenMealService, mealStations, type MealWorker } from "./kitchen/meal_service";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import { hullDistance, MealTraffic, SEPARATION_DOCK_M, solidsFootprint, staffTrafficAgent, TRAFFIC_STALL_S } from "./kitchen/meal_traffic";
import { articulatedRobotDef, SpatialContactWorld, bodyLinkShapes, composePose, interpolatePose, invertPose, kitchenLocalPoseFromThreeMatrix, planarPose, poseFromThreeMatrix, rigidLinkClearance, solidGap, staffAgentDef, staffProposal, type RigidPose, vesselAgentDef } from "./kitchen/spatial_contacts";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";

const assets = "../static/kitchen/assets/commissary_catering_3200.";
const model = await Bun.file(new URL(assets + "scene3d.v1.json", import.meta.url)).json();
const metadata = await Bun.file(new URL(assets + "site_metadata.json", import.meta.url)).json();
const room = manifestFromKitchenFiles(metadata, model);

test("the arm-dog backs clear of the holding cabinet before pivoting after dry delivery", () => {
  const body = ARCHETYPE_CATALOG["quad-arm"], tolerance = .065;
  if (!body || !room.service_static_aabbs) throw new Error("Missing service fixtures or arm-dog chassis");
  const aligned = dockedChassisFootprint(0, body, tolerance);
  const radius = Math.hypot(body.hull_half_len_m, body.hull_half_wid_m);
  const pivot = {halfX: radius + tolerance, halfY: radius + tolerance};
  const floor = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs, .30, 1.85);
  const edge: FloorPoint = [12.58, 9.055];
  expect(floor.clear(edge, edge, {halfX: radius, halfY: radius})).toBe(true);
  expect(floor.clear(edge, edge, pivot)).toBe(false);
  expect(clearDockTurn(edge, 0, body, floor, tolerance)).toBeArray();
  // D0 and D2 range backsteps. The centre is walkable but a hind leg
  // sweeps through holding-cab-1 if the idle route starts here.
  for (const start of [[13.10919, 9.50217], [13.08646, 9.53083]] as FloorPoint[]) {
    expect(floor.clear(start, start, aligned)).toBe(true);
    expect(floor.clear(start, start, pivot)).toBe(false);
    let at = start;
    let travel = 0;
    for (let i = 0; i < 6; i++) {
      const next = clearDockTurn(at, 0, body, floor, tolerance);
      if (!next) break;
      const stride = Math.hypot(next[0] - at[0], next[1] - at[1]);
      expect(stride).toBeLessThan(.30);
      travel += stride;
      expect(floor.clear(at, next, aligned)).toBe(true);
      expect(floor.clear(at, next)).toBe(true);
      at = next;
    }
    expect(floor.clear(at, at, pivot)).toBe(true);
    // The straight side step fits here. A diagonal-first search travels
    // more than 65 cm and carries the extended hand across another bay.
    expect(travel).toBeLessThanOrEqual(.56);
    expect(clearDockTurn(at, 0, body, floor, tolerance)).toBeUndefined();
  }
  const pocket = new KitchenWalkMap(4, 1, [], .30, 1.85);
  expect(pocket.clear([2, .5], [2, .5], aligned)).toBe(true);
  expect(clearDockTurn([2, .5], 0, body, pocket, tolerance)).toBeNull();
});

test("KitchenWalkMap.clear and crossesCookware fail closed on NaN, Infinity, or negative footprints", () => {
  const solidRoom = new KitchenWalkMap(10, 10, [{ id: "wall", min_m: [0, 0, 0], max_m: [10, 10, 2] }], 0.3, 1.85);
  expect(solidRoom.clear([5, 5], [5, 5])).toBe(false);
  expect(solidRoom.clear([Number.NaN, 5], [Number.NaN, 5])).toBe(false);
  expect(solidRoom.clear([5, 5], [Number.NaN, 5])).toBe(false);
  expect(solidRoom.clear([5, 5], [Number.POSITIVE_INFINITY, 5])).toBe(false);

  const openRoom = new KitchenWalkMap(10, 10, [], 0.3, 1.85);
  expect(openRoom.clear([5, 5], [5, 5])).toBe(true);
  expect(openRoom.clear([5, 5], [5, 5], { halfX: Number.NaN, halfY: 0.3 })).toBe(false);
  expect(openRoom.clear([5, 5], [5, 5], { halfX: -0.1, halfY: 0.3 })).toBe(false);

  const load: KitchenAabb = { id: "load", min_m: [0, 0, 1], max_m: [0.5, 0.5, 1.2] };
  const pot: KitchenAabb = { id: "pot", min_m: [2, 2, 1], max_m: [2.5, 2.5, 1.2] };
  expect(crossesCookware(load, pot, 0, 0, 0, 0)).toBe(false);
  expect(crossesCookware(load, pot, Number.NaN, 0, 0, 0)).toBe(true);
  expect(crossesCookware(load, pot, 0, 0, Number.NaN, 0)).toBe(true);
  expect(crossesCookware(load, pot, 0, 0, 0, Number.NaN)).toBe(true);
  expect(crossesCookware({ ...load, min_m: [Number.NaN, 0, 1] }, pot, 0, 0, 0, 0)).toBe(true);
});

// The trained shift used the wider carrier. Refit its removable sheet and
// two guides at the dimensions in 4755b679, meal_pour.ts. Only the steel
// and board remain on the rest after all eleven pieces have been poured.
async function emptiedWideCarrier() {
  const file = new URL("./kitchen/testdata/recorded-wide-produce.json", import.meta.url);
  const carrier = new ObjectLoader().parse(await Bun.file(file).json());
  const tray = carrier.getObjectByName("prep-board-insert")?.parent;
  if (!tray) throw new Error("Recorded carrier lacks the mounted prep board");
  const board = tray.children.findIndex(child => child.name === "prep-board-insert");
  expect(board).toBe(8);
  const food = tray.children.slice(board + 1);
  expect(food).toHaveLength(11);
  for (const piece of food) piece.visible = false;
  const sheet = new Mesh(new BoxGeometry(Math.hypot(.084, .034), .003, .195));
  sheet.rotation.z = Math.atan2(.034, .084);
  sheet.position.set(.114, .0435, 0);
  tray.add(sheet);
  for (const side of [-1, 1]) {
    const a = new Vector3(.072, .036, side * .095), b = new Vector3(.156, .070, side * .067);
    const axis = b.clone().sub(a);
    const guide = new Mesh(new CylinderGeometry(.0045, .0045, axis.length(), 12));
    guide.position.copy(a).lerp(b, .5);
    guide.quaternion.setFromUnitVectors(new Vector3(0, 1, 0), axis.normalize());
    tray.add(guide);
  }
  return carrier;
}

test.each([30, 32] as const)("a released ladle lets the P50 step away from the seated vegetable carrier before crossing the range at %i Hz (frob-68pto)",
  hz => replayLadleExit(hz), 45_000);

const recordedExits = [30, 32].flatMap(hz => Array.from({length: 8}, (_, k) => [hz, k] as const));
test.each(recordedExits)("the recorded P50 ladle exit clears the empty caddy at %i Hz with G1 heading %iπ/4 (frob-68pto)",
  (hz, heading) => replayLadleExit(hz, heading), 45_000);

async function replayLadleExit(hz: number, recordedHeading?: number) {
  const recorded = recordedHeading !== undefined;
  const directory = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  thermal.initSync({module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", directory)).arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "pass");
  const props = await MealProps.load(stations, async id => (await loader.parseAsync(
    await Bun.file(new URL("meal/" + id + ".glb", directory)).arrayBuffer(), "")).scene);
  props.update(batch);
  const kitchen = await fittedKitchen(), contacts = new ServiceContacts(kitchen), world = contacts.world;
  const fleet = new CommissaryFleetController(room, "service"), cad = new KitchenCadFleet();
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  fleet.startServiceShift("hybrid");
  // All three base positions came from the trained terminal state. Exercise
  // complete idle CAD rigs, varying the heading of the nearest G1.
  for (const [robot, x, y, yaw] of [
    ["g1-01", 13.062193557304196, 7.708113043439863, (recordedHeading ?? 0) * Math.PI / 4],
    ["optimus-01", 13.839125678355234, 10.247266926279993, 1.5660362857711139],
    ["quad-arm-01", 7.167936831840027, 1.5430878652730664, .00010555761483210802],
  ] as const) {
    const member = fleet.robots.find(r => r.id === robot)!;
    member.pose = {t: [x, y, 0], q: quatFromRpy(0, 0, yaw)};
    member.yaw_rad = yaw;
  }
  const packet = fleet.snapshot(), rigs = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", directory)).json());
  cad.sync(packet.robots, packet.robots[0]!.id, null, false);
  const cell = new MealWorkcell({scene: kitchen, manifest: model, controller: fleet, cadFleet: cad, contacts},
    stations, rigs, lab, props);
  cell["batch"] = batch;
  const crew = cell["crew"], id = "chef-prep", partner = "chef-line", yaw = -2.0510342851533115e-10;
  const start = {x: 14.001711895679625, y: 7.87303794722154, yaw};
  const other = {x: 12.276825890685213, y: 9.526576749403596, yaw: 1.6533852424234539};
  const exit: FloorPoint = [14.001711895773973, 8.333037947221541];
  // R4 trained shift, sim 1552.625 s, firstHit and last settled cargoMotion.to
  // (log SHA-256 d1e63c0162850adc3ff975396635625acaba2c8e37a2844b864a4bac23d37e59).
  // The contemporary carrier instead presents its handle toward the aisle.
  const produce: RigidPose = {
    p: [14.394126078603884, 8.193004945557954, 1.2578156689242226],
    q: recorded ? [.0018956980212368464, .00025865803317231276, -4.904409710746956e-7, .9999981697107219]
      : [0, 0, -Math.SQRT1_2, Math.SQRT1_2],
  };
  const produceMesh = recorded ? await emptiedWideCarrier() : props.cargo.get("produce")!;
  produceMesh.position.set(0, 0, 0);
  produceMesh.quaternion.identity();
  produceMesh.updateMatrixWorld(true);
  const solids = visibleSolids(produceMesh);
  world.registerAgent(vesselAgentDef("produce", [0, 0, 0], solids));
  world.detachVessel("produce", produce);
  for (const p of props.physical(batch).filter(p => ["stockpot-soup", "stockpot-pasta", "soup-tipping-rest", "soup-addition-tipping-rest"].includes(p.id))) {
    world.registerAgent(vesselAgentDef(p.id, [0, 0, 0], visibleSolids(p.mesh)));
    world.detachVessel(p.id, kitchenLocalPoseFromThreeMatrix(p.mesh.matrixWorld));
  }
  crew.dispatch({staff_id: partner, seq: 1, preset: "p95", at: other, goal: other, activity: "walk"});
  crew.dispatch({staff_id: id, seq: 1, preset: "p50", at: start, goal: {x: exit[0], y: exit[1], yaw}, activity: "walk", walk_facing_rad: yaw});
  cell["commandSeq"] = 2;
  cell["releasing"].set(id, {job: "broth", station: "soup", object: "stove-ladle-soup", stance: [start.x, start.y], yaw, exit});
  const dt = 1 / hz;
  function step() {
    const motions = crew.propose(dt);
    contacts.resolve(cad, packet, packet, motions, () => {}, [], new Map(), dt, [], undefined,
      {pose: (who, f) => crew.previewFraction(who, f), physical: () => []});
    for (const p of motions) crew.commitFraction(p.staff_id, contacts.last!.agents.get(p.staff_id)!.fraction);
    return contacts.last!.agents.get(id)!;
  }
  let stoppedShape: number | undefined;
  for (let i = 0; i < 70; i++) {
    const a = step();
    if (a.fraction > 0) continue;
    const hit = a.contacts.find(c => c.a.link === "torso_upper" && c.b.fixture === "vessel:produce");
    if (hit?.b.shape === undefined) throw new Error("Withdrawal setup stopped without a torso-caddy contact");
    expect(hit.gap_m).toBeGreaterThan(0);
    expect(hit.gap_m).toBeLessThanOrEqual(world.skin + 1e-5);
    stoppedShape = hit.b.shape;
    if (recorded) {
      expect(hit.a.shape).toBe(0);
      expect(stoppedShape).toBe(16);
      if (hz === 32) {
        const point = [14.189873615991662, 8.075503394130273, 1.4062021949844978] as const;
        const normal = [-.916256067052442, -.3524222332457865, -.19045574053738462] as const;
        for (const axis of [0, 1, 2] as const) {
          expect(hit.point[axis]).toBeCloseTo(point[axis], 12);
          expect(hit.normal[axis]).toBeCloseTo(normal[axis], 12);
        }
        expect(hit.gap_m).toBeCloseTo(.0007186343456779265, 12);
      }
    }
    break;
  }
  if (stoppedShape === undefined) throw new Error("Direct ladle exit never stopped at the caddy");
  const stopped = crew.frames().find(p => p.staff_id === id)!.root;
  if (!recorded) expect(Math.abs(stopped.y - 8.059)).toBeLessThan(.02);
  // The old positive-Y command is permanently refused at this admitted root.
  function retryExit() {
    const refused = step();
    expect(refused.fraction).toBe(0);
    const contact = refused.contacts.find(c =>
      c.a.link === "torso_upper" && c.b.fixture === "vessel:produce" && c.b.shape === stoppedShape);
    if (!contact) throw new Error("The repeated stop lost its original contact");
    return contact;
  }
  for (let i = 0; i < 7; i++) retryExit();
  const hit = retryExit();
  const worker: MealWorker = {id, role: "cook", position: [stopped.x, stopped.y]};
  const approach = hit.normal[0] * (exit[0] - stopped.x) + hit.normal[1] * (exit[1] - stopped.y);
  expect(approach).toBeLessThan(-world.skin);
  if (recorded && hz === 32) expect(approach).toBeCloseTo(-.116266823357, 10);
  // Verify across all 8 real G1 headings at the trained terminal position that the retreat stays clear.
  const g1Member = fleet.robots.find(r => r.id === "g1-01")!;
  const g1SavedYaw = g1Member.yaw_rad;
  for (let k = 0; k < 8; k++) {
    const h = k * Math.PI / 4;
    g1Member.pose = {t: [13.062193557304196, 7.708113043439863, 0], q: quatFromRpy(0, 0, h)};
    g1Member.yaw_rad = h;
    const p8 = fleet.snapshot();
    cad.sync(p8.robots, p8.robots[0]!.id, null, false);
    const vis = cad.visuals.get("g1-01")!;
    vis.container.updateMatrixWorld(true);
    world.setAgentPose("g1-01", poseFromThreeMatrix(vis.modelRoot.matrixWorld),
      Object.fromEntries(vis.posed.map(({link, node}) => [link.name, poseFromThreeMatrix(node.matrixWorld)])));
    expect(clearLadleExit(id, worker.position, exit, yaw, hit, world, cell["walkMap"], STAFF_FACING_WALK_MAX_M)).toBeDefined();
  }
  g1Member.pose = {t: [13.062193557304196, 7.708113043439863, 0], q: quatFromRpy(0, 0, g1SavedYaw)};
  g1Member.yaw_rad = g1SavedYaw;
  cad.sync(packet.robots, packet.robots[0]!.id, null, false);
  const g1Vis = cad.visuals.get("g1-01")!;
  g1Vis.container.updateMatrixWorld(true);
  world.setAgentPose("g1-01", poseFromThreeMatrix(g1Vis.modelRoot.matrixWorld),
    Object.fromEntries(g1Vis.posed.map(({link, node}) => [link.name, poseFromThreeMatrix(node.matrixWorld)])));
  // A real G1 standing 0.47 m behind in the withdrawal corridor starts > 100 mm clear
  // yet excludes every backstep.
  const g1 = world.committedPose("g1-01")!, blockedBy = "g1-at-range";
  // Keep the planted blocker facing the range even as the nearby G1 turns.
  // Apply the same rigid displacement to the root and every link.
  const plant = composePose(planarPose(stopped.x - .47, stopped.y, 0),
    invertPose(planarPose(g1.root.p[0], g1.root.p[1], g1SavedYaw)));
  const moved = (p: RigidPose) => composePose(plant, p);
  world.registerAgent(articulatedRobotDef(blockedBy, g1Vis.posed.map(s => s.link)));
  world.setAgentPose(blockedBy, moved(g1.root), Object.fromEntries(Object.entries(g1.links).map(([k, v]) => [k, moved(v)])));
  const blockerGaps = world.gapsBetween({agent: id}, {agent: blockedBy}, 1);
  expect(blockerGaps.length).toBeGreaterThan(0);
  expect(Math.min(...blockerGaps.map(c => c.gap_m))).toBeGreaterThan(.10);
  expect(clearLadleExit(id, worker.position, exit, yaw, hit, world, cell["walkMap"], STAFF_FACING_WALK_MAX_M)).toBeUndefined();
  world.removeAgent(blockedBy);
  const grips = packet.robots.map(robot => cad.saveWorkGrip(robot.id));
  expect(cell["releasingHandle"](worker)).toBe(true);
  const cleared = cell["releasing"].get(id)!.exit!;
  expect(cleared[0]).toBeLessThan(exit[0] - .18);
  expect(cleared[1]).toBeCloseTo(exit[1], 8);
  let reached = false;
  for (let i = 0; i < 100; i++) {
    expect(step().fraction).toBe(1);
    for (const peer of packet.robots) expect(world.gapsBetween({agent: id}, {agent: peer.id}, .15)).toHaveLength(0);
    expect(world.gapsBetween({agent: id}, {agent: partner}, .15)).toHaveLength(0);
    const p = crew.frames().find(p => p.staff_id === id)!.root;
    expect(Math.abs(p.yaw - yaw)).toBeLessThan(1e-6);
    if (i === 0) {
      expect(p.x).toBeLessThan(stopped.x);
      expect(Math.abs(p.y - stopped.y)).toBeLessThan(1e-6);
    }
    worker.position = [p.x, p.y];
    if (!cell["releasingHandle"](worker)) { reached = true; break; }
  }
  expect(reached).toBe(true);
  expect(world.gapsBetween({agent: id, link: "torso_upper"}, {fixture: "vessel:produce", shape: stoppedShape}, 1)[0]!.gap_m).toBeGreaterThan(.15);
  expect(world.gapsBetween({agent: id}, {fixture: "vessel:produce"}, .15)).toHaveLength(0);
  expect(world.gapsBetween({agent: id}, {agent: partner}, 1)).toHaveLength(0);
  expect(packet.robots.map(robot => cad.saveWorkGrip(robot.id))).toEqual(grips);
  cell.dispose();
}

test.each([[30, .486669], [32, .492172]] as const)("a detouring P50 cook clears the south wall at %i Hz", async (hz, blockedRootY) => {
  const rig = parseStaffManifest(await Bun.file(new URL("../static/kitchen/staff/staff_rig_manifest.json", import.meta.url)).json());
  const kitchen = await fittedKitchen(), id = "chef-prep";
  const fleet = new CommissaryFleetController(room, "service"), cad = new KitchenCadFleet();
  fleet.robots = [];
  const packet = fleet.snapshot(), dt = 1 / hz;
  const origin = {x: 11.9329159095, y: 4.7673224500, yaw: -.7923257887};
  const prefix: FloorPoint[] = [[9.1, 2.9], [9.1, 1.9]], corner: FloorPoint = [8.7, .3], west: FloorPoint = [5.3, .5];
  const narrow = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs!, .30, 1.85);
  const stride = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs!, .30, 1.85, false, .50);
  expect(narrow.clear(prefix[1]!, corner)).toBe(true);
  expect(stride.clear(prefix[1]!, corner)).toBe(false);
  const detour = stride.route(prefix[1]!, west);
  expect(detour.at(-1)).toEqual(west);
  for (const original of [true, false]) {
    const route = [...prefix, ...(original ? [corner, west] : detour)];
    const goal = {x: 5.3, y: 2.7}, crew = new KitchenStaffCrew(rig), contacts = new ServiceContacts(kitchen);
    crew.dispatch({staff_id: id, seq: 1, preset: "p50", at: origin, goal, via: route.map(([x,y]) => ({x,y})), activity: "prep"});
    let wallHits = 0, minGap = Infinity;
    for (let tick = 0; tick < 1000; tick++) {
      const proposal = crew.propose(dt);
      contacts.resolve(cad, packet, packet, proposal, () => {}, [], new Map(), dt, [], undefined,
        {pose: (worker,f) => crew.previewFraction(worker,f), physical: () => []});
      const step = contacts.last!.agents.get(id)!;
      crew.commitFraction(id, step.fraction);
      const frame = crew.frames()[0]!;
      for (const foot of frame.volumes.filter(v => v.capsule_id.startsWith("foot_"))) {
        minGap = Math.min(minGap, Math.min(foot.p0[1], foot.p1[1]) - foot.radius_m);
      }
      if (step.contacts.some(c => c.a.link === "foot_R" && c.b.fixture === "arch_walls_frp_and_ss" && c.b.shape === 9)) wallHits++;
      if (wallHits > 32 || Math.hypot(frame.root.x - goal.x, frame.root.y - goal.y) < .04) break;
    }
    const root = crew.frames()[0]!.root;
    if (original) {
      expect(wallHits).toBeGreaterThan(32);
      expect(root.y).toBeCloseTo(blockedRootY, 3);
      expect(minGap).toBeGreaterThanOrEqual(0);
      expect(minGap).toBeLessThan(.002);
    } else {
      expect(wallHits).toBe(0);
      expect(Math.hypot(root.x - goal.x, root.y - goal.y)).toBeLessThan(.04);
      expect(minGap).toBeGreaterThan(.05);
    }
  }
}, 45000);

test("the loaded hotel chooses the open side of a parked bean carrier and stays put when both sides are obstructed", async () => {
  const loader = new GLTFLoader();
  const props = await MealProps.load(mealStations(model.fixtures), async id => (await loader.parseAsync(
    await Bun.file(new URL("../static/kitchen/meal/" + id + ".glb", import.meta.url)).arrayBuffer(), "")).scene);
  const world = new SpatialContactWorld();
  world.registerAgent(vesselAgentDef("beans", [0, 0, 0], visibleSolids(props.cargo.get("beans")!)));
  const parked = (pose: RigidPose) => {
    world.detachVessel("beans", pose);
    return world.fixtureSolids("vessel:beans").map(({aabb}): KitchenAabb => ({id: "beans",
      min_m: [aabb[0]!, aabb[1]!, aabb[2]!], max_m: [aabb[3]!, aabb[4]!, aabb[5]!]}));
  };
  // The cook seats this provision carrier on the range at t=102.033 s. These
  // are the occupied hotel's bounds once the robot has lifted its settled wrist.
  const loaded: KitchenAabb = {id: "pasta-pan", min_m: [14.359406215, 8.693444921, .968945820],
    max_m: [14.720123562, 8.958634542, 1.071169603]};
  const beans: RigidPose = {p: [14.560816212, 8.563001745, .914716185], q: [0, 0, 0, 1]};
  const near = parked(beans);
  expect(near).toHaveLength(44);
  const far = parked({p: [loaded.min_m[0] + loaded.max_m[0] - beans.p[0],
    loaded.min_m[1] + loaded.max_m[1] - beans.p[1], beans.p[2]], q: [0, 0, 1, 0]});
  const floor = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, .30, 1.85);
  const stance: FloorPoint = [13.877967170, 8.632929792];
  const exit = (solids: KitchenAabb[]) => loadedRangeExit(stance, 0, [.56, .46, .36, .25], loaded, solids, .035, floor);
  expect(exit([])).toEqual([stance[0] - .56, stance[1]]);
  const open = exit(near)!, other = exit(far)!;
  expect(open[0]).toBeLessThan(stance[0] - .20);
  expect(open[1] - stance[1]).toBeCloseTo(loaded.max_m[1] - loaded.min_m[1], 7);
  expect(other[1]).toBeLessThan(stance[1] - .20);
  expect(exit([...near, ...far])).toBeUndefined();
  const overhead = parked({p: [beans.p[0], beans.p[1], beans.p[2] + .40], q: beans.q});
  expect(exit(overhead)).toEqual(exit([]));
}, 45_000);
const docks = Object.entries(mealStations(model.fixtures));

async function fittedKitchen() {
  const loader = new GLTFLoader(), directory = new URL("../static/kitchen/", import.meta.url);
  const load = async (name: string) => (await loader.parseAsync(await Bun.file(new URL(name, directory)).arrayBuffer(), "")).scene;
  const [scene, hardware] = await Promise.all([
    load("assets/commissary_catering_3200.glb"), load("fixtures/equipment_contacts.glb"),
  ]);
  const {installEquipmentContacts} = await import(new URL("equipment.mjs", directory).href);
  installEquipmentContacts(scene, model, hardware);
  return scene;
}

test("an empty board carrier has a checked turning aisle and leaves an occupied waiting bay to the cook", async () => {
  const directory = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  const file = (name: string) => Bun.file(new URL(name, directory));
  thermal.initSync({module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
  const dock: FloorPoint = [1.8958669985, 13.2358487724], yaw = 1.5713629217;
  const body = ARCHETYPE_CATALOG.optimus!;
  const radius = Math.hypot(body.hull_half_len_m, body.hull_half_wid_m);
  const aligned = dockedChassisFootprint(Math.PI/2, body);
  const laneX = (radius + 1.2 - aligned.halfX)/2;
  const centre: FloorPoint = [dock[0], 13.048], corner: FloorPoint = [laneX, centre[1]], bay: FloorPoint = [laneX, 15.182];
  const floor = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs!, .30, 1.85);
  expect(floor.clear(dock, centre, dockedChassisFootprint(yaw, body, 0))).toBe(true);
  expect(floor.clear(centre, corner, {halfX:radius, halfY:radius})).toBe(true);
  expect(floor.clear(corner, bay, {halfX:radius, halfY:radius})).toBe(false);
  expect(floor.clear(corner, bay, aligned)).toBe(true);
  // This is where the original generic retreat stopped. Turning this chassis here clips the opposing table.
  expect(floor.clear([1.8960911267, 12.8402782545], corner, {halfX:radius, halfY:radius})).toBe(false);
  for (const [position, at] of [
    ["away", {x:13.5270286041, y:5.3558140952, yaw:-1.5538037873}],
    ["at turn", {x:.8736720431, y:12.8515383253, yaw:-3.0766990032}],
    ["across path", {x:1.705, y:12.69, yaw:-1.57}],
    ["held load", {x:.65, y:11.92, yaw:Math.PI/2}],
    ["manual robot", {x:13.5270286041, y:5.3558140952, yaw:-1.5538037873}],
  ] as const) {
    const kitchen = await fittedKitchen(), scene = new Scene(), cad = new KitchenCadFleet(), contacts = new ServiceContacts(kitchen);
    const fleet = new CommissaryFleetController(room, "service"), batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    const props = await MealProps.load(stations, async name => (await loader.parseAsync(await file("meal/" + name + ".glb").arrayBuffer(), "")).scene);
    scene.add(kitchen, cad.group);
    const cell = new MealWorkcell({scene, manifest:model, controller:fleet, cadFleet:cad, contacts}, stations, rigs, lab, props);
    cell.start("hybrid", "minestrone", batch);
    const id = "optimus-01", robot = fleet.robots.find(r => r.id === id)!;
    robot.pose = {t:[...dock,0], q:quatFromRpy(0,0,yaw)};
    robot.yaw_rad = yaw;
    if (position === "manual robot") {
      const other = fleet.robots.find(r => r.id === "g1-01")!;
      other.pose = {t:[bay[0] + .07, bay[1], 0], q:quatFromRpy(0,0,0)};
      other.yaw_rad = 0;
      cell["manualDispatches"].add(other.id);
    }
    const crew = cell["crew"], cook = "chef-prep";
    crew.release(cook);
    crew.dispatch({staff_id:cook,seq:10,preset:"p50",at,goal:at,activity:"walk"});
    cell["people"] = crew.frames();
    const packet = fleet.snapshot();
    cad.sync(packet.robots, id, null, false);
    contacts.resolve(cad, packet, packet, crew.propose(1/30), () => {}, [], new Map(), 1/30, []);
    const worker = cell["workers"](packet).find(peer => peer.id === id)!;
    expect(contacts.world.agentSolids(cook).length).toBeGreaterThanOrEqual(15);
    expect(contacts.world.agentSolids(id).length).toBeGreaterThan(100);
    const blocker = position === "manual robot" ? "g1-01" : cook;
    if (position === "manual robot") expect(cell["workers"](packet).some(peer => peer.id === blocker)).toBe(false);
    const pose = contacts.world.committedPose(blocker)!;
    const outline = solidsFootprint(contacts.world.agentSolids(blocker).map(s => ({shape:s.solid, pose:pose.links[s.link]!})));
    const bayGap = hullDistance(bay, outline);
    if (position === "manual robot") expect(bayGap).toBeLessThan(radius);
    else expect(bayGap).toBeGreaterThan(radius);
    if (position === "at turn") expect(hullDistance(corner, outline)).toBeLessThan(radius);
    if (position === "held load") {
      expect(cell["boardParking"](worker, yaw)).toBeDefined();
      // Plant the real GN in front of this standing cook. His own swept footprint clears,
      // but the steel projects into the turn. No recipe pickup is performed in this control.
      const id = "produce", loaded: RigidPose = {p:[.65, 12.53, .96], q:[0,0,0,1]};
      contacts.world.registerAgent(vesselAgentDef(id,[0,0,0],visibleSolids(props.cargo.get(id)!)));
      contacts.last = contacts.world.resolve([...contacts.last!.agents.values()].map(actor => ({
        id: actor.id, root:{from:actor.root, to:actor.root},
        links:Object.fromEntries(Object.entries(actor.links).map(([link, p]) => [link,{from:p,to:p}])),
        carried:actor.id === cook ? {[id]:{from:loaded,to:loaded}} : undefined,
      })));
      expect(contacts.last.agents.get(cook)!.carried[id]!.p).toEqual(loaded.p);
    }
    const plan = cell["boardParking"](worker, yaw);
    if (position === "away") expect(plan).toEqual({centre, corner, bay, turnRadius: radius});
    else expect(plan).toBeUndefined();
    cell.dispose();
  }
}, 45000);

for (const hz of [30, 32]) test(`an idle cook plants clear of the pasta burner and can leave for the basket at ${hz} Hz`, async () => {
  const dir = new URL("../static/kitchen/", import.meta.url), file = (name: string) => Bun.file(new URL(name, dir));
  thermal.initSync({module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures), loader = new GLTFLoader();
  const props = await MealProps.load(stations, async name => (await loader.parseAsync(await file("meal/"+name+".glb").arrayBuffer(), "")).scene);
  const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
  const scene = new Scene(), contacts = new ServiceContacts(await fittedKitchen()), cad = new KitchenCadFleet();
  const fleet = new CommissaryFleetController(room, "service"), id = "chef-line";
  const cell = new MealWorkcell({scene, controller:fleet, manifest:model, cadFleet:cad, contacts}, stations, rigs, lab, props);
  cell.start("human", "minestrone");
  try {
    const crew = cell["crew"], packet = fleet.snapshot(), dt = 1/hz;
    for (const who of crew.ids()) crew.release(who);
    // Ladle release and the next waiting spot in the cold four-robot shift.
    const at = {x:13.58173916, y:9.53637529, yaw:0}, waiting: FloorPoint = [14.04630566, 8.72575398];
    cell["waiting"].set(id, waiting);
    crew.dispatch({staff_id:id, seq:++cell["commandSeq"], preset:"p95", at, goal:{x:waiting[0],y:waiting[1]}, activity:"walk"});
    const step = () => {
      contacts.resolve(cad,packet,packet,crew.propose(dt),()=>{},[],new Map(),dt,[],undefined,
        {pose:(who,f)=>crew.previewFraction(who,f),physical:()=>[]});
      const resolved = contacts.last!.agents.get(id)!;
      crew.commitFraction(id,resolved.fraction);
      cell["people"] = crew.frames();
      return resolved;
    };
    for (let i=0; i<4*hz; i++) step();
    const blocked = step();
    expect(blocked.fraction).toBe(0);
    expect(blocked.contacts.some(c => c.b.node === "fx_range_6b_2_burner_knobs" && c.gap_m >= 0)).toBe(true);
    const stopped = cell["people"][0]!.root;
    cell["direct"](cell["workers"](packet)[0]!, undefined);
    expect(cell["waiting"].get(id)).toEqual([stopped.x, stopped.y]);
    for (let i=0; i<hz; i++) expect(step().fraction).toBe(1);
    expect(cell["people"][0]!.phase).toBe("standing");
    const goal = {x:13.35228,y:8.89440,yaw:0};
    crew.dispatch({staff_id:id,seq:++cell["commandSeq"],activity:"prep",gesture:"touch",free_hand:"tuck",goal});
    for (let i=0; i<5*hz; i++) step();
    const end = cell["people"][0]!.root;
    expect(Math.hypot(end.x-goal.x,end.y-goal.y)).toBeLessThan(.026);
  } finally { cell.dispose(); }
}, 45_000);

for (const hz of [30, 32]) test(`the cook backs the empty hand clear of the fixed basket rest before turning to the soup ladle at ${hz} Hz`, async () => {
  const directory = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  const file = (name: string) => Bun.file(new URL(name, directory));
  thermal.initSync({module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
  const props = await MealProps.load(stations, async name => (await loader.parseAsync(await file("meal/"+name+".glb").arrayBuffer(),"")).scene);
  const kitchen = await fittedKitchen(), contacts = new ServiceContacts(kitchen), scene = new Scene(), cad = new KitchenCadFleet();
  const fleet = new CommissaryFleetController(room, "service"), id = "chef-prep";
  const batch = new KitchenMealService(stations, lab, "human", "minestrone");
  const cell = new MealWorkcell({scene, controller:fleet, manifest:model, cadFleet:cad, contacts}, stations, rigs, lab, props);
  cell.start("human","minestrone",batch);
  fleet.robots = [];
  props.soupAdditions.stockEmpty();
  const job = {id:"beans-in",worker:id,phase:"collect",station:"soup",progress:0} as const;
  batch.assignments.set(id,job);
  const crew = cell["crew"], packet = fleet.snapshot(), dt = 1 / hz;
  for (const staff of crew.ids()) crew.release(staff);
  props.update(batch);
  const fitted = props.physical(batch).filter(p => ["pasta-basket-rest","stockpot-soup","stockpot-pasta"].includes(p.id));
  const step = () => {
    const motion = crew.propose(dt);
    contacts.resolve(cad,packet,packet,motion,()=>{},fitted,new Map(),dt,[],undefined,
      {pose:(who,f)=>crew.previewFraction(who,f),physical:()=>fitted});
    const result = contacts.last!.agents.get(id)!;
    crew.commitFraction(id,result.fraction);
    cell["people"] = crew.frames();
    return result;
  };
  const direct = () => cell["direct"](cell["workers"](packet)[0]!,job);
  // The two real empty-can positions immediately before the ladle assignment.
  const stance = {x:13.9605240675,y:8.8799202729,yaw:0}, dock = {x:13.985,y:8.88,yaw:0};
  const placing = {staff_id:id,preset:"p50",activity:"prep",goal:dock,walk_facing_rad:0,gesture:"touch",free_hand:"tuck"} as const;
  crew.dispatch({...placing,at:stance,seq:++cell["commandSeq"],work_point:{x:14.4421153492,y:8.6066123378,z:1.1409586523}});
  for(let i=0;i<Math.round(1.1 * hz);i++)step();
  crew.dispatch({...placing,seq:++cell["commandSeq"],work_point:{x:14.4458162117,y:8.6030017453,z:1.2437161846}});
  for(let i=0;i<Math.round(.1 * hz);i++)step();
  direct();
  const apron = cell["staffAprons"].get(id)!;
  expect(apron.aligned).toBe(false);
  // The obstructed route in the cold shift turned left while the right hand was still extended.
  crew.dispatch({staff_id:id,seq:++cell["commandSeq"],activity:"prep",gesture:"touch",free_hand:"tuck",
    goal:{x:apron.at[0],y:apron.at[1],yaw:apron.facing},via:[{x:13.8105240675,y:9.1397278941},{x:12.756,y:7.873}]});
  let blocked = 0;
  for(let i=0;i<90;i++){
    const result = step();
    if(result.fraction === 0 && result.contacts.some(c=>c.a.link==="middle_03_R" && c.b.fixture==="vessel:pasta-basket-rest" && c.b.shape===6))blocked++;
  }
  expect(blocked).toBeGreaterThan(60);
  const hit = contacts.last!.agents.get(id)!.contacts[0]!;
  expect(hit.gap_m).toBeGreaterThanOrEqual(0);
  expect(hit.gap_m).toBeLessThan(contacts.world.skin);
  const stuck = {...cell["people"][0]!.root};
  let backing = 0, leftRest = false;
  for(let i=0;i<220;i++){
    direct();
    step();
    const frame = cell["people"][0]!;
    const dx = frame.root.x-stuck.x, dy=frame.root.y-stuck.y;
    if(!leftRest && Math.abs(stuck.yaw-frame.root.yaw)<.002){
      backing=Math.max(backing,-dx*Math.cos(stuck.yaw)-dy*Math.sin(stuck.yaw));
    }
    if(backing>.12)leftRest=true;
    if(Math.hypot(frame.root.x-apron.at[0],frame.root.y-apron.at[1])<.05)break;
  }
  const end = cell["people"][0]!.root;
  expect(backing).toBeGreaterThan(.12);
  expect(Math.hypot(end.x-apron.at[0],end.y-apron.at[1])).toBeLessThan(.05);
}, 45_000);

for (const height of ["recorded", "seated"]) test(`a loaded hotel can clear the range stockpot only after its rim opens the measured contact (${height})`, async () => {
  const directory = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  thermal.initSync({module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", directory)).arrayBuffer()});
  const stations = mealStations(model.fixtures), batch = new KitchenMealService(stations, measureKitchenLab(thermal), "hybrid", "minestrone");
  const props = await MealProps.load(stations, async id => (await loader.parseAsync(
    await Bun.file(new URL("meal/" + id + ".glb", directory)).arrayBuffer(), "")).scene);
  props.update(batch);
  const hotel = visibleSolids(props.cargo.get("pasta-pan")!);
  const pot = props.physical(batch).find(prop => prop.id === "stockpot-pasta")!.mesh;
  // The browser poses below predate both the grate correction (9p7of) and the
  // open-loop stockpot handle (whose 10 mm crossbar sits 15 mm below the former
  // solid tab top). Replay the recorded handle-height interference as well as
  // today's seated open-loop steel.
  expect(pot.position.y).toBeCloseTo(stations.pasta.work[2], 8);
  if (height === "recorded") {
    pot.position.y += .004 + .015;
    pot.updateMatrixWorld(true);
  }
  const world = new SpatialContactWorld({skin_m: .0015});
  world.registerAgent(vesselAgentDef("stockpot-pasta", [0, 0, 0], visibleSolids(pot)));
  world.detachVessel("stockpot-pasta", kitchenLocalPoseFromThreeMatrix(pot.matrixWorld));
  world.registerAgent(vesselAgentDef("hotel", [0, 0, 0], hotel));
  const wall = world.fixtureSolids("vessel:stockpot-pasta").find(side => side.shape === 280)!;
  const gap = (pose: RigidPose) => solidGap(hotel[2]!, pose, wall.solid, null).gap;
  // Two successive targets from the full browser shift. The second endpoint
  // clears the steel, but the rotation along the way would enter it.
  const from: RigidPose = {p: [14.427563392, 8.909292846, .964049278],
    q: [-.002525116, -.004832368, .000990436, .999984645]};
  const up: RigidPose = {p: [14.420870124, 8.916992843, 1.004123735],
    q: [-.023305410, -.040259646, .002940443, .998913096]};
  const sweep = (to: RigidPose) => {
    const motion = {from, to};
    return world.resolve([{id: "hotel", root: motion, links: {body: motion}}]).agents.get("hotel")!;
  };
  if (height === "recorded") {
    expect(gap(from)).toBeGreaterThan(0);
    expect(gap(from)).toBeLessThan(world.skin);
    const interference = gap(interpolatePose({from, to: up}, .1));
    expect(interference).toBeLessThan(-.0008);
    expect(gap(up)).toBeGreaterThan(.034);
    const blocked = sweep(up);
    expect(blocked.fraction).toBe(0);
    expect(blocked.contacts.some(c => c.a.shape === 2 && c.b.fixture === "vessel:stockpot-pasta" && c.b.shape === wall.shape)).toBe(true);
    expect(sweep({p: up.p, q: from.q}).fraction).toBe(0);
    const away = sweep({p: [from.p[0] - .07, from.p[1] - .02, from.p[2]], q: from.q});
    expect(away.fraction).toBe(1);
    expect(gap(away.root)).toBeGreaterThan(.020);
  } else {
    // With the lower open-loop crossbar seated on the physical grate, the recorded lift clears the handle cleanly.
    expect(gap(from)).toBeGreaterThan(.009);
    expect(gap(up)).toBeGreaterThan(.050);
    expect(sweep(up).fraction).toBe(1);
  }
}, 45_000);

test("the loaded hotel rim strikes the fitted cabinet door on the recorded aisle turn and can withdraw", async () => {
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const kitchen = await fittedKitchen(), fixture = "fx_holding_cab_2";
  world.addFixturesFromGltf(kitchen, {skip: n => n.parent === kitchen && n.name !== fixture});
  const door = world.fixtureSolids(fixture).find(s => s.shape === 5 && s.node === "asset_nsf_holding_cabinet_door_mesh")!;
  const loader = new GLTFLoader(), props = await MealProps.load(mealStations(model.fixtures), async id =>
    (await loader.parseAsync(await Bun.file(new URL("../static/kitchen/meal/" + id + ".glb", import.meta.url)).arrayBuffer(), "")).scene);
  const pan = visibleSolids(props.cargo.get("pasta-pan")!);
  const from: RigidPose = {p: [12.286992793, 11.060920369, .988494673],
    q: [.009276656, -.030280708, .339165356, .940193535]};
  const to: RigidPose = {p: [12.288553845, 11.061208448, .981088997],
    q: [.002910970, -.028070734, .338411179, .940575055]};
  const gap = (pose: RigidPose) => solidGap(pan[0]!, pose, door.solid, null).gap;
  expect(gap(from)).toBeCloseTo(.000475977, 7);
  expect(gap(interpolatePose({from, to}, .5))).toBeCloseTo(-.000296014, 7);
  expect(gap(to)).toBeCloseTo(-.001068517, 7);
  world.registerAgent(vesselAgentDef("hotel", [0, 0, 0], pan));
  const move = (goal: RigidPose) => {
    const motion = {from, to: goal};
    return world.resolve([{id: "hotel", root: motion, links: {body: motion}}]).agents.get("hotel")!;
  };
  const blocked = move(to);
  expect(blocked.fraction).toBeLessThan(.1);
  expect(blocked.contacts.some(c => c.b.fixture === fixture && c.b.shape === door.shape)).toBe(true);
  const open = move({p: [from.p[0] - .04, from.p[1], from.p[2]], q: from.q});
  expect(open.fraction).toBe(1);
  expect(gap(open.root)).toBeGreaterThan(.040);
}, 45_000);

test("traffic and the cook use the packed pasta carrier's gross weight on both sides of the two-hand limit", async () => {
  const assets = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  thermal.initSync({module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", assets)).arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const props = await MealProps.load(stations, async name =>
    (await loader.parseAsync(await Bun.file(new URL("meal/" + name + ".glb", assets)).arrayBuffer(), "")).scene);
  const rigs = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", assets)).json());
  const batch = new KitchenMealService(stations, lab, "human", "minestrone", "storage");
  const fleet = new CommissaryFleetController(room, "service"), cad = new KitchenCadFleet();
  const cell = new MealWorkcell({scene: new Scene(), manifest: model, controller: fleet, cadFleet: cad,
    contacts: new ServiceContacts(await fittedKitchen())}, stations, rigs, lab, props);
  cell.start("human", "minestrone", batch);
  const id = "chef-prep", crew = cell["crew"], at = {x: 9.2, y: 7, yaw: 0};
  for (const person of crew.ids()) crew.release(person);
  crew.dispatch({staff_id: id, preset: "p50", seq: 1, at, goal: at, activity: "walk"});
  cell["people"] = crew.frames();
  cell["commandSeq"] = 1;
  const job = {id: "dry", phase: "deliver", worker: id, station: "pasta", progress: 0} as const;
  batch.assignments.set(id, job);
  const lot = batch.lots["dry-pasta"];
  lot.holder = id;
  props.update(batch);
  const tare = props.loadFor(batch, id)!.kg - lot.kg;
  expect(tare).toBeGreaterThan(.26);
  const stance: FloorPoint = [at.x, at.y], worker: MealWorker = {id, position: stance, role: "cook"};
  cell["withdrawals"].set(id, {job: job.id, source: "pantry", stance, yaw: at.yaw, index: 0, steps: [], cleared: true});
  for (const [grossKg, hand] of [[4.99, "right"], [5.01, "both"]] as const) {
    lot.kg = grossKg - tare;
    cell["observeTraffic"](1 / 6, fleet.snapshot());
    const observed = cell["traffic"]!["tracks"].get(id)!.agent.carrying_kg;
    expect(observed).toBeCloseTo(grossKg, 10);
    cell["routes"].delete(id);
    cell["direct"](worker, job);
    const command = crew["members"].get(id)!.dispatch;
    expect(command.load?.mass_kg).toBeCloseTo(grossKg, 10);
    expect(command.carry_hand).toBe(hand);
  }
  cell.dispose();
}, 45_000);

test.each([30, 32] as const)("the P95 carries dry macaroni around the pantry turn without pinning the carton against the torso at %i Hz", async (hz) => {
  const dir = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  const read = (name: string) => Bun.file(new URL(name, dir));
  thermal.initSync({module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const props = await MealProps.load(stations, async name =>
    (await loader.parseAsync(await read("meal/" + name + ".glb").arrayBuffer(), "")).scene);
  const rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
  const controller = new CommissaryFleetController(room, "service"), contacts = new ServiceContacts(await fittedKitchen());
  const cell = new MealWorkcell({scene: new Scene(), controller, cadFleet: new KitchenCadFleet(), contacts, manifest: model},
    stations, rigs, lab, props);
  const batch = new KitchenMealService(stations, lab, "human", "minestrone", "storage");
  cell.start("human", "minestrone", batch);
  // The storage shift's pantry stance, before the pickup. Reach for the actual shelf load.
  const id = "chef-line", at = {x: 10.904551949, y: 1.818232286, yaw: Math.PI / 2};
  const crew = cell["crew"];
  for (const worker of crew.ids()) crew.release(worker);
  crew.dispatch({staff_id: id, preset: "p95", seq: 1, at, goal: at, activity: "walk"});
  cell["people"] = crew.frames();
  batch.assignments.set(id, {id: "dry", worker: id, phase: "collect", station: "pantry", progress: 0});
  const input = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0} as const;
  let packet = controller.snapshot(), carried = 0, closest = Infinity;
  for (let tick = 0; tick < 35 * hz && !batch.completed.has("dry"); tick++) {
    cell.beforeStep(1 / hz, packet);
    packet = controller.step(1 / hz, input);
    cell.afterStep(packet);
    if (!contacts.last?.agents.get(id)?.carried["dry-pasta"]) continue;
    carried++;
    for (const gap of contacts.world.gapsBetween({agent: id, link: "torso_lower"}, {agent: "dry-pasta"}, .5)) {
      closest = Math.min(closest, gap.gap_m);
    }
  }
  expect(carried).toBeGreaterThan(hz);
  expect(closest).toBeLessThan(.5);
  expect(closest).toBeGreaterThan(contacts.world.skin);
  expect(batch.completed.has("dry")).toBe(true);
  expect(batch.lots["dry-pasta"]).toMatchObject({at: "pasta", holder: null});
  const range = "fx_" + stations.pasta.fixture.replaceAll("-", "_");
  expect(contacts.world.restingSupport("dry-pasta", null, range, .002, .88)).toBeTruthy();
  cell.dispose();
}, 90_000);

test("a released traffic reservation resumes the loaded aisle and a cook still occupying it stops the hotel", async () => {
  const assets = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  thermal.initSync({module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", assets)).arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  const props = await MealProps.load(stations, async id =>
    (await loader.parseAsync(await Bun.file(new URL("meal/" + id + ".glb", assets)).arrayBuffer(), "")).scene);
  const kitchen = await fittedKitchen(), scene = new Scene(), cad = new KitchenCadFleet();
  scene.add(kitchen, cad.group);
  const rigs = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", assets)).json());
  const fleet = new CommissaryFleetController(room, "service");
  const cell = new MealWorkcell({scene, manifest: model, controller: fleet, cadFleet: cad,
    contacts: new ServiceContacts(kitchen)}, stations, rigs, lab, props);
  cell.start("hybrid", "minestrone", batch);
  // Native storage-start positions when chef-line makes way at 1474.033 s.
  const start: FloorPoint = [12.374884971, 9.183072487];
  const id = "optimus-01", robot = fleet.robots.find(r => r.id === id)!;
  for (const [actor, x, y, yaw, parkX, parkY] of [
    [id, ...start, 2.977453563, ...start],
    ["g1-01", 12.758724803, 8.026224650, 1.546, 12.763247210, 8.046619271],
    ["quad-arm-01", 7.162759971, 1.528204513, -3.08733031, 6.95, 1.55],
  ] as const) {
    const member = fleet.robots.find(r => r.id === actor)!;
    member.pose = {t: [x, y, 0], q: quatFromRpy(0, 0, yaw)};
    member.yaw_rad = yaw;
    cell["waiting"].set(actor, [parkX, parkY]);
  }
  const crew = cell["crew"];
  for (const [staff, preset, x, y, yaw] of [
    ["chef-prep", "p50", 9.879357796, 5.919278702, 1.868716594],
    ["chef-line", "p95", 11.068513821, 9.301857730, -3.141116108],
  ] as const) {
    crew.release(staff);
    const root = {x, y, yaw};
    crew.dispatch({staff_id: staff, seq: 10, preset, at: root, goal: root, activity: "walk"});
  }
  cell["people"] = crew.frames();
  const job = {id: "pasta-pass", phase: "deliver", worker: id, station: "pass", progress: 0} as const;
  batch.assignments.set(id, job);
  Object.assign(batch.lots["pasta-pan"], {at: "pasta", kg: 1.790408291, holder: id});
  const pan = props.cargo.get("pasta-pan")!;
  pan.position.set(11.655355650, .966107729, -9.187308931);
  pan.quaternion.set(-.000312520, .990620846, .000408233, .136638484);
  cell["carryLocal"].set(id, new Vector3(.499057275, 1.048878190, -.190998085));
  cell["withdrawals"].set(id, {job: job.id, source: "pasta", stance: [13.877967170, 8.632929792],
    yaw: 0, index: 0, steps: [], cleared: true});
  const radius = .958910781, maps: KitchenWalkMap[] = [];
  for (let r = radius; r > .52; r -= .06) {
    maps.push(new KitchenWalkMap(room.room_width_m, room.room_depth_m, fleet.map.static_aabbs, r, 1.85));
  }
  cell["loadedAisles"].set(id, {radius, maps, cookware: []});
  const packet = fleet.snapshot();
  cad.sync(packet.robots, id, null, false);
  cell["observeTraffic"](1 / 6, packet);
  const worker: MealWorker = {id, position: start, role: "humanoid", archetype: "optimus"};
  cell["direct"](worker, job);
  expect(cell["traffic"]!.current(id)?.state).toBe("go");
  const goal: FloorPoint = [robot.goal_pos_m[0], robot.goal_pos_m[1]];
  // Traffic releases the loaded aisle. Its last turn is on the surveyed centreline
  // between the tables, so the carrier can square its chassis before docking.
  const aisle = servingPassAisles(room.static_aabbs, stations.pass.fixture, stations.board.fixture)!;
  const turn = aisle.backFromRack(goal)!;
  expect(turn).toEqual([goal[0], 13.048]);
  const loaded = [...cell["path"](start, turn, worker), goal];
  const cut = cell["routeAroundCrew"](worker, loaded);
  expect(loaded[0]![0]).toBeCloseTo(11.70, 5);
  expect(loaded[1]).toEqual([loaded[0]![0], 11.3]);
  expect(cut[1]![0]).toBeCloseTo(12.10, 5);
  expect(cut[1]![1]).toBeCloseTo(10.50, 5);
  expect(robot.active_path.map(([x, y]) => [x, y])).toEqual(loaded);
  const traffic = cell["traffic"]!, track = traffic["tracks"].get(id)!;
  expect(track.dispatchedRoute ?? track.plan!.route).toEqual(loaded);
  expect(track.agent.loadedTurnM).toBe(radius);

  // From farther back at the range the robot arrives at the same rack
  // facing west. Turning on the spot sweeps the forward rim into its post.
  const range: FloorPoint = [13.325, 8.635];
  const square = cell["path"](range, turn, worker);
  const bend = cell["passEntry"](range, turn, worker);
  expect(bend.slice(-square.length + 1)).toEqual(square.slice(1));
  const floor = cell["transitMaps"].get(worker.role)!;
  expect(bend.every((p, i) => floor.clear(bend[i - 1] ?? range, p))).toBe(true);
  // Carry the measured pan-to-base transform from the stopped service
  // frame (1581.033 s) through the turn against the fitted steel.
  const mount = composePose(invertPose(planarPose(11.716732, 9.319141, 2.079404)), {
    p: [11.174825, 9.912955, 1.049419], q: [.03602738, -.01972954, .87409060, .48402313],
  });
  const steel = ["fx_speedrack_8", "fx_holding_cab_1"].flatMap(name => cell["contacts"].world.fixtureSolids(name));
  const shell = visibleSolids(pan), fixtures = steel.map(part => part.solid);
  const entryClear = (from: FloorPoint, path: FloorPoint[], clearance: number) => {
    const clear = rigidLinkClearance(shell, fixtures, clearance), fixed = planarPose(0, 0, 0);
    const heading = (a: FloorPoint, b: FloorPoint) => Math.atan2(b[1] - a[1], b[0] - a[0]);
    for (let i = 0; i < path.length - square.length + 1; i++) {
      const p = path[i]!, before = heading(path[i - 1] ?? from, p), after = heading(p, path[i + 1]!);
      const sweep = Math.atan2(Math.sin(after - before), Math.cos(after - before));
      const steps = Math.max(1, Math.ceil(Math.abs(sweep) * radius / .001));
      for (let j = 0; j <= steps; j++) {
        const pose = composePose(planarPose(...p, before + sweep * j / steps), mount);
        if (!clear(pose, fixed)) return false;
      }
    }
    return true;
  };
  expect(entryClear(range, square, 0)).toBe(false);
  expect(entryClear(range, bend, .0015)).toBe(true);
  // The G1's second crossing paused the 32 Hz carrier inside the bend.
  const paused: FloorPoint = [12.046772, 9.312147];
  const resumed = cell["passEntry"](paused, turn, worker);
  expect(entryClear(paused, cell["path"](paused, turn, worker), 0)).toBe(false);
  expect(entryClear(paused, resumed, .0015)).toBe(true);
  expect(resumed.slice(1 - square.length)).toEqual(square.slice(1));
  expect(resumed.every((p, i) => floor.clear(resumed[i - 1] ?? paused, p))).toBe(true);

  // Hold the P95 at the accepted torso pose on the intercepted sidestep. The same motor command
  // that traverses free floor then strikes the lower torso before the first turn.
  crew.release("chef-line");
  const still = {x: 11.058486495, y: 9.303816140, yaw: -3.141116108};
  crew.dispatch({staff_id: "chef-line", seq: 11, preset: "p95", at: still, goal: still, activity: "walk"});
  const person = crew.propose(1 / 30).find(f => f.staff_id === "chef-line")!;
  const motion = {
    from: {p: [11.412495904, 9.087424691, .976988646], q: [-.002231335, .000436847, .997170553, .075137991]},
    to: {p: [11.406868489, 9.086850510, .947783355], q: [-.024472281, -.000020377, .996841685, .075549736]},
  } satisfies {from: RigidPose; to: RigidPose};
  const check = (occupied: boolean) => {
    const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
    world.registerAgent(vesselAgentDef("pasta-pan", [0, 0, 0], visibleSolids(pan)));
    if (occupied) world.registerAgent(staffAgentDef("chef-line", person.volumes_from));
    return world.resolve([...(occupied ? [staffProposal(person)] : []),
      {id: "pasta-pan", root: motion, links: {body: motion}}]).agents.get("pasta-pan")!;
  };
  expect(check(false).fraction).toBe(1);
  const blocked = check(true);
  expect(blocked.fraction).toBeLessThan(.1);
  expect(blocked.contacts.some(c => c.b.agent === "chef-line" && c.b.link === "torso_lower" ||
    c.a.agent === "chef-line" && c.a.link === "torso_lower")).toBe(true);
}, 45_000);

test("the loaded cook resumes the clear aisle after the G1 gives way without turning diced produce into the speed rack", async () => {
  const kitchen = await fittedKitchen(), assets = new URL("../static/kitchen/", import.meta.url);
  const loader = new GLTFLoader(), stations = mealStations(model.fixtures);
  const props = await MealProps.load(stations, async id => (await loader.parseAsync(
    await Bun.file(new URL("meal/" + id + ".glb", assets)).arrayBuffer(), "")).scene);
  // Use the assembled GN, chute and actual diced vegetables seen after cutting.
  thermal.initSync({module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", assets)).arrayBuffer()});
  const lab = measureKitchenLab(thermal), batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  batch.completed.add("knife");
  props.update(batch);
  const tray = visibleSolids(props.cargo.get("produce")!);
  const rack = "fx_speedrack_8", world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.addFixturesFromGltf(kitchen, {skip: n => n.parent === kitchen && n.name !== rack});
  const upright = world.fixtureSolids(rack).find(r => r.shape === 207)!;
  const from: RigidPose = {p: [11.178842063, 10.124787548, 1.093043981],
    q: [.000316780, .001455348, .999990539, .004087012]};
  const to: RigidPose = {p: [11.167233109, 10.037543988, 1.093043981],
    q: [-.000219125, -.001473218, -.998041426, .062538732]};
  world.registerAgent(vesselAgentDef("produce", [0, 0, 0], tray));
  const step = (start: RigidPose, end: RigidPose) => {
    const motion = {from: start, to: end};
    return world.resolve([{id: "produce", root: motion, links: {body: motion}}]).agents.get("produce")!;
  };
  // The former wider carrier hit the rack on this recorded turn. The GN clears it,
  // but pushing its nearest solid toward the same upright still has to stop.
  expect(step(from, to).fraction).toBe(1);
  const nearest = tray.map((shape, i) => ({i, ...solidGap(shape, from, upright.solid, null)}))
    .sort((a, b) => a.gap - b.gap)[0]!;
  expect(nearest.gap).toBeCloseTo(.0398922, 6);
  const normal = new Vector3(...nearest.n);
  const translated = (start: RigidPose, metres: number): RigidPose => ({
    p: new Vector3(...start.p).addScaledVector(normal, metres).toArray(), q: start.q,
  });
  const through = translated(from, -.060), hit = step(from, through);
  expect(hit.fraction).toBeGreaterThan(.60);
  expect(hit.fraction).toBeLessThan(.68);
  const strike = hit.contacts.find(c => c.a.shape === nearest.i && c.b.fixture === rack && c.b.shape === 207)!;
  expect(strike.gap_m).toBeCloseTo(world.skin, 7);
  expect(solidGap(tray[nearest.i]!, through, upright.solid, null).gap).toBeLessThan(0);
  let seated = hit.root;
  for (let tick = 0; tick < 12; tick++) {
    const pressed = step(seated, through);
    expect(pressed.contacts.some(c => c.a.shape === nearest.i && c.b.shape === 207)).toBe(true);
    seated = pressed.root;
    expect(solidGap(tray[nearest.i]!, seated, upright.solid, null).gap).toBeGreaterThan(0);
  }
  expect(step(seated, through).fraction).toBe(0);
  const clear = translated(seated, .030);
  expect(step(seated, clear).fraction).toBe(1);
  expect(solidGap(tray[nearest.i]!, clear, upright.solid, null).gap).toBeGreaterThan(.030);
  // At 457.3667 s the actual G1 yields. The cook still faces down the aisle and holds the tray.
  const scene = new Scene(), cad = new KitchenCadFleet();
  const fleet = new CommissaryFleetController(room, "service"), contacts = new ServiceContacts(kitchen);
  scene.add(kitchen, cad.group);
  const rigs = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", assets)).json());
  const cell = new MealWorkcell({scene, manifest: model, controller: fleet, cadFleet: cad, contacts}, stations, rigs, lab, props);
  cell.start("hybrid", "minestrone", batch);
  const start: FloorPoint = [11.699379691534679, 9.987938453216959], id = "chef-prep", crew = cell["crew"];
  for (const [actor, x, y, yaw] of [
    ["optimus-01", 7.244483407, 14.005732242, 1.177487952],
    ["g1-01", 11.592427582, 7.926533579, -1.937697845],
    ["quad-arm-01", 7.162764858, 1.528211094, -3.087327743],
  ] as const) {
    const robot = fleet.robots.find(r => r.id === actor)!;
    robot.pose = {t: [x, y, 0], q: quatFromRpy(0, 0, yaw)};
    robot.yaw_rad = yaw;
  }
  for (const [staff, preset, x, y, yaw] of [
    [id, "p50", ...start, -1.570097733], ["chef-line", "p95", 13.325644670, 9.550007017, -3.128903935],
  ] as const) {
    const root = {x, y, yaw};
    crew.release(staff);
    crew.dispatch({staff_id: staff, seq: 10, preset, at: root, goal: root, activity: "walk"});
  }
  cell["people"] = crew.frames();
  cell["commandSeq"] = 10;
  const job = {id: "load-veg", phase: "deliver", worker: id, station: "soup", progress: 0} as const;
  batch.assignments.set(id, job);
  batch.completed.add("knife");
  Object.assign(batch.lots.produce, {at: "board", kg: .8646604553125, holder: id});
  props.update(batch);
  const held = props.cargo.get("produce")!;
  held.position.set(11.685721736, 1.093043981, -9.510526512);
  held.quaternion.set(.000808836, -.707879245, .001250668, .706331902);
  cell["withdrawals"].set(id, {job: job.id, source: "board", stance: [1.847156345, 13.409997569],
    yaw: Math.PI / 2, index: 0, steps: [], cleared: true, deliveryYaw: .002887775682397731});
  const radius = .7891782130739851, maps: KitchenWalkMap[] = [];
  for (let r = radius; r > .52; r -= .06) maps.push(new KitchenWalkMap(
    room.room_width_m, room.room_depth_m, fleet.map.static_aabbs, r, 1.85));
  cell["loadedAisles"].set(id, {radius, maps, cookware: []});
  const packet = fleet.snapshot();
  cad.sync(packet.robots, id, null, false);
  cell["observeTraffic"](1 / 6, packet);
  const worker: MealWorker = {id, position: start, role: "cook"};
  cell["direct"](worker, job);
  const goal = cell["docks"].get(id)!;
  const commanded = crew["members"].get(id)!.waypoints;
  const loaded = cell["path"](start, goal, worker), narrower = cell["routeAroundCrew"](worker, loaded);
  expect(cell["traffic"]!.current(id)?.state).toBe("go");
  expect(commanded[0]!.x).toBeCloseTo(12.199379692, 6);
  expect(commanded[0]!.y).toBeCloseTo(9.121913049, 6);
  expect(narrower[0]![1]).toBeGreaterThan(start[1] + .7);
  // After tipping all the vegetables, the same carrier still supports the steel (including rear and upper-left cook grips) and its chute.
  batch.lots.produce.kg = 0;
  props.vegetablePour.stockEmpty();
  cell["observeTraffic"](1 / 6, packet);
  expect(cell["traffic"]!["tracks"].get(id)!.agent.carrying_kg).toBeCloseTo(2.47016312, 7);
  cell.dispose();
}, 45_000);

async function storageWorkcell() {
  const assets = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  thermal.initSync({module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", assets)).arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  const props = await MealProps.load(stations, async id =>
    (await loader.parseAsync(await Bun.file(new URL("meal/" + id + ".glb", assets)).arrayBuffer(), "")).scene);
  const kitchen = await fittedKitchen(), scene = new Scene(), cad = new KitchenCadFleet();
  scene.add(kitchen, cad.group);
  const rigs = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", assets)).json());
  const fleet = new CommissaryFleetController(room, "service");
  const cell = new MealWorkcell({scene, manifest: model, controller: fleet, cadFleet: cad,
    contacts: new ServiceContacts(kitchen)}, stations, rigs, lab, props);
  return {cell, batch, props, fleet, cad, kitchen};
}

for (const hz of [30, 32]) test(`the P95 cook plants a blocked shoe and finishes the pantry approach at ${hz} Hz`, async () => {
  const {cell, batch, fleet, cad} = await storageWorkcell();
  cell.start("hybrid", "minestrone", batch);
  fleet.robots = [];
  const id = "chef-line", crew = cell["crew"], contacts = cell["contacts"], dt = 1 / hz;
  const packet = fleet.snapshot();
  // Seed 102 after yielding to the pasta carrier. The detour turns toward
  // the shelf before the left shoe can finish its step along the south wall.
  const at = {x: 12.443203139, y: 1.598539163, yaw: -2.444608697};
  const goal = {x: 11.2495, y: 1.115, yaw: Math.PI / 2};
  const job = {id: "beans", phase: "collect", station: "pantry", worker: id, progress: 0} as const;
  setScenarioWalkSpeed(1.0716337085591399);
  try {
    for (const who of crew.ids()) crew.release(who);
    batch.assignments.set(id, job);
    crew.dispatch({staff_id: id, seq: ++cell["commandSeq"], preset: "p95", at, goal: at, activity: "walk"});
    cell["people"] = crew.frames();
    const direct = () => cell["direct"](cell["workers"](packet)[0]!, job);
    direct();
    expect(cell["staffAprons"].get(id)?.at[1]).toBeCloseTo(goal.y, 6);
    crew.dispatch({staff_id: id, seq: ++cell["commandSeq"], goal,
      via: [{x: 11.3995, y: .724807615}, {x: goal.x, y: .465}], activity: "prep", gesture: "touch"});
    const step = () => {
      contacts.resolve(cad, packet, packet, crew.propose(dt), () => {}, [], new Map(), dt, [], undefined,
        {pose: (who, f) => crew.previewFraction(who, f), physical: () => []});
      const result = contacts.last!.agents.get(id)!;
      crew.commitFraction(id, result.fraction);
      cell["people"] = crew.frames();
      return result;
    };
    let hit = step();
    for (let i = 0; i < 3 * hz && hit.fraction === 1; i++) hit = step();
    expect(hit.fraction).toBeLessThan(1);
    expect(hit.contacts.some(c => c.a.link === "foot_L" && c.b.fixture === "arch_walls_frp_and_ss" && c.gap_m >= 0)).toBe(true);
    const stopped = cell["people"][0]!.root;
    let planted = false;
    for (let i = 0; i < 6 * hz; i++) {
      direct();
      expect(step().fraction).toBe(1);
      const cook = cell["people"][0]!;
      if (!planted) {
        expect(cook.root).toEqual(stopped);
        planted = cook.phase === "standing";
      }
      if (Math.hypot(cook.root.x - goal.x, cook.root.y - (goal.y + .65)) < .026) break;
    }
    const end = cell["people"][0]!.root;
    expect(planted).toBe(true);
    expect(Math.hypot(end.x - goal.x, end.y - (goal.y + .65))).toBeLessThan(.026);
    expect(Math.abs(end.yaw - goal.yaw)).toBeLessThan(.05);
  } finally {
    setScenarioWalkSpeed();
    cell.dispose();
  }
}, 45_000);

for (const hz of [30, 32]) test(`the P95 cook keeps the ladle grip when Optimus blocks the way to the range at ${hz} Hz`, async () => {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  await initKitchenWasm();
  const {cell, batch, props, fleet} = await storageWorkcell(), id = "chef-line", dt = 1 / hz;
  // Open at the probe job. The approach and tool motion below use the workcell and its collision solver.
  const worker: MealWorker = {id, role: "cook", position: [0, 0], atDock: () => true, handReady: a => a.id !== "probe"};
  for (let s = 0; s < 16000 && batch.assignments.get(id)?.id !== "probe"; s++) batch.advance(1, [worker]);
  expect(batch.assignments.get(id)?.id).toBe("probe");
  cell.start("hybrid", "minestrone", batch);
  fleet.addRobot("quad-arm");
  fleet.removeRobot("optimus-01");
  props.accept("base", planarPose(14.557403, 7.825395, 0, 0.914375));
  props.accept("beans", planarPose(14.560291, 8.563998, 0, 0.914375));
  props.accept("dry-pasta", planarPose(14.560326, 9.533988, 0, 0.914375));
  props.update(batch);
  const crew = cell["crew"], at = {x: 12.82820756, y: 9.52640262, yaw: 1.64782033};
  for (const who of crew.ids()) crew.release(who);
  crew.dispatch({staff_id: id, preset: "p95", seq: ++cell["commandSeq"], at, goal: at, activity: "walk"});
  cell["people"] = crew.frames();
  const input = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0} as const;
  let packet = fleet.snapshot(), peer: string | undefined;
  let heldTicks = 0, driftM = 0, closestM = Infinity;
  let pause: Vector3 | undefined;
  for (let i = 0; i < 55 * hz; i++) {
    // Introduce the obstacle only once the ladle leaves its rack, at Optimus's
    // recorded position in the four-robot shift. Let traffic decide who waits.
    if (!peer && props.soupTransfer.snapshot().phase === "leave-rack") {
      const position: [number, number, number] = [13.4244948334, 7.349816988, 0];
      peer = fleet.addRobot("optimus", "optimus-01", {position, yaw: .74172254246});
      expect(fleet.robots.find(r => r.id === peer)?.pose.t).toEqual(position);
      packet = fleet.snapshot();
    }
    cell.beforeStep(dt, packet);
    packet = fleet.step(dt, input);
    cell.afterStep(packet);
    if (!peer) continue;
    const traffic = cell["traffic"]!.current(id);
    if (traffic?.state === "hold" && traffic.waitFor === peer) {
      const pinch = new Vector3(...cell["people"][0]!.sockets.pinch_grip_R);
      pause ??= pinch;
      driftM = Math.max(driftM, pinch.distanceTo(pause));
      heldTicks++;
    } else pause = undefined;
    const contacts = cell["contacts"];
    if (contacts.last?.agents.get(id)?.carried["deep-stockpot-ladle"]) {
      const gaps = contacts.world.gapsBetween({agent: id, link: "forearm_R"}, {agent: "deep-stockpot-ladle"}, 1.5);
      for (const gap of gaps) closestM = Math.min(closestM, gap.gap_m);
    }
    if (props.soupTransfer.snapshot().strokes > 0) break;
  }
  expect(heldTicks).toBeGreaterThan(5);
  expect(driftM).toBeLessThan(.001);
  expect(closestM).toBeLessThan(1.5);
  expect(closestM).toBeGreaterThanOrEqual(-1e-6);
  expect(props.soupTransfer.snapshot().strokes).toBeGreaterThan(0);
  cell.dispose();
}, 60_000);

test("a traffic stop on the way to the griddle keeps both kettle grips and the measured load", async () => {
  const {cell, batch, props, fleet, cad} = await storageWorkcell();
  cell.start("hybrid", "minestrone", batch);
  const crew = cell["crew"], id = "chef-line", dt = 1 / 30;
  // After seven ladle strokes the cook carries the kettle and both rim rests.
  const job = {id: "probe", phase: "collect", worker: id, station: "soup", progress: 0} as const;
  batch.assignments.set(id, job);
  const transfer = props.soupTransfer, finish = transfer["finish"], kettle = finish.kettle;
  transfer["active"] = {worker: id, step: "finish", last: -Infinity, preset: "p95"};
  transfer["referenceKg"] = 3.68;
  finish["task"] = "over-plate";
  kettle.mount();
  kettle.accept(kettle.translated(new Vector3(-.49, .31, 1.02)));
  const {target, leftTarget} = kettle.hands(kettle.pose());
  const point = (v: Vector3) => ({x: v.x, y: -v.z, z: v.y});
  const at = {x: 13.546, y: 7.1745, yaw: 0}, load = cell["measuredStaffLoad"](id, kettle.id);
  expect(load?.mass_kg).toBeGreaterThan(6);
  crew.release(id);
  crew.dispatch({staff_id: id, preset: "p95", seq: 10, at, goal: at, activity: "prep", gesture: "touch",
    carry_hand: "both", work_point: point(target), left_work_point: point(leftTarget), load});
  for (let i = 0; i < 50; i++) crew.step(dt);
  cell["people"] = crew.frames();
  cell["commandSeq"] = 10;
  cell["handStages"].set(id, {key: "probe/collect/soup/soup-kettle/round-valve/0.000", step: 2, implement: kettle.id});
  // The cook has already turned to the range before lifting the kettle. Keep
  // the same aligned approach as the preceding round-valve step.
  cell["staffAprons"].set(id, {task: "probe/soup/" + kettle.id, at: [at.x, at.y], facing: at.yaw, aligned: true});
  const packet = fleet.snapshot();
  cad.sync(packet.robots, id, null, false);
  cell["observeTraffic"](1 / 6, packet);
  const worker: MealWorker = {id, position: [at.x, at.y], role: "cook"};
  cell["direct"](worker, job);
  const traffic = cell["traffic"]!, track = traffic["tracks"].get(id)!;
  const member = crew["members"].get(id);
  if (!member) throw new Error("missing kettle carrier");
  expect(member.dispatch).toMatchObject({activity: "prep", preserve_work_grip: true, carry_hand: "both", load});
  const {goal} = member.dispatch;
  expect(goal.x).toBeCloseTo(14.116, 3);
  const before = member.solved.sockets;
  traffic["setPlan"](track, "hold", [worker.position], "optimus-01", "waiting at the griddle", at.yaw);
  cell["direct"](worker, job);
  expect(member.dispatch).toMatchObject({activity: "carry", keep_grip: true, carry_hand: "both", load});
  for (let i = 0; i < 6; i++) {
    crew.step(dt);
    for (const grip of ["grip_L", "pinch_grip_R"] as const) {
      const held = new Vector3(...member.solved.sockets[grip]);
      expect(held.distanceTo(new Vector3(...before[grip]))).toBeLessThan(.001);
    }
  }
  traffic["setPlan"](track, "go", [track.goal!], null, "way clear");
  cell["people"] = crew.frames();
  cell["direct"](worker, job);
  expect(member.dispatch).toMatchObject({activity: "prep", preserve_work_grip: true, carry_hand: "both", load});
  expect(crew.step(dt).find(f => f.staff_id === id)?.root.x).toBeGreaterThan(at.x);
  cell.dispose();
}, 60_000);

for (const hz of [30, 32]) test(`the P95 cook carries the full stockpot straight to the griddle after the arm-dog has made way at ${hz} Hz`, async () => {
  const {cell, batch, props, fleet} = await storageWorkcell(), id = "chef-line", dt = 1 / hz;
  const worker: MealWorker = {id, role: "cook", position: [0, 0], atDock: () => true, handReady: a => a.id !== "probe"};
  for (let s = 0; s < 16000 && batch.assignments.get(id)?.id !== "probe"; s++) batch.advance(1, [worker]);
  expect(batch.assignments.get(id)?.id).toBe("probe");
  cell.start("hybrid", "minestrone", batch);
  const parked = fleet.addRobot("quad-arm");
  for (const robot of fleet.robots.filter(r => r.id !== parked)) fleet.removeRobot(robot.id);
  props.accept("base", planarPose(14.557403, 7.825395, 0, 0.914375));
  props.accept("beans", planarPose(14.560291, 8.563998, 0, 0.914375));
  props.accept("dry-pasta", planarPose(14.560326, 9.533988, 0, 0.914375));
  props.update(batch);
  // Both ladles are put away and the cook stands in the aisle before the pot. Everything after that is the workcell's own work.
  const crew = cell["crew"], transfer = props.soupTransfer, finish = transfer["finish"], kettle = finish.kettle;
  transfer["active"] = {worker: id, step: "finish", last: -Infinity, preset: "p95"};
  transfer["referenceKg"] = 3.68;
  transfer.accept("stove-ladle-soup", transfer["parkingPose"]);
  finish["preset"] = "p95";
  finish["task"] = "front-kettle";
  const stance = finish.plan("p95").stancePoint, at = {x: stance.x - .65, y: -stance.z, yaw: 0};
  for (const who of crew.ids()) crew.release(who);
  crew.dispatch({staff_id: id, preset: "p95", seq: ++cell["commandSeq"], at, goal: at, activity: "walk"});
  cell["people"] = crew.frames();
  const input = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0} as const;
  const cook = () => cell["people"].find(p => p.staff_id === id)!.root, step = () => finish["task"];
  let packet = fleet.snapshot(), last = -1, turned = 0, from = 0;
  for (let i = 0; i < 60 * hz; i++) {
    if (last < 0 && step() === "over-plate") {
      // Recorded in a whole meal at 5289 s: the arm-dog has just cleared the cook's way and stands behind the cook.
      fleet.addRobot("quad-arm", "dog", {position: [12.4822, 5.5674, 0], yaw: -2.6081});
      fleet.removeRobot(parked);
      packet = fleet.snapshot();
      last = i;
      from = cook().x;
    }
    if (last >= 0 && (cook().x > 14.1 || i > last + 12 * hz)) break;
    cell.beforeStep(dt, packet);
    packet = fleet.step(dt, input);
    cell.afterStep(packet);
    if (last >= 0) turned = Math.max(turned, Math.abs(cook().yaw));
  }
  // The last step, 0.6 m to the griddle: the pot arrives with the cook, who faces the range all the way.
  expect(from).toBeCloseTo(13.51, 1);
  expect(cook().x).toBeGreaterThan(14.1);
  expect(turned).toBeLessThan(.01);
  cell.dispose();
}, 120_000);

for (const hz of [30, 32]) test(`the prep cook clocks out at the receiving doors although a finger touches the wall beside them at ${hz} Hz`, async () => {
  const {cell, fleet} = await storageWorkcell(), id = "chef-prep", dt = 1 / hz;
  const input = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0} as const;
  // The last metre and the heading of a recorded whole meal. Each start meets the wall in another phase of the arm swing.
  const yaw = -2.3261, late: number[] = [];
  for (let k = 0; k < 10; k++) {
    cell.start("prep-relief-supply", "minestrone");
    const batch = cell["batch"]!, crew = cell["crew"], far = 1.08 + .035 * k;
    for (const done of ["board-setup", "produce", "wash", "board", "knife", "load-veg", "return-veg-tray"] as const) batch.completed.add(done);
    for (const who of crew.ids()) crew.release(who);
    const at = {x: 7.387 - far * Math.cos(yaw), y: .4264 - far * Math.sin(yaw), yaw};
    crew.dispatch({staff_id: id, preset: "p50", seq: ++cell["commandSeq"], at, goal: at, activity: "walk"});
    cell["people"] = crew.frames();
    let packet = fleet.snapshot();
    for (let i = 0; i < 6 * hz && !batch.prepClockOut; i++) {
      cell.beforeStep(dt, packet);
      packet = fleet.step(dt, input);
      cell.afterStep(packet);
    }
    const out = batch.prepClockOut;
    if (!out) late.push(+far.toFixed(3));
    else expect(Math.hypot(out.position[0] - 7.362, out.position[1] - .4)).toBeLessThanOrEqual(.05);
  }
  expect(late).toEqual([]);
  cell.dispose();
}, 120_000);

test("the loaded pasta pan turns past the parked oil bottle before entering the cabinet aisle", async () => {
  const {cell, props} = await storageWorkcell();
  const crew = cell["crew"], world = cell["contacts"].world;
  const id = "chef-line", pan = "pasta-pan", bottle = "pasta-oil-bottle";
  world.registerAgent(vesselAgentDef(bottle, [0, 0, 0], visibleSolids(props.pastaPour.oilBottle)));
  world.detachVessel(bottle, planarPose(14.50442405, 9.45033830, .011662411, .927881823));
  world.registerAgent(vesselAgentDef(pan, [0, 0, 0], visibleSolids(props.cargo.get(pan)!)));
  // At the first rejected step the hotel was still rigid in the P95 grip.
  // Replay that offset from the preceding detour around the two parked robots.
  const grip = composePose(invertPose(planarPose(13.64642905, 9.23012536, .348077533)),
    planarPose(14.307959675, 9.329825565, .348077533, 1.097362549));
  const pose = (p: StaffRoot) => composePose(planarPose(p.x, p.y, p.yaw), grip);
  const approach = (route: FloorPoint[]) => {
    crew.release(id);
    crew.dispatch({staff_id: id, preset: "p95", seq: ++cell["commandSeq"],
      at: {x: 13.128531422, y: 8.859547901, yaw: .933333333},
      goal: {x: 5.711, y: 13.0515, yaw: Math.PI / 2}, via: route.map(([x, y]) => ({x, y})),
      activity: "carry", carry_hand: "right", load: {id: pan, mass_kg: 2.569408291, size_m: [.325, .265, .10]}});
    for (let i = 0; i < 180; i++) {
      const {from, to} = crew.propose(1 / 30)[0]!;
      const root = {from: pose(from), to: pose(to)};
      world.setAgentPose(pan, root.from, {body: root.from});
      const step = world.resolve([{id: pan, root, links: {body: root}}]).agents.get(pan)!;
      if (step.fraction < 1) return step.contacts[0]?.b.fixture;
      crew.commitFraction(id, 1);
      if (to.y > 11.5) return null;
    }
    throw new Error("Cook never reached the second holding cabinet");
  };
  const route: FloorPoint[] = [[13.278531422, 9.119355522], [13.839, 9.3], [13.839, 13.1]];
  const radius = .79513999;
  const floor = (extra: KitchenAabb[] = []) => new KitchenWalkMap(room.room_width_m, room.room_depth_m,
    [...room.service_static_aabbs!, ...extra], .30, 1.85);
  const rounded = loadedAisleEntry(route, radius, floor());
  expect(approach(route)).toBe("vessel:pasta-oil-bottle");
  expect(approach(route.slice(1))).toBe("vessel:pasta-oil-bottle");
  expect(rounded[0]).toEqual(route[0]);
  expect(rounded.at(-1)).toEqual(route.at(-1));
  expect(approach(rounded)).toBeNull();
  const cart = floor([{id: "cart", min_m: [13.47, 9.67, 0], max_m: [13.49, 9.70, 1]}]);
  expect(cart.clear(route[0]!, route[1]!)).toBe(true);
  expect(cart.clear(route[1]!, route[2]!)).toBe(true);
  expect(loadedAisleEntry(route, radius, cart)).toEqual(route);
});

test("the cook detouring with the pasta hotel keeps the loaded route clear of the speed rack", async () => {
  const {cell, batch, props, fleet, cad, kitchen} = await storageWorkcell();
  cell.start("hybrid", "minestrone", batch);
  // The line cook has taken the pan from the range after a blocked pickup.
  const id = "chef-line", start: FloorPoint = [12.48, 8.98], crew = cell["crew"];
  for (const [actor, x, y, yaw] of [
    ["optimus-01", 10.9980234, 11.2367859, -1.0808374],
    ["g1-01", 11.5971483, 8.4364412, 2.5656015],
    ["quad-arm-01", 7.1642098, 1.5251876, 3.0867993],
  ] as const) {
    const robot = fleet.robots.find(r => r.id === actor)!;
    robot.pose = {t: [x, y, 0], q: quatFromRpy(0, 0, yaw)};
    robot.yaw_rad = yaw;
    cell["waiting"].set(actor, [x, y]);
  }
  const at = {x: start[0], y: start[1], yaw: 2.54014499};
  crew.release(id);
  crew.dispatch({staff_id: id, preset: "p95", seq: 10, at, goal: at, activity: "carry", carry_hand: "right",
    load: {id: "pasta-pan", mass_kg: 2.569408291, size_m: [.325, .265, .10]}});
  cell["people"] = crew.frames();
  cell["commandSeq"] = 10;
  const job = {id: "pasta-pass", phase: "deliver", worker: id, station: "pass", progress: 0} as const;
  batch.assignments.set(id, job);
  Object.assign(batch.lots["pasta-pan"], {at: "pasta", kg: 1.790408291, holder: id});
  props.update(batch);
  cell["withdrawals"].set(id, {job: job.id, source: "pasta", stance: [13.87796717, 8.63292979],
    yaw: 0, index: 0, steps: [], cleared: true});
  const radius = .96, maps: KitchenWalkMap[] = [];
  for (let r = radius; r > .52; r -= .06) maps.push(new KitchenWalkMap(
    room.room_width_m, room.room_depth_m, fleet.map.static_aabbs, r, 1.85));
  cell["loadedAisles"].set(id, {radius, maps, cookware: []});
  const packet = fleet.snapshot();
  cad.sync(packet.robots, id, null, false);
  cell["observeTraffic"](1 / 6, packet);
  const worker: MealWorker = {id, position: start, role: "cook"};
  cell["direct"](worker, job);
  const traffic = cell["traffic"]!, track = traffic["tracks"].get(id)!;
  const goal = track.goal!;
  const detour: FloorPoint[] = [[11.65, 9.55], [10.15, 9.65], [8.85, 11.05], [7.75, 11.05], [6.95, 12.75], goal];
  traffic["setPlan"](track, "detour", detour, null, "around optimus-01");
  cell["direct"](worker, job);
  const member = crew["members"].get(id);
  if (!member) throw new Error("missing line cook");
  const commanded = member.waypoints.map(({x, y}) => [x, y] as FloorPoint);
  expect(traffic.current(id)?.state).toBe("detour");
  expect(commanded.at(-1)).toEqual(goal);
  // Sweep the first leg of each path with the measured offset of the steel in the
  // cook's frame. The rack upright is outside the body's travel corridor.
  const rack = "fx_speedrack_8", world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.addFixturesFromGltf(kitchen, {skip: n => n.parent === kitchen && n.name !== rack});
  world.registerAgent(vesselAgentDef("hotel", [0, 0, 0], visibleSolids(props.cargo.get("pasta-pan")!)));
  const sweep = (next: FloorPoint) => {
    const yaw = Math.atan2(next[1] - start[1], next[0] - start[0]);
    const angle = yaw - at.yaw, c = Math.cos(angle), s = Math.sin(angle);
    const dx = 11.221297301 - 11.687988170, dy = 10.003368892 - 9.523224655;
    const pose = ([x, y]: FloorPoint) => planarPose(x + c*dx - s*dy, y + s*dx + c*dy, yaw, 1.097033328);
    const motion = {from: pose(start), to: pose(next)};
    world.setAgentPose("hotel", motion.from, {body: motion.from});
    return world.resolve([{id: "hotel", root: motion, links: {body: motion}}]).agents.get("hotel")!;
  };
  const blocked = sweep(detour[0]!);
  expect(blocked.fraction).toBeLessThan(1);
  expect(blocked.contacts.some(c => c.b.fixture === rack)).toBe(true);
  expect(sweep(commanded[0]!).fraction).toBe(1);
  // An explicit reservation still belongs to the peer. Preserve its route.
  const bay: FloorPoint = [12.45, 9.32];
  traffic["setPlan"](track, "yield", [bay], "optimus-01", "oncoming optimus-01", at.yaw);
  cell["direct"](worker, job);
  expect(member.waypoints.map(({x, y}) => [x, y])).toEqual([bay]);
  expect(member.dispatch.walk_facing_rad).toBe(at.yaw);
  cell.dispose();
}, 60_000);

test("the raw Optimus toe is stopped by the speed-rack caster and can lift clear with a different motor step", async () => {
  const scene = await fittedKitchen();
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const rack = "fx_speedrack_3", toe = "left.toe";
  world.addFixturesFromGltf(scene, {skip: node => node.parent === scene && node.name !== rack});
  const wheel = world.fixtureSolids(rack).filter(s => s.node === "asset_nsf_speedrack_20pan_caster_0_mesh_1");
  expect(wheel.length).toBeGreaterThan(0);
  const parts = bodyLinkShapes(makers.optimus!().links.find(link => link.name === toe)!);
  world.registerAgent({id: "optimus-01", kind: "robot", links: [{id: toe, shapes: parts}]});
  // Accepted donor transform at 490.900 s of the mixed storage start. Both targets
  // are joint-driven proposals measured from those same encoders with the native plant.
  const from: RigidPose = {p: [8.603859549, 4.826256194, .083247491], q: [.060791212, .695013619, .715867962, .028170175]};
  const closing: RigidPose = {p: [8.606898388, 4.795373042, .098508650], q: [.065223825, .707434748, .703312723, .025162356]};
  const opening: RigidPose = {p: [8.602048768, 4.825253397, .095091689], q: [.063503687, .693210802, .717487924, .025241708]};
  const gap = (pose: RigidPose) => Math.min(...wheel.map(s => solidGap(parts[0]!, pose, s.solid, null).gap));
  const sweep = (to: RigidPose) => {
    const motion = {from, to};
    return world.resolve([{id: "optimus-01", root: motion, links: {[toe]: motion}}]).agents.get("optimus-01")!;
  };
  expect(gap(from)).toBeCloseTo(.000626915, 7);
  expect(gap(interpolatePose({from, to: closing}, .1))).toBeLessThan(-.002);
  const hit = sweep(closing);
  expect(hit.fraction).toBe(0);
  expect(hit.contacts.some(c => c.a.link === toe && c.b.fixture === rack && c.b.node === wheel[0]!.node)).toBe(true);
  expect(sweep(opening).fraction).toBe(1);
  expect(gap(opening)).toBeGreaterThan(.0012);
});

for (const hz of [30, 32]) test(`the P50 cook clears the holding cabinet on the way to the dry pasta at ${hz} Hz`, async () => {
  const id = "chef-prep", cabinet = "fx_holding_cab_1", dt = 1 / hz;
  const dir = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  const read = (name: string) => Bun.file(new URL(name, dir));
  const rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
  thermal.initSync({module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const props = await MealProps.load(stations, async name =>
    (await loader.parseAsync(await read("meal/" + name + ".glb").arrayBuffer(), "")).scene);
  const kitchen = await fittedKitchen();
  // The cook's last accepted stance and the two waypoints actually issued by the cold service.
  const start = {x: 13.527028604, y: 5.355814095, yaw: -1.553803787};
  const oldTurn = {x: 13.413811897, y: 9.547524640, yaw: 0};
  const job = {id: "pasta-in", worker: id, phase: "collect", station: "pasta", progress: 0} as const;
  for (const original of [true, false]) {
    const contacts = new ServiceContacts(kitchen), cad = new KitchenCadFleet();
    const fleet = new CommissaryFleetController(room, "service");
    const batch = new KitchenMealService(stations, lab, "human", "minestrone");
    const cell = new MealWorkcell({scene: new Scene(), controller: fleet, cadFleet: cad, contacts, manifest: model}, stations, rigs, lab, props);
    cell.start("human", "minestrone", batch);
    fleet.robots = [];
    const packet = fleet.snapshot(), crew = cell["crew"];
    for (const staff of crew.ids()) crew.release(staff);
    batch.lots["dry-pasta"].at = "pasta";
    batch.assignments.set(id, job);
    props.update(batch);
    props.accept("dry-pasta", {p: [14.560326, 9.533988, .914375], q: [0, 0, 0, 1]});
    crew.dispatch({staff_id: id, seq: ++cell["commandSeq"], preset: "p50", at: start, goal: start, activity: "walk"});
    cell["people"] = crew.frames();
    if (original) crew.dispatch({staff_id: id, seq: ++cell["commandSeq"], goal: oldTurn,
      via: [{x: 12.763811897, y: oldTurn.y}], activity: "prep", gesture: "touch", free_hand: "tuck"});
    let refusals = 0, reached = false, closest = Infinity;
    for (let tick = 0; tick < 16 * hz; tick++) {
      if (!original) cell["direct"](cell["workers"](packet)[0]!, job);
      const motion = crew.propose(dt);
      contacts.resolve(cad, packet, packet, motion, () => {}, [], new Map(), dt, [], undefined,
        {pose: (staff, fraction) => crew.previewFraction(staff, fraction), physical: () => []});
      const accepted = contacts.last!.agents.get(id)!;
      crew.commitFraction(id, accepted.fraction);
      cell["people"] = crew.frames();
      if (accepted.contacts.some(h => h.a.link === "foot_R" && h.b.fixture === cabinet)) refusals++;
      for (const foot of ["foot_L", "foot_R"]) {
        for (const hit of contacts.world.gapsBetween({agent: id, link: foot}, {fixture: cabinet}, .65)) {
          closest = Math.min(closest, hit.gap_m);
        }
      }
      const root = cell["people"][0]!.root, dock = cell["docks"].get(id);
      if (dock && cell["staffAprons"].get(id)?.aligned && Math.hypot(root.x - dock[0], root.y - dock[1]) < .05) {
        expect(dock[0]).toBeCloseTo(14.064, 2);
        expect(dock[1]).toBeCloseTo(oldTurn.y, 2);
        expect(Math.cos(root.yaw)).toBeGreaterThan(Math.cos(.05));
        reached = true;
        break;
      }
      if (refusals > 30) break;
    }
    if (original) {
      expect(refusals).toBeGreaterThan(30);
      expect(closest).toBeGreaterThan(0);
      expect(closest).toBeLessThan(.002);
    } else {
      expect(refusals).toBe(0);
      expect(reached).toBe(true);
      expect(closest).toBeGreaterThan(.02);
    }
  }
}, 45_000);

test("the P95 cook turns clear of cabinet 1 and walks facing the dry pasta tool", async () => {
  const id = "chef-line", cabinet = "fx_holding_cab_1", yaw = 0;
  const kitchen = await fittedKitchen();
  const rigs = parseStaffManifest(await Bun.file(new URL("../static/kitchen/staff/staff_rig_manifest.json", import.meta.url)).json());
  const fixtures = room.service_static_aabbs!;
  const transit = new KitchenWalkMap(room.room_width_m, room.room_depth_m, fixtures, .66, 1.85, true);
  const facing = new KitchenWalkMap(room.room_width_m, room.room_depth_m, fixtures, .30, 1.85);
  // The mixed shift approaches this dry-pasta work stance from the west of cabinet 1.
  const from = {x: 10.504688142, y: 9.085580155, yaw: -2.555306943};
  const dock: FloorPoint = [14.063866153, 9.547618159], nominal: FloorPoint = [dock[0] - .65, dock[1]];
  expect(transit.clear(nominal, nominal)).toBe(false);
  const apron = rangeTurnApron(nominal, dock, yaw, transit, facing, STAFF_FACING_WALK_MAX_M - .02);
  expect(transit.clear(apron, apron)).toBe(true);
  expect(facing.clear(apron, dock)).toBe(true);
  const route = MealWorkcell.prototype["aislePath"]([from.x, from.y], apron, facing, transit, true);
  expect(route.at(-1)).toEqual(apron);
  for (const hz of [30, 32]) {
    const world = new ServiceContacts(kitchen).world, cook = new KitchenStaffCrew(rigs);
    cook.dispatch({staff_id: id, seq: 1, preset: "p95", at: from, goal: {x: apron[0], y: apron[1], yaw},
      via: route.slice(0, -1).map(([x, y]) => ({x, y})), activity: "walk"});
    world.registerAgent(staffAgentDef(id, cook.frames()[0]!.volumes));
    let facingSteps = 0, reached = false, closest = .6;
    for (let i = 0; i < 18 * hz; i++) {
      const next = cook.propose(1 / hz)[0]!;
      const accepted = world.resolve([staffProposal(next)]).agents.get(id)!;
      expect(accepted.fraction).toBe(1);
      cook.commitFraction(id, accepted.fraction);
      for (const foot of ["foot_L", "foot_R"]) {
        for (const hit of world.gapsBetween({agent: id, link: foot}, {fixture: cabinet}, .6)) {
          closest = Math.min(closest, hit.gap_m);
        }
      }
      const root = cook.frames()[0]!.root;
      if (facingSteps) {
        facingSteps++;
        expect(Math.cos(root.yaw - yaw)).toBeGreaterThan(Math.cos(.05));
        if (Math.hypot(root.x - dock[0], root.y - dock[1]) < .05) { reached = true; break; }
      } else if (Math.hypot(root.x - apron[0], root.y - apron[1]) < .05 && Math.cos(root.yaw - yaw) > Math.cos(.05)) {
        cook.dispatch({staff_id: id, seq: 2, goal: {x: dock[0], y: dock[1], yaw}, walk_facing_rad: yaw, activity: "walk"});
        facingSteps++;
      }
    }
    expect(reached).toBe(true);
    expect(facingSteps).toBeGreaterThan(hz);
    expect(closest).toBeGreaterThan(.08);
    expect(closest).toBeLessThan(.6);
  }
});

test("the fitted cabinet stops a P95 shoe when the dry pasta approach is aimed through its front corner", async () => {
  const id = "chef-line", cabinet = "fx_holding_cab_1";
  const rigs = parseStaffManifest(await Bun.file(new URL("../static/kitchen/staff/staff_rig_manifest.json", import.meta.url)).json());
  const kitchen = await fittedKitchen();
  // Reuse the ordinary stalled root. The original right shoe was 0.626 mm
  // from this steel face at [12.9942, 9.9399, 0.1447]. A fresh gait starts
  // clear there, then puts the same working shoe into the blocked approach.
  const from = {x: 12.751552447, y: 9.469507682, yaw: .966561950};
  // Deliberately send the cook across that same steel face with the full
  // walking rig and the workcell's fixed cabinet and hinged hardware.
  const goal = {x: 12.994231608, y: 10.12, yaw: from.yaw};
  const fleet = new CommissaryFleetController(room, "service"), cad = new KitchenCadFleet();
  fleet.robots = [];
  const packet = fleet.snapshot();
  for (const hz of [30, 32]) for (const refit of [false, true]) {
    const contacts = new ServiceContacts(kitchen), world = contacts.world, cook = new KitchenStaffCrew(rigs);
    const steel = world.fixtureSolids(cabinet).find(s => s.shape === 0)!;
    expect(steel.node).toBe("asset_nsf_holding_cabinet_mesh");
    cook.dispatch({staff_id: id, seq: 1, preset: "p95", at: from, goal, activity: "walk"});
    let stopped = 0, firstStrike = false, refusedTravel = 0;
    for (let i = 0; i < 3 * hz; i++) {
      const dt = 1 / hz, proposal = cook.propose(dt);
      contacts.resolve(cad, packet, packet, proposal, () => {}, [], new Map(), dt, [], undefined,
        refit ? {pose: (worker, f) => cook.previewFraction(worker, f), physical: () => []} : undefined);
      const step = contacts.last!.agents.get(id)!;
      cook.commitFraction(id, step.fraction);
      if (i === 0) {
        expect(step.fraction).toBe(1);
        const initial = world.gapsBetween({agent: id, link: "foot_R"}, {fixture: cabinet}, .6);
        expect(initial.length).toBeGreaterThan(0);
        expect(Math.min(...initial.map(c => c.gap_m))).toBeGreaterThan(.01);
      }
      const blocked = step.contacts.find(c => c.a.link === "foot_R" && c.b.fixture === cabinet &&
        c.b.node === "asset_nsf_holding_cabinet_mesh");
      if (!blocked) continue;
      if (!firstStrike) {
        const foot = world.gapsBetween({agent: id, link: "foot_R"}, {fixture: cabinet, shape: blocked.b.shape}, .02);
        expect(foot).toHaveLength(1);
        expect(foot[0]!.gap_m).toBeGreaterThan(0);
        expect(step.fraction).toBeGreaterThan(0);
        expect(step.fraction).toBeLessThan(1);
        firstStrike = true;
      }
      if (step.fraction === 0) {
        const {from, to} = proposal[0]!, root = cook.frames()[0]!.root;
        expect(root).toEqual(from);
        refusedTravel += Math.hypot(to.x - from.x, to.y - from.y);
        stopped++;
      }
    }
    expect(firstStrike).toBe(true);
    expect(stopped).toBeGreaterThan(hz);
    expect(refusedTravel).toBeGreaterThan(.1);
    expect(cook.frames()[0]!.root.y).toBeLessThan(goal.y - .2);
    const shoe = cook.frames()[0]!.volumes.find(v => v.capsule_id === "foot_R")!;
    const drawnGap = solidGap({kind: "capsule", a: shoe.p0, b: shoe.p1, r: shoe.radius_m}, null, steel.solid, null).gap;
    const measured = world.gapsBetween({agent: id, link: "foot_R"}, {fixture: cabinet, shape: steel.shape}, .02);
    expect(measured).toHaveLength(1);
    expect(measured[0]!.gap_m).toBeCloseTo(drawnGap, 7);
    // Removing the production re-fit admits the linear sweep's root fraction
    // even when its nonlinear gait would put the right toe inside the cabinet.
    if (refit) expect(drawnGap).toBeGreaterThan(.0015);
    else expect(drawnGap).toBeLessThan(-.0005);
  }
});

test("the empty P95 cook clears the holding cabinet on the way to collect broth", async () => {
  const rigs = parseStaffManifest(await Bun.file(new URL("../static/kitchen/staff/staff_rig_manifest.json", import.meta.url)).json());
  const kitchen = await fittedKitchen(), id = "chef-line";
  // The mixed storage shift has just put the pasta on the pass. The cook is standing
  // between the warmers and the ovens when the broth job acquires him.
  const from = {x: 13.896017478, y: 10.038757954, yaw: 1.733333333};
  const goal: FloorPoint = [13.376, 7.803], boxes = room.service_static_aabbs!;
  const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, boxes, .43, 1.85);
  const route = combiDepartureRoute(boxes, [from.x, from.y], goal, (a, b) => walk.route(a, b))!;
  const warmer = boxes.find(b => b.id === "holding-cab-1")!;
  const clear = route.find(p => p[1] < warmer.min_m[1] - .40)!;
  const follow = (path: FloorPoint[]) => {
    const world = new ServiceContacts(kitchen).world, cook = new KitchenStaffCrew(rigs);
    cook.dispatch({staff_id: id, seq: 1, preset: "p95", at: from, goal: from, activity: "walk"});
    world.registerAgent(staffAgentDef(id, cook.frames()[0]!.volumes));
    cook.dispatch({staff_id: id, seq: 2, goal: {x: goal[0], y: goal[1], yaw: 0},
      via: path.slice(0, -1).map(([x, y]) => ({x, y})), activity: "walk"});
    let first: typeof from | undefined, least = 1, bodyClearance = Infinity, footClearance = Infinity;
    for (let i = 0; i < 180; i++) {
      const proposal = cook.propose(1 / 30)[0]!;
      const accepted = world.resolve([staffProposal(proposal)]).agents.get(id)!;
      least = Math.min(least, accepted.fraction);
      for (const hit of world.gapsBetween({agent: id}, {fixture: "fx_holding_cab_1"}, .60)) {
        bodyClearance = Math.min(bodyClearance, hit.gap_m);
        if (hit.a.link?.startsWith("foot")) footClearance = Math.min(footClearance, hit.gap_m);
      }
      if (!first && accepted.contacts.some(c => c.a.link === "foot_L" && c.b.fixture === "fx_holding_cab_1")) {
        first = proposal.from;
      }
      cook.commitFraction(id, accepted.fraction);
    }
    const end = cook.frames()[0]!.root;
    return {first, least, bodyClearance, footClearance, miss: Math.hypot(end.x - goal[0], end.y - goal[1])};
  };
  const faceCabinet = follow([[clear[0], from.y], ...route]);
  expect(faceCabinet.first?.x).toBeCloseTo(13.82101748, 6);
  expect(faceCabinet.first?.yaw).toBeCloseTo(2.93333333, 6);
  expect(faceCabinet.least).toBe(0);
  expect(faceCabinet.miss).toBeGreaterThan(2.2);
  const depart = follow(route);
  expect(depart.first).toBeUndefined();
  expect(depart.least).toBe(1);
  expect(depart.bodyClearance).toBeCloseTo(.1487, 3);
  expect(depart.footClearance).toBeCloseTo(.2604, 3);
  expect(depart.miss).toBeLessThan(.035);
}, 30_000);

const idleCamera = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};

function afterBoardTransfer() {
  const yaw = -2.973178505;
  const fleet = new CommissaryFleetController(room, "service");
  fleet.startServiceShift("hybrid");
  const r = fleet.robots.find(robot => robot.archetype_id === "optimus")!;
  fleet.robots = [r];
  // Settled encoders after the storage-start board transfer, before giving way to the prep cook.
  r.pose = {t: [9.075173481, 5.886431975, 0], q: quatFromRpy(0, 0, yaw)};
  r.yaw_rad = yaw;
  r.joints.mech_clock_s = 87.65549989035;
  r.joints.gait_phase = 550.755749004529;
  r.joints.leg_angles_rad = {
    "left.hip.yaw": .456284079, "left.hip.roll": -.013174550, "left.hip.pitch": .471313763,
    "left.knee": -.457881841, "left.ankle.pitch": -.013431824, "left.ankle.roll": .013174555,
    "right.hip.yaw": -.119143427, "right.hip.roll": -.054736361, "right.hip.pitch": .092579794,
    "right.knee": -.545772539, "right.ankle.pitch": .453193143, "right.ankle.roll": .054736374,
  };
  return {fleet, r};
}

test("the empty Optimus reaches its yielding bay from the raw encoders without crossing its feet", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const contacts = new ServiceContacts(await fittedKitchen()), cad = new KitchenCadFleet();
  const sample = afterBoardTransfer(), measured = new KitchenCadFleet();
  measured.sync(sample.fleet.snapshot().robots, sample.r.id, null, false);
  const links = measured.visuals.get(sample.r.id)!.posed;
  const ankle = links.find(p => p.link.name === "left.ankle.roll")!, toe = links.find(p => p.link.name === "right.toe")!;
  const housing = bodyLinkShapes(ankle.link)[0]!, shoe = bodyLinkShapes(toe.link)[0]!;
  const footGap = (packet: ReturnType<typeof sample.fleet.snapshot>) => {
    measured.sync(packet.robots, sample.r.id, null, false);
    measured.group.updateMatrixWorld(true);
    return solidGap(housing, poseFromThreeMatrix(ankle.node.matrixWorld), shoe, poseFromThreeMatrix(toe.node.matrixWorld)).gap;
  };
  // Recorded from the fixed-heading route at 3fb53408. Replay the actual
  // encoder proposals which first crossed the ankle, then pressed into it.
  type RecordedFrame = Pick<ReturnType<typeof sample.fleet.snapshot>["robots"][number], "pose_blender_m"|"velocity"|"joints">;
  const strokes: {tick:number;fraction:number;from:RecordedFrame;to:RecordedFrame}[] =
    await Bun.file(new URL("./kitchen/testdata/optimus-yield-foot-sweep.json", import.meta.url)).json();
  expect(strokes.map(s=>s.tick)).toEqual([123,126]);
  const restore = (frame: RecordedFrame) => {
    const packet = sample.fleet.snapshot(), robot = packet.robots[0]!;
    robot.pose_blender_m = frame.pose_blender_m;
    robot.velocity = frame.velocity;
    robot.joints = {...robot.joints, ...frame.joints};
    return packet;
  };
  for (const stroke of strokes) {
    const from = restore(stroke.from), to = restore(stroke.to);
    expect(footGap(from)).toBeGreaterThanOrEqual(0);
    expect(footGap(to)).toBeLessThan(-.002);
    contacts.reset();
    contacts.patrol(cad, from, to);
    const hit = contacts.last!.agents.get(sample.r.id)!;
    const contact = hit.contacts.find(({a,b}) => a.agent === sample.r.id && b.agent === sample.r.id && a.shape === 0 && b.shape === 0 &&
      ((a.link === ankle.link.name && b.link === toe.link.name) || (b.link === ankle.link.name && a.link === toe.link.name)));
    expect(contact?.committed_gap_m).toBeGreaterThanOrEqual(0);
    if (stroke.fraction === 0) expect(hit.fraction).toBe(0);
    else expect(hit.fraction).toBeCloseTo(stroke.fraction,3);
  }
  const drive = (keepHeading: boolean) => {
    contacts.reset();
    const {fleet, r} = afterBoardTransfer();
    fleet.setTaskPath(r.id, [[9.35, 4.65, 0]], "Give way to chef-prep",
      {yaw: keepHeading ? r.yaw_rad : undefined, toleranceM: SEPARATION_DOCK_M});
    let selfStops = 0, minAcceptedGap = Infinity, peakEffort = 0, ticks = 0;
    fleet.setMotionAcceptance((from, to) => {
      const admitted = contacts.patrol(cad, from, to), step = contacts.last!.agents.get(r.id)!;
      const self = step.contacts.filter(c => c.a.agent === r.id && c.b.agent === r.id);
      if (step.fraction < 1 && self.length) selfStops++;
      return admitted;
    }, {coldRoomDoors: true});
    while (ticks < 210 && !fleet.isTaskDocked(r.id)) {
      const packet = fleet.step(1 / 30, idleCamera);
      minAcceptedGap = Math.min(minAcceptedGap, footGap(packet));
      for (const a of packet.robots[0]!.mechanics.actuators) {
        const ratio = "force_n" in a ? a.force_n / a.max_force_n : a.torque_nm / a.max_torque_nm;
        peakEffort = Math.max(peakEffort, Math.abs(ratio));
      }
      ticks++;
    }
    expect(fleet.snapshot().engine_backend).toBe("rust-wasm-delassus-frob-lie");
    expect(peakEffort).toBeGreaterThan(0);
    expect(peakEffort).toBeLessThanOrEqual(1 + 1e-9);
    return {docked: fleet.isTaskDocked(r.id), selfStops, minAcceptedGap,
      ticks, miss: Math.hypot(r.pose.t[0] - 9.35, r.pose.t[1] - 4.65)};
  };
  for (const keepHeading of [true,false]) {
    const result = drive(keepHeading);
    expect(result.docked).toBe(true);
    expect(result.selfStops).toBe(0);
    expect(result.minAcceptedGap).toBeGreaterThan(.08);
    expect(result.ticks).toBeLessThan(keepHeading ? 210 : 120);
    expect(result.miss).toBeLessThan(SEPARATION_DOCK_M);
  }
}, 30_000);

test("the unloaded humanoid reaches the pasta pickup apron before facing the pan", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {fleet, r} = afterBoardTransfer();
  const contacts = new ServiceContacts(await fittedKitchen()), cad = new KitchenCadFleet();
  let selfContacts = 0;
  fleet.setMotionAcceptance((from, to) => {
    const admitted = contacts.patrol(cad, from, to), step = contacts.last!.agents.get(r.id)!;
    if (step.fraction < 1 && step.contacts.some(c => c.a.agent === r.id && c.b.agent === r.id)) selfContacts++;
    return admitted;
  }, {coldRoomDoors: true});
  fleet.setTaskPath(r.id, [[9.35, 4.65, 0]], "Give way to the prep cook", {toleranceM: SEPARATION_DOCK_M});
  for (let i = 0; i < 160 && !fleet.isTaskDocked(r.id); i++) fleet.step(1 / 30, idleCamera);
  expect(fleet.isTaskDocked(r.id)).toBe(true);
  // Unobstructed south aisle from the real bay to the mixed shift's measured pan stance.
  const goal: FloorPoint = [13.885539443, 8.633], apron: FloorPoint = [goal[0] - .65, goal[1]];
  const map = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.service_static_aabbs!, .55, 1.85);
  const via = map.route([r.pose.t[0], r.pose.t[1]], apron);
  expect(via.at(-1)).toEqual(apron);
  fleet.setTaskPath(r.id, [...via, goal].map(([x, y]) => [x, y, 0]), "Collect pasta pan",
    {yaw: 0, toleranceM: .008, faceDockOnApproach: "at-apron"});
  let entry: {distance: number; yaw: number} | undefined;
  for (let i = 0; i < 700 && !fleet.isTaskDocked(r.id); i++) {
    fleet.step(1 / 30, idleCamera);
    if (!entry && r.active_path_idx === via.length) {
      entry = {distance: Math.hypot(r.pose.t[0] - apron[0], r.pose.t[1] - apron[1]), yaw: r.yaw_rad};
    }
  }
  expect(selfContacts).toBe(0);
  expect(entry).toBeDefined();
  expect(entry!.distance).toBeLessThan(.035);
  expect(Math.abs(entry!.yaw)).toBeLessThan(.045);
  expect(fleet.isTaskDocked(r.id)).toBe(true);
  expect(Math.hypot(r.pose.t[0] - goal[0], r.pose.t[1] - goal[1])).toBeLessThan(.008);
  expect(Math.abs(r.yaw_rad)).toBeLessThan(.035);
}, 30_000);

test("a loaded carrier with a required approach heading still faces its dock before the apron", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {fleet, r} = afterBoardTransfer();
  const [x, y] = r.pose.t;
  fleet.setPayload(r.id, 5, [.34, 0, .9]);
  fleet.setTaskPath(r.id, [[x, y + .8, 0], [x + .65, y + .8, 0]], "Approach with tray",
    {yaw: 0, toleranceM: .008, faceDockOnApproach: true});
  const packet = fleet.step(1 / 30, idleCamera).robots[0]!;
  expect(packet.raw_subgoal_blender_m!.yaw).toBe(0);
  expect(packet.raw_subgoal_blender_m!.y).toBeCloseTo(y + .8, 8);
  expect(packet.payload!.mass_kg).toBe(5);
});

test("Optimus parks its whole chassis outside the serving cook's turn to the ladle rack", () => {
  const stations = mealStations(model.fixtures);
  const aisles = servingPassAisles(room.static_aabbs, stations.pass.fixture, stations.board.fixture)!;
  const robot = ARCHETYPE_CATALOG.optimus!;
  const radius = robot.collision_radius_m, tolerance = .24;
  const parked: FloorPoint = [7.181489275, 14.227684769];
  const bay = aisles.robotWaitingBay(parked, robot, tolerance)!;
  const route = aisles.rackRoute([5.4, 15.18], [4.573, 13.0406])!;
  const turnX = Math.max(...route.map(([x]) => x));
  expect(Math.abs(parked[0] - turnX)).toBeLessThan(radius);
  expect(bay[0] - radius - tolerance - turnX).toBeGreaterThan(.66);
  const reach = trafficChassisFootprint(0, robot).turnRadius + COOK_SWING_CLEARANCE_M;
  expect(bay[0] - tolerance - reach - turnX).toBeGreaterThan(.66);
  const map = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, radius, robot.height_m);
  expect(map.clear(parked, bay)).toBe(true);
  expect(aisles.robotWaitingBay(bay, robot, tolerance)).toBeUndefined();
  expect(aisles.robotWaitingBay([6.95, 1.55], robot, tolerance)).toBeUndefined();
});

test("a P95 walk keeps its full turning radius through both surveyed prep-table aisles", () => {
  const radius = .66, map = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, radius, 1.85, true);
  for (const index of [2, 4]) {
    const south = room.static_aabbs.find(b => b.id === "preptable-prep-" + index)!;
    const north = room.static_aabbs.find(b => b.id === "preptable-prep-" + (index + 2))!;
    const y = (south.max_m[1] + north.min_m[1]) / 2;
    const from: FloorPoint = [south.max_m[0] + radius + .15, y + .34], to: FloorPoint = [2, y];
    expect(north.min_m[1] - south.max_m[1] - 2 * radius).toBeCloseTo(.052, 6);
    expect(map.clear(from, to)).toBe(false);
    const path = map.route(from, to);
    expect(path.at(-1)).toEqual(to);
    let p = from;
    for (const next of path) {
      expect(map.clear(p, next)).toBe(true);
      p = next;
    }
    const outside: FloorPoint = [to[0], y + .030];
    expect(map.clear(outside, outside)).toBe(false);
  }
});

for (const [radius, height] of [[0.27, 1.60], [0.32, 1.74]] as const) {
  test(`the actual food stations are connected with ${radius} m clearance`, () => {
    const map = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, radius, height);
    for (const [from, start] of docks) {
      for (const [to, end] of docks) {
        const path = map.route(start.approach, end.approach);
        expect(path.length, `${from} → ${to}`).toBeGreaterThan(0);
        let at = start.approach;
        for (const next of path) {
          expect(map.clear(at, next)).toBe(true);
          at = next;
        }
        expect(at).toEqual(end.approach);
      }
    }
    expect(map.route([1, 2], docks[0]![1].approach)).toEqual([]); // Inside the walk-in shell.
  });
}

test("the loaded Optimus turns between the prep tables before docking at the pasta pass", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const stations = mealStations(model.fixtures);
  const aisles = servingPassAisles(room.static_aabbs, stations.pass.fixture, stations.board.fixture)!;
  const table = room.static_aabbs.find(box => box.id === stations.pass.fixture)!;
  // Accepted chassis and payload centre from the stalled cold browser shift.
  const stance: FloorPoint = [5.881461723, 13.157620754], yaw = 2.342818861;
  const dock: FloorPoint = [5.891, 13.221500006], centre = aisles.backFromRack(dock)!;
  expect(centre[1]).toBeLessThan(dock[1]);

  function drive(route: FloorPoint[]) {
    const fleet = new CommissaryFleetController(room, "service");
    const robot = fleet.robots.find(r => r.archetype_id === "optimus")!;
    robot.pose = {t: [...stance, -.018], q: quatFromRpy(0, 0, yaw)};
    robot.yaw_rad = yaw;
    fleet.setPayload(robot.id, 2.610408291, [.682886790, .188448619, 1.058757078]);
    fleet.setTaskPath(robot.id, route.map(([x, y]) => [x, y, 0]), "Deliver pasta",
      {yaw: stations.pass.yaw, toleranceM: .008, faceDockOnApproach: "at-apron"});
    let packet = fleet.snapshot();
    for (let tick = 0; tick < 300 && !fleet.isTaskDocked(robot.id); tick++) packet = fleet.step(1/30, idleCamera);
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    return {robot, arrived: fleet.isTaskDocked(robot.id)};
  }
  const stuck = drive([dock]);
  expect(stuck.arrived).toBe(false);
  expect(stuck.robot.mechanics.contact.bumper_force_n).toBeGreaterThan(300);
  expect(stuck.robot.contact_point_world_m?.[1]).toBeCloseTo(table.min_m[1], 3);
  const turned = drive([centre, dock]);
  expect(turned.arrived).toBe(true);
  expect(turned.robot.mechanics.contact.bumper_force_n).toBe(0);
  expect(Math.hypot(turned.robot.pose.t[0] - dock[0], turned.robot.pose.t[1] - dock[1])).toBeLessThan(.008);
});

test("a cook brings the pasta hotel to the pass without swinging it into the processor or a serving bowl (pasta-pass stall)", async () => {
  // A cooks-only shift (factor seed 2) stalled here: the cook walked on to the point 0.65 m behind the dock, the
  // hotel met the food processor on the opposite prep table, and after backing off it the cook stood at the dock and
  // turned the hotel into a serving bowl, where every step was refused. Root and hotel pose recorded at 1556.8 s.
  const directory = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  thermal.initSync({module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", directory)).arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const rigs = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", directory)).json());
  const kitchen = await fittedKitchen();
  const root = {x: 6.5026, y: 13.0505, yaw: 3.0923};
  const hotel: RigidPose = {p: [5.882062687, 13.212285871, .983889286], q: [0, 0, .999696302, .024643541]};
  const grip = composePose(invertPose(planarPose(root.x, root.y, root.yaw)), hotel);
  for (const [preset, hz] of [["p50", 30], ["p95", 32]] as const) {
    const batch = new KitchenMealService(stations, lab, "human", "minestrone", "storage");
    const props = await MealProps.load(stations, async id => (await loader.parseAsync(
      await Bun.file(new URL("meal/" + id + ".glb", directory)).arrayBuffer(), "")).scene);
    props.update(batch);
    const contacts = new ServiceContacts(kitchen), world = contacts.world;
    const cell = new MealWorkcell({scene: kitchen, manifest: model, controller: new CommissaryFleetController(room, "service"),
      cadFleet: new KitchenCadFleet(), contacts}, stations, rigs, lab, props);
    cell.start("human", "minestrone", batch);
    const bowls = props.physical(batch).filter(p => p.id.startsWith("service-bowl-"));
    expect(bowls.length).toBeGreaterThan(1);
    for (const bowl of bowls) {
      world.registerAgent(vesselAgentDef(bowl.id, [0, 0, 0], visibleSolids(bowl.mesh)));
      world.detachVessel(bowl.id, kitchenLocalPoseFromThreeMatrix(bowl.mesh.matrixWorld));
    }
    const id = "chef-prep", crew = cell["crew"], job = {id: "pasta-pass", phase: "deliver", worker: id, station: "pass", progress: 0} as const;
    for (const staff of crew.frames()) crew.release(staff.staff_id);
    const load = {id: "pasta-pan", mass_kg: 2.6104, size_m: [.33, .53, .15] as [number, number, number]};
    crew.dispatch({staff_id: id, seq: 1, preset, at: root, goal: root, activity: "carry", carry_hand: "both", load});
    cell["commandSeq"] = 1;
    cell["people"] = crew.frames();
    batch.assignments.clear();
    batch.assignments.set(id, job);
    Object.assign(batch.lots["pasta-pan"], {at: "pasta", kg: 1.790408291, holder: id});
    world.registerAgent(staffAgentDef(id, crew.frames()[0]!.volumes));
    world.registerAgent(vesselAgentDef("pasta-pan", [0, 0, 0], visibleSolids(props.cargo.get("pasta-pan")!)));
    const dock = {x: 5.591, y: 13.3615, yaw: stations.pass.yaw}, dt = 1 / hz;
    let refused = 0, arrived = false;
    for (let i = 0; i < 14 * hz && !arrived; i++) {
      const at = crew.frames()[0]!.root;
      cell["direct"]({id, role: "cook", position: [at.x, at.y]}, job);
      const next = crew.propose(dt)[0]!, held = (r: StaffRoot) => composePose(planarPose(r.x, r.y, r.yaw), grip);
      const accepted = world.resolve([{...staffProposal(next),
        carried: {"pasta-pan": {from: held(next.from), to: held(next.to)}}}]).agents.get(id)!;
      if (accepted.fraction < .98) refused++;
      crew.commitFraction(id, accepted.fraction);
      cell["people"] = crew.frames();
      const now = crew.frames()[0]!.root;
      arrived = Math.hypot(now.x - dock.x, now.y - dock.y) < .1 && Math.cos(now.yaw - dock.yaw) > Math.cos(.05);
    }
    expect([preset, refused]).toEqual([preset, 0]);
    expect(arrived).toBe(true);
  }
}, 60_000);

test("the P95 cook brings the ladle from its rack to the hotels without a shoe under the opposite prep table (serve stall)", async () => {
  // A mixed shift (factor seed 8) stalled here: the cook walked on to the point 0.65 m behind the stance, a shoe landed
  // under the opposite prep table, and lifting it met the table's rail on every later step. The root, the raised
  // ladle and the stroke over the pasta hotel are the ones recorded at 5228.6 to 5228.8 s.
  const directory = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  thermal.initSync({module: await Bun.file(new URL("thermal/fs_kitchen_engine_bg.wasm", directory)).arrayBuffer()});
  const lab = measureKitchenLab(thermal), stations = mealStations(model.fixtures);
  const rigs = parseStaffManifest(await Bun.file(new URL("staff/staff_rig_manifest.json", directory)).json());
  const props = await MealProps.load(stations, async id => (await loader.parseAsync(
    await Bun.file(new URL("meal/" + id + ".glb", directory)).arrayBuffer(), "")).scene);
  const kitchen = await fittedKitchen(), hz = 30;
  // Where the shoe lands depends on the walking speed, here that shift's, and on the gait phase at the turn. The
  // recorded place comes first, then two more 40 mm apart along the rack.
  setScenarioWalkSpeed(.9788283468585773);
  try { for (const along of [0, .04, .08]) {
    const root = {x: 4.2964 - along, y: 13.4115, yaw: Math.PI / 2};
    const batch = new KitchenMealService(stations, lab, "human", "minestrone", "storage");
    props.update(batch);
    const contacts = new ServiceContacts(kitchen), world = contacts.world;
    const cell = new MealWorkcell({scene: kitchen, manifest: model, controller: new CommissaryFleetController(room, "service"),
      cadFleet: new KitchenCadFleet(), contacts}, stations, rigs, lab, props);
    cell.start("human", "minestrone", batch);
    const id = "chef-line", crew = cell["crew"], dt = 1 / hz;
    const job = {id: "serve", phase: "collect", worker: id, station: "pass", progress: 0} as const;
    for (const staff of crew.frames()) crew.release(staff.staff_id);
    crew.dispatch({staff_id: id, seq: 1, preset: "p95", at: root, goal: root, activity: "prep", gesture: "touch", carry_hand: "right",
      work_point: {x: 4.281, y: 13.9906, z: 1.251}});
    for (let i = 0; i < 2 * hz; i++) crew.step(dt);
    cell["commandSeq"] = 1;
    cell["people"] = crew.frames();
    batch.assignments.clear();
    batch.assignments.set(id, job);
    const ladle = props.tools["slots"]["service-ladle"];
    ladle.hold = {worker: id, job: "serve", step: "over-pan", component: "pasta", ordinal: 0, contactAt: -Infinity,
      command: {phase: "service-ladle/over-pan/pasta/0", gesture: "touch", revision: 0, at: 0,
        target: new Vector3(5.7509, 1.251, -13.7306), stancePoint: new Vector3(5.6509, .915, -14.0617)}};
    world.registerAgent(staffAgentDef(id, crew.frames()[0]!.volumes));
    let refused = 0, travelled = 0, stance: StaffRoot | undefined, at: StaffRoot = root;
    for (let i = 0; i < 14 * hz; i++) {
      ladle.hold!.frame = crew.frames()[0]!;
      cell["direct"]({id, role: "cook", position: [at.x, at.y]}, job);
      stance = crew["members"].get(id)!.dispatch.goal as StaffRoot;
      const next = crew.propose(dt)[0]!, accepted = world.resolve([staffProposal(next)]).agents.get(id)!;
      if (accepted.fraction < .98) refused++;
      crew.commitFraction(id, accepted.fraction);
      cell["people"] = crew.frames();
      const now = crew.frames()[0]!.root;
      travelled += Math.hypot(now.x - at.x, now.y - at.y);
      at = now;
      if (travelled > 1 && Math.hypot(at.x - stance.x, at.y - stance.y) < .05 && Math.cos(at.yaw - stance.yaw) > Math.cos(.05)) break;
    }
    expect([along, refused]).toEqual([along, 0]);
    expect(Math.hypot(at.x - stance!.x, at.y - stance!.y)).toBeLessThan(.05);
    expect(at.x).toBeGreaterThan(5.3);
  } } finally { setScenarioWalkSpeed(); }
}, 60_000);

test("the washed tray backs down the prep aisle without pivoting into the parked ladle", async () => {
  const {props, batch} = await storageWorkcell();
  props.update(batch);
  const ladle = props.physical(batch).find(p => p.id === "service-ladle")?.mesh;
  if (!ladle) throw new Error("The fitted service ladle is missing from the prep counter");
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent(vesselAgentDef("service-ladle", [0, 0, 0], visibleSolids(ladle)));
  world.detachVessel("service-ladle", kitchenLocalPoseFromThreeMatrix(ladle.matrixWorld));
  world.registerAgent(vesselAgentDef("produce", [0, 0, 0], visibleSolids(props.cargo.get("produce")!)));
  const sweep = (from: RigidPose, to: RigidPose) => {
    world.setAgentPose("produce", from, {body: from});
    const root = {from, to};
    return world.resolve([{id: "produce", root, links: {body: root}}]).agents.get("produce")!;
  };
  // The 30 Hz yield to the prep cook. Replay the rejected swing against
  // the actual ladle, then translate the same grip down the reserved aisle.
  const at: RigidPose = {p: [4.381070296, 13.774057457, 1.023227033],
    q: [.017094717, -.022801758, .378750465, .925059963]};
  const hit = sweep(at, {p: [4.333227145, 13.799465777, 1.027786692],
    q: [.016935161, -.020201687, .416450299, .908776232]});
  expect(hit.fraction).toBe(0);
  expect(hit.contacts.some(c => c.a.shape === 2 && c.b.fixture === "vessel:service-ladle" && c.b.shape === 1)).toBe(true);
  const offset = composePose(invertPose(planarPose(4.037874479, 13.202254197, .804033231)), at);
  const start: FloorPoint = [4.053071887, 13.051254999], bay: FloorPoint = [7.55, 13.15], yaw = 3.140237525;
  const tray = ([x, y]: FloorPoint) => composePose(planarPose(x, y, yaw), offset);
  const floor = (walls: KitchenAabb[]) => new KitchenWalkMap(room.room_width_m, room.room_depth_m, walls, .30, 1.85);
  const walls = room.service_static_aabbs!;
  const retreat = (map: KitchenWalkMap, end = bay, facing = yaw) =>
    backOutWithLoad(start, end, facing, ARCHETYPE_CATALOG.optimus!, .895694279, map, SEPARATION_DOCK_M);
  const aisle = floor(walls);
  expect(retreat(aisle)).toBe(true);
  expect(sweep(tray(start), tray(bay)).fraction).toBe(1);
  expect(retreat(floor([]))).toBe(false);
  expect(retreat(aisle, bay, yaw + Math.PI)).toBe(false);
  expect(retreat(aisle, [7.55, 13.45])).toBe(false);
  expect(retreat(floor([...walls, {id: "cart", min_m: [5, 13, 0], max_m: [5.5, 13.2, 1]}]))).toBe(false);
});

test("the loaded Optimus recovers its turning room after yielding beside the prep board", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const body = ARCHETYPE_CATALOG.optimus!, dockYaw = Math.PI / 2;
  const walls = room.service_static_aabbs!;
  const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, walls, .30, 1.85);
  const dock: FloorPoint = [1.895, 13.243539443], nominal: FloorPoint = [dock[0], dock[1] - .65];
  const apron = robotDockApron(nominal, dock, dockYaw, body, walk)!;
  const radius = Math.hypot(body.hull_half_len_m, body.hull_half_wid_m) + .035;
  const pivot = {halfX: radius, halfY: radius};
  expect(walk.clear(nominal, nominal, pivot)).toBe(false);
  expect(walk.clear(dock, dock, pivot)).toBe(false);
  expect(walk.clear(apron, apron, pivot)).toBe(true);
  expect(walk.clear(apron, dock, dockedChassisFootprint(dockYaw, body, 0))).toBe(true);
  const closed = new KitchenWalkMap(room.room_width_m, room.room_depth_m, [...walls, {
    id: "parked-cart", min_m: [1.64, 12.99, 0], max_m: [2.15, 13.13, .85],
  }], .30, 1.85);
  expect(robotDockApron(nominal, dock, dockYaw, body, closed)).toBeUndefined();
  function deliver(route: FloorPoint[]) {
    const fleet = new CommissaryFleetController(room, "service");
    const robot = fleet.robots.find(r => r.archetype_id === "optimus")!;
    // Accepted 30 Hz handoff after the cook cleared the aisle at t193.5.
    const yaw = 3.073068638;
    robot.pose = {t: [1.992865711, 13.338749108, 0], q: quatFromRpy(0, 0, yaw)};
    robot.yaw_rad = yaw;
    fleet.setPayload(robot.id, 2.224613720, [.648656880, .122378985, 1.015779086]);
    fleet.setTaskPath(robot.id, route.map(([x, y]) => [x, y, 0]), "Deliver washed vegetables",
      {yaw: dockYaw, toleranceM: .008, faceDockOnApproach: "at-apron"});
    for (let tick = 0; tick < 360 && !fleet.isTaskDocked(robot.id); tick++) fleet.step(1 / 30, idleCamera);
    return {arrived: fleet.isTaskDocked(robot.id), bumper: robot.mechanics.contact.bumper_force_n,
      error: Math.hypot(robot.pose.t[0] - dock[0], robot.pose.t[1] - dock[1])};
  }
  const jam = deliver([dock]), seated = deliver([apron, dock]);
  expect(jam.arrived).toBe(false);
  expect(jam.bumper).toBeGreaterThan(300);
  expect(jam.error).toBeGreaterThan(.07);
  expect(seated.arrived).toBe(true);
  expect(seated.bumper).toBe(0);
  expect(seated.error).toBeLessThan(.008);
});

test("the released Optimus steps away from the pass without driving its back into the opposite prep table", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const walls = room.service_static_aabbs!;
  const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, walls, .30, 1.85);
  const opposite = walls.find(box => box.id === "preptable-prep-2")!;
  // Final accepted base at the raw pasta GN deposit, before opening the hand.
  const stance: [number, number] = [5.888204064, 13.214096512], yaw = 1.580382940;
  const body = ARCHETYPE_CATALOG.optimus!, chassis = dockedChassisFootprint(yaw, body);
  const original = walk.retreat(stance, stance, yaw, [])!, fitted = walk.retreat(stance, stance, yaw, [], chassis)!;
  expect(walk.clear(stance, original)).toBe(true);
  expect(walk.clear(stance, original, chassis)).toBe(false);
  expect(walk.clear(stance, fitted, chassis)).toBe(true);
  expect(fitted[1] - opposite.max_m[1]).toBeGreaterThan(chassis.halfY);
  expect(stance[1] - fitted[1]).toBeGreaterThan(.29);
  expect(Math.hypot(fitted[0] - stance[0], fitted[1] - stance[1])).toBeGreaterThan(.44);
  const idle = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};
  function drive(goal: [number, number]) {
    const fleet = new CommissaryFleetController(room, "service");
    const robot = fleet.robots.find(r => r.archetype_id === "optimus")!;
    robot.pose.t = [...stance, 0];
    robot.yaw_rad = yaw;
    robot.pose.q = quatFromRpy(0, 0, yaw);
    fleet.setTaskPath(robot.id, [[...goal, 0]], "Clear the work surface", {yaw, toleranceM: .035});
    let packet = fleet.snapshot(), peakBumperN = 0;
    for (let i = 0; i < 360; i++) {
      packet = fleet.step(1 / 30, idle);
      const r = packet.robots.find(r => r.id === robot.id)!;
      peakBumperN = Math.max(peakBumperN, r.mechanics.contact.bumper_force_n);
    }
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    const {x, y} = packet.robots.find(r => r.id === robot.id)!.pose_blender_m;
    return {docked: fleet.isTaskDocked(robot.id), y, missM: Math.hypot(x - goal[0], y - goal[1]), peakBumperN};
  }
  const blocked = drive(original), clear = drive(fitted);
  expect(blocked.docked).toBe(false);
  expect(blocked.peakBumperN).toBeGreaterThan(100);
  expect(blocked.missM).toBeGreaterThan(.065);
  expect(blocked.y - opposite.max_m[1]).toBeCloseTo(body.hull_half_len_m, 2);
  expect(clear.docked).toBe(true);
  expect(clear.missM).toBeLessThan(.035);
  expect(clear.peakBumperN).toBe(0);
});

test("a ladle handle raised from the pasta and soup hotels clears the P95 chest at the chosen standing position", async () => {
  const dir = new URL("../static/kitchen/", import.meta.url);
  const file = (name: string) => Bun.file(new URL(name, dir));
  thermal.initSync({module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
  const rigs = parseStaffManifest(await file("staff/staff_rig_manifest.json").json());
  const stations = mealStations(model.fixtures), lab = measureKitchenLab(thermal), loader = new GLTFLoader();
  const props = await MealProps.load(stations, async name =>
    (await loader.parseAsync(await file(`meal/${name}.glb`).arrayBuffer(), "")).scene);
  const cell = new MealWorkcell({
    scene: new Scene(), controller: new CommissaryFleetController(room, "service"), manifest: model,
    cadFleet: new KitchenCadFleet(), contacts: new ServiceContacts(await fittedKitchen()),
  }, stations, rigs, lab, props);
  const batch = new KitchenMealService(stations, lab, "prep-relief", "minestrone", "pass");
  const id = "chef-line", yaw = Math.PI / 2;
  const job = {id: "serve", worker: id, station: "pass", phase: "collect", progress: 0} as const;
  cell.start("prep-relief", "minestrone", batch);
  const crew = cell["crew"];
  try {
    // Two accepted lift-scoop strokes in the cold shift. The pinch and dip
    // angle must stay fixed while the complete catalog ladle clears the cook.
    for (const [component, ordinal, stand, wrist, panStand, dipY, dipZ] of [
      ["pasta",10,[5.68817974,13.43315480],[5.74790691,13.73305070,1.22691351],[5.71245346,14.06838573],.27635565,.96105544],
      ["soup",4,[5.35138683,13.43214832],[5.39498953,13.73178715,1.23102979],[5.32707561,14.06748855],.32076656,.94715828],
    ] as const) {
      const slot = props.tools["state"](batch, job)!;
      const metal = visibleSolids(slot.tool.mesh);
      const key = `service-ladle/lift-scoop/${component}/${ordinal}`;
      const root = {x: stand[0], y: stand[1], yaw};
      const work_point = {x: wrist[0], y: wrist[1], z: wrist[2]};
      const clearance = (at: StaffRoot) => {
        crew.release(id);
        crew.dispatch({staff_id: id, seq: ++cell["commandSeq"], preset: "p95", at, goal: at,
          gesture: "touch", activity: "prep", work_point});
        for (let i = 0; i < 60; i++) {
          crew.propose(1 / 30);
          crew.commitFraction(id, 1);
        }
        cell["people"] = crew.frames();
        const next = crew.propose(1 / 30).find(p => p.staff_id === id)!;
        const chest = staffAgentDef(id, next.volumes_to).links.find(link => link.id === "torso_upper")!.shapes[0]!;
        const pose = staffProposal(next).links.torso_upper!.to;
        const accepted = next.sockets_to.pinch_grip_R;
        const ladle: RigidPose = {p: accepted, q: [0, dipY, dipZ, 0]};
        expect(Math.hypot(...accepted.map((v, i) => v - wrist[i]!))).toBeLessThan(.001);
        return Math.min(...metal.map(shape => solidGap(chest, pose, shape, ladle).gap));
      };
      expect(clearance(root)).toBeLessThan(-.006);
      slot.hold.step = "lift-scoop";
      slot.hold.component = component;
      slot.hold.ordinal = ordinal;
      slot.hold.command = {phase: key, gesture: "touch", revision: 0, at: 0,
        target: new Vector3(wrist[0], 1.251, -wrist[1]), stancePoint: new Vector3(panStand[0], .915, -panStand[1])};
      cell["routes"].delete(id);
      cell["docks"].set(id, [...stand]);
      cell["direct"]({id, role: "cook", position: [...stand]}, job);
      const dock = cell["docks"].get(id)!;
      expect(clearance({x: dock[0], y: dock[1], yaw})).toBeGreaterThan(.010);
    }
  } finally { cell.dispose(); }
}, 30_000);

// Raw Chromium minestrone, captured-physical-wrist.0q8F6i. These are two stopped
// frames on the same pickup, before any pan is held. Roll, pitch and the gait
// clock matter: levelling the root changes which solid the sweep encounters.
const rackStops = [
  {
    tick: 19206, link: "right.hand.middle.pip", shape: 2, rackShape: 113, gap: .0003940674274875988,
    x: 9.924832301425626, y: 10.617862428989996, z: -.015181008858161397,
    roll: -.0009196604788002105, pitch: -.0005263037179741303, yaw: .4709158897607626,
    path: [[10.25, 11.05], [11.45, 10.95], [12.25, 9.45]],
    joints: {
      mech_clock_s: 105.64159170007004, gait_phase: 663.7656967969443, gait_blend: .9974569387979425,
      mast_yaw_rad: .4681427160625482, mast_pitch_rad: -.013352, waist_yaw_rad: -.02052288144333583,
      leg_angles_rad: {
        "left.hip.yaw": -.3998657584578369, "left.hip.roll": .07145709869891181, "left.hip.pitch": .7485111053235721,
        "left.knee": -.677982363424637, "left.ankle.pitch": -.0738004822158625, "left.ankle.roll": -.07011346334349011,
        "right.hip.yaw": -.15488556636145717, "right.hip.roll": -.05592123285108596, "right.hip.pitch": .03105310083840163,
        "right.knee": -.6524474169164433, "right.ankle.pitch": .6202094199752217, "right.ankle.roll": .05659883027022559,
      },
    },
  },
  {
    tick: 19293, link: "right.toe", shape: 0, rackShape: 1669, gap: .0005829248587309186,
    x: 9.923703083970446, y: 10.523215029593, z: -.015605416171732075,
    roll: .0007359313793884326, pitch: -.00145595070981841, yaw: -.502693443238158,
    path: [[9.9, 9.3], [9.9, 5.5], [10.7, 5.1], [13.3, 5.1], [13.3, 9.1], [13.235539443026424, 8.633000000233913]],
    joints: {
      mech_clock_s: 107.15557020561121, gait_phase: 673.2783042983463, gait_blend: .9578913318220758,
      mast_yaw_rad: -1.100108855543562, mast_pitch_rad: -.01976, waist_yaw_rad: -.042384603429710004,
      leg_angles_rad: {
        "left.hip.yaw": -.16153587514584272, "left.hip.roll": .06452841559065588, "left.hip.pitch": .08460898476305995,
        "left.knee": -.6170436076716962, "left.ankle.pitch": .5329349940403753, "left.ankle.roll": -.06438355979330503,
        "right.hip.yaw": .3331952219860572, "right.hip.roll": -.1005452251475258, "right.hip.pitch": 1.009505034830337,
        "right.knee": -.8014591302628942, "right.ankle.pitch": -.09169411691373944, "right.ankle.roll": .10053390200876251,
      },
    },
  },
] as const;

function drainedHotel(batch: KitchenMealService, props: MealProps, id: string) {
  // Measured storage-start drain. Start with the hotel's full mass on the range.
  for (const job of ["base", "water", "produce", "beans", "dry", "board-setup", "wash", "board", "soup-water",
    "knife", "load-veg", "return-veg-tray", "pasta-in", "drain"] as const) batch.completed.add(job);
  const drain = {sourceWaterKg: 5.620823252, retainedWaterKg: 1.027670213, freeWaterInBasketKg: 0,
    drainedWaterKg: 4.593153039, runoffKg: 3.513761137, basketFoodKg: 0, pastaInPanKg: 1.736408291,
    oilInPanKg: .054, pastaSpilledKg: 0, oilSpilledKg: 0, spilledKg: 0, complete: true};
  batch["drained"] = drain;
  batch.pastaHotel.add(drain.pastaInPanKg - drain.retainedWaterKg + drain.oilInPanKg, drain.retainedWaterKg, 87);
  const pan = batch.lots["pasta-pan"];
  pan.kg = batch.pastaHotel.contentsKg;
  batch.assignments.set(id, {id: "pasta-pass", worker: id, station: "pasta", phase: "collect", progress: 0});
  props.update(batch);
  return pan;
}

test("Optimus follows the dispatched pasta aisle past the stall deadline and replans on a real stop", async () => {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {cell, batch, fleet, cad, props} = await storageWorkcell();
  try {
    cell.start("hybrid", "minestrone", batch);
    const id = "optimus-01", traffic = cell["traffic"]!, dt = 1 / 32;
    // Storage shift at 1459 s. The arm dog blocks the shortcut to the range.
    for (const [who, x, y, yaw] of [
      [id, 7.260961, 12.7291101, -.050809],
      ["g1-01", 11.4355139, 8.5231942, .5118864],
      ["quad-arm-01", 11.6928812, 11.398908, -1.4694136],
    ] as const) {
      const r = fleet.robots.find(r => r.id === who)!;
      r.pose = {t: [x, y, 0], q: quatFromRpy(0, 0, yaw)};
      r.yaw_rad = yaw;
      cell["waiting"].set(who, [x, y]);
      fleet.setTaskPath(who, [r.pose.t], "Waiting for service");
    }
    const pan = drainedHotel(batch, props, id);
    const robot = fleet.robots.find(r => r.id === id)!;
    let packet = fleet.snapshot();
    cad.sync(packet.robots, id, null, false);
    cell.beforeStep(dt, packet);
    const plan = traffic.current(id)!;
    expect(plan.state).toBe("go");
    const route = robot.active_path.map(([x, y]): FloorPoint => [x, y]);
    expect(route.at(-1)).toEqual(plan.goal);
    expect(route[0]![1]).toBeLessThan(plan.route[0]![1] - 5);
    const track = traffic["tracks"].get(id)!;
    expect(track.dispatchedRoute).toEqual(route);
    for (let t = 0; t < 12; t += dt) {
      if (t > 0) cell.beforeStep(dt, packet);
      packet = fleet.step(dt, idleCamera);
      cell.afterStep(packet);
      expect(cell["contacts"].last?.agents.get(id)?.fraction).toBe(1);
      expect(traffic.revision(id)).toBe(plan.revision);
    }
    expect(pan.holder).toBeFalsy();
    expect(robot.pose.t[1]).toBeLessThan(plan.goal[1] - .5);
    // A working cook standing on the next leg still owns that space.
    const occupied = new MealTraffic(cell["walkMap"], room.room_width_m, room.room_depth_m);
    occupied.observe(0, [track.agent]);
    const clear = occupied.plan(id, track.agent.position, plan.goal, plan.goalYaw);
    occupied.dispatchedWalk(id, route);
    const peer = "chef-line", at = {x: 7.5, y: robot.pose.t[1] - 1.1, yaw: Math.PI / 2};
    const crew = new KitchenStaffCrew(cell["rigs"]);
    crew.dispatch({staff_id: peer, seq: 1, preset: "p95", at, goal: at, activity: "prep"});
    occupied.observe(.17, [track.agent, staffTrafficAgent(crew.frames()[0]!, "working")]);
    const around = occupied.current(id)!;
    expect(around.revision).toBeGreaterThan(clear.revision);
    expect(around.state).toBe("detour");
    expect(around.reason).toContain(peer);
    expect(around.route.at(-1)).toEqual(plan.goal);
    // Hold the accepted pose still for two watchdog periods.
    for (let t = 0; t < 2 * TRAFFIC_STALL_S; t += dt) cell["observeTraffic"](dt, packet);
    expect(traffic.events.some(e => e.id === id && e.reason === "stalled")).toBe(true);
  } finally { cell.dispose(); }
}, 30_000);

for (const stop of rackStops) test.each([30, 32] as const)(
  `Optimus clears fx_speedrack_8 from tick ${stop.tick} and reaches the supported hotel at %i Hz (frob-o32eg)`,
  async hz => {
    await MeshoptDecoder.ready;
    addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
    expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
    const {cell, batch, fleet, cad, props} = await storageWorkcell();
    try {
      cell.start("hybrid", "minestrone", batch);
      const contacts = cell["contacts"], id = "optimus-01", fixture = "fx_speedrack_8";
      const robot = fleet.robots.find(r => r.id === id)!;
      fleet.robots = [robot];
      const {x, y, z, roll, pitch, yaw} = stop;
      robot.pose = {t: [x, y, z], q: quatFromRpy(roll, pitch, yaw)};
      robot.roll_rad = roll;
      robot.pitch_rad = pitch;
      robot.yaw_rad = yaw;
      robot.joints = {...robot.joints, ...stop.joints, impact_brace: .28, leg_angles_rad: {...stop.joints.leg_angles_rad}};
      const pan = drainedHotel(batch, props, id);
      let packet = fleet.snapshot();
      cad.sync(packet.robots, id, null, false);
      const dt = 1 / hz, dock: FloorPoint = [13.885539443026424, 8.633000000100596];
      let cleared = false, reached = false;
      for (let i = 0; i < 40 * hz && !pan.holder && !batch.pickupHandoffs.length; i++) {
        cell.beforeStep(dt, packet);
        // Restore the browser's active command once. All retries and route changes belong to the workcell.
        if (!i) fleet.setTaskPath(id, [...stop.path, dock].map(([a, b]) => [a, b, 0]), "Collect pasta pan");
        packet = fleet.step(dt, idleCamera);
        cell.afterStep(packet);
        const step = contacts.last!.agents.get(id)!;
        if (!i) {
          expect(step.fraction).toBe(0);
          const hit = step.contacts.find(c => c.a.agent === id && c.a.link === stop.link && c.a.shape === stop.shape &&
            c.b.fixture === fixture && c.b.shape === stop.rackShape)!;
          expect(hit.gap_m).toBeCloseTo(stop.gap, 8);
          expect(hit.compliant).toBeFalsy();
          if (stop.link === "right.toe") {
            expect(hit.normal[0]).toBeCloseTo(-.391827915, 7);
            expect(hit.normal[2]).toBeCloseTo(.920038524, 7);
          }
        }
        if (!cleared && step.fraction === 1) {
          const gaps = contacts.world.gapsBetween({agent: id, link: stop.link}, {fixture}, .05);
          cleared = gaps.every(g => g.gap_m > contacts.world.skin);
        }
        if (i === 6 * hz) {
          expect(cleared).toBe(true);
          expect(Math.hypot(robot.pose.t[0] - x, robot.pose.t[1] - y)).toBeGreaterThan(.15);
        }
        if (!pan.holder) expect(contacts.supportsResting("pasta-pan", cell["stations"].pasta.fixture)).toBe(true);
        if (Math.hypot(robot.pose.t[0] - dock[0], robot.pose.t[1] - dock[1]) < .01) reached = true;
      }
      expect(cleared && reached).toBe(true);
      expect(pan.kg).toBeCloseTo(1.790408291, 7);
      if (pan.holder) {
        expect(pan.holder).toBe(id);
        expect(contacts.grasp.opposedPinch(id, "pasta-pan", cad)).toBe(true);
        expect(batch.pickupHandoffs).toHaveLength(0);
      } else {
        expect(batch.pickupHandoffs).toEqual([expect.objectContaining({job: "pasta-pass", worker: id, fixture: "vessel:pasta-pan"})]);
        expect(pan.at).toBe("pasta");
        expect(batch.assignments.has(id)).toBe(false);
      }
    } finally { cell.dispose(); }
  }, 90_000,
);

test.each([30, 32] as const)("an unloaded Optimus pulls its struck free right finger clear of fx_speedrack_7 while retracting its left hand at %i Hz (frob-o32eg)",
  hz => rackRetreat(hz, false), 30_000);

test.each([30, 32] as const)("the first step out of a failed pickup frees the empty glove from the rack at %i Hz",
  hz => rackRetreat(hz, true), 30_000);

async function rackRetreat(hz: 30 | 32, exiting: boolean) {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  const {cell, fleet, cad} = await storageWorkcell();
  const contacts = cell["contacts"], world = contacts.world;
  // Resolve each proposed step exactly once below, including its prior grip.
  fleet.startServiceShift("hybrid");
  const id = "optimus-01", opt = fleet.robots.find(r => r.id === id)!;
  // Exact rack7-right-index-1494.json witness: left hand (hand=1, activeMask=2) retreating after unheld handoff
  // while remote right.hand.index.pip[2] sits +0.49 mm off fx_speedrack_7[112] (normal [0, -1, 0]).
  const pose = {x: 9.923110650796225, y: 8.567371862848775, yaw: 0.4900328896886492};
  const joints = {
    gait_phase: 808.2793284242578,
    gait_blend: 0.9028057487154941,
    mech_clock_s: 128.64165051771843,
    waist_yaw_rad: -0.010546749496216493,
    impact_brace: 0.2723685013538053,
    leg_angles_rad: {
      "left.hip.yaw": -0.2899202390099171, "left.hip.roll": 0.07986947545842853, "left.hip.pitch": 0.502970758297961,
      "left.knee": -0.5001791951501038, "left.ankle.pitch": 0.0644663453786089, "left.ankle.roll": -0.07477006076175638,
      "right.hip.yaw": -0.40269155744293245, "right.hip.roll": -0.061473104037812025, "right.hip.pitch": 0.36590616902076256,
      "right.knee": -0.6260259396813022, "right.ankle.pitch": 0.2646736906720467, "right.ankle.roll": 0.03982960127326041,
    },
  };
  const relTarget = new Vector3(9.721453375745305, 0.7349303615869031, -8.744950688485131);
  const relAtt = new Quaternion(-0.11750632954972097, 0.16674382748948735, -0.6386507434965902, 0.7419662973081466);
  const savedAngles = [
    [0.467548, -0.179256, 0.04, 0.398029, 0, 0.029058, 0.05, 0.239694, 0.275648, 0.299617, 0.34456, 0.299617, 0.34456, 0.299617, 0.34456, 0.479426, 0.239809, 0.28777],
    [-0.248298, 0.150571, -0.024256, 0.185126, -0.0034, 0.11912, -0.107953, -0.33478, -0.384998, -0.378815, -0.435637, -0.378815, -0.435637, -0.378815, -0.435637, -0.411909, -0.242365, -0.290837],
  ];
  const dt = 1 / hz;
  cell["stepSeconds"] = dt;
  opt.pose = {t: [pose.x, pose.y, 0], q: quatFromRpy(0, 0, pose.yaw)};
  opt.yaw_rad = pose.yaw;
  opt.joints = {...opt.joints, ...joints, leg_angles_rad: {...joints.leg_angles_rad}};
  opt.linear_vel_mps = [0, 0, 0];
  opt.angular_vel_rps = [0, 0, 0];
  fleet.setTaskPath(id, [[pose.x, pose.y, 0]], "Withdraw", {yaw: pose.yaw, toleranceM: .035});
  let pkt = fleet.snapshot();
  cad.sync(pkt.robots, id, null, false);
  const baseSnap = cad.saveWorkGrip(id)!;
  const activeLeftSnap = {...baseSnap, hand: 1, activeMask: 2, angles: savedAngles, waistPitch: 0.050966569320582834};
  cad.restoreWorkGrip(id, activeLeftSnap, 0);
  cad.sync(pkt.robots, id, null, false);
  contacts.resolve(cad, pkt, pkt, [], () => {}, [], new Map(), dt, []);
  const startGap = Math.min(...world.gapsBetween({agent: id, link: "right.hand.index.pip"}, {fixture: "fx_speedrack_7", shape: 112}, .05).map(g => g.gap_m));
  expect(startGap).toBeGreaterThan(0);
  expect(startGap).toBeLessThan(.0015);
  // First step without prior fixture contact reproduces the exact solid-sweep refusal on fx_speedrack_7 shape 112.
  const runStep = (seq: number) => {
    const savedP = {t: [...opt.pose.t] as [number, number, number], q: [...opt.pose.q] as [number, number, number, number]};
    const savedY = opt.yaw_rad;
    const savedJ = {...opt.joints, leg_angles_rad: {...opt.joints.leg_angles_rad!}};
    const priorWork = cad.saveWorkGrip(id)!;
    const next = fleet.step(dt, {source: "idle", frame_seq: seq, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0});
    const f = contacts.resolve(cad, pkt, next, [], (p, move) => {
      if (exiting && seq >= 2) {
        cell["pose"](p, move);
        return;
      }
      cad.sync(p.robots, id, null, false);
      if (move) cad.setWorkTarget(id, relTarget, .055, dt, undefined, {precision: "approach", attitude: relAtt});
    }, [], new Map(), dt, [], undefined, {
      pose: () => { throw new Error("no staff"); },
      physical: () => [],
      priorWork: new Map([[id, priorWork]]),
    }).get(id)!;
    cad.restoreWorkGrip(id, priorWork, f);
    if (f === 1) pkt = next;
    else {
      opt.pose = savedP; opt.yaw_rad = savedY; opt.joints = savedJ;
      opt.linear_vel_mps = [0, 0, 0]; opt.angular_vel_rps = [0, 0, 0];
    }
    return f;
  };
  expect(runStep(0)).toBeLessThan(.1);
  const blocked = contacts.last!.agents.get(id)!.contacts.find(c => c.a.link === "right.hand.index.pip" && c.b.fixture === "fx_speedrack_7");
  expect(blocked).toBeDefined();
  expect(blocked!.gap_m).toBeGreaterThan(0);
  // Negative control: clearing observed fixture contacts keeps the unsteered right finger clipped against fx_speedrack_7.
  cad.observeWorkContacts(id, []);
  expect(runStep(1)).toBeLessThan(.1);
  if (exiting) {
    // The vessel is still on its support. The workcell normally holds the
    // arms fixed during a backstep, which leaves this contact unresolved.
    const exit: FloorPoint = [pose.x - .46 * Math.cos(pose.yaw), pose.y - .46 * Math.sin(pose.yaw)];
    cell["releasing"].set(id, {job: "pasta-pass", station: "pasta", object: "pasta-pan",
      unheld: true, stance: [pose.x, pose.y], yaw: pose.yaw, exit, target: relTarget});
    fleet.setTaskPath(id, [[...exit, 0]], "Withdraw", {yaw: pose.yaw, toleranceM: .035, faceDockOnApproach: true});
    expect(runStep(2)).toBe(1);
    const gaps = world.gapsBetween({agent: id, link: "right.hand.index.pip"}, {fixture: "fx_speedrack_7"}, .05);
    expect(Math.min(...gaps.map(g => g.gap_m))).toBeGreaterThan(world.skin);
    cell.dispose();
    return;
  }
  // Once observeWorkContacts retains the rigid rack strike, clearFreeHands separates the right digit while
  // keeping the rack 100% solid and continuing the left-hand release at fraction 1.
  for (let i = 2; i <= 9; i++) expect(runStep(i)).toBe(1);
  const endGaps = world.gapsBetween({agent: id, link: "right.hand.index.pip"}, {fixture: "fx_speedrack_7"}, .05);
  expect(endGaps.length === 0 || Math.min(...endGaps.map(g => g.gap_m)) > .04).toBe(true);
  // Also verify transit clearance (target = null) clears a struck free arm without hijacking later hand selection.
  cad.observeWorkContacts(id, [blocked!]);
  cad.setWorkTarget(id, null, .055, dt, undefined, {returnToGait: true});
  expect(cad.saveWorkGrip(id)!.activeMask).toBeGreaterThan(0);
  cad.observeWorkContacts(id, []);
  // A target near the left shoulder must still select left hand (hand=1) even while right free-clear bit is active.
  const leftShoulder = cad.visuals.get(id)!.posed.find(p => p.link.name === "left.shoulder.pitch")!.node.getWorldPosition(new Vector3());
  cad.setWorkTarget(id, leftShoulder.clone().add(new Vector3(0.25, -0.25, 0)), .055, dt);
  expect(cad.saveWorkGrip(id)!.hand).toBe(1);
  cell.dispose();
}

test.each([
  [30, "in the aisle"], [32, "in the aisle"],
  [30, "away from the aisle"], [32, "away from the aisle"],
] as const)("P50 carries and tips the diced produce tray at %i Hz with a fourth arm-dog %s (frob-f1u93)", async (hz, location) => {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  await initKitchenWasm();
  const dir = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  const read = (name: string) => Bun.file(new URL(name, dir));
  const { createKitchenMovers, addRichKitchenProps } = await import(new URL("kitchen_scene.mjs", dir).href);
  const kitchen = await fittedKitchen();
  const scene = new Scene();
  scene.add(kitchen);
  const movers = createKitchenMovers(kitchen, model);
  scene.add(movers.rack);
  const shell = model.room_shell;
  const equipment = addRichKitchenProps(scene, shell.width_m, shell.depth_m, shell.ceiling_height_m);
  const contacts = new ServiceContacts(kitchen, movers, equipment, model.fixtures);
  const cadFleet = new KitchenCadFleet();
  scene.add(cadFleet.group);
  const controller = new CommissaryFleetController(room, "service");
  thermal.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
  const twin = await import(new URL("twin/frob_kitchen_twin.js", dir).href);
  twin.initSync({ module: await read("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
  const cold = await import(new URL("twin/frob_kitchen_cold.js", dir).href);
  cold.initSync({ module: await read("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
  const lab = withColdChain(withRangeBurners(measureKitchenLab(thermal), twin), cold), stations = mealStations(model.fixtures);
  const props = await MealProps.load(stations, async name =>
    (await loader.parseAsync(await read("meal/" + name + ".glb").arrayBuffer(), "")).scene);
  const rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
  const cell = new MealWorkcell({ scene, controller, cadFleet, contacts, manifest: model }, stations, rigs, lab, props);
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
  for (const done of ["board-setup", "base", "water", "produce", "beans", "dry", "wash", "board", "soup-water", "knife", "pasta-in"] as const) {
    batch.completed.add(done);
  }
  batch.history.push({ id: "knife", worker: "chef-prep", atS: 100 });
  Object.assign(batch.lots.produce, { at: "board", kg: 0.8646604553125, holder: null });
  Object.assign(batch.lots.beans, { at: "soup", kg: 0.97097116703125, holder: null });
  Object.assign(batch.lots["dry-pasta"], { at: "pasta", kg: 0.708738078125, holder: null });
  Object.assign(batch.lots.base, { at: "soup", kg: 3.1636470745, holder: null });
  cell.start("hybrid", "minestrone", batch);

  // Vary only the starting bay. Both crews must carry the same load to the same pot.
  const inAisle = location === "in the aisle";
  const position: [number, number, number] = inAisle ? [11.72, 10.6, 0] : [7.362, 4.2, 0];
  const extraId = controller.addRobot("quad-arm", undefined, { position, yaw: Math.PI / 2 });
  expect(extraId).toBe("quad-arm-02");
  // addRobot falls back to another aisle if the requested staging spot is occupied.
  expect(controller.robots.find(r => r.id === extraId)?.pose.t).toEqual(position);

  const crew = cell["crew"];
  crew.release("chef-prep");
  crew.dispatch({ staff_id: "chef-prep", seq: 10, preset: "p50", at: { x: 1.52, y: 13.048, yaw: Math.PI / 2 }, goal: { x: 1.52, y: 13.048, yaw: Math.PI / 2 }, activity: "walk" });
  cell["people"] = crew.frames();
  cell["commandSeq"] = 10;

  const dt = 1 / hz;
  const input = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;
  let packet = controller.snapshot();
  let lvHeld = 0, lvOpposed = 0, transitZero = 0, thumbStops = 0, overlapTicks = 0, nearDogTicks = 0;
  let maxCarryingKg = 0, minTransitKg = Infinity;
  let stop: { step: number; x: number; y: number; dogX: number; dogY: number; kg: number } | undefined;
  let stoppedAt: { x: number; y: number } | undefined;
  let walkedIn = false, holdTicks = 0, stoppedTicks = 0, dogTravel = 0, resumed = false;
  const tray = props.cargo.get("produce")!, rotation = new Quaternion(), normal = new Vector3();
  let tippedKg = 0;

  for (let step = 0; step < Math.ceil(90 / dt); step++) {
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, input);
    cell.afterStep(packet);
    // Count food crossing the inlet while the accepted tray itself is tilted.
    const transfer = cell["vegetableTransfer"];
    if (transfer && transfer.enteredKg > 0) {
      normal.set(0, 1, 0).applyQuaternion(tray.getWorldQuaternion(rotation));
      if (normal.y < Math.cos(Math.PI / 4)) tippedKg += transfer.enteredKg;
    }
    if (stop && !resumed) expect(batch.lots.produce.holder).toBe("chef-prep");
    if (batch.assignments.get("chef-prep")?.id === "load-veg" && batch.lots.produce.holder === "chef-prep") {
      lvHeld++;
      if (contacts.grasp.opposedPinch("chef-prep", "produce", cadFleet)) lvOpposed++;
      const kg = props.loadFor(batch, "chef-prep")?.kg ?? 0;
      const prep = cell["people"].find(p => p.staff_id === "chef-prep")!;
      maxCarryingKg = Math.max(maxCarryingKg, kg);
      if (prep.phase !== "working") minTransitKg = Math.min(minTransitKg, kg);
      const dogPos = packet.robots.find(r => r.id === extraId)!.pose_blender_m;
      const { x, y } = prep.root;
      if (Math.hypot(x - dogPos.x, y - dogPos.y) < 1.8) nearDogTicks++;

      // Observe the actual reservation and accepted motion. A plan alone cannot show a stop.
      const traffic = cell["traffic"]!, plan = traffic.current("chef-prep");
      if (!stop && prep.phase === "walking") walkedIn = true;
      if (plan?.state === "hold" && plan.waitFor === extraId) {
        const peer = traffic.current(extraId);
        expect(peer?.state).toBe("make-way");
        expect(peer?.waitFor).toBe("chef-prep");
        stop ??= { step, x, y, dogX: dogPos.x, dogY: dogPos.y, kg };
        expect(step).toBe(stop.step + holdTicks);
        // Under bounded bilateral carry deceleration (frob-3kmgq), braking from walk speed takes a short
        // physical stopping rollout before settling to a dead stop (< 1 mm drift for the rest of the hold).
        if (prep.speed_m_s < 1e-3) {
          stoppedAt ??= { x, y };
          expect(Math.hypot(x - stoppedAt.x, y - stoppedAt.y)).toBeLessThan(.001);
          stoppedTicks++;
        } else {
          expect(stoppedAt).toBeUndefined();
          expect(Math.hypot(x - stop.x, y - stop.y)).toBeLessThan(.35);
        }
        expect(kg).toBeCloseTo(stop.kg, 9);
        dogTravel = Math.hypot(dogPos.x - stop.dogX, dogPos.y - stop.dogY);
        holdTicks++;
      } else if (stop && !resumed && prep.phase === "walking" && stop.y - y > 1) {
        expect(kg).toBeCloseTo(stop.kg, 9);
        resumed = true;
      }
      if (prep.phase !== "working") {
        const gaps = contacts.world.gapsBetween({ agent: "chef-prep", link: "thumb_03_R" }, { agent: "produce" }, .05);
        expect(gaps.length).toBeGreaterThan(0);
        expect(Math.min(...gaps.map(g => g.gap_m))).toBeGreaterThanOrEqual(-.002);
      }
      const cp = contacts.last?.agents.get("chef-prep");
      for (const c of cp?.contacts ?? []) if (c.gap_m < 0 && !c.compliant) overlapTicks++;
      if (cp && cp.fraction < 0.02 && prep.phase !== "working") {
        transitZero++;
        if (cp.contacts.some(c => (c.a.link === "thumb_03_R" || c.b.link === "thumb_03_R") && (c.a.agent === "produce" || c.b.agent === "produce"))) thumbStops++;
      }
    }
    if (batch.completed.has("load-veg")) break;
  }

  expect(batch.completed.has("load-veg")).toBe(true);
  expect(walkedIn).toBe(true);
  if (inAisle) {
    expect(holdTicks).toBeGreaterThanOrEqual(2 * hz);
    expect(stoppedTicks).toBeGreaterThanOrEqual(Math.round(1.5 * hz));
    expect(dogTravel).toBeGreaterThan(1);
    expect(resumed).toBe(true);
    expect(nearDogTicks).toBeGreaterThan(0);
  } else {
    expect(holdTicks).toBe(0);
    expect(nearDogTicks).toBe(0);
  }
  expect(lvHeld).toBeGreaterThan(500);
  expect(lvOpposed).toBe(lvHeld);
  expect(maxCarryingKg).toBeGreaterThan(3.24);
  expect(minTransitKg).toBeGreaterThan(3.24);
  expect(transitZero).toBe(0);
  expect(thumbStops).toBe(0);
  expect(overlapTicks).toBe(0);
  const veg = cell.snapshot()!.vegetableTransfer!;
  expect(veg.complete).toBe(true);
  expect(veg.receivedKg).toBeGreaterThan(0.86);
  expect(tippedKg).toBeCloseTo(veg.receivedKg, 8);
  expect(veg.spilledTotalKg).toBe(0);
  // Cold-pickup bilateral free-carry & rack-transfer wrench audit (frob-de1sr, frob-3kmgq)
  const carryWrench = cell.snapshot()!.produceCarryWrench!;
  expect(carryWrench).toBeDefined();
  expect(carryWrench.loaded).toMatchObject({ feasible: true, refusedSteps: 0, reason: "ok" });
  expect(carryWrench.loaded.evaluatedSteps).toBeGreaterThan(500);
  expect(carryWrench.loaded.refusedSteps).toBe(0);
  expect(carryWrench.loaded.opposedRightSteps).toBe(carryWrench.loaded.evaluatedSteps);
  expect(carryWrench.loaded.opposedLeftSteps).toBe(carryWrench.loaded.evaluatedSteps);
  expect(carryWrench.loaded.peakForceResidualN).toBeLessThan(1e-9);
  expect(carryWrench.loaded.peakMomentResidualNm).toBeLessThan(1e-9);
  expect(carryWrench.loaded.capacity.calibration).toBe("modeled");
  expect(veg.wrench).toBeDefined();
  expect(veg.wrench!.warmStart).toBe(false);
  expect(veg.wrench!.feasible).toBe(true);
  expect(veg.wrench!.mode).toBe("two-hand");
  // Arriving bilaterally on the 3-point rack transfers support directly without a single-hand refusal.
  expect(veg.wrench!.refusedSteps).toBe(0);
  expect(veg.wrench!.slippedSteps).toBe(0);
  expect(veg.wrench!.twoHandSteps).toBeGreaterThan(40);
  expect(veg.wrench!.minRollerNormalN).toBeGreaterThanOrEqual(0);
  expect(veg.wrench!.peakPinchRN).toBeLessThanOrEqual(veg.wrench!.capacity.maxPinchN);
  expect(veg.wrench!.peakPinchLN).toBeLessThanOrEqual(veg.wrench!.capacity.maxPinchN);
  expect(veg.wrench!.peakWristRNm).toBeLessThanOrEqual(veg.wrench!.capacity.maxWristTorqueNm);
  expect(veg.wrench!.peakWristLNm).toBeLessThanOrEqual(veg.wrench!.capacity.maxWristTorqueNm);
  expect(veg.wrench!.peakForceResidualN).toBeLessThan(1e-9);
  expect(veg.wrench!.peakMomentResidualNm).toBeLessThan(1e-9);
  expect(veg.wrench!.capacity.calibration).toBe("modeled");
  cell.dispose();
}, 60_000);

test.each([30, 32] as const)("laden arm-dog and P50 cook separate from fitted shank/foot and thigh/thigh contacts and deliver dry macaroni with a blocked-exit negative at %i Hz (frob-pk0ho)", async (hz) => {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  await initKitchenWasm();
  const dir = new URL("../static/kitchen/", import.meta.url), loader = new GLTFLoader();
  const read = (name: string) => Bun.file(new URL(name, dir));
  const loadGltf = async (name: string) => (await loader.parseAsync(await read(name).arrayBuffer(), "")).scene;
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", dir).href);
  const { createKitchenMovers, addRichKitchenProps } = await import(new URL("kitchen_scene.mjs", dir).href);
  const [baseKitchen, baseEquip] = await Promise.all([
    loadGltf("assets/commissary_catering_3200.glb"),
    loadGltf("fixtures/equipment_contacts.glb"),
  ]);
  thermal.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
  const twin = await import(new URL("twin/frob_kitchen_twin.js", dir).href);
  twin.initSync({ module: await read("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
  const cold = await import(new URL("twin/frob_kitchen_cold.js", dir).href);
  cold.initSync({ module: await read("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
  const lab = withColdChain(withRangeBurners(measureKitchenLab(thermal), twin), cold), stations = mealStations(model.fixtures);
  const rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
  const dt = 1 / hz;
  const input = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;

  const buildAtDryAisle = async () => {
    const kitchen = baseKitchen.clone(true);
    installEquipmentContacts(kitchen, model, baseEquip.clone(true));
    const scene = new Scene();
    scene.add(kitchen);
    const movers = createKitchenMovers(kitchen, model);
    scene.add(movers.rack);
    const shell = model.room_shell;
    const equipment = addRichKitchenProps(scene, shell.width_m, shell.depth_m, shell.ceiling_height_m);
    const contacts = new ServiceContacts(kitchen, movers, equipment, model.fixtures);
    const cadFleet = new KitchenCadFleet();
    scene.add(cadFleet.group);
    const controller = new CommissaryFleetController(room, "service");
    const props = await MealProps.load(stations, name => loadGltf("meal/" + name + ".glb"));
    const cell = new MealWorkcell({ scene, controller, cadFleet, contacts, manifest: model }, stations, rigs, lab, props);
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    for (const done of ["board-setup", "base", "water", "produce", "beans", "wash", "board", "soup-water", "knife", "load-veg", "return-veg-tray"] as const) {
      batch.completed.add(done);
    }
    batch.lots.base.at = "soup";
    batch.lots.beans.at = "soup";
    batch.lots.produce.at = "soup";
    cell.start("hybrid", "minestrone", batch);
    const internal = cell as unknown as {
      crew: KitchenStaffCrew;
      people: ReturnType<KitchenStaffCrew["frames"]>;
      waiting: Map<string, FloorPoint>;
      routes: Map<string, unknown>;
      traffic: {
        current: (id: string) => { state: string; waitFor: string | null; facing?: number } | undefined;
        tracks: Map<string, { goal: FloorPoint | null; goalYaw?: number }>;
      };
    };
    let packet = controller.snapshot();
    for (let tick = 0; tick < Math.ceil(65 / dt); tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, input);
      cell.afterStep(packet);
      const a = batch.assignments.get("quad-arm-01");
      const dog = controller.robots.find(r => r.id === "quad-arm-01")!;
      if (a?.id === "dry" && a.phase === "deliver" && batch.lots["dry-pasta"].holder === "quad-arm-01" &&
          dog.pose.t[1] > 7.35 && Math.abs(dog.yaw_rad - Math.PI / 2) < 0.25) {
        // Move chef-line clear of the pasta range dock after dry pickup so delivery completes organically.
        const moveLine = new KitchenStaffCrew(rigs);
        moveLine.dispatch({ staff_id: "chef-line", seq: 1, preset: "p95", at: { x: 4.0, y: 12.0, yaw: 0 }, goal: { x: 4.0, y: 12.0, yaw: 0 }, activity: "walk" });
        const lp = moveLine.propose(dt)[0]!;
        const lsp = staffProposal({ staff_id: "chef-line", from: lp.from, to: lp.from, volumes_from: lp.volumes_from, volumes_to: lp.volumes_from });
        if (lp.hands) for (const [k, v] of Object.entries(lp.hands.from)) lsp.links[k] = { from: v, to: v };
        contacts.world.setAgentPose("chef-line", lsp.root.from, Object.fromEntries(Object.entries(lsp.links).map(([k, v]) => [k, v.from])));
        (internal.crew as unknown as { members: Map<string, unknown> }).members.set(
          "chef-line", (moveLine as unknown as { members: Map<string, unknown> }).members.get("chef-line")!);
        internal.waiting.set("chef-line", [4.0, 12.0]);
        internal.people = internal.crew.frames();
        return { cell, batch, contacts, controller, cadFleet, internal, packet };
      }
    }
    throw new Error("quad-arm-01 did not reach dry delivery aisle");
  };

  const minPawFloorGap = (cadFleet: KitchenCadFleet) => {
    const rig = cadFleet.visuals.get("quad-arm-01")!;
    let minGap = Infinity;
    for (const p of rig.posed) {
      if (!p.link.name.endsWith(".shank")) continue;
      const paw = p.link.parts.find(part => part.s === "ball" && part.m === "rubber")!;
      const c = p.node.localToWorld(new Vector3(...paw.p));
      minGap = Math.min(minGap, c.y - paw.d[0]);
    }
    return minGap;
  };

  const runScenario = async (cfg: {
    sxOff: number; syOff: number; yaw: number; goalDx: number; goalDy: number; walkFacing: boolean;
    driveDogNorth?: boolean; expectedDogLink: string; expectedCookLink: string;
    blockExitWall?: boolean;
  }) => {
    const { cell, batch, contacts, controller, cadFleet, internal, packet: startPacket } = await buildAtDryAisle();
    let packet = startPacket;
    const world = contacts.world;
    const dogPose = world.committedPose("quad-arm-01")!;
    const sx = dogPose.root.p[0] + cfg.sxOff, sy = dogPose.root.p[1] + cfg.syOff;
    const probe = new KitchenStaffCrew(rigs);
    probe.dispatch({
      staff_id: "chef-prep", seq: 1, preset: "p50",
      at: { x: sx, y: sy, yaw: cfg.yaw },
      goal: { x: sx + cfg.goalDx, y: sy + cfg.goalDy, yaw: cfg.yaw },
      walk_facing_rad: cfg.walkFacing ? cfg.yaw : undefined,
      activity: "walk",
    });
    const seedP = probe.propose(dt)[0]!;
    const seedSp = staffProposal({ staff_id: "chef-prep", from: seedP.from, to: seedP.from, volumes_from: seedP.volumes_from, volumes_to: seedP.volumes_from });
    if (seedP.hands) for (const [k, v] of Object.entries(seedP.hands.from)) seedSp.links[k] = { from: v, to: v };
    world.setAgentPose("chef-prep", seedSp.root.from, Object.fromEntries(Object.entries(seedSp.links).map(([k, v]) => [k, v.from])));

    let sawExpectedContact = false;
    if (!cfg.driveDogNorth) {
      for (let s = 0; s < Math.ceil(2 / dt); s++) {
        const p = probe.propose(dt)[0]!;
        const sp = staffProposal(p);
        if (p.hands) for (const [k, v] of Object.entries(p.hands.to)) sp.links[k] = { from: p.hands.from[k] ?? v, to: v };
        const res = world.resolve([sp]).agents.get("chef-prep")!;
        if (res.fraction < 1 && res.contacts.some(c =>
          (c.a.link === cfg.expectedCookLink && c.b.link === cfg.expectedDogLink) ||
          (c.b.link === cfg.expectedCookLink && c.a.link === cfg.expectedDogLink))) {
          // Stop cleanly on the positive-clearance side of the contact and sync world to crew's exact from-pose.
          probe.commitFraction("chef-prep", res.fraction * 0.5);
          const syncP = probe.propose(0)[0]!;
          const syncSp = staffProposal({ staff_id: "chef-prep", from: syncP.from, to: syncP.from, volumes_from: syncP.volumes_from, volumes_to: syncP.volumes_from });
          if (syncP.hands) for (const [k, v] of Object.entries(syncP.hands.from)) syncSp.links[k] = { from: v, to: v };
          world.setAgentPose("chef-prep", syncSp.root.from, Object.fromEntries(Object.entries(syncSp.links).map(([k, v]) => [k, v.from])));
          sawExpectedContact = true;
          break;
        }
        probe.commitFraction("chef-prep", res.fraction);
      }
    }
    const hitFrame = probe.frames()[0]!;
    (internal.crew as unknown as { members: Map<string, unknown> }).members.set(
      "chef-prep", (probe as unknown as { members: Map<string, unknown> }).members.get("chef-prep")!);
    internal.people = internal.crew.frames();
    internal.waiting.set("chef-prep", [hitFrame.root.x, hitFrame.root.y]);
    if (!cfg.driveDogNorth) {
      const tCook = internal.traffic.tracks.get("chef-prep");
      if (tCook) { tCook.goal = [hitFrame.root.x, hitFrame.root.y]; tCook.goalYaw = undefined; }
    }

    let wallNorthFace = -Infinity, wallInstalled = false, sawWallStop = false, minDogY = Infinity;
    let sawAcceptedSeparation = false, sawPeerHeldDuringSep = false;
    let overlapTicks = 0, minPawGap = Infinity, minFullStepPawGap = Infinity, carryTicks = 0, opposedTicks = 0;
    const maxTicks = Math.ceil((cfg.blockExitWall ? 10 : 35) / dt);
    for (let tick = 0; tick < maxTicks; tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, input);
      cell.afterStep(packet);
      const dogRes = contacts.last?.agents.get("quad-arm-01");
      const cookRes = contacts.last?.agents.get("chef-prep");
      for (const res of [dogRes, cookRes]) {
        for (const c of res?.contacts ?? []) {
          if (!c.compliant && c.gap_m < -1e-4) overlapTicks++;
          if ((c.a.agent === "quad-arm-01" && c.a.link === cfg.expectedDogLink && c.b.agent === "chef-prep" && c.b.link === cfg.expectedCookLink) ||
              (c.b.agent === "quad-arm-01" && c.b.link === cfg.expectedDogLink && c.a.agent === "chef-prep" && c.a.link === cfg.expectedCookLink)) {
            sawExpectedContact = true;
          }
          if (wallInstalled && ((c.a.agent === "quad-arm-01" && c.b.fixture === "fx_blocked_exit") ||
              (c.b.agent === "quad-arm-01" && c.a.fixture === "fx_blocked_exit"))) {
            if (dogRes && dogRes.fraction < 1) sawWallStop = true;
          }
        }
      }
      if (cfg.blockExitWall && sawExpectedContact && !wallInstalled) {
        const dp = controller.robots.find(r => r.id === "quad-arm-01")!.pose.t;
        const wallCenterY = dp[1] - 0.56, wallHalfY = 0.05;
        wallNorthFace = wallCenterY + wallHalfY;
        world.addFixture("fx_blocked_exit", [{ shape: { kind: "box", c: [dp[0], wallCenterY, 0.45], half: [0.9, wallHalfY, 0.45] } }]);
        wallInstalled = true;
      }
      const dogPos = controller.robots.find(r => r.id === "quad-arm-01")!.pose.t;
      if (wallInstalled) minDogY = Math.min(minDogY, dogPos[1]);
      const pawGap = minPawFloorGap(cadFleet);
      minPawGap = Math.min(minPawGap, pawGap);
      if (dogRes && dogRes.fraction === 1) minFullStepPawGap = Math.min(minFullStepPawGap, pawGap);

      const dogPlan = internal.traffic.current("quad-arm-01");
      const cookPlan = internal.traffic.current("chef-prep");
      if (sawExpectedContact) {
        if (dogPlan && (dogPlan.state === "make-way" || dogPlan.state === "yield") && dogPlan.waitFor === "chef-prep" &&
            dogPlan.facing !== undefined && dogRes && dogRes.fraction === 1) {
          sawAcceptedSeparation = true;
          if (cookPlan?.state === "hold" || (cookRes && cookRes.fraction === 1)) sawPeerHeldDuringSep = true;
        }
        if (cookPlan && (cookPlan.state === "make-way" || cookPlan.state === "yield") && cookPlan.waitFor === "quad-arm-01" &&
            cookPlan.facing !== undefined && cookRes && cookRes.fraction === 1) {
          sawAcceptedSeparation = true;
          if (dogPlan?.state === "hold") sawPeerHeldDuringSep = true;
        }
      }
      if (batch.lots["dry-pasta"].holder === "quad-arm-01") {
        carryTicks++;
        if (contacts.grasp.opposedPinch("quad-arm-01", "dry-pasta", cadFleet)) opposedTicks++;
      }
      if (batch.completed.has("dry")) break;
    }
    const result = {
      sawExpectedContact, sawAcceptedSeparation, sawPeerHeldDuringSep, overlapTicks, minPawGap, minFullStepPawGap,
      carryTicks, opposedTicks, delivered: batch.completed.has("dry"),
      at: batch.lots["dry-pasta"].at, kg: batch.lots["dry-pasta"].kg,
      wallInstalled, sawWallStop, minDogY, wallNorthFace,
    };
    cell.dispose();
    return result;
  };

  // Pair 1 (robot steps clear while cook holds): fore.right.shank vs foot_R at recorded heading -2.575 rad.
  const shankFootR = await runScenario({
    sxOff: 0.36, syOff: 0.55, yaw: -2.575, goalDx: -0.05, goalDy: -0.05, walkFacing: true,
    driveDogNorth: true, expectedDogLink: "fore.right.shank", expectedCookLink: "foot_R",
  });
  expect(shankFootR.sawExpectedContact).toBe(true);
  expect(shankFootR.sawAcceptedSeparation).toBe(true);
  expect(shankFootR.sawPeerHeldDuringSep).toBe(true);
  expect(shankFootR.overlapTicks).toBe(0);
  expect(shankFootR.minPawGap).toBeGreaterThanOrEqual(-0.001);
  expect(shankFootR.minFullStepPawGap).toBeGreaterThanOrEqual(-1e-5);
  expect(shankFootR.delivered).toBe(true);
  expect(shankFootR.at).toBe("pasta");
  expect(shankFootR.kg).toBeCloseTo(0.762738078125, 6);
  expect(shankFootR.opposedTicks).toBe(shankFootR.carryTicks);

  // Pair 2: fore.right.thigh vs thigh_R at recorded heading -2.575 rad.
  const thighThighR = await runScenario({
    sxOff: 0.55, syOff: 0.24, yaw: -2.575, goalDx: -0.60, goalDy: 0.0, walkFacing: true,
    expectedDogLink: "fore.right.thigh", expectedCookLink: "thigh_R",
  });
  expect(thighThighR.sawExpectedContact).toBe(true);
  expect(thighThighR.sawAcceptedSeparation).toBe(true);
  expect(thighThighR.sawPeerHeldDuringSep).toBe(true);
  expect(thighThighR.overlapTicks).toBe(0);
  expect(thighThighR.minPawGap).toBeGreaterThanOrEqual(-0.001);
  expect(thighThighR.minFullStepPawGap).toBeGreaterThanOrEqual(-1e-5);
  expect(thighThighR.delivered).toBe(true);
  expect(thighThighR.at).toBe("pasta");
  expect(thighThighR.kg).toBeCloseTo(0.762738078125, 6);
  expect(thighThighR.opposedTicks).toBe(thighThighR.carryTicks);

  // Cook-moves side near east range margin: fore.right.shank vs foot_L (inside east-range 0.30 m clearance margin).
  const rangeMarginCook = await runScenario({
    sxOff: 0.85, syOff: 0.25, yaw: -2.575, goalDx: -0.75, goalDy: 0.0, walkFacing: false,
    expectedDogLink: "fore.right.shank", expectedCookLink: "foot_L",
  });
  expect(rangeMarginCook.sawExpectedContact).toBe(true);
  expect(rangeMarginCook.sawAcceptedSeparation).toBe(true);
  expect(rangeMarginCook.sawPeerHeldDuringSep).toBe(true);
  expect(rangeMarginCook.overlapTicks).toBe(0);
  expect(rangeMarginCook.minPawGap).toBeGreaterThanOrEqual(-0.001);
  expect(rangeMarginCook.minFullStepPawGap).toBeGreaterThanOrEqual(-1e-5);
  expect(rangeMarginCook.delivered).toBe(true);
  expect(rangeMarginCook.at).toBe("pasta");
  expect(rangeMarginCook.kg).toBeCloseTo(0.762738078125, 6);

  // Blocked-exit negative: real solid wall behind the arm-dog refuses the south retreat with zero bypass.
  const blockedExit = await runScenario({
    sxOff: 0.36, syOff: 0.55, yaw: -2.575, goalDx: -0.05, goalDy: -0.05, walkFacing: true,
    driveDogNorth: true, expectedDogLink: "fore.right.shank", expectedCookLink: "foot_R",
    blockExitWall: true,
  });
  expect(blockedExit.wallInstalled).toBe(true);
  expect(blockedExit.sawWallStop).toBe(true);
  expect(blockedExit.overlapTicks).toBe(0);
  expect(blockedExit.minDogY).toBeGreaterThan(blockedExit.wallNorthFace);
  expect(blockedExit.minPawGap).toBeGreaterThanOrEqual(-0.001);
  expect(blockedExit.minFullStepPawGap).toBeGreaterThanOrEqual(-1e-5);
}, 120_000);
