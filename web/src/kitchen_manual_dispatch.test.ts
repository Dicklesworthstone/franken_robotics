import { expect, test } from "bun:test";
import { Scene } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { BUILTIN_COMMISSARY, CommissaryFleetController, manifestFromKitchenFiles, type CommissaryManifest, type Vec3 } from "./kitchen/lie_fleet";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { ServiceContacts } from "./kitchen/meal_contacts";
import { MealProps } from "./kitchen/meal_props";
import { KitchenMealService, mealStations, type MealCrew } from "./kitchen/meal_service";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";

const file = (path: string) => Bun.file(new URL("../static/kitchen/" + path, import.meta.url));

async function startShift(map?: CommissaryManifest, mode: MealCrew = "hybrid") {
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
  const batch = new KitchenMealService(stations, lab, mode);
  cell.start(mode, undefined, batch);
  return {cell, fleet, batch};
}

test("a service restart installs the selected cooking crew before its first assignment", async () => {
  const {cell, fleet} = await startShift();
  try {
    for (const [crew, ids] of [
      ["optimus-dog", ["optimus-01", "quad-arm-01"]],
      ["human", []],
      ["one-cook-supply", ["optimus-01", "quad-arm-01"]],
      ["one-cook-supply-g1", ["optimus-01", "g1-01", "quad-arm-01"]],
      ["one-cook-dog", ["quad-arm-01"]],
      ["one-cook-g1", ["g1-01"]],
      ["one-cook", []],
      ["prep-relief", []],
      ["prep-relief-supply", ["optimus-01", "quad-arm-01"]],
      ["hybrid", ["optimus-01", "g1-01", "quad-arm-01"]],
      ["optimus-dog", ["optimus-01", "quad-arm-01"]],
    ] as const) {
      cell.start(crew, "minestrone");
      expect(fleet.snapshot().robots.map(r => r.id)).toEqual([...ids]);
      const meal = cell.snapshot()!;
      expect(meal.mode).toBe(crew);
      expect(meal.people.map(p => p.id)).toEqual(crew.startsWith("one-cook") ? ["chef-prep"] : ["chef-prep", "chef-line"]);
      expect(meal.elapsedS).toBe(0);
      expect(meal.assignments).toHaveLength(0);
    }
  } finally { cell.dispose(); }
});

test("the prep cook stays paid and solid on the walk to receiving, and returns on restart", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const door = {node: "receiving_dock_entry", pos_m: [4.88, 13.05, 0] as Vec3};
  const {cell, fleet, batch} = await startShift({...BUILTIN_COMMISSARY, static_aabbs: [], waypoints: [door]}, "prep-relief");
  const dt = 1 / 30;
  const idle = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};
  const step = () => {
    cell.beforeStep(dt, fleet.snapshot());
    cell.afterStep(fleet.step(dt, idle));
  };
  try {
    batch.completed.add("return-veg-tray");
    expect(cell.advanceCooking()).toBe(0);
    let travelled = 0;
    for (let i = 0; i < 180 && !batch.prepClockOut; i++) {
      step();
      const cook = cell.snapshot()!.people.find(p => p.id === "chef-prep");
      expect(batch.assignments.has("chef-prep")).toBe(false);
      if (cook) {
        expect(batch.humanOnShiftS).toBeCloseTo(2 * batch.elapsedS, 8);
        travelled = Math.max(travelled, cook.root.x - 3.88);
      }
    }
    expect(travelled).toBeGreaterThan(.94);
    expect(batch.prepClockOut!.atS).toBeGreaterThan(1);
    expect(cell.snapshot()!.people.map(p => p.id)).toEqual(["chef-line"]);
    expect(cell.snapshot()!.traffic!.agents.map(agent => agent.id)).toEqual(["chef-line"]);
    const out = batch.prepClockOut!.atS;
    for (let i = 0; i < 15; i++) step();
    expect(batch.humanOnShiftS).toBeCloseTo(out + batch.elapsedS, 8);
    cell.start("prep-relief", "minestrone", "pass");
    step();
    expect(cell.snapshot()!.people.map(p => p.id)).toEqual(["chef-line"]);
    expect(cell.snapshot()!.humanOnShiftS).toBeCloseTo(dt, 9);
    cell.start("prep-relief", "minestrone");
    expect(cell.snapshot()!.prepClockOut).toBeUndefined();
    expect(cell.snapshot()!.people.map(p => p.id)).toEqual(["chef-prep", "chef-line"]);
    step();
    expect(cell.snapshot()!.humanOnShiftS).toBeCloseTo(2 * dt, 9);
  } finally { cell.dispose(); }
}, 15000);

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

test("staffed time counts each physical robot through standby, dispatch, removal and unattended cooking", async () => {
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
  const ordinary = await startShift(), observed = await startShift(), human = await startShift(undefined, "human");
  try {
    const idle = {source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0};
    const step = ({cell, fleet}: typeof ordinary) => {
      cell.beforeStep(1 / 30, fleet.snapshot());
      cell.afterStep(fleet.step(1 / 30, idle));
    };
    const {cell, fleet, batch} = observed, observer = cell.addStandbyRobot("mobile-manipulator");
    expect(fleet.robots).toHaveLength(4);
    expect(human.fleet.robots).toHaveLength(0);
    const seconds = cell.advanceCooking();
    expect(seconds).toBeGreaterThan(0);
    expect(ordinary.cell.advanceCooking()).toBe(seconds);
    expect(human.cell.advanceCooking()).toBeGreaterThan(0);
    expect(ordinary.batch.robotOnShiftS).toBeCloseTo(3 * seconds, 9);
    expect(batch.robotOnShiftS).toBeCloseTo(4 * seconds, 9);
    expect(batch.robotWorkS).toBe(ordinary.batch.robotWorkS);
    expect([...batch.assignments.values()]).toEqual([...ordinary.batch.assignments.values()]);
    expect(batch.lots).toEqual(ordinary.batch.lots);
    const robot = fleet.robots.find(r => r.archetype_id === "g1")!;
    expect(cell.dispatchRobot(robot.id, robot.pose.t)).toBe(true);
    for (let i = 0; i < 30; i++) step(observed);
    expect(batch.robotOnShiftS).toBeCloseTo(4 * (seconds + 1), 8);
    expect(batch.assignments.has(observer)).toBe(false);
    expect(batch.assignments.has(robot.id)).toBe(false);
    cell.returnToService(robot.id);
    step(observed);
    expect(batch.robotOnShiftS).toBeCloseTo(4 * batch.elapsedS, 8);
    cell.assertRobotCanChange(observer);
    fleet.removeRobot(observer);
    cell.bodyChanged(observer);
    const beforeRemoval = batch.robotOnShiftS;
    for (let i = 0; i < 30; i++) step(observed);
    expect(batch.robotOnShiftS - beforeRemoval).toBeCloseTo(3, 8);
    step(human);
    expect(human.batch.robotOnShiftS).toBe(0);
    expect(human.batch.robotWorkS).toBe(0);
    expect(human.batch.humanOnShiftS).toBeCloseTo(2 * human.batch.elapsedS, 8);
  } finally {
    for (const shift of [ordinary, observed, human]) shift.cell.dispose();
  }
}, 45000);

test("manual dispatch and robot removal clear stale work-arm, contact-relief, and CAD contact state", async () => {
  const {cell, fleet} = await startShift();
  try {
    const dog = fleet.robots.find(r => r.archetype_id === "quad-arm")!;
    const cad = (cell as unknown as {
      options: { cadFleet: KitchenCadFleet };
      acceptedTool: Map<string, unknown>;
      boardParkingTurns: Map<string, unknown>;
      blockedProduceLinks: Map<string, string>;
      waiting: Map<string, unknown>;
    });
    cad.options.cadFleet.sync(fleet.snapshot().robots, fleet.focal_robot, null, false);
    fleet.setWorkArmCommand(dog.id, { angles: [0.1, -0.2, 0.3, 0.05, -0.1, 0.02], opening: 0.4 });
    fleet.setLegContactRelief(dog.id, { leg: "front-left", normal: [0, 1, 0] });
    cad.options.cadFleet.observeWorkContacts(dog.id, [{
      a: { agent: dog.id, link: "hand", shape: 0 },
      b: { agent: dog.id, link: "torso", shape: 0 },
      toi: 0,
      pass: 0,
      point: [0, 0, 0],
      normal: [0, 0, 1],
      gap_m: -0.001,
    }]);
    cad.acceptedTool.set(dog.id, { x: 1, y: 2, z: 3 });
    cad.boardParkingTurns.set(dog.id, { corner: [1, 2], bay: [3, 4] });
    cad.blockedProduceLinks.set(dog.id, "hand");

    expect(cell.dispatchRobot(dog.id, dog.pose.t)).toBe(true);
    expect(dog.workArm).toBeUndefined();
    expect(dog.legContactRelief).toBeUndefined();
    expect(cad.acceptedTool.has(dog.id)).toBe(false);
    expect(cad.boardParkingTurns.has(dog.id)).toBe(false);
    expect(cad.blockedProduceLinks.has(dog.id)).toBe(false);
    expect(cad.options.cadFleet.visuals.get(dog.id)?.selfContacts ?? []).toHaveLength(0);

    const standby = cell.addStandbyRobot("mobile-manipulator");
    cad.waiting.set(standby, [5, 5]);
    fleet.removeRobot(standby);
    cell.bodyChanged(standby);
    expect(cad.waiting.has(standby)).toBe(false);
  } finally {
    cell.dispose();
  }
}, 20000);

test("bodyChanged and soup-water handoff reset SoupStockAdditions and PastaPotFiller without disturbing other workers", async () => {
  const {cell, fleet, batch} = await startShift(undefined, "one-cook-supply-g1");
  try {
    const internals = cell as unknown as {
      props: MealProps;
      stations: ReturnType<typeof mealStations>;
    };
    const soupAdditions = internals.props.soupAdditions;
    const pastaFiller = internals.props.pastaFiller;
    const soupPriv = soupAdditions as unknown as {
      first: { w?: { worker: string; phase: string } };
      firstCharge: { drawn: number; travelM: number; flowKgS: number };
      robotApproach: number;
      valveStepsRemaining: number;
    };
    const fillerPriv = pastaFiller as unknown as {
      approach: number;
      operator?: unknown;
      operatorWorker?: string;
      mobileStage: string;
      mobileOperator?: string;
    };

    // 1) G1 starts soup-water, progresses approach/valve state, then hands off to chef-hot.
    const g1Job = { id: "soup-water" as const, worker: "g1-01", station: "soup" as const, phase: "collect" as const, progress: 0 };
    expect(soupAdditions.plan(batch, g1Job, "g1")).not.toBeNull();
    soupPriv.robotApproach = 3;
    soupPriv.valveStepsRemaining = 1;
    soupPriv.firstCharge.drawn = 0.05;
    soupPriv.firstCharge.travelM = 0.002;
    soupPriv.firstCharge.flowKgS = 0.25;

    const cookJob = { ...g1Job, worker: "chef-hot" };
    const cookPlan = soupAdditions.plan(batch, cookJob, "p50");
    expect(cookPlan).not.toBeNull();
    expect(soupPriv.first.w?.worker).toBe("chef-hot");
    expect(soupPriv.robotApproach).toBe(0);
    expect(soupPriv.valveStepsRemaining).toBe(0);
    expect(soupPriv.firstCharge.travelM).toBe(0);
    expect(soupPriv.firstCharge.flowKgS).toBe(0);
    expect(soupPriv.firstCharge.drawn).toBeCloseTo(0.05, 12);

    // 2) Re-assign g1-01 to soup-water, progress approach, then call bodyChanged("g1-01").
    expect(soupAdditions.plan(batch, g1Job, "g1")).not.toBeNull();
    soupPriv.robotApproach = 4;
    soupPriv.firstCharge.travelM = 0.0015;
    // Unrelated robot bodyChanged must not wipe g1-01's active soup-water progress.
    cell.bodyChanged("optimus-01");
    expect(soupPriv.first.w?.worker).toBe("g1-01");
    expect(soupPriv.robotApproach).toBe(4);
    // Releasing g1-01 itself clears first.w and resets approach/valve cleanly.
    cell.bodyChanged("g1-01");
    expect(soupPriv.first.w).toBeUndefined();
    expect(soupPriv.robotApproach).toBe(0);
    expect(soupPriv.firstCharge.travelM).toBe(0);
    expect(soupAdditions.plan(batch, g1Job, "g1")).not.toBeNull();
    expect(soupPriv.robotApproach).toBe(0);

    // 3) PastaPotFiller mobile & g1 state reset on own bodyChanged, untouched by unrelated robots.
    const pastaDock = internals.stations.pasta;
    expect(pastaFiller.mobilePlan("mobile-manip-01", pastaDock).key).toBe("mobile-filler/raise");
    fillerPriv.mobileStage = "press";
    cell.bodyChanged("optimus-01");
    expect(pastaFiller.mobilePlan("mobile-manip-01", pastaDock).key).toBe("mobile-filler/press");
    cell.bodyChanged("mobile-manip-01");
    expect(pastaFiller.mobilePlan("mobile-manip-01", pastaDock).key).toBe("mobile-filler/raise");

    fillerPriv.operator = {};
    fillerPriv.operatorWorker = "g1-01";
    fillerPriv.approach = 3;
    cell.bodyChanged("optimus-01");
    expect(fillerPriv.approach).toBe(3);
    cell.bodyChanged("g1-01");
    expect(fillerPriv.approach).toBe(0);
    expect(fillerPriv.operator).toBeUndefined();
    expect(fillerPriv.operatorWorker).toBeUndefined();
  } finally {
    cell.dispose();
  }
}, 20000);
