import { expect, test } from "bun:test";
import { Box3, Group, InstancedMesh, Matrix4, Quaternion, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { optimus } from "./figures/optimus";
import { addPack } from "./figures/three-kit";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { KitchenStaffCrew, parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, type KitchenAabb, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { combiBroadsideApron, combiCookExit, combiDeliveryRoute, combiDepartureRoute, combiPanApron, combiPanEntry, combiSeat, combiServiceExit, squareCaddyInsertionM } from "./kitchen/meal_combi";
import { KitchenWalkMap, servingPassAisles } from "./kitchen/meal_navigation";
import { MealTraffic, staffTrafficAgent, TRAFFIC_STALL_S, trafficBlockers, trafficDispatch } from "./kitchen/meal_traffic";
import { MealProps } from "./kitchen/meal_props";
import { type FloorPoint, KitchenMealService, mealStations, minestroneIngredients } from "./kitchen/meal_service";
import { lemonBroccoliRecipe } from "./kitchen/meal_side";
import { broccoliPourPoint } from "./kitchen/meal_side_props";
import { warmerPanSeat } from "./kitchen/meal_warmer";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import { bodyLinkShapes, interpolatePose, kitchenLocalPoseFromThreeMatrix, type LinkMotion, planarPose, type RigidPose, solidGap, type SolidShape,
  SpatialContactWorld, staffAgentDef, type Vec3, vesselAgentDef } from "./kitchen/spatial_contacts";
import { handModel } from "./kitchen/staff_hand_contacts";

const assets = new URL("../static/kitchen/", import.meta.url);
const read = (name: string) => Bun.file(new URL(name, assets));
const loader = new GLTFLoader();
const glb = async (name: string) => (await loader.parseAsync(await read(name).arrayBuffer(), "")).scene;
const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
const metadata = await read("assets/commissary_catering_3200.site_metadata.json").json();
const stations = mealStations(manifest.fixtures);
const staff = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
const { createKitchenMovers, addRichKitchenProps }: {
  createKitchenMovers: (g: Group, s: unknown) => MovingFixtures;
  addRichKitchenProps: (s: Scene, w: number, d: number, h: number) => Group;
} = await import(new URL("kitchen_scene.mjs", assets).href);
thermal.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const twin = await import(new URL("twin/frob_kitchen_twin.js", assets).href);
twin.initSync({ module: await read("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
const cold = await import(new URL("twin/frob_kitchen_cold.js", assets).href);
cold.initSync({ module: await read("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
const lab = withColdChain(withRangeBurners(measureKitchenLab(thermal), twin), cold);

test("the loaded turn fits outside the speed racks and the straight section approaches the open oven from the south", async () => {
  const layout = manifestFromKitchenFiles(metadata, manifest),
    walls = layout.static_aabbs,
    walk = new KitchenWalkMap(layout.room_width_m, layout.room_depth_m, walls, .43, 1.85);
  const room = await glb("assets/commissary_catering_3200.glb"), moving = createKitchenMovers(room, manifest);
  const door = moving.doors.find((d) => d.door.name === "fx_combi_rollin_1_cavity_door")!;
  door.door.rotation.y -= 3 * Math.PI / 4;
  room.updateMatrixWorld(true);
  const radius = .8184, goal: [number, number] = [14.0826, 10.4955];
  const route = combiDeliveryRoute(
    walls,
    [5.17, 6.865],
    goal,
    radius,
    (a, b) => walk.route(a, b),
    door.door,
  )!;
  const boxes = (id: string) => walls.find((o) => o.id === id)!;
  const rack7 = boxes("speedrack-7"), rack8 = boxes("speedrack-8"), cart = boxes("carrier-sealed-2");
  const gate = route.findIndex((p, i) =>
    p[0] < rack7.min_m[0] && route[i + 1]![0] > rack8.max_m[0] && Math.abs(p[1] - route[i + 1]![1]) < 1e-7
  );
  expect(gate).toBeGreaterThanOrEqual(0);
  const [x, y] = route[gate]!;
  expect(x - cart.max_m[0]).toBeGreaterThan(radius);
  expect(rack7.min_m[0] - x).toBeGreaterThan(radius);
  expect(rack8.min_m[1] - y).toBeCloseTo(y - rack7.max_m[1], 8);
  expect(rack8.min_m[1] - rack7.max_m[1]).toBeLessThan(2 * radius);
  expect(route.at(-3)![1]).toBeLessThan(boxes("combi-rollin-1").min_m[1]);
  expect(route.at(-2)![1]).toBeLessThan(goal[1]);
  const cold = boxes("walkin-freezer-10x14");
  expect(route[0]![0] - cold.max_m[0]).toBeGreaterThan(1.067 + radius);
  expect(route[0]![1]).toBeGreaterThan((cold.min_m[1] + cold.max_m[1]) / 2);
  expect(route.at(-1)).toEqual(goal);
  const apron = combiPanApron(goal, stations.combi.yaw);
  const entry = combiPanEntry(goal, stations.combi.yaw);
  expect(apron[0] - boxes("holding-cab-1").max_m[0]).toBeGreaterThan(.30);
  expect(goal[1] - apron[1]).toBeCloseTo(.34, 6);
  expect(entry[1]).toBeCloseTo(goal[1], 6);
  expect(goal[0] - entry[0]).toBeCloseTo(.39, 6);
  const home: [number, number] = [3.88, 13.05];
  const depart = combiDepartureRoute(walls, [13.60, 10.45], home, (a, b) => walk.route(a, b))!;
  const clear = depart.find((p) => p[1] < boxes("combi-rollin-1").min_m[1])!;
  expect(clear[0] - boxes("holding-cab-1").max_m[0]).toBeGreaterThan(.34);
  expect(new Box3().setFromObject(door.door, true).min.x - clear[0]).toBeGreaterThan(.35);
  expect(depart.at(-1)).toEqual(home);
  expect(combiDepartureRoute(walls, home, [10, 8], (a, b) => walk.route(a, b))).toBeNull();
});

test("a northern combi delivery aligns the suspended GN load before entering the measured rack passage", async () => {
  const layout = manifestFromKitchenFiles(metadata, manifest);
  const walls = layout.static_aabbs;
  const rack = walls.find(o => o.id === "speedrack-8")!, bank = walls.find(o => o.id === "holding-cab-1")!;
  const walk = new KitchenWalkMap(layout.room_width_m, layout.room_depth_m, walls, .43, 1.85);
  const room = await glb("assets/commissary_catering_3200.glb");
  room.updateMatrixWorld(true);
  const rackBounds = new Box3().setFromObject(room.getObjectByName("fx_speedrack_8")!, true);
  const radius = .90, x = (rack.max_m[0] + bank.min_m[0]) / 2;
  // Accepted traffic path around the scale table during the five-member
  // raw shift. Its final diagonal to the west gate hit the upright at 1.297 m.
  const diversion: [number, number][] = [[7.30,12.90],[7.73,13.15],[11.55,13.16],[11.70,12.90],
    [9.70,10.50],[9.63,9.28]];
  const goalAtOven: [number, number] = [13.839, 10.3355];
  const diverted = combiDeliveryRoute(walls, [7.42,13.02], goalAtOven, radius,
    () => diversion, undefined, "broccoli-stock", true)!;
  const crossed = diverted.findIndex(p => p[0] === x && p[1] >= rack.max_m[1] + radius + .24);
  expect(crossed).toBeGreaterThan(0);
  expect(diverted[crossed + 1]![0]).toBe(x);
  expect(diverted[crossed + 1]![1]).toBeLessThan(rack.min_m[1]);
  expect(diverted).not.toContainEqual(diversion[4]!);
  expect(diverted.at(-1)).toEqual(goalAtOven);
  const route = (from: [number, number]) => combiDeliveryRoute(walls, from, [13.6506, 10.3355], radius,
    (a, b) => walk.route(a, b), undefined, "broccoli-stock")!;
  // The raw hybrid shift stalled at this actual root while the held pan struck rack 8 at 1.29 m.
  const recovery = route([11.4810204, 11.3339444]);
  const entrance = recovery.findIndex(p => Math.abs(p[0] - x) < 1e-6 && p[1] >= -rackBounds.min.z + radius + .23);
  expect(entrance).toBeGreaterThanOrEqual(0);
  const following = recovery[entrance + 1]!;
  expect(following[0]).toBeCloseTo(x, 7);
  expect(following[1]).toBeLessThan(rack.min_m[1]);
  const inPassage = route([x, 10.8]);
  expect(inPassage[0]![0]).toBeCloseTo(x, 7);
  expect(inPassage[0]![1]).toBeLessThan(10.8);
  const goal: [number, number] = [combiBroadsideApron(walls, radius)![0], 10.3355];
  // The loaded robot resumed here after yielding to the line cook. It must clear
  // the south end of the holding cabinet before crossing toward the oven apron.
  const resumed = combiDeliveryRoute(walls, [11.7209, 10.33545], goal, radius, (a, b) => walk.route(a, b),
    undefined, "broccoli-stock", true)!;
  expect(resumed[0]![0]).toBeCloseTo(x, 7);
  expect(resumed[0]![1]).toBeLessThan(rack.min_m[1] - .65);
  expect(resumed.at(-2)).toEqual(combiBroadsideApron(walls, radius)!);
  const legged = combiDeliveryRoute(walls, [5.17, 6.865], goal, radius, (a, b) => walk.route(a, b),
    undefined, "broccoli-stock", true)!;
  const apron = legged.at(-2)!, prior = legged.at(-3)!;
  expect(apron[0]).toBeCloseTo(goal[0], 8);
  expect(bank.min_m[1] - apron[1]).toBeGreaterThan(radius);
  expect(Math.abs(Math.atan2(apron[1] - prior[1], apron[0] - prior[0]))).toBeLessThan(.20);
  expect(combiDeliveryRoute(walls, apron, goal, radius, (a, b) => walk.route(a, b),
    undefined, "broccoli-stock", true)).toEqual([goal]);
});

test("the loaded arm-dog turns broadside before backing through the measured combi passage under native drive", async () => {
  expect(await initKitchenWasm()).toBeTruthy();
  const layout = manifestFromKitchenFiles(metadata, manifest);
  const oven = layout.static_aabbs.find(o => o.id === "combi-rollin-1")!;
  const warmer = layout.static_aabbs.find(o => o.id === "holding-cab-1")!;
  const spec = ARCHETYPE_CATALOG["quad-arm"]!;
  const open = oven.min_m[0] - warmer.max_m[0];
  expect(2 * spec.hull_half_len_m).toBeGreaterThan(open);
  expect(2 * spec.hull_half_wid_m).toBeLessThan(open);
  const goal: [number, number] = [combiBroadsideApron(layout.static_aabbs, .9)![0], 10.3355];
  const route = combiDeliveryRoute(layout.static_aabbs, [12, 9.20], goal, .9, (_, b) => [b],
    undefined, "broccoli-stock", true)!;
  const apron = route.at(-2)!;
  const fleet = new CommissaryFleetController(layout, "service");
  const dog = fleet.robots.find(r => r.archetype_id === "quad-arm")!;
  const yaw = stations.combi.yaw - Math.PI / 2;
  dog.pose.t = [apron[0] - .16, apron[1] + .055, 0];
  dog.yaw_rad = yaw + .20;
  dog.pose.q = [0, 0, Math.sin(dog.yaw_rad / 2), Math.cos(dog.yaw_rad / 2)];
  fleet.setPayload(dog.id, 2.20, [.61, 0, 1.20]);
  fleet.setTaskPath(dog.id, [[...apron, 0], [...goal, 0]], "Seat the frozen broccoli pan",
    { yaw, toleranceM: .012, faceDockOnApproach: true });
  const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 };
  expect(fleet.step(1 / 30, idle).engine_backend).toBe("rust-wasm-delassus-frob-lie");
  expect(dog.active_path_idx).toBe(0);
  expect(dog.raw_subgoal_blender_m.yaw).toBeCloseTo(yaw, 8);
  let inBay = 0, minClear = Infinity;
  for (let i = 0; i < 600 && !fleet.isTaskDocked(dog.id); i++) {
    fleet.step(1 / 30, idle);
    if (dog.pose.t[1] < warmer.min_m[1]) continue;
    inBay++;
    const halfX = Math.abs(Math.cos(dog.yaw_rad)) * spec.hull_half_len_m +
      Math.abs(Math.sin(dog.yaw_rad)) * spec.hull_half_wid_m;
    minClear = Math.min(minClear, dog.pose.t[0] - halfX - warmer.max_m[0], oven.min_m[0] - dog.pose.t[0] - halfX);
  }
  expect(inBay).toBeGreaterThan(4);
  expect(minClear).toBeGreaterThan(.05);
  expect(fleet.isTaskDocked(dog.id)).toBe(true);
});

test("the loaded Optimus takes the north end of the scale before turning toward the caddy bay", () => {
  const layout = manifestFromKitchenFiles(metadata, manifest), walls = layout.static_aabbs;
  const box = (id: string) => walls.find(w => w.id === id)!;
  const cart = box("carrier-sealed-3"), table = box("preptable-staging-scale"), rack = box("speedrack-8");
  const radius = .67, goal: [number, number] = [13.90754, 9.7875];
  expect(table.min_m[1] - cart.max_m[1]).toBeLessThan(2 * radius);
  const walk = new KitchenWalkMap(layout.room_width_m, layout.room_depth_m, walls, .48, 1.85);
  // The carrying route begins after the contact-accepted backstep from the drainboard.
  const clearedSink: [number, number] = [2.294585, 17.687156];
  expect(walk.clear(stations.sink.approach, stations.sink.approach)).toBe(false);
  expect(walk.clear(clearedSink, clearedSink)).toBe(true);
  const route = combiDeliveryRoute(walls, clearedSink, goal, radius,
    (a, b) => walk.route(a, b), undefined, "side-dressing", true)!;
  const passage = (rack.max_m[0] + box("holding-cab-1").min_m[0]) / 2;
  const north = route.findIndex(p => Math.abs(p[0] - passage) < 1e-6 && p[1] > table.max_m[1] + radius);
  expect(north).toBeGreaterThanOrEqual(0);
  expect(route[north + 1]![0]).toBeCloseTo(passage, 8);
  expect(route[north + 1]![1]).toBeLessThan(rack.min_m[1]);
  expect(route.at(-2)![0]).toBeGreaterThan(box("holding-cab-1").max_m[0] + 0.20);
  expect(box("combi-rollin-1").min_m[0] - route.at(-2)![0]).toBeGreaterThan(radius);
  expect(box("holding-cab-1").min_m[1] - route.at(-2)![1]).toBeGreaterThanOrEqual(0.39);
  expect(combiDeliveryRoute(walls, route.at(-2)!, goal, radius, (a, b) => walk.route(a, b),
    undefined, "side-dressing", true)).toEqual([goal]);
});

async function startColdStores(mode: "human" | "hybrid" | "prep-relief-supply") {
  expect(await initKitchenWasm()).toBeTruthy();
  const b = new KitchenMealService(stations, lab, mode, "soup-and-broccoli", "storage");
  if (mode === "human") {
    // Start the side at its cold stores so the two cooks enter the freezer and refrigerator jobs directly.
    const prepared = new KitchenMealService(stations, lab, mode, "minestrone", "pass");
    for (const job of prepared.completed) b.completed.add(job);
    b.completed.add("serve");
  } else {
    await MeshoptDecoder.ready;
    addPack("g1", new Uint8Array(await read("../figures/g1.bin").arrayBuffer()), MeshoptDecoder);
  }
  const room = await glb("assets/commissary_catering_3200.glb"), scene = new Scene();
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", assets).href);
  installEquipmentContacts(room, manifest, await glb("fixtures/equipment_contacts.glb"));
  const spec = manifest.room_shell, moving = createKitchenMovers(room, manifest);
  const rich = addRichKitchenProps(scene, spec.width_m, spec.depth_m, spec.ceiling_height_m);
  const contacts = new ServiceContacts(room, moving, rich, manifest.fixtures), cadFleet = new KitchenCadFleet();
  scene.add(room, moving.rack, cadFleet.group);
  const controller = new CommissaryFleetController(manifestFromKitchenFiles(metadata, manifest), "service");
  const props = await MealProps.load(stations, (id) => glb("meal/" + id + ".glb"));
  const cell = new MealWorkcell({ scene, controller, cadFleet, contacts, manifest }, stations, staff, lab, props);
  cell.start(mode, "soup-and-broccoli", b);
  return { b, cell, controller, props, contacts, cadFleet };
}

for (const hz of [30, 32]) test(`the P95 cook steps clear of the articulated warmer door at ${hz} Hz`, async () => {
  const { cell, controller, contacts, cadFleet } = await startColdStores("prep-relief-supply");
  const packet = controller.snapshot(), id = "chef-line", door = "fx_holding_cab_1_door", dt = 1/hz;
  // The cold shift pins the left glove here on the walk from the soup station.
  const x = 12.0767576, y = 9.8348753, yaw = -.40396073;
  const start: FloorPoint = [x - .45 * Math.cos(yaw), y - .45 * Math.sin(yaw)];
  const goal: FloorPoint = [x + .95 * Math.cos(yaw), y + .95 * Math.sin(yaw)];
  for (const recognizeDoor of [false, true]) {
    const crew = new KitchenStaffCrew(staff);
    let seq = 1, blocked = 0, retreatDistance = 0, reached = false;
    let firstStop: FloorPoint | undefined;
    crew.dispatch({ staff_id: id, preset: "p95", seq, at: {x: start[0], y: start[1], yaw},
      goal: {x: goal[0], y: goal[1]}, activity: "walk" });
    const traffic = new MealTraffic(cell["walkMap"], controller.map.room_width_m, controller.map.room_depth_m);
    traffic.observe(0, [staffTrafficAgent(crew.frames()[0]!, "crossing")]);
    let revision = traffic.plan(id, start, goal).revision, observedS = 0;
    for (let tick = 0; tick < 10 * hz && !reached; tick++) {
      const motion = crew.propose(dt), plan = traffic.current(id)!;
      if (plan.state === "yield" && plan.facing !== undefined && plan.braceArm) {
        motion[0] = crew.steadyFreeArm(id, plan.braceArm);
      }
      contacts.resolve(cadFleet, packet, packet, motion, () => {}, [], new Map(), dt, [], undefined, {
        pose: (workerId, f) => crew.previewFraction(workerId, f), physical: () => [],
      });
      const resolution = contacts.last!, accepted = resolution.agents.get(id)!;
      crew.commitFraction(id, accepted.fraction);
      const frame = crew.frames()[0]!, at: FloorPoint = [frame.root.x, frame.root.y];
      const contact = accepted.contacts.find(c => c.a.agent === door || c.b.agent === door);
      if (accepted.fraction < .02 && contact) {
        const link = contact.a.agent === id ? contact.a.link : contact.b.link;
        if (link?.endsWith("_L") && handModel("p95").bones.some(b => b.name === link)) {
          firstStop ??= at;
          blocked++;
        }
      }
      if (firstStop && plan.state === "yield" && plan.waitFor === door && plan.braceArm === "L") {
        retreatDistance = Math.max(retreatDistance, Math.hypot(at[0] - firstStop[0], at[1] - firstStop[1]));
      }
      reached = Math.hypot(at[0] - goal[0], at[1] - goal[1]) < .05;
      observedS += dt;
      // Repeat the original inward command for the negative control.
      if (!recognizeDoor || observedS < .16) continue;
      traffic.observe(observedS, [staffTrafficAgent(frame, "crossing")],
        trafficBlockers(resolution, contacts.doorIds));
      observedS = 0;
      const next = traffic.plan(id, at, goal);
      if (next.revision === revision) continue;
      revision = next.revision;
      const command = trafficDispatch(next, at);
      crew.dispatch({ staff_id: id, seq: ++seq, activity: "walk",
        goal: {x: command.stand[0], y: command.stand[1], yaw: command.facing ?? command.yaw},
        via: command.via.map(([x, y]) => ({x, y})), walk_facing_rad: command.facing });
    }
    expect(blocked).toBeGreaterThan(recognizeDoor ? 10 : 3 * hz);
    expect(reached).toBe(recognizeDoor);
    if (recognizeDoor) expect(retreatDistance).toBeGreaterThan(.24);
    else expect(retreatDistance).toBe(0);
    contacts.resolve(cadFleet, packet, packet, [], () => {}, [], new Map(), dt, []);
  }
}, 90_000);

test("the combi stays sealed while its incoming cook is at the sink and opens on approach", async () => {
  for (const near of [false, true]) {
    const {cell, b, controller, contacts} = await startColdStores("prep-relief-supply");
    const id = "chef-line", dt = 1/30;
    const start = near ? {x: 13.9, y: 9.32, yaw: 0} : {x: 2.13767, y: 18.40248, yaw: Math.PI/2};
    const crew = new KitchenStaffCrew(staff);
    crew.dispatch({staff_id:id, preset:"p95", seq:1, at:start, goal:start, activity:"walk"});
    cell["crew"] = crew;
    cell["people"] = crew.frames();
    b.assignments.set(id, {worker:id, id:"lemon-dressing", phase:"deliver", station:"combi", progress:0});
    let packet = controller.snapshot(), widest = 0;
    for (let tick=0; tick<30; tick++) {
      cell.beforeStep(dt,packet);
      packet = controller.step(dt,idleColdInput);
      cell.afterStep(packet);
      const angle = contacts.applianceDoors().combi;
      if (angle === null) throw new Error("The fitted combi has no hinge");
      widest = Math.max(widest, angle);
    }
    expect(b.assignments.get(id)?.id).toBe("lemon-dressing");
    if (near) expect(widest).toBeGreaterThan(.15);
    else expect(widest).toBeLessThan(.005);
  }
}, 30_000);

for (const hz of [30, 32]) test(`Optimus takes the lemon caddy by its opposed pads and carries it to the drainboard at ${hz} Hz`, async () => {
  const {b, cell, controller, props, cadFleet, contacts} = await startColdStores("prep-relief-supply");
  const robot = controller.robots.find(r => r.id === "optimus-01")!, id = robot.id, dt = 1 / hz;
  // Begin in the cooler aisle with the soup already charged. The caddy still rests on its original shelf.
  b.completed.add("beans-in");
  b.assignments.set(id, {worker: id, id: "lemon-wash", station: "cooler", phase: "collect", progress: 0});
  robot.pose.t = [6.7, 3.1, 0];
  robot.yaw_rad = 3.14;
  robot.pose.q = [0, 0, Math.sin(robot.yaw_rad / 2), Math.cos(robot.yaw_rad / 2)];
  let packet = controller.snapshot(), held = 0, unsupported = 0, travelM = 0, openAtPickup = false, supported = false;
  const caddy = props.cargo.get("side-lemons")!, p = new Vector3(), source = caddy.getWorldPosition(new Vector3());
  let oneSided = 0, collectedOnOnePad = 0;
  for (let tick = 0; tick < 160 * hz && !b.completed.has("lemon-wash"); tick++) {
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, idleColdInput);
    cell.afterStep(packet);
    if (tick % hz === 0) cell.advanceCooking();
    const assignment = b.assignments.get(id);
    if (assignment?.id === "lemon-wash" && assignment.phase === "collect") {
      const pads = contacts.grasp.pinchWitnesses(id, "side-lemons", cadFleet, .010);
      if (pads && Math.min(pads.index.gap_m, pads.thumb.gap_m) < 0 &&
          Math.max(pads.index.gap_m, pads.thumb.gap_m) > .0001) {
        oneSided++;
        if (cell["workers"](packet).find(w => w.id === id)?.handReady?.(assignment)) collectedOnOnePad++;
      }
    }
    if (b.lots["side-lemons"].holder !== id) continue;
    if (!held) openAtPickup = contacts.canCollect("cooler", caddy);
    held++;
    if (!contacts.grasp.opposedPinch(id, "side-lemons", cadFleet)) unsupported++;
    const dist = caddy.getWorldPosition(p).distanceTo(source);
    travelM = Math.max(travelM, dist);
    if (dist > 14) supported ||= contacts.supportsPlacement("side-lemons", id, stations.sink.fixture);
  }
  const diag = JSON.stringify({held, unsupported, travelM, supported, jobs:cell.snapshot()?.assignments});
  expect(openAtPickup, diag).toBe(true);
  expect(oneSided).toBeGreaterThan(0);
  expect(collectedOnOnePad).toBe(0);
  expect(held, diag).toBeGreaterThan(30);
  expect(unsupported, diag).toBe(0);
  expect(travelM, diag).toBeGreaterThan(14);
  expect(supported, diag).toBe(true);
  expect(b.history.find(job => job.id === "lemon-wash")?.worker, diag).toBe(id);
}, 180_000);

for (const hz of [30, 32]) test(`Optimus unloads the bottoming caddy pad before taking its weight at ${hz} Hz`, async () => {
  const record = await Bun.file(new URL("./kitchen/testdata/cold-caddy-wrist.json", import.meta.url)).json();
  const {b, cell, controller, props, cadFleet, contacts} = await startColdStores("prep-relief-supply");
  const id = "optimus-01", cargo = "side-lemons", dt = 1 / hz;
  const robot = controller.robots.find(r => r.id === id)!, caddy = props.cargo.get(cargo)!;
  b.completed.add("beans-in");
  b.assignments.set(id, {worker: id, id: "lemon-wash", station: "cooler", phase: "collect", progress: 0});
  // The original 32 Hz shift parked this caddy 8 mm inboard of the nominal slot.
  props.update(b);
  const shelfPose = kitchenLocalPoseFromThreeMatrix(caddy.matrixWorld);
  props.accept(cargo, {...shelfPose, p: [shelfPose.p[0], shelfPose.p[1] + .008, shelfPose.p[2]]});
  props.update(b);
  robot.pose.t = [6.7, 3.1, 0];
  robot.yaw_rad = 3.14;
  robot.pose.q = [0, 0, Math.sin(robot.yaw_rad / 2), Math.cos(robot.yaw_rad / 2)];
  let packet = controller.snapshot();
  for (let tick = 0; tick < 4 * hz && !contacts.canCollect("cooler", caddy); tick++) {
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, idleColdInput);
    cell.afterStep(packet);
  }
  expect(contacts.canCollect("cooler", caddy)).toBe(true);
  Object.assign(robot, {pose: record.pose, joints: record.joints, yaw_rad: record.yaw,
    roll_rad: record.roll, pitch_rad: record.pitch, linear_vel_mps: [0, 0, 0], angular_vel_rps: [0, 0, 0]});
  const dock: FloorPoint = [record.dock[0], record.dock[1]];
  cell["docks"].set(id, dock);
  cell["handStages"].set(id, {key: "lemon-wash/collect/cooler/", step: 2, closing: true});
  packet = controller.snapshot();
  cadFleet.sync(packet.robots, id, null, false);
  expect(cadFleet.restoreWorkGrip(id, {...cadFleet.saveWorkGrip(id)!, ...record.work})).toBe(true);
  contacts.resolve(cadFleet, packet, packet, [], () => {}, props.physical(b), new Map([[id, cargo]]), dt, ["walkin_door"]);
  const pads = () => contacts.grasp.pinchWitnesses(id, cargo, cadFleet, .015)!;
  const before = pads();
  expect(before.index.gap_m).toBeCloseTo(-.001989112, 6);
  expect(before.thumb.gap_m).toBeCloseTo(.001996740, 6);
  expect(contacts.grasp.opposedPinch(id, cargo, cadFleet)).toBe(false);
  expect(b.lots[cargo].holder).toBeNull();

  // Isolate the wrist at the recorded stopped chassis. The usual arm motor limits,
  // swept contacts, opposing-pad requirement and scheduler dwell still run every tick.
  let held = 0;
  for (let tick = 0; tick < 20 * hz && held < 20; tick++) {
    cell.beforeStep(dt, packet);
    if (tick === 0) {
      controller.setTaskPath(id, [[dock[0], dock[1], 0]], "Collect lemons",
        {yaw: record.dockYaw, toleranceM: record.toleranceM, faceDockOnApproach: false});
      robot.task!.holding = true;
      expect(controller.isTaskDocked(id)).toBe(true);
    }
    const next = {...packet, tick: packet.tick + 1, sim_time_s: packet.sim_time_s + dt};
    cell["accept"](packet, next);
    packet = next;
    cell.afterStep(packet);
    if (tick % hz === 0) cell.advanceCooking();
    if (tick === 0) {
      expect(pads().index.gap_m).toBeGreaterThan(before.index.gap_m + .001);
      expect(pads().thumb.gap_m).toBeLessThan(before.thumb.gap_m - .001);
      expect(b.lots[cargo].holder).toBeNull();
    }
    if (b.lots[cargo].holder === id) {
      expect(contacts.grasp.opposedPinch(id, cargo, cadFleet)).toBe(true);
      held++;
    }
  }
  expect(held).toBe(20);
  cell.dispose();
}, 60_000);

test("the rejected inward lemon pickup still stops at the Optimus hip", () => {
  // The old aisle approach proposed this motor step at 5.0 s, before either digit reached the caddy.
  const hip: LinkMotion = {
    from: { p: [5.288123615, 2.3856691171, 0.8911600061], q: [0.1378174958, 0.6858169694, 0.7005144191, -0.1412125026] },
    to: { p: [5.2881230656, 2.3856652714, 0.8911666768], q: [0.1378075498, 0.6858151405, 0.7005199384, -0.1412037116] },
  };
  const finger: LinkMotion = {
    from: { p: [5.2372020901, 2.2683790911, 0.7311220457], q: [0.1935448227, 0.2253129179, 0.9547525674, -0.0149005276] },
    to: { p: [5.1870500916, 2.3031652641, 0.7535635682], q: [0.2746960014, 0.0512066109, 0.9601661356, 0.0009909025] },
  };
  const body = optimus(false), id = "optimus-01", hipLink = "left.hip.pitch", fingerLink = "left.hand.middle.pip";
  const housing = bodyLinkShapes(body.links.find(link => link.name === hipLink)!)[1]!;
  const knuckle = bodyLinkShapes(body.links.find(link => link.name === fingerLink)!)[2]!;
  const proposed = (t: number) => solidGap(housing, interpolatePose(hip,t), knuckle, interpolatePose(finger,t)).gap;
  expect(proposed(0)).toBeGreaterThan(0);
  expect(Math.min(proposed(.5), proposed(1))).toBeLessThan(-.001);
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  const root: RigidPose = { p: [5.2881309864, 2.4807250168, 0.9660891453], q: [0.0000374025, 0.7073703679, 0.7068430929, -0.0000571071] };
  world.registerAgent({id, kind:"robot", links:[{id:hipLink, shapes:[housing]}, {id:fingerLink, shapes:[knuckle]}]});
  world.setAgentPose(id, root, {[hipLink]:hip.from, [fingerLink]:finger.from});
  const accepted = world.resolve([{id, root:{from:root, to:root}, links:{[hipLink]:hip, [fingerLink]:finger}}]).agents.get(id)!;
  expect(accepted.fraction).toBeGreaterThan(0);
  expect(accepted.fraction).toBeLessThan(.5);
  expect(accepted.contacts.some(c => c.a.link === hipLink && c.b.link === fingerLink ||
    c.a.link === fingerLink && c.b.link === hipLink)).toBe(true);
  expect(solidGap(housing, accepted.links[hipLink]!, knuckle, accepted.links[fingerLink]!).gap).toBeGreaterThanOrEqual(-1e-6);
});

test("the frozen broccoli clears the surveyed rack edge and stops when a drawn crown crosses it", async () => {
  const {contacts, props} = await startColdStores("hybrid");
  const rack = contacts.world.fixtureSolids("fx_speedrack_1").find(s => s.shape === 3389)?.solid;
  if (!rack) throw new Error("Missing fitted speed rack face 3389");
  const pan = props.cargo.get("broccoli-stock")!, shapes = pan.userData.contactShapes as SolidShape[];
  const probe: SolidShape = {kind: "sphere", c: [0,0,.066], r: 0};
  const aboveRim = shapes.filter(shape => solidGap(shape, null, probe, null).gap <= 0);
  expect(aboveRim).toHaveLength(1);
  const food = aboveRim[0]!;
  // Actual 30 Hz sprung-backstep proposal. The closest material on the rack side is lower crown 22.
  const motion: LinkMotion = {
    from:{p:[7.983050566,2.659338393,1.031383801],q:[-.001916290,-.030932077,-.058873226,.997784284]},
    to:{p:[7.981826981,2.659717044,1.029600324],q:[-.002399976,-.027319134,-.058866998,.997889063]},
  };
  const crowns = pan.getObjectByName("lower-crowns") as InstancedMesh, placed = new Matrix4();
  crowns.getMatrixAt(22, placed);
  const positions = crowns.geometry.getAttribute("position"), points: Vec3[] = [];
  for (let i = 0; i < positions.count; i++) {
    const vertex = new Vector3().fromBufferAttribute(positions, i).applyMatrix4(placed);
    points.push([vertex.x, -vertex.z, vertex.y]);
  }
  const crown: SolidShape = {kind: "hull", points};
  for (let i = 0; i <= 16; i++) {
    const pose = interpolatePose(motion, i / 16);
    const material = solidGap(crown, pose, rack, null).gap, envelope = solidGap(food, pose, rack, null).gap;
    expect(envelope).toBeGreaterThan(.023);
    expect(envelope).toBeLessThanOrEqual(material + 1e-7);
  }
  const intoCrown: RigidPose = {p: [8.004683829, 2.659337797, 1.009014218], q: motion.from.q};
  expect(solidGap(crown, intoCrown, rack, null).gap).toBeLessThan(-.0059);
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.addFixture("rack", [{shape: rack}]);
  world.registerAgent({id: "dog", kind: "robot", links: []});
  world.registerAgent(vesselAgentDef("food", [0,0,0], [food]));
  const root = planarPose(7.31, 2.43, -.088);
  world.setAgentPose("dog", root);
  world.attachVessel("food", "dog");
  const sweep = (to: RigidPose) => {
    world.setAgentPose("food", motion.from);
    return world.resolve([{id: "dog", root: {from: root, to: root}, links: {},
      carried: {food: {from: motion.from, to}}}]).agents.get("dog")!;
  };
  expect(sweep(motion.to).fraction).toBe(1);
  const stopped = sweep(intoCrown);
  expect(stopped.fraction).toBeGreaterThan(0);
  expect(stopped.fraction).toBeLessThan(1);
  expect(stopped.contacts.some(c => c.a.agent === "food" && c.b.fixture === "rack")).toBe(true);
});

test("the original inward freezer reach stops before the middle finger enters the hip housing", () => {
  // The first forbidden arm command in a storage-start mixed service, at 4049.133 s.
  const hip: LinkMotion = {
    from: { p: [4.623644388, 6.773054647, .891066548], q: [.136754267, .710553860, .670183514, -.165122804] },
    to: { p: [4.623640791, 6.773055799, .891067135], q: [.136751624, .710555473, .670182697, -.165121368] },
  };
  const finger: LinkMotion = {
    from: { p: [4.557585918, 6.650483976, .735289100], q: [.225019567, .220854901, .948896428, -.013596892] },
    to: { p: [4.505030993, 6.690597374, .763582733], q: [.318797986, .039697262, .946977694, .005021860] },
  };
  const body = optimus(false), hipLink = "left.hip.pitch", fingerLink = "left.hand.middle.pip";
  const housing = bodyLinkShapes(body.links.find(link => link.name === hipLink)!)[1]!;
  const phalanx = bodyLinkShapes(body.links.find(link => link.name === fingerLink)!)[2]!;
  const proposedGap = (t: number) => solidGap(housing, interpolatePose(hip, t), phalanx, interpolatePose(finger, t)).gap;
  expect(proposedGap(0)).toBeGreaterThan(.005);
  expect(proposedGap(.5)).toBeLessThan(-.015);
  expect(proposedGap(1)).toBeLessThan(-.014);

  const world = new SpatialContactWorld({ skin_m: .0015, slideIterations: 0 });
  const id = "optimus-01", root = planarPose(4.6238, 6.8680, Math.PI, .9661);
  world.registerAgent({ id, kind: "robot", links: [{ id: hipLink, shapes: [housing] }, { id: fingerLink, shapes: [phalanx] }] });
  world.setAgentPose(id, root, { [hipLink]: hip.from, [fingerLink]: finger.from });
  const accepted = world.resolve([{ id, root: { from: root, to: root }, links: { [hipLink]: hip, [fingerLink]: finger } }]).agents.get(id)!;
  expect(accepted.fraction).toBeGreaterThan(.01);
  expect(accepted.fraction).toBeLessThan(.15);
  expect(accepted.contacts.some(c => (c.a.link === hipLink && c.b.link === fingerLink) ||
    (c.a.link === fingerLink && c.b.link === hipLink))).toBe(true);
  expect(solidGap(housing, accepted.links[hipLink]!, phalanx, accepted.links[fingerLink]!).gap).toBeGreaterThanOrEqual(-1e-6);
});

for (const hz of [30, 32]) {
  test("G1 clears the broth tote after the metered first charge at " + hz + " Hz", async () => {
    const { b, cell, controller, contacts, props, cadFleet } = await startColdStores("hybrid");
    const id = "g1-01", dt = 1 / hz, barrier = "range aisle trolley rail";
    // The first-charge handoff with the original ingredient totes standing on the range.
    for (const job of ["board-setup", "base", "water", "produce", "beans", "dry", "wash", "board"] as const) {
      b.completed.add(job);
    }
    b.lots.base.at = b.lots.beans.at = "soup";
    b.lots.produce.at = "board";
    b.lots["dry-pasta"].at = "pasta";
    props.update(b);
    props.accept("base", {p: [14.557403, 7.825395, .914375], q: [0, 0, 0, 1]});
    props.accept("beans", {p: [14.560291, 8.563998, .914375], q: [0, 0, 0, 1]});
    const robot = controller.robots.find(r => r.id === id)!;
    robot.pose.t = [13.66, 7.5832, 0];
    robot.yaw_rad = stations.soup.yaw + Math.PI / 2;
    robot.pose.q = [0, 0, Math.sin(robot.yaw_rad / 2), Math.cos(robot.yaw_rad / 2)];
    cell["waiting"].set(id, [11.8, 8.4]);
    const input = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};
    const actor = {agent: id}, rail = {fixture: barrier};
    const tote = props.cargo.get("base")!, initialTote = tote.position.clone();
    let packet = controller.snapshot(), wet = 0, blocked = 0, removed = false, clear = false;
    let fromX: number | undefined, firstStowM: number | undefined, minRailM = Infinity, handOnTote = false;
    const previous = new Map<string, Quaternion>();
    let maxRate = 0, fastest = "", loweringTicks = 0, priorMask: number | undefined;
    let lastStage = "", integratedKg = 0, firstWet = -1, lastWet = -1, metered = 0;
    const trace = process.env.FROB_TRACE_G1_VALVE === "1";
    for (let tick = 0; tick < hz * 75 && !clear; tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, input);
      cell.afterStep(packet);
      const r = packet.robots.find(r => r.id === id)!.pose_blender_m, dose = props.soupAdditions.snapshot().firstWater;
      const release = cell["releasing"].get(id), accepted = contacts.last!.agents.get(id)!;
      const mask = cadFleet.saveWorkGrip(id)?.activeMask;
      if (trace) {
        const tap = props.soupAdditions, pad = tap["robotValve"]?.active;
        const stage = [tap["robotApproach"], tap["alignmentTries"], tap["alignment"]?.clear, !!pad,
          tap["first"].w?.phase, dose.flowKgS > 0, !!release, mask].join("/");
        if (lastStage !== stage || tick % hz === 0) {
          lastStage = stage;
          const palm = new Vector3();
          cadFleet.readToolFrame(id, palm, new Quaternion());
          const gap = pad && contacts.world.gapsBetween(pad.selector, tap["leverSelector"](), .003)[0];
          console.log(JSON.stringify({hz, tick, stage, palm: palm.sub(tap["button"]).toArray(),
            offset: tap["robotOffset"].toArray(), correction: tap["alignment"]?.correction.toArray(),
            travel: pad && tap["padTravel"](pad), gap: gap?.gap_m, normal: gap?.normal,
            fraction: accepted.fraction, contact: accepted.contacts.map(c => [c.a.link, c.b.fixture]),
            kg: b.firstWater.receivedKg, rate: dose.flowKgS, lever: dose.valveTravelM,
            x: r.x, blocked, firstStowM}));
        }
      }
      if (dose.flowKgS > 0) {
        if (firstWet < 0) firstWet = tick;
        lastWet = tick;
        if (Math.abs(dose.valveTravelM - .0015) <= .0002) metered++;
        expect(accepted.touches.some(c => c.a.link === "right.hand" && c.compliant &&
          c.b.fixture === "vessel:soup-addition-water-valve" && c.gap_m < 0)).toBe(true);
        const assignment = b.assignments.get(id)!;
        expect(props.soupAdditions.observeRobotWater(b, assignment, cadFleet, dt)).toEqual(dose);
        wet++;
        expect(release).toBeUndefined();
        expect(mask).toBe(1);
      }
      integratedKg += dose.flowKgS * dt;
      expect(dose.received.waterKg + dose.airborne.waterKg + dose.spilled.waterKg).toBeCloseTo(integratedKg, 10);
      if (!dose.complete) continue;
      let activeTick = false;
      for (const posed of cadFleet.visuals.get(id)!.posed) {
        const joint = posed.link.name;
        if (!/^right\.(shoulder\.(pitch|roll|yaw)|elbow|wrist\.(roll|pitch|yaw))$/.test(joint)) continue;
        const now = posed.node.quaternion, before = previous.get(joint);
        if (before && priorMask === 1) {
          const speed = before.angleTo(now) / dt;
          if (speed > maxRate) { maxRate = speed; fastest = joint; }
          activeTick ||= speed > .02;
        }
        if (before) before.copy(now);
        else previous.set(joint, now.clone());
      }
      if (activeTick) loweringTicks++;
      priorMask = mask;
      expect(dose.valveTravelM + dose.flowKgS + dose.airborne.waterKg + dose.spilled.waterKg).toBe(0);
      if (fromX === undefined) {
        fromX = r.x;
        contacts.world.addFixture(barrier, [{node: "rail", shape: {
          kind: "box", c: [r.x - .37, r.y, .32], half: [.012, .35, .25],
        }}]);
        const initial = contacts.world.gapsBetween(actor, rail, .65);
        expect(initial.length).toBeGreaterThan(0);
        expect(Math.min(...initial.map(g => g.gap_m))).toBeGreaterThan(.025);
      }
      handOnTote ||= accepted.contacts.some(c => c.a.link === "right.hand" && c.b.fixture === "vessel:base");
      if (!removed && accepted.contacts.some(c => c.b.fixture === barrier)) {
        blocked++;
        expect(accepted.fraction).toBeLessThan(1);
        expect(mask).toBe(1);
        expect(release?.exit).toBeDefined();
        const gaps = contacts.world.gapsBetween(actor, rail, .003);
        expect(gaps.length).toBeGreaterThan(0);
        minRailM = Math.min(minRailM, ...gaps.map(c => c.gap_m));
        if (blocked === 15) {
          contacts.world.removeFixture(barrier);
          removed = true;
        }
      }
      if (mask === 0) firstStowM ??= fromX - r.x;
      clear = !release && mask === 0 && fromX - r.x > .55;
    }
    const water = props.soupAdditions.snapshot().firstWater;
    const clearance = contacts.world.gapsBetween(actor, {fixture: "vessel:soup-addition-water-valve"}, .055);
    if (trace) console.log(JSON.stringify({event: "withdrawal", hz, firstWet, lastWet, wet, metered, integratedKg,
      peakTravelM: water.peakValveTravelM, blocked, minRailM, firstStowM, maxRate, clear, within55mm: clearance.length}));
    expect(clearance).toHaveLength(0);
    expect(water.peakValveTravelM).toBeGreaterThanOrEqual(.0015);
    expect(water.peakValveTravelM).toBeLessThan(.003);
    expect(metered).toBeGreaterThanOrEqual(.85 * (lastWet - firstWet + 1));
    expect(integratedKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 10);
    expect(wet).toBeGreaterThan(5 * hz);
    expect(b.completed.has("soup-water")).toBe(true);
    expect(b.firstWater.receivedKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 10);
    expect(blocked).toBe(15);
    expect(minRailM).toBeGreaterThanOrEqual(-1e-7);
    expect(handOnTote).toBe(false);
    expect(tote.position.distanceTo(initialTote)).toBeLessThan(.001);
    expect(firstStowM).toBeGreaterThan(.30);
    expect(clear).toBe(true);
    expect(previous.size).toBe(7);
    expect(loweringTicks).toBeGreaterThan(1);
    expect(maxRate, fastest).toBeLessThanOrEqual(3.2 + 1e-6);
  }, 90_000);
}

test("the tall cook takes the occupied board aisle around the fitted table without clipping the left hand", async () => {
  const { cell, controller, contacts, cadFleet } = await startColdStores("hybrid");
  const optimus = controller.robots.find(r => r.archetype_id === "optimus")!;
  // Accepted location after leaving the washed produce at the board.
  optimus.pose.t[0] = 3.201550;
  optimus.pose.t[1] = 13.069927;
  optimus.yaw_rad = .0042712;
  const packet = controller.snapshot(), id = "chef-line", dt = 1 / 32;
  const start: FloorPoint = [8.761, 12.939], end: FloorPoint = [1.714, 13.023];
  const { static_aabbs } = controller.map;
  const row = static_aabbs.find(fx => fx.id === "preptable-prep-4")!;
  const approach: FloorPoint = [6.7, 13.048];
  const worker = cell["workers"](packet).find(w => w.id === id)!;
  const route = cell["routeAroundCrew"]({ ...worker, position: start }, [approach, end]);
  expect(route.at(-1)).toEqual(end);
  const table = contacts.world.fixtureSolids("fx_preptable_prep_4"), glove = handModel("p95").bones;
  function gloveGap(link: string, triangle: number, pose: RigidPose) {
    const bone = glove.find(b => b.name === link), face = table.find(f => f.shape === triangle);
    if (!bone || !face) throw new Error(`Missing fitted ${link} or table triangle ${triangle}`);
    return solidGap({ kind: "hull", points: bone.vertices }, pose, face.solid, null).gap;
  }
  // The original P95 turn in 2f500e59 stopped the palm at this accepted pose on tick 102.
  const oldPalm: LinkMotion = {
    from: { p: [6.619100375, 13.709584299, .910737566], q: [.170744645, -.145319484, .948991698, .221682818] },
    to: { p: [6.619798569, 13.746601709, .909320275], q: [.173238926, -.155812551, .947338058, .219684610] },
  };
  expect(gloveGap("hand_L", 1454, oldPalm.from)).toBeCloseTo(.000748016, 7);
  expect(gloveGap("hand_L", 1454, oldPalm.to)).toBeLessThan(-.011);
  function walk(path: FloorPoint[]) {
    const crew = new KitchenStaffCrew(staff);
    const via = path.slice(0, -1).map(([x, y]) => ({ x, y }));
    crew.dispatch({ staff_id: id, preset: "p95", seq: 1, activity: "walk",
      at: { x: start[0], y: start[1], yaw: 3.089 }, via, goal: { x: end[0], y: end[1] } });
    let rounded = false, stopped: { link: string; triangle: number; gapM: number; quarterGapM: number; endGapM: number } | undefined;
    for (let tick = 0; tick < 320 && !rounded && !stopped; tick++) {
      const motion = crew.propose(dt);
      contacts.resolve(cadFleet, packet, packet, motion, () => {}, [], new Map(), dt, [], undefined, {
        pose: (workerId, f) => crew.previewFraction(workerId, f), physical: () => [],
      });
      const accepted = contacts.last?.agents.get(id);
      if (!accepted) throw new Error("The fitted cook has no accepted contact frame");
      crew.commitFraction(id, accepted.fraction);
      const [frame] = crew.frames();
      if (!frame) throw new Error("The fitted cook has no posed frame");
      const { root } = frame;
      rounded = root.y > row.max_m[1] && root.x < row.max_m[0] - .20;
      const contact = accepted.contacts.find(c => c.b.fixture === "fx_preptable_prep_4");
      if (!accepted.fraction && contact) {
        const link = contact.a.link!, triangle = contact.b.shape, hands = motion[0]!.hands!;
        const arc = { from: hands.from[link]!, to: hands.to[link]! };
        expect(gloveGap(link, triangle, arc.from)).toBeCloseTo(contact.gap_m, 8);
        stopped = { link, triangle, gapM: contact.gap_m,
          quarterGapM: gloveGap(link, triangle, interpolatePose(arc, .25)), endGapM: gloveGap(link, triangle, arc.to) };
      }
    }
    return { rounded, stopped };
  }
  // The old 30 cm root-only detour cleared that same corner on the walking grid.
  const old: FloorPoint[] = [approach, [6.9, 13.3], [6.9, 14.9], [.7, 14.9], end];
  const negative = walk(old);
  expect(negative.rounded).toBe(false);
  // The current gait brings the ring finger across the steel between two clear endpoints.
  expect(negative.stopped).toMatchObject({ link: "ring_02_L", triangle: 5028 });
  expect(negative.stopped?.gapM).toBeGreaterThanOrEqual(0);
  expect(negative.stopped?.gapM).toBeLessThan(.0008);
  expect(negative.stopped?.quarterGapM).toBeLessThan(-.005);
  expect(negative.stopped?.endGapM).toBeGreaterThan(.015);
  contacts.resolve(cadFleet, packet, packet, [], () => {}, [], new Map(), dt, []);
  expect(walk(route)).toEqual({ rounded: true, stopped: undefined });
}, 30_000);

test("the empty tall cook traverses the end of the prep row occupied by Optimus before taking the knife", async () => {
  const { b, cell, controller, contacts, props } = await startColdStores("hybrid");
  const cookId = "chef-line", robotId = "optimus-01", dt = 1 / 32;
  // The camera-clock shift held these two professionals at the southeast corner of prep table 4.
  const cookStart = { x: 7.6887874744, y: 13.191746048, yaw: 3.0969045153 };
  const robotStart = { x: 7.0953930977, y: 13.4986095845, yaw: .2207429128 };
  for (const [id, x, y, yaw] of [
    [robotId, robotStart.x, robotStart.y, robotStart.yaw],
    ["g1-01", 13.5628814, 7.0257671, .2689782],
    ["quad-arm-01", 13.1659223, 9.3950545, -.4119296],
  ] as const) {
    const robot = controller.robots.find(r => r.id === id)!;
    robot.pose.t = [x,y,0];
    robot.yaw_rad = yaw;
    robot.pose.q = [0,0,Math.sin(yaw / 2),Math.cos(yaw / 2)];
    cell["waiting"].set(id, [x,y]);
  }
  for (const job of ["board-setup", "base", "water", "produce", "beans", "dry", "wash", "board", "soup-water"] as const) {
    b.completed.add(job);
  }
  b.lots.produce.at = "board";
  b.lots.beans.at = b.lots.base.at = "soup";
  b.lots["dry-pasta"].at = "pasta";
  b.assignments.set(cookId, { id: "knife", station: "board", phase: "collect", progress: 0, worker: cookId });
  props.update(b);
  const crew = new KitchenStaffCrew(staff);
  crew.dispatch({ staff_id: cookId, preset: "p95", seq: 1, at: cookStart, goal: cookStart, activity: "walk" });
  const prep = { x: 13.5297375, y: 5.56188368, yaw: -1.5385450 };
  crew.dispatch({ staff_id: "chef-prep", preset: "p50", seq: 1, at: prep, goal: prep, activity: "walk" });
  cell["waiting"].set("chef-prep", [prep.x, prep.y]);
  cell["crew"] = crew;
  cell["people"] = crew.frames();
  let packet = controller.snapshot();
  cell.beforeStep(dt, packet);
  const traffic = cell["traffic"]!, cookTrack = traffic["tracks"].get(cookId)!, robotTrack = traffic["tracks"].get(robotId)!;
  const blockedRoute: FloorPoint = [7.05, 14.05];
  traffic["setPlan"](cookTrack, "hold", [[cookStart.x, cookStart.y]], robotId, "optimus-01 stepping clear", cookStart.yaw);
  traffic["setPlan"](robotTrack, "make-way", [blockedRoute], cookId, "separate from chef-line", robotStart.yaw);
  cell["yieldBays"].set(robotId, blockedRoute);
  const neutral = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 };
  let passed = false, yieldedOnContact = false, separationM = 0;
  for (let tick = 0; tick < 32 * 27 && !passed; tick++) {
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, neutral);
    cell.afterStep(packet);
    const cook = crew.frames().find(person => person.staff_id === cookId)!;
    if (tick === 0) {
      const hit = contacts.last!.agents.get(robotId)!.contacts.find(c =>
        c.a.link === "right.hand.thumb.ip" && c.b.agent === cookId && c.b.link === "torso_lower");
      if (!hit) throw new Error("The registered right thumb did not meet the P95 torso");
      const length = Math.hypot(hit.normal[0], hit.normal[1]);
      const away: FloorPoint = [hit.normal[0] / length, hit.normal[1] / length];
      expect(traffic["separateWaitingPeer"](cookTrack, robotTrack, [-away[0], -away[1]])).toBe(true);
      const goal = traffic.current(robotId)!.route[0]!;
      const dx = goal[0] - robotTrack.agent.position[0], dy = goal[1] - robotTrack.agent.position[1];
      const distance = Math.hypot(dx, dy);
      expect((dx * away[0] + dy * away[1]) / distance).toBeGreaterThan(.99999);
      expect(distance).toBeGreaterThan(.09);
      expect(distance).toBeLessThan(.25);
      expect(traffic.waitingForSeparation(cookId)).toBe(true);
    }
    yieldedOnContact ||= traffic.current(cookId)?.reason === "back off stopped optimus-01";
    if (yieldedOnContact) separationM = Math.max(separationM, cook.root.x - cookStart.x);
    passed = cook.root.x < 5.8 && cook.root.y > 12.38;
  }
  expect(yieldedOnContact).toBe(true);
  expect(separationM).toBeGreaterThan(.12);
  expect(passed).toBe(true);
}, 75_000);

test("the fitted combi door catches a shallow caddy bail and seals around the fully inserted caddy", async () => {
  const { controller, contacts, props, cadFleet } = await startColdStores("human");
  const frame = controller.snapshot(), caddy = props.cargo.get("side-dressing")!;
  const moveDoor = (open: boolean, loaded: boolean) => {
    const cargo = loaded ? [{ id: "side-dressing", mesh: caddy, holder: null }] : [];
    for (let tick = 0; tick < 120; tick++) {
      contacts.resolve(cadFleet, frame, frame, [], () => {}, cargo, new Map(), 1 / 30, open ? ["combi_door"] : []);
    }
  };
  moveDoor(true, false);
  expect(contacts.applianceDoors().combi!).toBeGreaterThan(2.30);
  // Accepted shallow deposit: the 18 mm bail stopped the real door 0.0074 rad short of its seal.
  caddy.position.set(14.591235805, 1.164749999, -9.970506891);
  caddy.rotation.y = .000040543;
  caddy.updateWorldMatrix(true, true);
  moveDoor(false, true);
  expect(contacts.applianceHeat().steamOn).toBe(false);
  const door = contacts.last!.agents.get("fx_combi_rollin_1_cavity_door")!;
  expect(door.contacts.some(c => c.b.fixture === "vessel:side-dressing")).toBe(true);
  combiSeat(caddy, stations.combi, true);
  const yaw = stations.combi.yaw;
  caddy.position.x += squareCaddyInsertionM * Math.cos(yaw);
  caddy.position.z -= squareCaddyInsertionM * Math.sin(yaw);
  caddy.updateWorldMatrix(true, true);
  moveDoor(false, true);
  expect(contacts.applianceDoors().combi!).toBeLessThan(.005);
  expect(contacts.applianceHeat().steamOn).toBe(true);
});

test("the empty dog clears a cook's shoe before crossing the warmer, and the cook clears the real tipping rest before turning", async () => {
  const { props, controller } = await startColdStores("human"), walls = controller.map.static_aabbs;
  const dog = ARCHETYPE_CATALOG["quad-arm"]!, stance: [number, number] = [13.83834, 10.32370];
  const chassis = { halfX: dog.hull_half_wid_m, halfY: dog.hull_half_len_m, broadside: true };
  // The CCD witness on the accepted left foot during an otherwise empty westbound exit.
  const shoe: KitchenAabb = { id: "chef-line/foot_L", min_m: [12.79754, 9.41531, .03664], max_m: [12.79754, 9.41531, .03664] };
  const open = combiServiceExit(walls, stance, chassis, [])!, occupied = combiServiceExit(walls, stance, chassis, [shoe])!;
  expect(open[1][0]).toBeLessThan(shoe.min_m[0]);
  expect(open[1][1] + chassis.halfY).toBeGreaterThan(shoe.min_m[1]);
  expect(occupied[0][0]).toBe(stance[0]);
  expect(occupied[1][1] + chassis.halfY).toBeLessThan(shoe.min_m[1] - .07);
  const range = walls.find(w => w.id === stations.soup.fixture)!, oven = walls.find(w => w.id === stations.combi.fixture)!;
  const rim = new Box3().setFromObject(props.vegetablePour.rack).min.x;
  const from: [number, number] = [13.97760, 7.82855];
  const back = combiCookExit(range, oven, from, rim)!;
  expect(back.backing).toBe(true);
  expect(back.point[1]).toBe(from[1]);
  expect(rim - back.point[0]).toBeGreaterThan(.39);
  const aisle = combiCookExit(range, oven, back.point, rim)!;
  expect(aisle.backing).toBe(false);
  expect(aisle.point[0]).toBe(back.point[0]);
  expect(combiCookExit(range, oven, aisle.point, rim)).toBeNull();
});

const idleColdInput = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0,
  steering_rad: 0, accel_mps2: 0, speed_mps: 0 };

for (const obstructed of [false, true]) test(obstructed
  ? "a trolley across the oven route stops the P95's frozen GN"
  : "the P95 seats the frozen GN on the oven rails and clears its closing door", async () => {
  const { b, cell, controller, props, contacts } = await startColdStores("prep-relief-supply");
  const id = "chef-line", cargo = "broccoli-stock", rail = "temporary trolley rail";
  // The normal storage shift had finished the bean charge and clocked out the prep cook.
  // Keep the packed GN at its original freezer seat and use the occupied aisle from that shift.
  for (const job of ["board-setup", "base", "water", "produce", "beans", "dry", "wash", "board",
    "soup-water", "knife", "load-veg", "return-veg-tray", "pasta-in", "drain", "pasta-pass", "broth", "beans-in"] as const) {
    b.completed.add(job);
  }
  b.elapsedS = 3661.6;
  b.prepClockOut = { atS: 534.166667, position: [7.34, .406] };
  const crew = new KitchenStaffCrew(staff);
  const start = { x: 13.9535825, y: 7.7950423, yaw: 0 };
  crew.dispatch({ staff_id: id, preset: "p95", seq: 1, at: start, goal: start, activity: "walk" });
  cell["crew"] = crew;
  cell["people"] = crew.frames();
  for (const [peer, x, y, yaw] of [
    ["optimus-01", 5.287420637, 2.474847854, -3.14150346],
    ["quad-arm-01", 7.162843787, 1.528186283, 3.105271785],
  ] as const) {
    const robot = controller.robots.find(r => r.id === peer)!;
    robot.pose.t = [x, y, 0];
    robot.yaw_rad = yaw;
    robot.pose.q = [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)];
    cell["waiting"].set(peer, [x, y]);
  }
  b.assignments.set(id, { id: cargo, phase: "collect", worker: id, station: "freezer", progress: 0 });
  b.assignments.set("optimus-01", { id: "lemon-wash", phase: "collect", worker: "optimus-01", station: "cooler", progress: 0 });
  const pan = props.cargo.get(cargo)!;
  const origin = pan.getWorldPosition(new Vector3()), at = new Vector3();
  let packet = controller.snapshot(), openAtPickup = false, travelM = 0, heldTicks = 0, stoppedTicks = 0;
  const cook = cell["workers"](packet).find(worker => worker.id === id)!;
  expect(cell["routeAroundCrew"](cook, [], true)).toEqual([]);
  let shelfContacts = 0, satOnRail = false, minTrolleyGapM = Infinity;
  for (let tick = 0; tick < 85 * 30; tick++) {
    cell.beforeStep(1 / 30, packet);
    packet = controller.step(1 / 30, idleColdInput);
    cell.afterStep(packet);
    if (b.lots[cargo].holder === id) {
      if (heldTicks === 0) {
        openAtPickup = contacts.canCollect("freezer", pan);
        // Rolled across the last leg to the oven once the cook has the pan: with it the cook comes down the aisle at
        // x = 11.7 m and turns east there. Standing there earlier it would stop the cook on the way to the freezer.
        if (obstructed) {
          contacts.world.addFixture(rail, [{ shape: { kind: "box", c: [12.9, 9.1, 1.23], half: [.02, .36, .10] } }]);
        }
      }
      heldTicks++;
      travelM = Math.max(travelM, origin.distanceTo(pan.getWorldPosition(at)));
      const accepted = contacts.last!.agents.get(id)!;
      for (const hit of accepted.contacts) {
        if (hit.a.agent !== cargo) continue;
        if (hit.b.fixture === "fx_shelving_pack_1") shelfContacts++;
        if (hit.b.node === "combi pan support rail" && hit.normal[2] > .9) satOnRail = true;
        if (hit.b.fixture === rail && accepted.fraction < .001) {
          stoppedTicks++;
          minTrolleyGapM = Math.min(minTrolleyGapM, hit.gap_m);
        }
      }
    }
    if (stoppedTicks >= 30 || b.completed.has(cargo) && contacts.applianceHeat().steamOn) break;
  }
  expect(openAtPickup).toBe(true);
  expect(heldTicks).toBeGreaterThan(30);
  expect(shelfContacts).toBe(0);
  if (obstructed) {
    expect(stoppedTicks).toBeGreaterThanOrEqual(30);
    expect(minTrolleyGapM).toBeGreaterThanOrEqual(-1e-6);
    expect(b.lots[cargo].holder).toBe(id);
    expect(b.completed.has(cargo)).toBe(false);
  } else {
    expect(travelM).toBeGreaterThan(10);
    expect(satOnRail).toBe(true);
    expect(b.history.find(h => h.id === cargo)?.worker).toBe(id);
    expect(b.lots[cargo].holder).toBeNull();
    expect(contacts.applianceHeat().steamOn).toBe(true);
  }
}, 160_000);

for (const [hz, obstructed] of [[30, false], [32, false], [30, true]] as const) test(
  `the P95 carries the hot broccoli pan from the warmer to a ${obstructed ? "blocked" : "clear"} serving shelf at ${hz} Hz`,
  async () => {
    const { b, cell, controller, props, contacts } = await startColdStores("human");
    const id = "chef-line", cargo = "side-pan", blocker = "steel pan on the serving shelf";
    cell["crew"].release("chef-prep");
    // Start this transfer with a cooked, dressed pan in the holding cabinet.
    for (const job of ["broccoli-stock", "lemon-wash", "lemon-dressing"] as const) {
      expect(b.side.pickup(job) && b.side.complete(job)).toBe(true);
      b.completed.add(job);
    }
    for (let s = 0; s < 900 && !b.side.ready("broccoli-finish"); s++) b.side.advance(1);
    expect(b.side.complete("broccoli-finish")).toBe(true);
    expect(b.side.pickup("broccoli-hold") && b.side.complete("broccoli-hold")).toBe(true);
    b.completed.add("broccoli-finish");
    b.completed.add("broccoli-hold");
    b.lots[cargo].at = "warmer";
    b.lots[cargo].kg = b.side.panKg;
    for (const spent of ["broccoli-stock", "side-dressing", "side-lemons"] as const) {
      b.lots[spent].at = "in-pot";
      b.lots[spent].kg = 0;
    }
    const target = new Group(), pan = props.cargo.get(cargo)!;
    props["seat"](target, cargo, "pass");
    const {x, y, z} = target.position;
    if (obstructed) contacts.world.addFixture(blocker, [{shape: {
      kind: "box", c: [x, -z, y + .050], half: [.17, .22, .050],
    }}]);
    const mass = b.lots[cargo].kg, shelf = "fx_" + stations.pass.fixture.replaceAll("-", "_");
    const freeHand = new Set(handModel("p95").bones.filter(bone => bone.name.endsWith("_L")).map(bone => bone.name));
    freeHand.add("hand_L");
    let packet = controller.snapshot(), held = 0, stopped = 0, minTorsoGap = .10, minFreeHandGap = .10;
    let seated = false, withdrawn = false;
    for (let i = 0; i < 65 * hz && !withdrawn && stopped < hz; i++) {
      cell.beforeStep(1 / hz, packet);
      packet = controller.step(1 / hz, idleColdInput);
      cell.afterStep(packet);
      const accepted = contacts.last?.agents.get(id);
      if (accepted?.carried[cargo]) {
        held++;
        for (const c of contacts.world.gapsBetween({agent: id}, {agent: cargo}, .10)) {
          if (c.a.link === "torso_upper" || c.a.link === "torso_lower") minTorsoGap = Math.min(minTorsoGap, c.gap_m);
          if (c.a.link && freeHand.has(c.a.link)) minFreeHandGap = Math.min(minFreeHandGap, c.gap_m);
        }
        if (accepted.fraction < .02 && accepted.contacts.some(c => c.a.agent === cargo && c.b.fixture === blocker)) stopped++;
      }
      if (b.completed.has("broccoli-pass") && !b.lots[cargo].holder) {
        seated = Boolean(contacts.world.restingSupport(cargo, null, shelf, .002, .88));
        withdrawn = seated && !contacts.world.gapsBetween({agent: id}, {agent: cargo}, .012).length;
      }
    }
    expect(held).toBeGreaterThan(hz);
    expect(minTorsoGap).toBeGreaterThan(0);
    expect(minFreeHandGap).toBeGreaterThan(0);
    expect(b.lots[cargo].kg).toBe(mass);
    expect(withdrawn).toBe(!obstructed);
    if (obstructed) {
      expect(stopped).toBe(hz);
      expect(b.lots[cargo].holder).toBe(id);
      expect(b.completed.has("broccoli-pass")).toBe(false);
    } else {
      expect(pan.getWorldPosition(new Vector3()).distanceTo(target.position)).toBeLessThan(.025);
      expect(pan.getWorldQuaternion(new Quaternion()).angleTo(target.quaternion)).toBeLessThan(.035);
      expect(b.side.temperatureC).toBeGreaterThan(lemonBroccoliRecipe.hotHoldC);
      let plated = 0, shoeStops = 0;
      const pos = new Vector3();
      for (let i = 0; i < 410 * hz && !b.completed.has("broccoli-serve"); i++) {
        cell.beforeStep(1 / hz, packet);
        packet = controller.step(1 / hz, idleColdInput);
        cell.afterStep(packet);
        const actor = contacts.last?.agents.get(id);
        if (actor && actor.fraction < .02 && actor.contacts.some(c =>
          c.a.agent === id && c.a.link === "foot_R" && c.b.fixture === "fx_preptable_prep_2")) shoeStops++;
        const served = b.portionsServed("broccoli");
        if (served > plated) {
          const objects = props.physical(b), bowl = objects.find(o => o.id === "broccoli-bowl-" + (1 + Math.floor(plated / 5)))!;
          const ladle = objects.find(o => o.id === "service-ladle")!;
          expect(ladle.holder).toBe(id);
          expect(served).toBe(plated + 1);
          expect(ladle.mesh.getObjectByName("pour_target")!.getWorldPosition(pos).distanceTo(broccoliPourPoint(bowl.mesh))).toBeLessThan(.035);
          expect(b.side.temperatureC).toBeGreaterThan(lemonBroccoliRecipe.hotHoldC);
          plated = served;
        }
      }
      expect(shoeStops).toBe(0);
      expect(b.completed.has("broccoli-serve")).toBe(true);
      expect(b.side.dishes.map(dish => dish.portions)).toEqual([5, 5, 5, 5, 5]);
      expect(b.side.dishes.reduce((kg, dish) => kg + dish.kg, 0)).toBeCloseTo(mass, 7);
    }
  }, 120_000);

test("the filled dressing caddy stops on the P95 torso when pulled inward at the sink", async () => {
  const { cell, props } = await startColdStores("prep-relief-supply");
  const cook = "chef-line", cargo = "side-dressing";
  const body = cell["crew"].propose(0).find(p => p.staff_id === cook)!;
  const torso = staffAgentDef(cook, body.volumes_from).links.find(link => link.id === "torso_lower")!;
  const shapes = visibleSolids(props.cargo.get(cargo)!);
  const world = new SpatialContactWorld({ skin_m: .0015, slideIterations: 0 });
  world.registerAgent({id:cook, kind:"human", links:[torso]});
  world.registerAgent(vesselAgentDef(cargo, [0,0,0], shapes));
  // Actual first blocked inward proposal after the original caddy was lifted off the sink.
  const axis: RigidPose["q"] = [.000836036, -.000925256, .7072885133, .7069239025];
  const from: RigidPose = {p:[2.096964868, 18.789254613, .9865924774], q:axis};
  const to: RigidPose = {p:[2.096964868, 18.7428426828, .9889991585], q:axis};
  const lower: RigidPose = {p:[2.1376655363, 18.4024824752, 1.112575], q:[0,0,0,1]};
  const root = planarPose(2.1376655363,18.4024824752,Math.PI/2);
  const links = {torso_lower: {from:lower, to:lower}};
  world.setAgentPose(cook,root,{torso_lower:lower});
  world.attachVessel(cargo,cook);
  world.setAgentPose(cargo,from);
  const collision = world.resolve([{id:cook,root:{from:root,to:root},links,carried:{[cargo]:{from,to}}}]).agents.get(cook)!;
  expect(solidGap(shapes[13]!,to,torso.shapes[0]!,lower).gap).toBeLessThan(-.02);
  expect(collision.fraction).toBeLessThan(.03);
  expect(collision.contacts.some(c => c.a.agent === cargo && c.a.shape === 13 && c.b.link === "torso_lower")).toBe(true);
}, 15_000);

test("the recorded loaded turn into the packing shelf still stops the pan", async () => {
  const { contacts, props } = await startColdStores("human");
  const id = "chef-line", cargo = "broccoli-stock", shelf = "fx_shelving_pack_1";
  const geometry = contacts.world.fixtureSolids(shelf);
  const world = new SpatialContactWorld({ skin_m: .0015, slideIterations: 0 });
  world.addFixture(shelf, geometry.map(s => ({ shape: s.solid, node: s.node })));
  world.registerAgent({ id, kind: "human", links: [] });
  world.registerAgent(vesselAgentDef(cargo, [0, 0, 0], props.cargo.get(cargo)!.userData.contactShapes));
  const root = planarPose(9.4964635883, 3.0878014127, .1505857542);
  // Captured P95 proposal from the normal raw shift at the packing shelf corner.
  const motion: LinkMotion = {
    from: { p: [10.04394102027, 3.03796324221, 1.22832], q: [0, 0, -.07522175785, -.99716683015] },
    to: { p: [10.04570717726, 3.13848648797, 1.22832], q: [0, 0, -.14148321710, -.98994065442] },
  };
  world.setAgentPose(id, root);
  world.attachVessel(cargo, id);
  const attempt = (to: RigidPose) => {
    world.setAgentPose(cargo, motion.from);
    return world.resolve([{ id, root: { from: root, to: root }, links: {}, carried: { [cargo]: { from: motion.from, to } } }]).agents.get(id)!;
  };
  const blocked = attempt(motion.to);
  const contact = blocked.contacts.find(c => c.a.agent === cargo && c.b.fixture === shelf);
  expect(blocked.fraction).toBe(0);
  expect(contact?.gap_m).toBeCloseTo(.000716365, 6);
  const [x, y, z] = motion.from.p;
  expect(attempt({ p: [x - .05, y, z], q: motion.from.q }).fraction).toBe(1);
});

test("the P50 cook withdraws the actual lemon caddy past his left fingertips and delivers it to the sink", async () => {
  const { b, cell, controller, props, contacts } = await startColdStores("human");
  // Replay the worker allocation observed in the raw mixed shift. The caddy starts on its shelf.
  const cook = "chef-prep";
  b.assignments.set(cook, { id: "lemon-wash", worker: cook, station: "cooler", phase: "collect", progress: 0 });
  const caddy = props.cargo.get("side-lemons")!;
  const source = caddy.getWorldPosition(new Vector3()), position = new Vector3();
  let packet = controller.snapshot(), travel = 0, shelfGap = Infinity;
  for (let tick = 0; tick < 120 * 30 && !b.completed.has("lemon-wash"); tick++) {
    cell.beforeStep(1 / 30, packet);
    packet = controller.step(1 / 30, idleColdInput);
    cell.afterStep(packet);
    if (b.lots["side-lemons"].holder !== cook) continue;
    const distance = caddy.getWorldPosition(position).distanceTo(source);
    travel = Math.max(travel, distance);
    if (distance < .60) {
      for (const link of ["pinky_03_L", "ring_03_L"]) {
        const gaps = contacts.world.gapsBetween({agent: cook, link}, {fixture: "vessel:cooler-shelf"}, .55);
        for (const contact of gaps) shelfGap = Math.min(shelfGap, contact.gap_m);
      }
    }
  }
  const state = cell.snapshot()!;
  const diagnostic = JSON.stringify({ travel, shelfGap, history: state.history,
    assignments: state.assignments, contact: state.contacts[0] });
  expect(Number.isFinite(shelfGap), diagnostic).toBe(true);
  expect(shelfGap, diagnostic).toBeGreaterThanOrEqual(-1e-6);
  expect(travel, diagnostic).toBeGreaterThan(14);
  expect(b.history.find(job => job.id === "lemon-wash")?.worker).toBe(cook);
  expect(b.lots["side-lemons"].holder).toBeNull();
  expect(b.side.rindKg).toBeGreaterThan(0);
}, 120_000);

test.each([30, 32])(
  "the cooks take both cold loads, seat the broccoli behind the sealing oven door and wash the citrus at %i Hz",
  async (hz) => {
    const { b, cell, controller, props, contacts } = await startColdStores("human");
    const caddy = props.cargo.get("side-lemons")!;
    const source = caddy.getWorldPosition(new Vector3()),
      g0 = props.cargoGripWorld("side-lemons", new Vector3(), "cook")!;
    const robotGrip = props.cargoGripWorld("side-lemons", new Vector3(), "humanoid")!;
    expect(g0.y - robotGrip.y).toBeCloseTo(.133, 6);
    const dt = 1 / hz;
    let packet = controller.snapshot(), held = 0, furthest = 0, open = false, owner = "";
    let freeFingerGapM = Infinity;
    let frozenHeld = 0, frozenOpen = false, ovenAisle = false, panCarryM = 0, sealedWithStock = false;
    let sealedAfterDressing = false;
    const freezerPan = props.cargo.get("broccoli-stock")!;
    const panSource = freezerPan.getWorldPosition(new Vector3()), panPosition = new Vector3();
    for (let t = 0; t < 180 / dt && !sealedAfterDressing; t++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleColdInput);
      cell.afterStep(packet);
      if (t % hz === 0) cell.advanceCooking();
      sealedWithStock ||= b.completed.has("broccoli-stock") && contacts.applianceHeat().steamOn &&
        b.side.steamHeatJ > 0;
      sealedAfterDressing ||= sealedWithStock && b.completed.has("lemon-dressing") && contacts.applianceHeat().steamOn;
      const holder = b.lots["side-lemons"].holder;
      if (!held && b.assignments.get("chef-line")?.id === "lemon-wash") {
        const gaps = contacts.world.gapsBetween(
          {agent: "chef-line", link: "ring_02_L"}, {agent: "fx_walkin_cooler_14x16_cam_door"}, .40,
        );
        for (const contact of gaps) freeFingerGapM = Math.min(freeFingerGapM, contact.gap_m);
      }
      if (holder) {
        if (held === 0) {
          const load = props.loadFor(b, holder)!;
          expect(load.kg).toBeCloseTo(b.lots["side-lemons"].kg + .28, 8);
          expect(load.size_m![0]).toBeCloseTo(.25, 5);
          expect(load.size_m![2]).toBeCloseTo(.167, 5);
        }
        owner = holder;
        held++;
        furthest = Math.max(furthest, source.distanceTo(caddy.getWorldPosition(new Vector3())));
        open ||= contacts.canCollect("cooler", caddy);
      }
      if (b.lots["broccoli-stock"].holder) {
        if (frozenHeld === 0) {
          const load = props.loadFor(b, b.lots["broccoli-stock"].holder)!;
          expect(load.kg).toBeCloseTo(b.lots["broccoli-stock"].kg + .82, 8);
          expect(load.size_m![0]).toBeCloseTo(.508, 4);
          expect(load.size_m![1]).toBeGreaterThan(.3048);
          expect(load.size_m![2]).toBeCloseTo(.157, 4);
        }
        frozenHeld++;
        frozenOpen ||= contacts.canCollect("freezer", freezerPan);
        freezerPan.getWorldPosition(panPosition);
        panCarryM = Math.max(panCarryM, panPosition.distanceTo(panSource));
        ovenAisle ||= panPosition.x > 13.40 && -panPosition.z > 9.20;
      }
    }
    const last = cell.snapshot()!;
    const diagnostic = JSON.stringify({
      assignments: last.assignments,
      history: last.history,
      contacts: last.contacts.slice(0, 3),
      held,
      owner,
      freeFingerGapM,
      furthest,
      frozenHeld,
      frozenOpen,
      ovenAisle,
      panCarryM,
      sealedWithStock,
      sealedAfterDressing,
      side: b.side.stage,
    });
    expect(held, diagnostic).toBeGreaterThan(10);
    expect(owner, diagnostic).toBe("chef-line");
    expect(Number.isFinite(freeFingerGapM), diagnostic).toBe(true);
    expect(freeFingerGapM, diagnostic).toBeGreaterThan(.001);
    expect(open).toBe(true);
    expect(furthest, diagnostic).toBeGreaterThan(14);
    expect(b.completed.has("lemon-wash"), diagnostic).toBe(true);
    expect(b.lots["side-lemons"].holder).toBeNull();
    expect(b.side.rindKg).toBeGreaterThan(0);
    expect(frozenHeld, diagnostic).toBeGreaterThan(10);
    expect(frozenOpen, diagnostic).toBe(true);
    expect(panCarryM, diagnostic).toBeGreaterThan(8.5);
    expect(ovenAisle, diagnostic).toBe(true);
    expect(sealedWithStock, diagnostic).toBe(true);
    expect(sealedAfterDressing, diagnostic).toBe(true);
  },
  120_000,
);

test("a cook rounds the fitted pass to the ladle and an idle cook clears the serving frontage", () => {
  const layout = manifestFromKitchenFiles(metadata, manifest), walls = layout.static_aabbs;
  const pass = walls.find(box => box.id === stations.pass.fixture)!, board = walls.find(box => box.id === stations.board.fixture)!;
  const aisles = servingPassAisles(walls, pass.id, board.id)!;
  const fullStride = new KitchenWalkMap(layout.room_width_m, layout.room_depth_m, walls, .66, 1.85);
  const dock: [number, number] = [4.573, 13.041];
  const route = aisles.rackRoute([6.08, pass.max_m[1] + .33], dock)!;
  expect(route.at(-1)).toEqual(dock);
  expect(route[0]![1] - pass.max_m[1]).toBeGreaterThan(.66);
  expect(route[1]![0] - pass.max_m[0]).toBeGreaterThan(.66);
  expect(pass.min_m[1] - route[2]![1]).toBeGreaterThan(.66);
  expect(fullStride.clear(route[0]!, route[1]!)).toBe(true);
  expect(fullStride.clear(route[1]!, route[2]!)).toBe(true);
  expect(fullStride.clear(route[0]!, dock)).toBe(false);
  expect(aisles.rackRoute(dock, dock)).toBeUndefined();
  expect(aisles.rackRoute(route[0]!, route[0]!)).toBeUndefined();
  const bay = aisles.waitingBay([3.88, 13.05])!;
  expect(bay[0]).toBeCloseTo((board.min_m[0] + board.max_m[0]) / 2, 6);
  expect(bay[1]).toBeCloseTo(route[2]![1], 6);
  expect(aisles.waitingBay(bay)).toBeUndefined();
  // The actual P95 cook's free left hand reaches the southwest steel corner if
  // the body turns for the range immediately after parking the service ladle.
  const rackingStance: [number, number] = [4.31647, 13.42966];
  const back = aisles.backFromRack(rackingStance)!;
  expect(back[0]).toBe(rackingStance[0]);
  expect(back[1]).toBeCloseTo(bay[1], 6);
  expect(fullStride.clear(rackingStance, rackingStance)).toBe(false);
  expect(fullStride.clear(back, back)).toBe(true);
  expect(aisles.backFromRack(back)).toBeUndefined();
});

test("from raw storage the arm-dog and Optimus supply the combi and the cook serves the same hot GN into five family bowls", async () => {
  const { b, cell, controller, props, contacts, cadFleet } = await startColdStores("hybrid");
  const pan = props.cargo.get("broccoli-stock")!, caddy = props.cargo.get("side-lemons")!;
  const dressing = props.cargo.get("side-dressing")!, raised = dressing.getObjectByName("meal_grip_cook")!;
  const rawBail = caddy.getObjectByName("meal_grip_cook")!;
  const cooked = props.cargo.get("side-pan")!, metal = cooked.getObjectByName("hotel-pan")!;
  const ovenFront = controller.map.static_aabbs.find(w => w.id === stations.combi.fixture)!.min_m[0];
  const metalBounds = new Box3();
  const holdingSeat = new Group();
  warmerPanSeat(holdingSeat, stations.warmer);
  const rack = controller.map.static_aabbs.find(w => w.id === "speedrack-8")!;
  const southRack = controller.map.static_aabbs.find(w => w.id === "speedrack-7")!;
  const shelf = new Group(), normal = new Vector3(Math.cos(stations.combi.yaw), 0, -Math.sin(stations.combi.yaw));
  combiSeat(shelf, stations.combi, true);
  const origin = pan.getWorldPosition(new Vector3()), citrusOrigin = caddy.getWorldPosition(new Vector3());
  const pos = new Vector3();
  const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 };
  let packet = controller.snapshot(), distance = 0, freezerOpen = false, broadside = false;
  let frozenCarryTicks = 0, firstLostPinch: number | undefined, supportedOnRail = false;
  let heat = 0, citrusTravelM = 0, coolerOpen = false, drainboardSupport = false, sinkRetreatM = 0;
  let sinkRoot: [number, number] | undefined, heldRawBail = false;
  let dressingOrigin: Vector3 | undefined, dressingTravelM = 0, graspedRaisedBail = false, supportedSquare = false;
  let furthestInsert = -Infinity, backtrackM = 0;
  let sealedAfterDressing = false;
  let dressingAtSealKg = 0, extracted = false, carryTemperatureC = 0, loadedKg = 0;
  let crossedRackSquare = false, supportedOnSlide = false, openToSlide = 0;
  let warmPlacementM = Infinity, holdingC = 0, passOnSteel = false, approachedFromNorth = false;
  let seatedAtPass = false, atPassC = 0, plated = 0, minServingC = Infinity, ladenFlorets = 0;
  let rackFeet: [number, number] | undefined, rackWalkM = 0;
  const loadedPortions = new Set<number>();
  const passTable = controller.map.static_aabbs.find(w => w.id === stations.pass.fixture)!;
  // The heat step reads the last accepted door angle. Its first positive joules
  // arrive on the tick after the solver first accepts the fully sealed leaf.
  for (let i = 0; i < 6800 * 30 && b.elapsedS < 6800 && !b.completed.has("broccoli-serve"); i++) {
    cell.beforeStep(1 / 30, packet);
    packet = controller.step(1 / 30, idle);
    cell.afterStep(packet);
    if (i % 30 === 0) cell.advanceCooking();
    if (b.lots["broccoli-stock"].holder === "quad-arm-01") {
      const carrier = "quad-arm-01", stock = "broccoli-stock";
      if (!frozenCarryTicks) {
        freezerOpen = contacts.canCollect("freezer", pan);
        expect(props.loadFor(b, carrier)?.kg).toBeCloseTo(b.lots[stock].kg + .82, 8);
      }
      frozenCarryTicks++;
      if (!contacts.grasp.opposedPinch(carrier, stock, cadFleet)) firstLostPinch ??= i;
      // A rejected sweep can touch the rail while the accepted steel is
      // still above it. Require actual support during the handoff.
      const step = contacts.last?.agents.get(carrier);
      if (step?.contacts.some(hit => hit.a.agent === stock && hit.b.node === "combi pan support rail" && hit.normal[2] > .9)) {
        supportedOnRail ||= contacts.supportsPlacement(stock, carrier, stations.combi.fixture);
      }
      distance = Math.max(distance, origin.distanceTo(pan.getWorldPosition(pos)));
      const r = packet.robots.find(r => r.id === carrier)!.pose_blender_m;
      broadside ||= r.x > 13.6 && r.y > 10 && Math.abs(Math.sin(r.yaw) + 1) < .005;
    }
    if (b.lots["side-lemons"].holder === "optimus-01") {
      coolerOpen ||= contacts.canCollect("cooler", caddy);
      heldRawBail ||= cadFleet.workContactReached("optimus-01", rawBail.getWorldPosition(pos), .018) &&
        !cadFleet.workContactReached("optimus-01", pos, .024);
      citrusTravelM = Math.max(citrusTravelM, citrusOrigin.distanceTo(caddy.getWorldPosition(pos)));
      if (citrusTravelM > 14) drainboardSupport ||= contacts.supportsPlacement("side-lemons", "optimus-01", stations.sink.fixture);
      if (drainboardSupport && !sinkRoot) {
        const root = packet.robots.find(r => r.id === "optimus-01")!.pose_blender_m;
        sinkRoot = [root.x, root.y];
      }
    } else if (sinkRoot && b.completed.has("lemon-wash")) {
      const root = packet.robots.find(r => r.id === "optimus-01")!.pose_blender_m;
      sinkRetreatM = Math.max(sinkRetreatM, Math.hypot(root.x - sinkRoot[0], root.y - sinkRoot[1]));
    }
    if (b.lots["side-dressing"].holder === "optimus-01") {
      if (!dressingOrigin) dressingOrigin = dressing.getWorldPosition(new Vector3());
      dressingTravelM = Math.max(dressingTravelM, dressingOrigin.distanceTo(dressing.getWorldPosition(pos)));
      if (dressingTravelM > 10) {
        const offset = pos.clone().sub(shelf.position), depth = offset.dot(normal);
        const lateral = Math.abs(normal.z * offset.x - normal.x * offset.z);
        if (depth > -.46 && lateral < .015) {
          furthestInsert = Math.max(furthestInsert, depth);
          backtrackM = Math.max(backtrackM, furthestInsert - depth);
        }
      }
      graspedRaisedBail ||= cadFleet.workContactReached("optimus-01", raised.getWorldPosition(pos), .018) &&
        !cadFleet.workContactReached("optimus-01", pos, .024);
      if (!supportedSquare && dressingTravelM > 10 && contacts.supportsPlacement("side-dressing", "optimus-01", stations.combi.fixture)) {
        const axis = new Vector3(1, 0, 0).applyQuaternion(dressing.getWorldQuaternion(new Quaternion()));
        supportedSquare = Math.cos(Math.atan2(-axis.z, axis.x) - stations.combi.yaw) > Math.cos(.035);
      }
    }
    if (contacts.applianceHeat().steamOn) {
      heat = Math.max(heat, b.side.steamHeatJ);
      sealedAfterDressing ||= b.completed.has("lemon-dressing") && b.lots["side-dressing"].at === "combi" &&
        !b.lots["side-dressing"].holder;
      if (sealedAfterDressing) dressingAtSealKg = Math.max(dressingAtSealKg, b.lots["side-dressing"].kg);
    }
    const cook = b.lots["side-pan"].holder;
    if (b.lots["side-pan"].at === "pass" && !cook && b.completed.has("broccoli-pass")) {
      seatedAtPass = true;
      atPassC = Math.max(atPassC, b.side.temperatureC);
    }
    const fill = props.tools.portion(), served = b.portionsServed("broccoli");
    if (served === lemonBroccoliRecipe.portions) {
      const serve = [...b.assignments.values()].find(job => job.id === "broccoli-serve");
      if (serve && !props.physical(b).find(prop => prop.id === "service-ladle")!.holder) {
        const root = cell.snapshot()!.people.find(person => person.id === serve.worker)!.root;
        rackFeet ??= [root.x, root.y];
        rackWalkM = Math.max(rackWalkM, Math.hypot(root.x - rackFeet[0], root.y - rackFeet[1]));
      }
    }
    if (fill?.component === "broccoli" && !loadedPortions.has(fill.ordinal)) {
      // The browser renders the accepted mechanics before inspecting the food on the ladle.
      cell.syncVisuals();
      const ladle = props.physical(b).find(p => p.id === "service-ladle")!;
      const rim = ladle.mesh.getObjectByName("pour_target")!;
      const spoonful = rim.children.find(c => c.name.startsWith("spoonful-broccoli-"));
      const count = Math.round(105 * (25 - fill.ordinal) / 25) - Math.round(105 * (24 - fill.ordinal) / 25);
      expect(spoonful?.visible).toBe(true);
      expect(spoonful!.name).toBe("spoonful-broccoli-" + count);
      expect(ladle.holder && contacts.last?.agents.get(ladle.holder)?.carried["service-ladle"]).toBeTruthy();
      loadedPortions.add(fill.ordinal);
      ladenFlorets += count;
    }
    if (served > plated) {
      const objects = props.physical(b), ladle = objects.find(p => p.id === "service-ladle")!.mesh;
      const bowl = objects.find(p => p.id === "broccoli-bowl-" + (1 + Math.floor(plated / 5)))!.mesh;
      expect(served).toBe(plated + 1);
      expect(loadedPortions.has(plated)).toBe(true);
      expect(ladle.getObjectByName("pour_target")!.getWorldPosition(pos).distanceTo(broccoliPourPoint(bowl))).toBeLessThan(.035);
      minServingC = Math.min(minServingC, b.side.temperatureC);
      plated = served;
    }
    if (b.lots["side-pan"].at === "warmer" && !cook) {
      warmPlacementM = Math.min(warmPlacementM, cooked.getWorldPosition(pos).distanceTo(holdingSeat.position));
      holdingC = b.side.temperatureC;
    }
    if (b.completed.has("lemon-dressing")) {
      const { x, y, yaw } = packet.robots.find(r => r.id === "optimus-01")!.pose_blender_m;
      crossedRackSquare ||= x > rack.min_m[0] && x < rack.max_m[0] &&
        Math.abs(y - (southRack.max_m[1] + rack.min_m[1]) / 2) < .045 && Math.cos(yaw - stations.combi.yaw) > .998;
    }
    if (cook && b.completed.has("broccoli-finish") && contacts.last?.agents.get(cook)?.carried["side-pan"]) {
      metalBounds.setFromObject(metal, true);
      if (!extracted && metalBounds.max.x < ovenFront - .05) {
        extracted = true;
        carryTemperatureC = b.side.temperatureC;
        loadedKg = b.lots["side-pan"].kg;
      }
      if (contacts.last.agents.get(cook)!.contacts.some(c =>
        c.a.agent === "side-pan" && c.b.node === "holding pan slide" && c.normal[2] > .98)) {
        supportedOnSlide = true;
        openToSlide = Math.max(openToSlide, contacts.applianceDoors().holding ?? 0);
      }
      if (b.assignments.get(cook)?.id === "broccoli-pass" && b.assignments.get(cook)?.phase === "deliver" &&
        contacts.supportsPlacement("side-pan", cook, stations.pass.fixture)) {
        passOnSteel = true;
        const carrier = cell.snapshot()!.people.find(person => person.id === cook)!;
        approachedFromNorth ||= carrier.root.y > passTable.max_m[1] && Math.sin(carrier.root.yaw) < -.99;
      }
    }
  }
  const state = cell.snapshot()!;
  const diag = JSON.stringify({ elapsedS: b.elapsedS, heat, sealedAfterDressing, frozenCarryTicks, firstLostPinch,
    supportedOnRail, assignments: state.assignments,
    releases: state.releases, contacts: state.contacts.slice(0, 2) });
  expect(freezerOpen, diag).toBe(true);
  expect(frozenCarryTicks, diag).toBeGreaterThan(30);
  expect(firstLostPinch, diag).toBeUndefined();
  expect(supportedOnRail, diag).toBe(true);
  expect(b.history.find(job => job.id === "broccoli-stock")?.worker, diag).toBe("quad-arm-01");
  expect(distance, diag).toBeGreaterThan(8.5);
  expect(broadside, diag).toBe(true);
  expect(b.completed.has("broccoli-stock"), diag).toBe(true);
  expect(b.lots["broccoli-stock"].holder).toBeNull();
  expect(heat, diag).toBeGreaterThan(0);
  expect(coolerOpen, diag).toBe(true);
  expect(heldRawBail, diag).toBe(true);
  expect(citrusTravelM, diag).toBeGreaterThan(14);
  expect(drainboardSupport, diag).toBe(true);
  expect(sinkRetreatM, diag).toBeGreaterThan(.20);
  expect(graspedRaisedBail, diag).toBe(true);
  expect(dressingTravelM, diag).toBeGreaterThan(10);
  expect(furthestInsert, diag).toBeGreaterThan(0);
  expect(backtrackM, diag).toBeLessThan(.05);
  expect(supportedSquare, diag).toBe(true);
  expect(sealedAfterDressing, diag).toBe(true);
  expect(b.completed.has("lemon-dressing"), diag).toBe(true);
  expect(b.completed.has("lemon-wash"), diag).toBe(true);
  expect(b.lots["side-lemons"].holder).toBeNull();
  expect(b.side.rindKg).toBeGreaterThan(0);
  expect(dressingAtSealKg).toBeGreaterThan(0);
  expect(extracted, diag).toBe(true);
  expect(loadedKg, diag).toBeGreaterThan(2.5);
  expect(carryTemperatureC, diag).toBeGreaterThan(lemonBroccoliRecipe.hotHoldC);
  expect(crossedRackSquare, diag).toBe(true);
  expect(supportedOnSlide, diag).toBe(true);
  expect(openToSlide, diag).toBeGreaterThan(2.80);
  expect(openToSlide, diag).toBeLessThan(2.85);
  expect(b.completed.has("broccoli-hold"), diag).toBe(true);
  expect(warmPlacementM, diag).toBeLessThan(.006);
  expect(holdingC, diag).toBeGreaterThan(lemonBroccoliRecipe.hotHoldC);
  expect(passOnSteel, diag).toBe(true);
  expect(approachedFromNorth, diag).toBe(true);
  expect(seatedAtPass, diag).toBe(true);
  expect(atPassC, diag).toBeGreaterThan(lemonBroccoliRecipe.hotHoldC);
  expect(b.lots["side-pan"].at, diag).toBe("served");
  expect(b.lots["side-pan"].holder, diag).toBeNull();
  expect(b.side.temperatureC, diag).toBeGreaterThan(lemonBroccoliRecipe.hotHoldC);
  expect(state.broccoliFinish.rocks).toBe(4);
  expect(state.broccoliFinish.juiceSpilledKg + state.broccoliFinish.margarineSpilledKg).toBe(0);
  expect(plated, diag).toBe(lemonBroccoliRecipe.portions);
  expect(rackFeet, diag).toBeDefined();
  expect(rackWalkM, diag).toBeLessThan(.055);
  expect(ladenFlorets, diag).toBe(105);
  expect(b.side.dishes.map(d => d.portions)).toEqual([5, 5, 5, 5, 5]);
  expect(b.side.dishes.reduce((sum, dish) => sum + dish.kg, 0)).toBeCloseTo(loadedKg, 7);
  expect(minServingC).toBeGreaterThan(lemonBroccoliRecipe.hotHoldC);
}, 870_000);

test("lowering the loaded GN early still strikes the parked bean carrier", async () => {
  const { props } = await startColdStores("hybrid");
  const dog = "quad-arm-01", pan = "broccoli-stock";
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent({id: dog, kind: "robot", links: []});
  world.registerAgent(vesselAgentDef(pan, [0,0,0], props.cargo.get(pan)!.userData.contactShapes));
  world.registerAgent(vesselAgentDef("beans", [0,0,0], visibleSolids(props.cargo.get("beans")!)));
  world.detachVessel("beans", planarPose(14.560291, 8.563998, 0, .914375));
  // The loaded wrist aimed for the oven rails while still 1.478 m short of the dock.
  const root = planarPose(13.66705248, 8.86781651, -1.57071914);
  const motion: LinkMotion = {
    from: {p:[14.23831307, 8.87852718, .90736331], q:[-.00231239, .10801060, .02610112, .99380435]},
    to: {p:[14.26352644, 8.88006025, .85178104], q:[-.00350949, .15704696, .02626055, .98723570]},
  };
  world.setAgentPose(dog, root);
  world.attachVessel(pan, dog);
  world.setAgentPose(pan, motion.from);
  const step = world.resolve([{id: dog, root: {from: root, to: root}, links: {}, carried: {[pan]: motion}}]).agents.get(dog)!;
  const hit = step.contacts.find(c => c.a.agent === pan && c.b.fixture === "vessel:beans");
  expect(step.fraction).toBeLessThan(.02);
  expect(hit?.gap_m).toBeGreaterThanOrEqual(0);
  expect(hit?.gap_m).toBeLessThan(world.skin);
});

test("the dog can raise the GN at the combi rail before inserting it", async () => {
  const { contacts, props } = await startColdStores("hybrid");
  const dog = "quad-arm-01", pan = "broccoli-stock", oven = "fx_combi_rollin_1";
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.addFixture(oven, contacts.world.fixtureSolids(oven).map(s => ({shape: s.solid, node: s.node})));
  world.registerAgent({id: dog, kind: "robot", links: []});
  world.registerAgent(vesselAgentDef(pan, [0,0,0], props.cargo.get(pan)!.userData.contactShapes));
  // The 32 Hz loaded proposal hit the end of the rail before the pan could rise over it.
  const root = planarPose(13.71410968, 10.32390042, -1.57087030);
  const from: RigidPose = {p:[14.32796065,10.34245683,.92234714],q:[-.00211342,.00004479,.02897098,.99957802]};
  const to: RigidPose = {p:[14.33519623,10.34202736,.92436638],q:[-.00205177,.00004227,.02834676,.99959604]};
  world.setAgentPose(dog, root);
  world.attachVessel(pan, dog);
  const attempt = (next: RigidPose) => {
    world.setAgentPose(pan, from);
    return world.resolve([{id: dog, root: {from: root, to: root}, links: {}, carried: {[pan]: {from,to: next}}}]).agents.get(dog)!;
  };
  const blocked = attempt(to);
  expect(blocked.fraction).toBeLessThan(.02);
  expect(blocked.contacts.some(c => c.a.agent === pan && c.b.node === "combi pan support rail")).toBe(true);
  expect(attempt({p:[from.p[0],from.p[1],from.p[2] + .045],q:from.q}).fraction).toBe(1);
});

for (const hz of [30, 32]) for (const blocked of [false, true]) {
  test(`the arm-dog carries the freezer GN to the ${blocked ? "blocked" : "open"} oven at ${hz} Hz`, async () => {
    const { b, cell, controller, props, contacts, cadFleet } = await startColdStores("hybrid");
    const id = "quad-arm-01", cargo = "broccoli-stock", dt = 1 / hz;
    // A late-shift freezer handoff with the prep cook washing lemons and both range carriers in place.
    for (const job of ["board-setup", "base", "water", "produce", "beans", "dry", "wash", "board",
      "soup-water", "knife", "load-veg", "return-veg-tray", "pasta-in", "drain", "pasta-pass", "broth", "beans-in"] as const) {
      b.completed.add(job);
    }
    const crew = new KitchenStaffCrew(staff);
    for (const [staffId, preset, x, y, yaw] of [
      ["chef-prep", "p50", 10.00758432, 17.97226174, 1.97079633],
      ["chef-line", "p95", 14.00135966, 7.79584107, 0],
    ] as const) {
      const at = { x, y, yaw };
      crew.dispatch({ staff_id: staffId, preset, seq: 1, at, goal: at, activity: "walk" });
    }
    cell["crew"] = crew;
    cell["people"] = crew.frames();
    for (const [peer, x, y, yaw] of [
      [id, 6.6, 6.86, Math.PI],
      ["optimus-01", 7.30751513, 11.86053981, -1.69432970],
      ["g1-01", 11.63832446, 7.19127973, -1.68980629],
    ] as const) {
      const robot = controller.robots.find(r => r.id === peer)!;
      robot.pose.t = [x, y, 0];
      robot.yaw_rad = yaw;
      robot.pose.q = [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)];
    }
    b.lots.beans.at = "soup";
    b.lots["dry-pasta"].at = "pasta";
    b.lots["pasta-pan"].at = "pass";
    b.assignments.set("chef-prep", { worker: "chef-prep", id: "lemon-wash", station: "cooler", phase: "collect", progress: 0 });
    b.assignments.set(id, { worker: id, id: cargo, station: "freezer", phase: "collect", progress: 0 });
    const rail = "trolley crossbar at combi mouth";
    if (blocked) contacts.world.addFixture(rail, [{shape: {
      kind: "box", c: [14.42, 10.3355, .975], half: [.025, .36, .11],
    }}]);
    const pan = props.cargo.get(cargo)!, origin = pan.getWorldPosition(new Vector3()), at = new Vector3();
    let packet = controller.snapshot(), held = 0, unsupported = 0, firstStop: number | undefined, travelled = 0, heat = 0;
    let freezerOpen = false, onOvenRail = false, blockedGap = Infinity, afterStop = 0;
    // Keep the crossbar in place after the first rejected move. The controller may back the pan away from it.
    for (let tick = 0; tick < 180 * hz && heat === 0 && (firstStop === undefined || tick <= firstStop + 2 * hz); tick++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idleColdInput);
      cell.afterStep(packet);
      if (tick % hz === 0) cell.advanceCooking();
      if (b.lots[cargo].holder === id) {
        if (held === 0) freezerOpen = contacts.canCollect("freezer", pan);
        held++;
        if (!contacts.grasp.opposedPinch(id, cargo, cadFleet)) unsupported++;
        travelled = Math.max(travelled, origin.distanceTo(pan.getWorldPosition(at)));
        const step = contacts.last!.agents.get(id)!;
        onOvenRail ||= step.contacts.some(hit => hit.a.agent === cargo &&
          hit.b.node === "combi pan support rail" && hit.normal[2] > .9);
        const obstruction = step.contacts.find(hit => hit.a.agent === cargo && hit.b.fixture === rail);
        if (obstruction && step.fraction < .02) firstStop ??= tick;
        if (firstStop !== undefined) afterStop = tick - firstStop;
        if (obstruction) blockedGap = Math.min(blockedGap, obstruction.gap_m);
      } else if (b.completed.has(cargo) && contacts.applianceHeat().steamOn) {
        heat = b.side.steamHeatJ;
      }
    }
    const diag = JSON.stringify({held, unsupported, firstStop, travelled, heat, onOvenRail, blockedGap,
      assignments: cell.snapshot()?.assignments, releases: cell.snapshot()?.releases});
    expect(freezerOpen, diag).toBe(true);
    expect(held, diag).toBeGreaterThan(hz);
    expect(unsupported, diag).toBe(0);
    expect(travelled, diag).toBeGreaterThan(8.5);
    if (blocked) {
      expect(firstStop, diag).toBeDefined();
      expect(afterStop, diag).toBe(2 * hz);
      expect(blockedGap, diag).toBeGreaterThanOrEqual(-1e-6);
      expect(b.lots[cargo].holder).toBe(id);
      expect(onOvenRail).toBe(false);
      expect(b.completed.has(cargo)).toBe(false);
      expect(b.side.steamHeatJ).toBe(0);
    } else {
      expect(onOvenRail, diag).toBe(true);
      expect(b.lots[cargo].holder).toBeNull();
      expect(b.history.find(h => h.id === cargo)?.worker).toBe(id);
      expect(heat, diag).toBeGreaterThan(0);
    }
  }, 150_000);
}

for (const [hz, obstructed] of [[30, false], [32, false], [30, true]] as const) test(obstructed
  ? "a parked rack blocks the loaded caddy's sidestep off the cooler door"
  : `Optimus frees its toe from the prep table and washes the lemons at ${hz} Hz`, async () => {
  const capture = await Bun.file(new URL("./kitchen/testdata/recorded-prep-table-toe.json", import.meta.url)).json();
  const {b, cell, controller, props, cadFleet, contacts} = await startColdStores("prep-relief-supply");
  const id = "optimus-01", robot = controller.robots.find(r => r.id === id)!, dt = 1 / hz;
  const p = capture.pose;
  // Restore the stopped suspension as well as the encoders. A fresh suspension
  // would lift this particular toe 18 mm before the first proposed swing.
  controller.step(dt, idleColdInput);
  expect(controller["wasmPhysics"]!.accept_stopped_suspension(robot.nativeBodyId!, p.z, p.pitch, p.roll)).toBe(true);
  robot.pose = {t: [p.x, p.y, p.z], q: p.quat_xyzw};
  robot.yaw_rad = p.yaw; robot.roll_rad = p.roll; robot.pitch_rad = p.pitch;
  robot.linear_vel_mps = [0, 0, 0]; robot.angular_vel_rps = [0, 0, 0];
  robot.roll_rate_rps = 0; robot.pitch_rate_rps = 0;
  robot.joints = capture.joints;

  const dog = controller.robots.find(r => r.id === "quad-arm-01")!;
  const [x, y] = capture.dog.position, yaw = capture.dog.yaw;
  dog.pose = {t:[x, y, 0], q:[0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
  dog.yaw_rad = yaw;
  controller.setTaskPath(dog.id, [[x, y, 0]], "Hold for service");
  const crew = cell["crew"];
  b.prepClockOut = {atS:644, position:[7.362, .4]};
  crew.release("chef-prep");
  crew.release("chef-line");
  crew.dispatch({staff_id:"chef-line", preset:"p95", seq:10, at:capture.lineCook, goal:capture.lineCook, activity:"walk"});
  cell["people"] = crew.frames();
  cell["commandSeq"] = 10;
  for (const who of [id, dog.id, "chef-line"]) cell["waiting"].set(who, capture.waiting[who]);

  for (const job of ["board-setup", "base", "water", "beans", "produce", "dry", "wash", "board", "soup-water",
    "knife", "load-veg", "return-veg-tray", "pasta-in", "drain", "pasta-pass", "broth", "beans-in", "broccoli-stock"] as const) b.completed.add(job);
  b.assignments.set(id, {worker:id, id:"lemon-wash", station:"cooler", phase:"collect", progress:0});
  controller.setTaskPath(id, capture.initialPath, b.label("lemon-wash"),
    {yaw:capture.goalYaw, toleranceM:.035, faceDockOnApproach:"at-apron"});
  const caddy = props.cargo.get("side-lemons")!;
  let packet = controller.snapshot(), stopped = 0, turned = false, nearShelf = false, held = 0, unsupported = 0;
  let firstGap: number | undefined;
  let doorStopped = 0, rackStopped = 0, sawSinkSupport = false;
  const rack = "caddy-side-rack";
  for (let tick = 0; tick < hz * 180 && !b.completed.has("lemon-wash"); tick++) {
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, capture.camera);
    cell.afterStep(packet);
    const motion = contacts.last!.agents.get(id)!;
    const toe = motion.contacts.find(c => c.a.link === "left.toe" && c.b.fixture === "fx_preptable_prep_3" &&
      c.b.shape === capture.toeContact.shape);
    if (toe && motion.fraction === 0) { stopped++; firstGap ??= toe.gap_m; }
    const plan = cell["traffic"]!.current(id);
    if (!turned && plan?.waitFor === "fx_preptable_prep_3") {
      // A straight step loses contact but strands the 32 Hz robot before
      // the cooler. Turn on the first recovery, after the real stall.
      expect(stopped / hz).toBeCloseTo(TRAFFIC_STALL_S, 6);
      expect(plan.facing).toBeDefined();
      expect(Math.abs(plan.facing! - p.yaw)).toBeGreaterThan(.25);
      turned = true;
    }
    if (b.lots["side-lemons"].holder !== id) continue;
    if (!held) nearShelf = contacts.canCollect("cooler", caddy);
    held++;
    if (!contacts.grasp.opposedPinch(id, "side-lemons", cadFleet)) unsupported++;
    sawSinkSupport ||= contacts.supportsPlacement("side-lemons", id, stations.sink.fixture);
    if (motion.fraction < .02 && motion.contacts.some(c => c.a.agent === "side-lemons" &&
        c.b.agent === "fx_walkin_cooler_14x16_cam_door")) {
      if (obstructed && doorStopped === 0) {
        const box = new Box3().setFromObject(caddy, true);
        // Leave 5 mm beside the stationary caddy before the recovery step.
        contacts.world.addFixture(rack, [{shape: {kind: "box",
          c: [(box.min.x + box.max.x) / 2, -box.min.z + .015, (box.min.y + box.max.y) / 2],
          half: [.14, .01, .10]}}]);
      }
      doorStopped++;
    }
    if (motion.fraction < .02 && motion.contacts.some(c => c.a.agent === "side-lemons" && c.b.fixture === rack)) {
      if (++rackStopped > hz) break;
    }
  }
  expect(stopped).toBeGreaterThan(hz);
  expect(firstGap).toBeCloseTo(capture.toeContact.gap_m, 7);
  expect(turned).toBe(true);
  expect(nearShelf).toBe(true);
  expect(held).toBeGreaterThan(hz);
  expect(unsupported).toBe(0);
  if (hz === 30) expect(doorStopped).toBeGreaterThan(0);
  if (obstructed) {
    expect(rackStopped).toBeGreaterThan(hz);
    expect(b.lots["side-lemons"].holder).toBe(id);
    expect(b.completed.has("lemon-wash")).toBe(false);
    expect(sawSinkSupport).toBe(false);
  } else {
    expect(sawSinkSupport).toBe(true);
    expect(b.history.find(job => job.id === "lemon-wash")?.worker).toBe(id);
  }
}, 180_000);
