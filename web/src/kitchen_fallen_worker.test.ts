import { expect, test } from "bun:test";
import { Box3, Group, Quaternion, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts } from "./kitchen/meal_contacts";
import { convexHull } from "./kitchen/meal_traffic";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { MealProps } from "./kitchen/meal_props";
import { type FloorPoint, KitchenMealService, mealStations, type MealWorker, minestroneIngredients } from "./kitchen/meal_service";
import { measureKitchenLab, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import { DelayedWorldPhysics } from "./kitchen/shift_record";
import { WorldFleet } from "./kitchen/world_fleet";
import { worldRobotModels } from "./kitchen/world_models";
import * as thermal from "../static/kitchen/thermal/fs_kitchen_engine.js";

const dir = new URL("../static/kitchen/", import.meta.url);
const asset = (path: string) => Bun.file(new URL(path, dir));
const loader = new GLTFLoader();
const model = async (path: string) => (await loader.parseAsync(await asset(path).arrayBuffer(), "")).scene;
const scene = await asset("assets/commissary_catering_3200.scene3d.v1.json").json();
const metadata = await asset("assets/commissary_catering_3200.site_metadata.json").json();
const stations = mealStations(scene.fixtures);
thermal.initSync({ module: await asset("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
const lab = measureKitchenLab(thermal);
const rawKg = new KitchenMealService(stations, lab, "hybrid").lots.produce.kg;

/** The whole recipe on its own clock, every worker walking its real route at 0.6 m/s. The robot that first carries the
 * vegetables for `job` goes down on the way and stays down. */
function serviceWithFall(job: "produce" | "board", takeover: boolean) {
  const room = manifestFromKitchenFiles(metadata, scene);
  const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.3, 1.74);
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  const crew: MealWorker[] = [
    { id: "chef-prep", role: "cook", position: [7.4, 12.8] },
    { id: "chef-line", role: "cook", position: [13.5, 7.7] },
    { id: "optimus", role: "humanoid", position: [7.3, 4.2] },
    { id: "dog", role: "arm-dog", position: [7.5, 6.5] },
  ];
  const routes = new Map<string, { station: string; path: FloorPoint[] }>();
  let fell: { id: string; atS: number } | undefined, after: string[] = [];
  for (let t = 0; t < 14000 && !batch.finished; t++) {
    batch.advance(1, crew);
    for (const w of crew) {
      if (w.id === fell?.id) {
        const a = batch.assignments.get(w.id);
        if (a && takeover) after.push(a.id);
        if (takeover && batch.elapsedS - fell.atS >= 5) batch.takeOver(w.id);
        continue;
      }
      const a = batch.assignments.get(w.id);
      if (!a) { routes.delete(w.id); continue; }
      let route = routes.get(w.id);
      if (route?.station !== a.station) {
        routes.set(w.id, route = { station: a.station, path: walk.route(w.position, stations[a.station].approach) });
        expect(route.path.length, a.id).toBeGreaterThan(0);
      }
      const next = route.path[0];
      if (next) {
        const dx = next[0] - w.position[0], dy = next[1] - w.position[1], d = Math.hypot(dx, dy), f = d <= 0.6 ? 1 : 0.6 / d;
        w.position = [w.position[0] + dx * f, w.position[1] + dy * f];
        if (f === 1) route.path.shift();
      }
      if (!fell && w.role !== "cook" && a.id === job && a.phase === "deliver") {
        fell = { id: w.id, atS: batch.elapsedS };
        w.available = false;
        after = [];
      }
    }
  }
  return { batch, fell, after };
}

test.each(["produce", "board"] as const)("the crew serves all five tables after a robot goes down with the vegetables of the %s job", (job) => {
  const { batch, fell, after } = serviceWithFall(job, true);
  expect(fell).toBeDefined();
  expect(batch.finished).toBe(true);
  expect(batch.takeovers).toEqual([{ job, worker: fell!.id, atS: expect.any(Number), lost: "produce", lostKg: rawKg }]);
  expect(batch.takeovers[0]!.atS - fell!.atS).toBeLessThanOrEqual(6);
  // It holds the job only until it counts as down, and never gets another one.
  expect(new Set(after)).toEqual(new Set([job]));
  expect(batch.history.filter(h => h.atS > fell!.atS).map(h => h.worker)).not.toContain(fell!.id);
  expect(batch.history.filter(h => h.id === "wash")).toHaveLength(job === "board" ? 2 : 1);
  expect(batch.completed.size).toBe(batch.jobCount);
  // One tray went to the floor and one into the soup. Nothing is made up and nothing disappears.
  const served = batch.dishes.reduce((sum, d) => sum + d.soupKg + d.pastaKg, 0);
  const supplied = Object.values(minestroneIngredients).reduce((sum, kg) => sum + kg, 0) + rawKg;
  const wasted = batch.takeovers.reduce((sum, t) => sum + t.lostKg, 0);
  expect(served + batch.drainedKg + batch.pasta.evaporatedKg + batch.soup.evaporatedKg + wasted).toBeCloseTo(supplied, 8);
  expect(batch.spareProduceTrays).toBe(0);
}, 60000);

test("without the takeover the same fall stops the meal", () => {
  const { batch, fell } = serviceWithFall("board", false);
  expect(fell).toBeDefined();
  expect(batch.finished).toBe(false);
  expect(batch.assignments.get(fell!.id)).toMatchObject({ id: "board", phase: "deliver" });
  expect(batch.completed.has("knife")).toBe(false);
}, 60000);

test("a worker that is down keeps a load that exists once, and hands on a job it had not picked up yet", () => {
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  const dog = "dog";
  batch.assignments.set(dog, { id: "beans", worker: dog, phase: "deliver", progress: 0, station: "soup" });
  batch.lots.beans.holder = dog;
  expect(batch.takeOver(dog)).toBeUndefined();
  expect(batch.assignments.get(dog)?.id).toBe("beans");
  expect(batch.lots.beans.holder).toBe(dog);
  expect(batch.down.has(dog)).toBe(true);
  // A second fall with vegetables finds no third tray.
  batch.spareProduceTrays = 0;
  const tall = "optimus";
  batch.assignments.set(tall, { id: "board", worker: tall, phase: "deliver", progress: 0, station: "board" });
  batch.lots.produce.holder = tall;
  expect(batch.takeOver(tall)).toBeUndefined();
  expect(batch.lots.produce.holder).toBe(tall);
  // Nobody waits for a carrier that lies on the floor: with both robots down, a cook sets off for the job at once.
  const cooks: MealWorker[] = [
    { id: "chef-prep", role: "cook", position: [7.4, 12.8] }, { id: "chef-line", role: "cook", position: [13.5, 7.7] },
    { id: tall, role: "humanoid", position: [7.3, 4.2], available: false }, { id: dog, role: "arm-dog", position: [7.5, 6.5], available: false },
  ];
  const alone = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  alone.takeOver(tall);
  alone.takeOver(dog);
  alone.advance(1, cooks);
  expect([...alone.assignments.values()].find(a => a.id === "produce")?.worker).toMatch(/^chef-/);
  // An empty-handed worker only leaves its place.
  batch.lots.produce.holder = null;
  batch.assignments.set(tall, { id: "board", worker: tall, phase: "collect", progress: 1.5, station: "sink" });
  batch.completed.add("produce").add("wash");
  expect(batch.takeOver(tall)).toMatchObject({ job: "board", worker: tall, lost: undefined, lostKg: 0 });
  expect(batch.assignments.has(tall)).toBe(false);
  expect(batch.completed.has("wash")).toBe(true);
});

test("the cooler's second tray stands clear behind the first and rolls to its place once the first is at the sink", async () => {
  const props = await MealProps.load(stations, id => model("meal/" + id + ".glb"));
  const contacts = new ServiceContacts(new Group());
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  const cad = new KitchenCadFleet(), packet = new CommissaryFleetController(manifestFromKitchenFiles(metadata, scene), "service").snapshot();
  packet.robots = [];
  const settle = () => {
    props.update(batch);
    contacts.resolve(cad, packet, packet, [], () => {}, props.physical(batch), new Map(), 1 / 30, []);
  };
  const at = (id: string) => props.physical(batch).find(p => p.id === id)?.mesh.getWorldPosition(new Vector3());
  settle();
  const front = at("produce")!, rear = at("produce-spare")!;
  expect(front.distanceTo(rear)).toBeCloseTo(.36, 6);
  // A hand's width lies between the two trays, and both stand on the shelf.
  expect(contacts.world.gapsBetween({ agent: "produce" }, { agent: "produce-spare" }, .14)).toHaveLength(0);
  expect(contacts.supportsResting("produce", "vessel:cooler-shelf")).toBe(true);
  expect(contacts.supportsResting("produce-spare", "vessel:cooler-shelf")).toBe(true);
  batch.lots.produce.at = "sink";
  batch.completed.add("produce");
  batch.elapsedS = 100;
  batch.history.push({ id: "produce", worker: "optimus", atS: 100 });
  settle();
  expect(at("produce-spare")!.distanceTo(rear)).toBeLessThan(1e-9);
  batch.elapsedS = 101;
  settle();
  expect(at("produce-spare")!.distanceTo(rear)).toBeCloseTo(.1, 6);
  batch.elapsedS = 110;
  settle();
  expect(at("produce-spare")!.distanceTo(front)).toBeLessThan(1e-9);
  // The next carrier finds its tray exactly where the first one stood, and the one on the floor stays there.
  const lying = new Vector3(4, .004, -9);
  props.cargo.get("produce")!.position.copy(lying);
  props.spoilProduce(() => 0);
  batch.assignments.set("optimus", { id: "board", worker: "optimus", phase: "deliver", progress: 0, station: "board" });
  batch.lots.produce.holder = "optimus";
  expect(batch.takeOver("optimus")?.lost).toBe("produce");
  settle();
  expect(at("produce")!.distanceTo(front)).toBeLessThan(1e-9);
  expect(at("produce-spare")).toBeUndefined();
  expect(at("produce-spoiled")!.distanceTo(lying)).toBeLessThan(.02);
  expect(contacts.world.hasAgent("produce-spoiled")).toBe(true);
}, 30000);

/** The kitchen's own workcell with its doors, equipment and FrankenSim's world, as the page builds it, with a film of
 * oil on the floor between the sink and the prep board if `oil` is set. */
async function workcell(oil: boolean) {
  await initKitchenWasm();
  const room = new Scene(), fixtures = await model("assets/commissary_catering_3200.glb");
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", dir).href);
  installEquipmentContacts(fixtures, scene, await model("fixtures/equipment_contacts.glb"));
  room.add(fixtures);
  const controller = new CommissaryFleetController(manifestFromKitchenFiles(metadata, scene), "service"), cadFleet = new KitchenCadFleet();
  room.add(cadFleet.group);
  const { createKitchenMovers, addRichKitchenProps } = await import(new URL("kitchen_scene.mjs", dir).href);
  const cold = await import(new URL("twin/frob_kitchen_cold.js", dir).href), range = await import(new URL("twin/frob_kitchen_twin.js", dir).href);
  cold.initSync({ module: await asset("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
  range.initSync({ module: await asset("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
  const doors: MovingFixtures = createKitchenMovers(fixtures, scene), shell = scene.room_shell;
  room.add(doors.rack);
  const equipment = addRichKitchenProps(room, shell.width_m, shell.depth_m, shell.ceiling_height_m);
  const contacts = new ServiceContacts(fixtures, doors, equipment, scene.fixtures);
  const props = await MealProps.load(stations, id => model("meal/" + id + ".glb"));
  const people = parseStaffManifest(await asset("staff/staff_rig_manifest.json").json());
  const measured = withColdChain(withRangeBurners(lab, range), cold);
  const cell = new MealWorkcell({ scene: room, manifest: scene, controller, cadFleet, contacts }, stations, people, measured, props);
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({ module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer() });
  const world = new WorldFleet(bindings, worldRobotModels(), await asset("world/fixture_twins.json").json(),
    { floorZones: oil ? [{ id: "oil", bounds: [1, 14, 6, 19.5], mu: .05, outer: .1, width: .1, smooth: false }] : [] });
  controller.useWorldPhysics(world);
  return { cell, controller, cadFleet, contacts, props, world, measured };
}

test("the workcell waits out a stumble, then hands the fallen Optimus's tray job on and routes around its body", async () => {
  const { cell, controller, contacts, props, world, measured } = await workcell(true);
  const batch = new KitchenMealService(stations, measured, "optimus-dog", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  try {
    const robot = controller.robots.find(r => r.archetype_id === "optimus")!, { id } = robot, dt = 1 / 30;
    // It carries the washed tray from the sink to the prep board, on the oil.
    robot.pose.t = [3.2, 16.9, 0];
    robot.yaw_rad = 0;
    robot.pose.q = [0, 0, 0, 1];
    for (const done of ["board-setup", "produce", "wash", "base", "water", "beans", "dry"] as const) batch.completed.add(done);
    batch.lots.produce.at = "sink";
    batch.lots.produce.holder = id;
    batch.assignments.set(id, { id: "board", worker: id, phase: "deliver", progress: 0, station: "board" });
    const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;
    let packet = controller.snapshot(), slips = true;
    const tick = () => {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idle);
      cell.afterStep(packet);
    };
    // Its feet slip as it sets off and turns back at 1 m/s. The fall itself is the world's.
    const command = world.command.bind(world);
    let ticks = 0;
    world.command = (who, vx, vy, wz) => who === id && slips ? command(who, ticks % 60 < 30 ? 1 : -1, 0, 0) : command(who, vx, vy, wz);
    while (!world.read(id)?.fallen && ticks++ < 150) tick();
    slips = false;
    expect(world.read(id)!.fallen).toBe(true);
    // A stumble: 1 s on the floor, then one reading on its feet, starts the count again.
    const read = world.read.bind(world);
    for (let i = 0; i < 30; i++) tick();
    world.read = who => { const r = read(who); return r && who === id ? { ...r, fallen: false } : r; };
    tick();
    world.read = read;
    for (let i = 0; i < 147; i++) tick();
    expect(batch.assignments.get(id)?.id).toBe("board");
    expect(batch.takeovers).toHaveLength(0);
    for (let i = 0; i < 5; i++) tick();
    expect(batch.takeovers).toMatchObject([{ job: "board", worker: id, lost: "produce", lostKg: rawKg }]);
    // Another worker sets off for the second tray, and Optimus gets nothing while it lies there.
    for (let i = 0; i < 5; i++) tick();
    const next = [...batch.assignments.values()].find(a => a.id === "produce");
    expect(next).toBeDefined();
    expect(next!.worker).not.toBe(id);
    expect(batch.assignments.has(id)).toBe(false);
    expect(batch.lots.produce).toMatchObject({ at: "cooler", holder: null, kg: rawKg });
    expect(props.physical(batch).some(p => p.id === "produce-spoiled")).toBe(true);
    // The others keep off the floor its body covers: every link the world has put down lies inside the outline.
    const lying = convexHull(cell["lyingFootprint"](id));
    expect(lying.length).toBeGreaterThan(2);
    const outsideM = (x: number, y: number) => Math.max(...lying.map(([ax, ay], i) => {
      const [bx, by] = lying[(i + 1) % lying.length]!;
      return -((bx - ax) * (y - ay) - (by - ay) * (x - ax)) / Math.hypot(bx - ax, by - ay);
    }));
    const links = [...world.linkPoses(id)].map(([name, p]) => [name, outsideM(p[0]!, p[1]!)] as const).sort((a, b) => b[1] - a[1]);
    expect(links[0]![1], links[0]![0] + " lies inside the outline").toBeLessThan(0);
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 240000);

test("the arm-dog brings the raw vegetables from the cooler to the sink, walks off on its feet, and the cook gets the tray", async () => {
  const { cell, controller, props, world, measured } = await workcell(false);
  const batch = new KitchenMealService(stations, measured, "one-cook-dog", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  try {
    const { id } = controller.robots.find(r => r.archetype_id === "quad-arm")!, dt = 1 / 30;
    const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;
    let packet = controller.snapshot(), lifted = 0, placed = 0, away = 0;
    // Each part of the round has failed: the tray stayed on its shelf, the dog marked time short of the sink, held the
    // tray over it for good, and fell as it backed out.
    for (let i = 1; i <= 180 * 30 && !away; i++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idle);
      cell.afterStep(packet);
      const { produce } = batch.lots, reading = world.read(id)!;
      expect(reading.fallen, `on its feet at ${(i * dt).toFixed(1)} s`).toBe(false);
      if (!lifted && produce.holder === id) lifted = i;
      if (!placed && batch.completed.has("produce")) placed = i;
      const sink = stations.sink.approach;
      if (placed && Math.hypot(reading.station[0] - sink[0], reading.station[1] - sink[1]) > 1.5) away = i;
    }
    expect(lifted * dt).toBeGreaterThan(0);
    expect(placed * dt).toBeGreaterThan(lifted * dt);
    expect(batch.lots.produce).toMatchObject({ at: "sink", holder: null, kg: rawKg });
    expect(away * dt).toBeGreaterThan(placed * dt);
    expect(batch.takeovers).toHaveLength(0);
    // The wash takes the cook two minutes and is not what this test is about. The reach for the tray the dog has set down
    // passes the rinse paddle on its far side: aimed straight at the grip, the ring finger caught on it in two of eight
    // shifts, and the meal stopped there.
    batch.completed.add("wash");
    const cook = "chef-prep";
    let reach: Vector3 | undefined;
    for (let i = 0; i < 90 * 30 && batch.lots.produce.holder !== cook; i++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idle);
      cell.afterStep(packet);
      const via = cell["intermediate"].get(cook), grip = cell["claimedTarget"].get(cook);
      if (batch.assignments.get(cook)?.id === "board" && cell["handStages"].get(cook)?.step === 2 && via && grip) {
        reach = via.clone().sub(grip).applyQuaternion(props.cargo.get("produce")!.getWorldQuaternion(new Quaternion()).invert());
      }
    }
    expect(batch.lots.produce.holder).toBe(cook);
    expect(reach!.length()).toBeCloseTo(.032, 6);
    expect(reach!.z).toBeLessThan(-.009);
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 600000);

test("the arm-dog standing nine millimetres off its place at the cooler takes the tray from there", async () => {
  const { cell, controller, world, measured } = await workcell(false);
  const batch = new KitchenMealService(stations, measured, "one-cook-dog", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  try {
    const { id } = controller.robots.find(r => r.archetype_id === "quad-arm")!, dt = 1 / 30;
    const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;
    const robot = () => controller.robots.find(r => r.id === id)!;
    const off = () => Math.hypot(robot().pose.t[0] - robot().goal_pos_m[0], robot().pose.t[1] - robot().goal_pos_m[1]);
    let packet = controller.snapshot(), docked = 0, moved = 0, lifted = 0, offAtMove = 0;
    for (let i = 1; i <= 120 * 30 && !lifted; i++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idle);
      cell.afterStep(packet);
      expect(world.read(id)!.fallen).toBe(false);
      if (moved && !offAtMove) offAtMove = off();
      docked = batch.assignments.get(id)?.id === "produce" && robot().workArm && controller.isTaskDocked(id) ? docked + 1 : 0;
      if (!moved && docked === 15) {
        // Its place moves back from the shelf until it stands 9.2 mm off it, as it stood on the live page.
        const { pose, goal_pos_m: goal, task } = robot(), back = [-Math.cos(task!.dockYaw), -Math.sin(task!.dockYaw)] as const;
        const dx = goal[0] - pose.t[0], dy = goal[1] - pose.t[1], along = dx * back[0] + dy * back[1];
        const away = Math.sqrt(along ** 2 - dx * dx - dy * dy + .0092 ** 2) - along;
        const place: [number, number, number] = [goal[0] + away * back[0], goal[1] + away * back[1], 0];
        robot().goal_pos_m = place;
        robot().active_path = [place];
        robot().active_path_idx = 0;
        cell["docks"].set(id, [place[0], place[1]]);
        moved = i;
      }
      if (batch.lots.produce.holder === id) lifted = i;
    }
    expect(moved * dt).toBeGreaterThan(0);
    // Inside the 10 mm from which its controller steps its feet again: nothing but the arm can close the rest.
    expect(offAtMove).toBeGreaterThan(.008);
    expect(offAtMove).toBeLessThan(.0125);
    expect(lifted * dt).toBeGreaterThan(moved * dt);
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 600000);

// Its arm lags behind the last side steps. The tray came in 35 to 43 mm out of line and hung by the end of its handle on the rinse pipe.
test.each([[3, 18, 5], [2.23, 18.01, 1]])("the arm-dog that comes to the sink by the east, over (%f, %f), sets the tray down, its readings %i ticks late", async (x, y, delay) => {
  const { cell, controller, world, measured } = await workcell(false);
  const batch = new KitchenMealService(stations, measured, "one-cook-dog", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  try {
    const { id } = controller.robots.find(r => r.archetype_id === "quad-arm")!, dt = 1 / 30;
    const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;
    controller.useWorldPhysics(new DelayedWorldPhysics(world, delay));
    let packet = controller.snapshot(), detour = 0, docked = 0, placed = 0;
    for (let i = 1; i <= 200 * 30 && !placed && !(docked && i > docked + 15 * 30); i++) {
      cell.beforeStep(dt, packet);
      packet = controller.step(dt, idle);
      cell.afterStep(packet);
      expect(world.read(id)!.fallen).toBe(false);
      if (batch.completed.has("produce")) placed = i;
      if (batch.lots.produce.holder !== id || batch.assignments.get(id)?.phase !== "deliver") continue;
      const now = controller.robots.find(r => r.id === id)!;
      if (!detour && world.read(id)!.station[1] > 15) {
        // The way it took round the Optimus that lay in the aisle.
        now.active_path = [[6, 17.65, 0], [x, y, 0], [...now.goal_pos_m]];
        now.active_path_idx = 0;
        detour = i;
      }
      if (detour && !docked && controller.isTaskDocked(id)) docked = i;
    }
    expect(detour * dt).toBeGreaterThan(0);
    expect(docked * dt).toBeGreaterThan(detour * dt);
    expect(placed * dt).toBeGreaterThan(docked * dt);
    expect(batch.lots.produce).toMatchObject({ at: "sink", holder: null, kg: rawKg });
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 600000);

test.each([1, 7])("the arm-dog leaves the range one stand at a time and on its feet, its readings %i ticks late", async (delay) => {
  const { cell, controller, world, measured } = await workcell(false);
  const batch = new KitchenMealService(stations, measured, "prep-relief-supply", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  try {
    const robot = controller.robots.find(r => r.archetype_id === "quad-arm")!, { id } = robot, dt = 1 / 30;
    controller.robots = [robot];
    // At the range as in the default crew's shift, the macaroni set down: first straight back, then sideways until it can turn.
    robot.pose.t = [13.5444, 9.5308, 0];
    robot.pose.q = [0, 0, 0, 1];
    robot.yaw_rad = 0;
    controller.useWorldPhysics(new DelayedWorldPhysics(world, delay));
    const exit: FloorPoint = [13.2537, 9.5334];
    cell["releasing"].set(id, { job: "dry", station: "pasta", object: "dry-pasta", stance: [13.5444, 9.5308], yaw: 0, exit });
    controller.setTaskPath(id, [[...exit, 0]], "Back from the range", { yaw: 0, toleranceM: .035, faceDockOnApproach: true });
    let place = "", steps = 0;
    for (let i = 0; i < 60 * 30 && cell["releasing"].has(id); i++) {
      const packet = controller.step(dt, { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 });
      expect(world.read(id)!.fallen).toBe(false);
      const read = controller.worldPhysics!.read(id)!;
      cell["releasingHandle"](cell["workers"](packet).find(w => w.id === id)!);
      const next = cell["releasing"].get(id)?.exit?.join();
      if (next && next !== place) {
        // Told to go on, it stands: no foot in the air, its body over all four.
        if (place) { steps++; expect(read.controller.standing, "step " + steps).toBe(true); }
        place = next;
      }
    }
    expect(steps).toBeGreaterThan(1);
    expect(cell["releasing"].has(id)).toBe(false);
  } finally {
    controller.useWorldPhysics(null);
    cell.dispose();
  }
}, 600000);

test.each([4.5, 4.7])("the cook who comes round the arm-dog to wash the second tray keeps to the part of her detour still ahead (from x %d m)", async (x) => {
  const { cell, controller, contacts, measured } = await workcell(false);
  controller.useWorldPhysics(null);
  const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;
  const batch = new KitchenMealService(stations, measured, "prep-relief-supply", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  for (const done of ["board-setup", "produce", "base", "water", "beans", "dry"] as const) batch.completed.add(done);
  batch.lots.produce.at = "sink";
  batch.lots.produce.holder = null;
  for (const r of controller.robots) {
    batch.down.add(r.id);
    r.pose.t = r.archetype_id === "quad-arm" ? [3.3, 17.82, 0] : [9.5, 13.13, 0];
  }
  const at = { x, y: 17, yaw: 3 }, line = { x: 13.82, y: 9.757, yaw: 1.55 };
  cell["crew"]["members"].clear();
  cell["crew"].dispatch({ staff_id: "chef-prep", seq: 1, preset: "p50", at, goal: at, activity: "walk" });
  cell["crew"].dispatch({ staff_id: "chef-line", seq: 1, preset: "p95", at: line, goal: line, activity: "walk" });
  cell["people"] = cell["crew"].frames();
  batch.assignments.set("chef-prep", { id: "wash", worker: "chef-prep", phase: "collect", progress: 0, station: "sink" });
  const dt = 1 / 30;
  let packet = controller.snapshot(), nearest = Infinity, back = 0, detoured = false, seconds = Infinity;
  for (let i = 0; i < 30 * 12; i++) {
    cell.beforeStep(dt, packet);
    packet = controller.step(dt, idle);
    cell.afterStep(packet);
    const cook = cell["people"].find(p => p.staff_id === "chef-prep")!, dock = cell["docks"].get("chef-prep")!;
    detoured ||= cell["traffic"]?.current("chef-prep")?.state === "detour";
    const away = Math.hypot(cook.root.x - dock[0], cook.root.y - dock[1]);
    nearest = Math.min(nearest, away);
    if (nearest < .05) back = Math.max(back, away - nearest);
    if (cell["ready"].get("chef-prep")) {
      seconds = i * dt;
      break;
    }
  }
  expect(detoured).toBe(true);
  // Sent back to the corner she had already turned, she swung away from the sink and laid a finger on its rim.
  expect(back).toBeLessThan(.01);
  expect(seconds).toBeLessThan(9);
  expect(contacts.last!.agents.get("chef-prep")!.fraction).toBe(1);
  cell.dispose();
}, 240000);

/** Optimus has been on the floor at `lies` for a minute, with no world to move it, and the P50 cook goes for the second washed tray. */
async function floorCase(lies: readonly [number, number, number], from: { x: number; y: number; yaw: number }) {
  const { cell, controller, props, measured } = await workcell(false);
  controller.useWorldPhysics(null);
  const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;
  const batch = new KitchenMealService(stations, measured, "prep-relief-supply", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  for (const done of ["board-setup", "produce", "wash", "base", "water", "beans", "dry"] as const) batch.completed.add(done);
  batch.lots.produce.at = "sink";
  batch.lots.produce.holder = null;
  const optimus = controller.robots.find(r => r.archetype_id === "optimus")!;
  for (const r of controller.robots) {
    batch.down.add(r.id);
    r.pose.t = [12.64, 8.54, 0];
  }
  cell["fallenS"].set(optimus.id, 60);
  const line = { x: 13.82, y: 9.757, yaw: 1.55 };
  cell["crew"]["members"].clear();
  cell["crew"].dispatch({ staff_id: "chef-prep", seq: 1, preset: "p50", at: from, goal: from, activity: "walk" });
  cell["crew"].dispatch({ staff_id: "chef-line", seq: 1, preset: "p95", at: line, goal: line, activity: "walk" });
  cell["people"] = cell["crew"].frames();
  batch.assignments.set("chef-prep", { id: "board", worker: "chef-prep", phase: "collect", progress: 0, station: "sink" });
  let packet = controller.snapshot();
  const tick = () => {
    optimus.pose.t = [...lies];
    cell.beforeStep(1 / 30, packet);
    packet = controller.step(1 / 30, idle);
    cell.afterStep(packet);
  };
  const activity = () => cell["traffic"]!["tracks"].get(optimus.id)!.agent.activity;
  return { cell, batch, props, tick, activity };
}

test.each(["the robot itself", "its tray"] as const)("the cook carries the second washed tray to the board although %s lies in her way", async (where) => {
  const { cell, batch, props, tick, activity } = await floorCase(where === "its tray" ? [10.5, 15.9, 0] : [3.45, 13.15, 0], { x: 2.3, y: 17.9, yaw: 1.57 });
  if (where === "its tray") {
    props.spoilProduce(() => 0);
    props["spoiledTray"].position.set(4.65, .01, -17.5);
  }
  // She used to wait for the robot to make way, and walked into the tray.
  for (let i = 0; i < 30 * 150 && !batch.completed.has("board"); i++) tick();
  expect(batch.completed.has("board")).toBe(true);
  expect(batch.lots.produce).toMatchObject({ at: "board", holder: null, kg: rawKg });
  expect(activity()).toBe("down");
  cell.dispose();
}, 240000);

test("the tray a robot fell with drops flat to the floor, or onto the counter it was over", async () => {
  const { cell, props } = await workcell(false);
  const tray = props.cargo.get("produce")!, lost = props["spoiledTray"], support = cell["supportBelow"].bind(cell);
  // Where it hung in the hand of an Optimus whose arm had stayed up: in front of the sink, turned by 101 degrees.
  tray.position.set(2.848, .738, -17.594);
  tray.quaternion.set(-.493, -.377, .461, .634).normalize();
  props.spoilProduce(support);
  const box = () => new Box3().setFromObject(lost);
  expect(box().min.y).toBeGreaterThanOrEqual(0);
  expect(box().min.y).toBeLessThan(.01);
  expect(new Vector3(0, 1, 0).applyQuaternion(lost.quaternion).y).toBeCloseTo(1, 9);
  expect(Math.hypot(lost.position.x - 2.848, lost.position.z + 17.594)).toBeLessThan(.15);
  // Over the prep board it stays on the counter.
  const [x, y, z] = stations.board.work;
  tray.position.set(x, z + .25, -y);
  props.spoilProduce(support);
  expect(box().min.y).toBeGreaterThan(z - .03);
  expect(box().min.y).toBeLessThan(z + .03);
  cell.dispose();
}, 60000);

test("the cook passes close by a robot in front of the sink when there is no other way", async () => {
  const { cell, batch, tick } = await floorCase([2.1, 17.6, 0], { x: 7, y: 17.4, yaw: 3.1 });
  for (let i = 0; i < 30 * 60 && batch.lots.produce.holder !== "chef-prep"; i++) tick();
  expect(batch.lots.produce.holder).toBe("chef-prep");
  cell.dispose();
}, 120000);

test("the cook waits beside a robot that lies where she has to stand, and the panel can say why", async () => {
  const { cell, batch, tick, activity } = await floorCase([2.1, 18.2, 0], { x: 7, y: 17.4, yaw: 3.1 });
  const cook = () => cell["people"].find(p => p.staff_id === "chef-prep")!.root;
  for (let i = 0; i < 30 * 15; i++) tick();
  const { x, y } = cook();
  let walkedM = 0;
  for (let i = 0; i < 30 * 60; i++) {
    tick();
    walkedM = Math.max(walkedM, Math.hypot(cook().x - x, cook().y - y));
  }
  // She steps back when it moves towards her, and stays near.
  expect(walkedM).toBeLessThan(1.5);
  // Nobody asks it to make way: it had no way out, and whoever asked gave way to it again and again.
  expect(activity()).toBe("down");
  expect([...batch.blockedBy]).toEqual([["chef-prep", "optimus-01"]]);
  cell.dispose();
}, 120000);

test.each([
  ["yielding near the sink", [2.55, 17.75, 0] as const, 0, [6.95, 1.55] as const, [[2.90, 16.65], [4.10, 16.65], [4.10, 18.70], [2.90, 18.70]] as const],
  ["parked behind fallen Optimus", [2.65, 18.10, 0] as const, -Math.PI / 2, [3.46, 16.89] as const, [[3.10, 16.65], [3.85, 16.65], [3.85, 18.25], [3.10, 18.25]] as const],
  ["standing right behind the cook", [2.15, 17.45, 0] as const, 0, [3.46, 16.89] as const, [[2.90, 16.65], [4.10, 16.65], [4.10, 18.70], [2.90, 18.70]] as const],
])("the arm-dog clears the sink aisle and the cook delivers the washed tray although Optimus lies at (3.46, 16.89) (%s)", async (_label, dogStart, dogYaw, dogWait, optimusPoly) => {
  const { cell, controller, measured } = await workcell(false);
  controller.useWorldPhysics(null);
  const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;
  const batch = new KitchenMealService(stations, measured, "prep-relief-supply", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  try {
    for (const done of ["board-setup", "produce", "wash", "base", "water", "beans", "dry"] as const) batch.completed.add(done);
    batch.lots.produce.at = "sink";
    batch.lots.produce.holder = null;
    const optimus = controller.robots.find(r => r.archetype_id === "optimus")!;
    const dog = controller.robots.find(r => r.archetype_id === "quad-arm")!;
    batch.down.add(optimus.id);
    cell["fallenS"].set(optimus.id, 60);
    optimus.pose.t = [3.46, 16.89, 0];
    const poly: FloorPoint[] = optimusPoly.map(([x, y]) => [x, y]);
    const origLying = cell["lyingFootprint"].bind(cell);
    cell["lyingFootprint"] = (id: string) => id === optimus.id ? poly : origLying(id);
    dog.pose.t = [...dogStart];
    dog.yaw_rad = dogYaw;
    dog.pose.q = [0, 0, Math.sin(dogYaw / 2), Math.cos(dogYaw / 2)];
    cell["waiting"].set(dog.id, [dogWait[0], dogWait[1]]);
    const at = { x: 2.10, y: 18.28, yaw: Math.PI / 2 }, line = { x: 13.82, y: 9.757, yaw: 1.55 };
    cell["crew"]["members"].clear();
    cell["crew"].dispatch({ staff_id: "chef-prep", seq: 1, preset: "p50", at, goal: at, activity: "walk" });
    cell["crew"].dispatch({ staff_id: "chef-line", seq: 1, preset: "p95", at: line, goal: line, activity: "walk" });
    cell["people"] = cell["crew"].frames();
    batch.assignments.set("chef-prep", { id: "board", worker: "chef-prep", phase: "collect", progress: 0, station: "sink" });
    const xMin = Math.min(...poly.map(p => p[0])), xMax = Math.max(...poly.map(p => p[0]));
    const yMin = Math.min(...poly.map(p => p[1])), yMax = Math.max(...poly.map(p => p[1]));
    const insideLying = (x: number, y: number) => x > xMin && x < xMax && y > yMin && y < yMax;
    let packet = controller.snapshot(), crossedLying = 0;
    for (let i = 0; i < 30 * 90 && !batch.completed.has("board"); i++) {
      optimus.pose.t = [3.46, 16.89, 0];
      cell.beforeStep(1 / 30, packet);
      packet = controller.step(1 / 30, idle);
      cell.afterStep(packet);
      const cook = cell["people"].find(p => p.staff_id === "chef-prep")!;
      if (insideLying(dog.pose.t[0], dog.pose.t[1]) || insideLying(cook.root.x, cook.root.y)) crossedLying++;
    }
    expect(batch.completed.has("board")).toBe(true);
    expect(batch.lots.produce).toMatchObject({ at: "board", holder: null, kg: rawKg });
    expect(crossedLying).toBe(0);
    expect(cell["traffic"]!["tracks"].get(optimus.id)!.agent.activity).toBe("down");
  } finally {
    cell.dispose();
  }
}, 180000);

test("passBlockedPickup refuses to hand off when the only other eligible worker is in batch.down", () => {
  const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone");
  const crew: MealWorker[] = [
    { id: "chef-prep", role: "cook", position: [7.4, 12.8] },
    { id: "chef-line", role: "cook", position: [13.5, 7.7] },
    { id: "optimus-01", role: "humanoid", position: [7.3, 4.2] },
    { id: "quad-arm-01", role: "arm-dog", position: [7.5, 6.5] },
  ];
  batch.assignments.set("chef-prep", { id: "board-setup", worker: "chef-prep", phase: "collect", progress: 0, station: "board" });
  batch.assignments.set("chef-line", { id: "water", worker: "chef-line", phase: "collect", progress: 0, station: "pasta" });
  batch.assignments.set("quad-arm-01", { id: "produce", worker: "quad-arm-01", phase: "collect", progress: 1, station: "cooler" });
  batch.takeOver("optimus-01");
  // Positive observable: downed optimus-01 does not count as an available replacement even when available is omitted.
  expect(batch.passBlockedPickup("quad-arm-01", "cooler", crew)).toBe(false);
  expect(batch.assignments.get("quad-arm-01")?.id).toBe("produce");
  expect(batch.pickupHandoffs).toHaveLength(0);
  // Planted negative: once optimus-01 is upright again (removed from down), handoff succeeds.
  batch.down.delete("optimus-01");
  expect(batch.passBlockedPickup("quad-arm-01", "cooler", crew)).toBe(true);
  expect(batch.assignments.has("quad-arm-01")).toBe(false);
  expect(batch.pickupHandoffs).toHaveLength(1);
});

test("a damped robot whose controller was removed always reads fallen even if propped above height/tilt thresholds", async () => {
  const bindings = await import(new URL("world/frob_kitchen_world.js", dir).href);
  bindings.initSync({ module: await asset("world/frob_kitchen_world_bg.wasm").arrayBuffer() });
  const fleet = new WorldFleet(bindings, worldRobotModels());
  try {
    const dt = 1 / 30;
    fleet.sync([{ id: "worker-1", archetype: "g1", x: 10, y: 0, yaw: 0 }], []);
    const rawWorld = (fleet as unknown as { world: { body_q: (id: string) => Float64Array } }).world;
    const realBodyQ = rawWorld.body_q.bind(rawWorld);
    let forceLow = true;
    rawWorld.body_q = (id: string) => {
      const q = Float64Array.from(realBodyQ(id));
      if (forceLow && id === "worker-1") q[2] = 0.1;
      return q;
    };
    for (let i = 0; i < 18; i++) fleet.step(dt);
    expect(fleet.isDamped("worker-1")).toBe(true);
    // Simulate pelvis propped back above 0.6*standHeight and upright quaternion (e.g. leaning against a worktop).
    forceLow = false;
    rawWorld.body_q = (id: string) => {
      const q = Float64Array.from(realBodyQ(id));
      if (id === "worker-1") { q[2] = 0.72; q[3] = 1; q[4] = 0; q[5] = 0; q[6] = 0; }
      return q;
    };
    // Positive observable: controllerless damped member still reports fallen: true so crew takeover cannot stall.
    expect(fleet.read("worker-1")!.fallen).toBe(true);
    // Planted negative: after reset() restores a live controller, the same upright pose reads fallen: false.
    fleet.reset();
    fleet.sync([{ id: "worker-1", archetype: "g1", x: 10, y: 0, yaw: 0 }], []);
    expect(fleet.isDamped("worker-1")).toBe(false);
    expect(fleet.read("worker-1")!.fallen).toBe(false);
  } finally {
    fleet.dispose();
  }
}, 60000);

test("MealWorkcell.direct holds a down robot at its lying pose instead of dispatching idle parking", async () => {
  const { cell, controller, measured } = await workcell(false);
  controller.useWorldPhysics(null);
  const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 } as const;
  const batch = new KitchenMealService(stations, measured, "prep-relief-supply", "minestrone", "storage");
  cell.start(batch.mode, batch.menu, batch);
  try {
    const optimus = controller.robots.find(r => r.archetype_id === "optimus")!;
    // Park Optimus in open spine space so planar contact/shield forces are zero, with a distinct waiting bay south.
    const lies: [number, number, number] = [7.4, 12.0, 0];
    optimus.pose.t = [...lies];
    optimus.linear_vel_mps = [0, 0, 0];
    optimus.angular_vel_rps = [0, 0, 0];
    batch.down.add(optimus.id);
    cell["fallenS"].set(optimus.id, 60);
    cell["waiting"].set(optimus.id, [7.4, 8.0]);
    let packet = controller.snapshot();
    // Positive observable: without overwriting optimus.pose.t, it stays parked at `lies` with mission_leg "Down".
    for (let i = 0; i < 30; i++) {
      cell.beforeStep(1 / 30, packet);
      packet = controller.step(1 / 30, idle);
      cell.afterStep(packet);
    }
    const downPkt = packet.robots.find(r => r.id === optimus.id)!;
    expect(downPkt.mission_leg).toBe("Down");
    expect(Math.hypot(downPkt.pose_blender_m.x - lies[0], downPkt.pose_blender_m.y - lies[1])).toBeLessThan(0.02);
    // Planted negative: once cleared from down/fallenS, direct() resumes routing it away from `lies`.
    batch.down.delete(optimus.id);
    cell["fallenS"].delete(optimus.id);
    for (let i = 0; i < 30; i++) {
      cell.beforeStep(1 / 30, packet);
      packet = controller.step(1 / 30, idle);
      cell.afterStep(packet);
    }
    const upPkt = packet.robots.find(r => r.id === optimus.id)!;
    expect(upPkt.mission_leg).not.toBe("Down");
    expect(Math.hypot(upPkt.pose_blender_m.x - lies[0], upPkt.pose_blender_m.y - lies[1])).toBeGreaterThan(0.1);
  } finally {
    cell.dispose();
  }
}, 60000);
