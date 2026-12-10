import { expect, test } from "bun:test";
import { Scene } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { BUILTIN_COMMISSARY, CommissaryFleetController, manifestFromKitchenFiles, type CommissaryManifest, type Vec3 } from "./kitchen/lie_fleet";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { ServiceContacts } from "./kitchen/meal_contacts";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations } from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";

const file = (path: string) => Bun.file(new URL("../static/kitchen/" + path, import.meta.url));

async function startShift(map?: CommissaryManifest) {
  const manifest = await file("assets/commissary_catering_3200.scene3d.v1.json").json();
  const stations = mealStations(manifest.fixtures);
  engine.initSync({ module: await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
  const lab = measureKitchenLab(engine);
  const props = await MealProps.load(stations, async id =>
    (await new GLTFLoader().parseAsync(await file("meal/" + id + ".glb").arrayBuffer(), "")).scene);
  const loader = new GLTFLoader();
  const room = map ? new Scene() : (await loader.parseAsync(await file("assets/commissary_catering_3200.glb").arrayBuffer(), "")).scene;
  map ??= manifestFromKitchenFiles(await file("assets/commissary_catering_3200.site_metadata.json").json(), manifest);
  const fleet = new CommissaryFleetController(map, "service");
  const cell = new MealWorkcell({
    scene: new Scene(), manifest, contacts: new ServiceContacts(room),
    controller: fleet, cadFleet: new KitchenCadFleet(),
  }, stations, parseStaffManifest(await file("staff/staff_rig_manifest.json").json()), lab, props);
  const batch = new KitchenMealService(stations, lab, "hybrid");
  cell.start("hybrid", undefined, batch);
  return {cell, fleet, batch};
}

test("a service restart installs the selected cooking crew before its first assignment", async () => {
  const {cell, fleet} = await startShift();
  try {
    for (const [crew, ids] of [
      ["optimus-dog", ["optimus-01", "quad-arm-01"]],
      ["human", []],
      ["hybrid", ["optimus-01", "g1-01", "quad-arm-01"]],
      ["optimus-dog", ["optimus-01", "quad-arm-01"]],
    ] as const) {
      cell.start(crew, "minestrone");
      expect(fleet.snapshot().robots.map(r => r.id)).toEqual([...ids]);
      const meal = cell.snapshot()!;
      expect(meal.mode).toBe(crew);
      expect(meal.people.length).toBe(2);
      expect(meal.elapsedS).toBe(0);
      expect(meal.assignments).toHaveLength(0);
    }
  } finally { cell.dispose(); }
});

test("an operator dispatch holds the robot off meal work until returned and preserves its physical load", async () => {
  const blocked = { id: "closed-station", min_m: [9, 9, 0] as Vec3, max_m: [10, 10, 2] as Vec3 };
  const bay = { node: "dispatch_bay", pos_m: [6.2, 3.55, 0] as Vec3 };
  const {cell, fleet, batch} = await startShift({
    ...BUILTIN_COMMISSARY, static_aabbs: [blocked], waypoints: [...BUILTIN_COMMISSARY.waypoints, bay],
  });
  try {
    expect(cell.snapshot()?.menu).toBe("minestrone");
    const robot = fleet.robots.find(r => r.archetype_id === "optimus")!, id = robot.id;
    const job = { worker: id, id: "produce", phase: "collect", station: "cooler", progress: 1.25 } as const;
    batch.assignments.set(id, job);
    const path = robot.active_path;
    expect(() => cell.dispatchRobot(id, "missing-bay")).toThrow("valid destination");
    expect(() => cell.dispatchRobot(id, [-1, 3, 0])).toThrow("inside the kitchen");
    expect(() => cell.dispatchRobot(id, [9.5, 9.5, 0])).toThrow("No service aisle");
    expect(robot.active_path).toBe(path);
    expect(batch.assignments.get(id)).toBe(job);

    // A held tray can outlive its pickup phase on the same mechanics tick.
    batch.lots.produce.holder = id;
    const mass = batch.lots.produce.kg;
    expect(() => cell.dispatchRobot(id, "dispatch_bay")).toThrow("Place the carried load");
    expect(batch.lots.produce.holder).toBe(id);
    expect(batch.lots.produce.kg).toBe(mass);
    expect(batch.assignments.get(id)).toBe(job);
    expect(robot.active_path).toBe(path);
    expect(cell.isManuallyDispatched(id)).toBe(false);
    batch.lots.produce.holder = null;

    expect(cell.dispatchRobot(id, "dispatch_bay")).toBe(true);
    expect(batch.assignments.has(id)).toBe(false);
    expect(robot.goal_pos_m).toEqual(bay.pos_m);
    expect(robot.task).not.toBeNull();
    // Run the same dispatch stage used by the page frame loop. Other crew can
    // reclaim the partially completed job, even for a destination at the robot's feet.
    for (let i = 0; i < 7; i++) cell.beforeStep(1 / 30, fleet.snapshot());
    expect(batch.assignments.has(id)).toBe(false);
    const replacement = [...batch.assignments.values()].find(a => a.id === "produce");
    expect(replacement?.worker).toBeDefined();
    expect(replacement?.progress).toBeCloseTo(job.progress, 6);
    expect(robot.goal_pos_m).toEqual(bay.pos_m);
    expect(robot.mission_leg).toContain("dispatch_bay");
    const submitted = cell.snapshot();
    expect(submitted?.manualDispatches).toEqual([id]);
    expect(submitted?.traffic?.agents.find(a => a.id === id)?.state).toBeNull();

    const second: Vec3 = [7, 3.8, 0];
    expect(cell.dispatchRobot(id, second)).toBe(true);
    expect(robot.goal_pos_m).toEqual(second);
    cell.returnToService(id);
    expect(cell.isManuallyDispatched(id)).toBe(false);
    cell.beforeStep(1 / 30, fleet.snapshot());
    expect(robot.mission_leg).not.toContain("Manual dispatch");
    expect(robot.mission_leg).not.toBe("Returning to meal service");
    expect(() => cell.returnToService(id)).toThrow("no manual dispatch");
    cell.dispatchRobot(id, second);
    cell.stop();
    expect(cell.isManuallyDispatched(id)).toBe(false);
    expect(cell.dispatchRobot(id, second)).toBe(false);
  } finally {
    cell.dispose();
  }
}, 18000);

test("a wheeled observation robot waits at spawn and holds its assigned station during service", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const {cell, fleet, batch} = await startShift();
  try {
    const id = cell.addStandbyRobot("mobile-manipulator");
    const robot = fleet.robots.find(r => r.id === id)!;
    const start = [...robot.pose.t];
    const dt = 1 / 30, idle = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};
    const step = () => {
      cell.beforeStep(dt, fleet.snapshot());
      cell.afterStep(fleet.step(dt, idle));
      expect(batch.assignments.has(id)).toBe(false);
    };
    for (let i = 0; i < 30; i++) step();
    expect(fleet.isTaskDocked(id)).toBe(true);
    expect(Math.hypot(robot.pose.t[0] - start[0]!, robot.pose.t[1] - start[1]!)).toBeLessThan(.005);
    const goal: Vec3 = [start[0]!, start[1]! + .8, 0];
    expect(cell.dispatchRobot(id, goal)).toBe(true);
    const fixture = fleet.map.static_aabbs.find(b => b.id === "preptable-prep-1")!;
    const interior: Vec3 = [(fixture.min_m[0] + fixture.max_m[0]) / 2, (fixture.min_m[1] + fixture.max_m[1]) / 2, 0];
    expect(() => cell.dispatchRobot(id, interior)).toThrow("No service aisle");
    expect(robot.goal_pos_m).toEqual(goal);
    for (let i = 0; i < 360 && !fleet.isTaskDocked(id); i++) step();
    expect(fleet.isTaskDocked(id)).toBe(true);
    for (let i = 0; i < 120; i++) {
      step();
      expect(Math.hypot(robot.pose.t[0] - goal[0], robot.pose.t[1] - goal[1])).toBeLessThanOrEqual(.04);
    }
    expect(cell.isManuallyDispatched(id)).toBe(true);
    cell.returnToService(id);
    expect(cell.isManuallyDispatched(id)).toBe(false);
    cell.stop();
    expect(cell.dispatchRobot(id, goal)).toBe(false);
  } finally {
    cell.dispose();
  }
}, 45000);
