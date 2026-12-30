import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";
import { Euler, Matrix4, Quaternion, Vector3 } from "three";
import { makers, type Body } from "./figures/bodies";
import { G1_JOINTS } from "./figures/g1_model";
import type { KitchenWorldBindings, KitchenWorldHandle, StanceReading } from "./kitchen/frankensim_world";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { BIPED_PLACEMENT_RESOLUTION_M, BUILTIN_COMMISSARY, CommissaryFleetController, correctMissedStance, manifestFromKitchenFiles, quadArmFolded, quadTurnToDock,
  retryLoadedHeading, shouldResetLoadedStance, type LoadedHeading, type LoadedStanceReset, type StanceRetry, type Vec3 } from "./kitchen/lie_fleet";
import { addJointTorques, figureJointName, loadShares, urdfJointDamping, WORLD_FALLEN_DAMP_S, WORLD_SUBSTEP_S, WorldFleet, type FixtureTwinAsset, type WorldRobotReading } from "./kitchen/world_fleet";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { clearDockTurn, KitchenWalkMap } from "./kitchen/meal_navigation";
import { COLLISION_N, sampleFromWorld, type FloorBox, type SafetySample } from "./kitchen/safety_labels";
import { contactKpi, worldContactStats, worldOptionsFrom, worldSlipStats, worldTorqueStats } from "./kitchen/world_view";
import { addStance, noSlip, parseFloorZones, SLIP_M, type FloorZone, type SlipTotals } from "./kitchen/floor_zones";
import { WorldWorkerFleet } from "./kitchen/world_worker_fleet";
import { nextDrainboardStepM } from "./kitchen/meal_workcell";
import { fixedMechanicsSteps, FRAME_PERIOD_S, OPTICAL_STEP_S } from "./kitchen/weighted_camera";
import { DelayedWorldPhysics, packetSafetySample, SafetyTally } from "./kitchen/shift_record";
import { spotWorldModel, worldRobotModels } from "./kitchen/world_models";
import { KitchenCadFleet } from "./kitchen/body_mesh";

// The worker and its synchronous comparison must exercise the same solver.
const candidate = Bun.env.FROB_KITCHEN_WORLD_MODULE;
const pkg = candidate ? pathToFileURL(candidate + "/") : new URL("../static/kitchen/world/", import.meta.url);
async function bindings(): Promise<KitchenWorldBindings> {
  const b = await import(new URL("frob_kitchen_world.js", pkg).href);
  b.initSync({ module: new WebAssembly.Module(readFileSync(new URL("frob_kitchen_world_bg.wasm", pkg))) });
  return b as KitchenWorldBindings;
}

const AXIS = { x: new Vector3(1, 0, 0), y: new Vector3(0, 1, 0), z: new Vector3(0, 0, 1) } as const;

/** Every figure link's world position (three.js frame) as the renderer poses it from a world reading
 * (`body_mesh.ts`: container at (x, heave, −y) turned by yaw, root at the body's height turned by roll and pitch,
 * each joint `set` then turned by its angle). */
function figurePositions(body: Body, r: WorldRobotReading): Map<string, Vector3> {
  const world: Matrix4[] = [];
  const out = new Map<string, Vector3>();
  const container = new Matrix4().compose(new Vector3(r.t[0], r.heave, -r.t[1]),
    new Quaternion().setFromAxisAngle(AXIS.y, r.yaw), new Vector3(1, 1, 1));
  for (const link of body.links) {
    let m: Matrix4;
    if (link.parent < 0) {
      m = container.clone().multiply(new Matrix4().compose(new Vector3(0, body.height, 0),
        new Quaternion().setFromEuler(new Euler(r.roll, 0, r.pitch)), new Vector3(1, 1, 1)));
    } else {
      const q = new Quaternion().setFromEuler(new Euler(...(link.set ?? [0, 0, 0])));
      if (link.joint === "x" || link.joint === "y" || link.joint === "z") {
        q.multiply(new Quaternion().setFromAxisAngle(AXIS[link.joint], r.angles[link.name] ?? 0));
      }
      m = world[link.parent]!.clone().multiply(new Matrix4().compose(new Vector3(...link.at), q, new Vector3(1, 1, 1)));
    }
    world.push(m);
    out.set(link.name, new Vector3().setFromMatrixPosition(m));
  }
  return out;
}

/** World link name → figure link name. */
function figureLinkOf(archetype: string, worldLink: string): string | undefined {
  if (archetype !== "g1") return worldLink;
  if (worldLink === "pelvis") return "base";
  const j = G1_JOINTS.find((x) => x.child === worldLink && x.type === "revolute");
  return j ? figureJointName("g1", j.name) : undefined;
}

test("a carried load hangs from the hand that holds it: one held out to a side from that hand, one between both shared", () => {
  // Optimus's produce tray in its left hand, as the meal reports its centre (12 to 17 cm left of its middle).
  expect(loadShares("optimus", 0.14)).toEqual([1, 0]);
  expect(loadShares("optimus", -0.15)).toEqual([0, 1]);
  // A pot between a humanoid's hands: shared, more by the hand it is nearer.
  expect(loadShares("g1", 0)).toEqual([0.5, 0.5]);
  expect(loadShares("g1", -0.06)).toEqual([0.25, 0.75]);
  // Not a number: shared evenly. The arm-dog has one jaw.
  expect(loadShares("g1", Number.NaN)).toEqual([0.5, 0.5]);
  expect(loadShares("quad-arm", 0.2)).toEqual([1]);
});

test("the renderer's figure of each world robot stands exactly where the world's links are", async () => {
  const b = await bindings();
  for (const archetype of ["g1", "optimus", "quad-arm"]) {
    const fleet = new WorldFleet(b, worldRobotModels());
    fleet.sync([{ id: archetype, archetype, x: 1, y: 2, yaw: 0.7 }], []);
    // Walk a little so every joint is away from its rest angle, then compare.
    fleet.command(archetype, 0.25, 0, 0.3);
    fleet.step(1.0);
    const r = fleet.read(archetype)!;
    expect(r.fallen).toBe(false);
    const fig = figurePositions(makers[archetype]!(true), r);
    let compared = 0, worst = 0, worstName = "";
    for (const [name, pose] of fleet.linkPoses(archetype)) {
      const figName = figureLinkOf(archetype, name);
      const p = figName ? fig.get(figName) : undefined;
      if (!p) continue;
      // Kitchen (x, y, z) is three.js (x, z, −y).
      const err = Math.hypot(p.x - pose[0]!, p.y - pose[2]!, p.z + pose[1]!);
      if (err > worst) { worst = err; worstName = name; }
      compared++;
    }
    console.log(`${archetype}: ${compared} links compared, worst ${(worst * 1e3).toFixed(3)} mm (${worstName})`);
    expect(compared).toBeGreaterThan(10);
    expect(worst).toBeLessThan(0.001);
    fleet.dispose();
  }
});

test("an arm posture the task layer names (figure joints) is reached by the robot's own torques while it stands", async () => {
  const b = await bindings();
  // Figure-frame angles, as the work grip poses them; the G1's shoulder pitch and roll turn the figure against their
  // URDF axes, so this also checks the sign each way.
  const cases: Record<string, Record<string, number>> = {
    g1: { "left.shoulder.pitch": 0.9, "left.elbow": -1.1, "right.shoulder.roll": -0.4 },
    optimus: { "left.shoulder.pitch": -0.9, "left.elbow": 1.1, "right.shoulder.roll": -0.4 },
  };
  for (const [archetype, target] of Object.entries(cases)) {
    const fleet = new WorldFleet(b, worldRobotModels());
    fleet.sync([{ id: archetype, archetype, x: 0, y: 0, yaw: 0 }], []);
    const before = fleet.read(archetype)!;
    fleet.posture(archetype, target);
    fleet.step(1.5);
    const held = fleet.read(archetype)!;
    for (const [joint, angle] of Object.entries(target)) {
      console.log(`${archetype} ${joint}: ${before.angles[joint]!.toFixed(3)} -> ${held.angles[joint]!.toFixed(3)} (target ${angle})`);
      expect(Math.abs(held.angles[joint]! - angle)).toBeLessThan(0.03);
    }
    expect(held.fallen).toBe(false);
    expect(held.controller.qpFailures).toBe(0);
    // It balances the raised arm with its feet where they were: no step. The pelvis shifts a few centimetres to put
    // the centre of mass back over them.
    expect(held.controller.stepsTaken).toBe(before.controller.stepsTaken);
    expect(Math.hypot(held.t[0] - before.t[0], held.t[1] - before.t[1])).toBeLessThan(0.06);
    // Released, the arm returns to the controller's posture.
    fleet.posture(archetype, null);
    fleet.step(1.5);
    const back = fleet.read(archetype)!;
    for (const joint of Object.keys(target)) expect(Math.abs(back.angles[joint]! - before.angles[joint]!)).toBeLessThan(0.1);
    fleet.dispose();
  }
}, 120_000);

const IDLE = { collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, source: "idle", frame_seq: 0, latency_ms: 0 };

// Run the page's worker. Only the browser's fetch of the WASM changes to a file read.
async function withWorldWorker(run: (world: WorldWorkerFleet, drain: (capacity?: 1 | 3) => Promise<void>) => Promise<void>) {
  const url = URL.createObjectURL(new Blob([`
    import { initSync } from "${pkg}frob_kitchen_world.js";
    export { KitchenWorld } from "${pkg}frob_kitchen_world.js";
    export default async () => initSync({ module: await Bun.file(new URL("${pkg}frob_kitchen_world_bg.wasm")).arrayBuffer() });
  `], { type: "text/javascript" }));
  const path = fileURLToPath(new URL("./kitchen/world_worker.ts", import.meta.url));
  const world = new WorldWorkerFleet(path, url, worldRobotModels());
  const drain = async (capacity: 1 | 3 = 3) => {
    const deadline = performance.now() + 3000;
    while (world.room() !== capacity && performance.now() < deadline) await Bun.sleep(1);
    expect(world.room(), world.error ?? "world ticks in flight").toBe(capacity);
  };
  try {
    await drain();
    await run(world, drain);
  } finally {
    world.dispose();
    URL.revokeObjectURL(url);
  }
}

test("a world initialization failure stops the fleet before its pose or clock advances", async () => {
  const url = URL.createObjectURL(new Blob([
    `export default async () => { throw new Error("world WASM unavailable"); };`,
  ], { type: "text/javascript" }));
  const path = fileURLToPath(new URL("./kitchen/world_worker.ts", import.meta.url));
  const world = new WorldWorkerFleet(path, url, {});
  const fleet = new CommissaryFleetController(undefined, "service");
  fleet.useWorldPhysics(world);
  try {
    const before = fleet.snapshot();
    const deadline = performance.now() + 3000;
    while (world.error === null && performance.now() < deadline) await Bun.sleep(1);
    expect(world.error).toContain("world WASM unavailable");
    expect(() => world.room()).toThrow("FrankenSim world worker stopped: world WASM unavailable");
    expect(() => world.step(1 / 30)).toThrow("world WASM unavailable");
    expect(() => world.reset()).toThrow("world WASM unavailable");
    expect(() => fleet.step(1 / 30, IDLE)).toThrow("world WASM unavailable");
    expect(fleet.snapshot()).toEqual(before);
    // Explicitly choosing planar physics remains a recovery path.
    fleet.useWorldPhysics(null);
    expect(fleet.step(1 / 30, IDLE).tick).toBe(before.tick + 1);
  } finally {
    world.dispose();
    URL.revokeObjectURL(url);
  }
});

test("a crashed world worker keeps its last reading and ignores queued ready and state replies", () =>
  withWorldWorker(async (world, drain) => {
    const robot = { id: "g1", archetype: "g1", x: 1, y: 1, yaw: 0 };
    world.sync([robot], []);
    world.step(.032);
    await drain();
    const reading = world.read(robot.id);
    const joints = world.figureJoints(robot.id);
    expect(reading).not.toBeNull();
    expect(joints.length).toBeGreaterThan(0);
    // Deliver the browser's error event after a real native tick. These callbacks can
    // already be queued when terminate() runs, so exercise both late reply variants.
    const worker = (world as unknown as { worker: Worker }).worker;
    const crash = new ErrorEvent("error", { message: "world worker trapped", cancelable: true });
    worker.onerror!(crash);
    expect(crash.defaultPrevented).toBe(true);
    expect(world.error).toBe("world worker trapped");
    expect(() => world.room()).toThrow("world worker trapped");
    expect(() => world.step(.032)).toThrow("world worker trapped");
    expect(() => world.reset()).toThrow("world worker trapped");
    worker.onmessage!(new MessageEvent("message", { data: { type: "ready", movingBoxSupport: true } }));
    worker.onmessage!(new MessageEvent("message", { data: {
      type: "state", generation: 0, seq: 100, stepMs: 0, builds: 99,
      readings: { [robot.id]: { ...reading, yaw: 9 } }, joints: { [robot.id]: ["stale"] },
      worst: null, firstFall: null,
    } }));
    worker.onmessageerror!(new MessageEvent("messageerror"));
    expect(world.error).toBe("world worker trapped");
    expect(world.read(robot.id)).toBe(reading);
    expect(world.figureJoints(robot.id)).toBe(joints);
    expect(world.builds).toBe(1);
    expect(() => world.room()).toThrow("world worker trapped");
  }));

test("an unreadable world reply stops the controller without discarding its accepted state", () =>
  withWorldWorker(async (world, drain) => {
    const fleet = new CommissaryFleetController(undefined, "service");
    fleet.useWorldPhysics(world);
    fleet.step(1 / 30, IDLE);
    await drain();
    const before = fleet.snapshot();
    const reading = world.read("g1-01");
    expect(reading).not.toBeNull();
    const worker = (world as unknown as { worker: Worker }).worker;
    worker.onmessageerror!(new MessageEvent("messageerror"));
    expect(world.error).toBe("The world worker reply could not be read");
    expect(() => fleet.step(1 / 30, IDLE)).toThrow("world worker reply could not be read");
    expect(fleet.snapshot()).toEqual(before);
    expect(world.read("g1-01")).toBe(reading);
    expect(() => world.reset()).toThrow("world worker reply could not be read");
  }));

test("a worker reply in flight across a body swap can still update the unchanged robot", () =>
  withWorldWorker(async (world, drain) => {
    const old = { id: "swap", archetype: "g1", x: 1, y: 1, yaw: 0 };
    const kept = { ...old, id: "kept", x: 4 };
    const replacement = { ...old, archetype: "optimus", y: 2, yaw: .7 };
    world.sync([old, kept], []);
    world.command(old.id, 0.3, 0, 0);
    world.payload(old.id, 2);
    world.posture(old.id, { "right.shoulder.roll": -.4 });
    world.stance(old.id, [1.05, 1, .05]);
    world.step(.032);
    expect(world.room()).toBe(0);
    await drain(1);
    const before = world.read(kept.id);
    const oldJoints = world.figureJoints(old.id);
    expect(before).not.toBeNull();
    expect(oldJoints.length).toBeGreaterThan(0);
    world.step(.032);
    // No yield until the new roster is in place. The next reply still describes two G1s.
    world.sync([replacement, kept], []);
    expect(world.room()).toBe(2); // the retired body's loaded stance no longer limits the new roster
    expect(world.read(old.id)).toBeNull();
    expect(world.figureJoints(old.id)).toEqual([]);
    expect(world.read(kept.id)).toBe(before);
    await drain();
    expect(world.read(kept.id)).not.toBe(before);
    expect(world.read(kept.id)).not.toBeNull();
    expect(world.read(old.id)).toBeNull();
    expect(world.figureJoints(old.id)).toEqual([]);
    world.step(.032);
    await drain();
    expect(world.read(old.id)).not.toBeNull();
    expect(world.figureJoints(old.id).length).toBeGreaterThan(0);
    expect(world.figureJoints(old.id)).not.toEqual(oldJoints);
    // The replacement starts at its admitted position, without the outgoing body's load or commands.
    const control = new WorldFleet(await bindings(), worldRobotModels());
    try {
      control.sync([replacement, kept], []);
      control.step(.032);
      const fresh = control.read(old.id)!;
      const actual = world.read(old.id)!;
      expect(actual.t[1]).toBeCloseTo(fresh.t[1], 8);
      expect(actual.yaw).toBeCloseTo(fresh.yaw, 8);
      expect(actual.angles).toEqual(fresh.angles);
    } finally { control.dispose(); }
    world.step(.032);
    world.sync([kept], []);
    world.sync([{ ...replacement, y: 5 }, kept], []);
    await drain();
    expect(world.read(old.id)).toBeNull();
    expect(world.figureJoints(old.id)).toEqual([]);
    world.step(.032);
    await drain();
    expect(world.read(old.id)?.station[1]).toBeCloseTo(5, 1);
    expect(world.builds).toBe(3);
    world.step(.032);
    world.retire(old.id);
    expect(world.has(old.id)).toBe(false);
    expect(world.read(old.id)).toBeNull();
    await drain();
    expect(world.figureJoints(old.id)).toEqual([]);
    expect(world.read(kept.id)).not.toBeNull();
  }));

test("a loaded dock waits for fresh world support on all four ticks of a camera exposure", () =>
  withWorldWorker(async (world, drain) => {
    const fleet = new CommissaryFleetController(undefined, "service");
    fleet.useWorldPhysics(world);
    const id = "optimus-01";
    const robot = fleet.robots.find(r => r.id === id)!;
    fleet.setTaskPath(id, [robot.pose.t], "board", {yaw: robot.yaw_rad, toleranceM: .008});
    fleet.step(OPTICAL_STEP_S, IDLE);
    await drain();
    expect(world.room()).toBe(3); // empty hands
    fleet.setPayload(id, 2.165518, [.32, .14, 0], true);
    const start = fleet.sim_time_s;
    const readings = new Set<WorldRobotReading>();
    for (let tick = 0; tick < 4; tick++) {
      const due = FRAME_PERIOD_S - (fleet.sim_time_s - start);
      expect(fixedMechanicsSteps(1, OPTICAL_STEP_S, due).steps).toBe(4 - tick);
      const before = world.read(id)!;
      expect(before).not.toBeNull();
      readings.add(before);
      fleet.step(OPTICAL_STEP_S, IDLE);
      expect(world.room()).toBe(0);
      const held = fleet.snapshot();
      // A second call in this same draw cannot have received the worker's response.
      expect(fleet.step(OPTICAL_STEP_S, IDLE)).toEqual(held);
      expect(world.read(id)).toBe(before);
      await drain(1);
      expect(world.read(id)).not.toBe(before);
    }
    expect(readings.size).toBe(4);
    expect(fleet.sim_time_s - start).toBe(FRAME_PERIOD_S);
    fleet.setTaskPath(id, [[robot.pose.t[0] + 1, robot.pose.t[1], 0]], "travel");
    fleet.step(OPTICAL_STEP_S, IDLE);
    expect(world.room()).toBe(2); // a loaded walk can still pipeline
    await drain();
    expect(world.error).toBeNull();
    expect(world.droppedS).toBe(0);
    expect(world.mergedS).toBe(0);
  }));

test("a dock entered mid-draw drains earlier travel and releases capacity with the load", () =>
  withWorldWorker(async (world, drain) => {
    const carrier = {id: "tray", archetype: "optimus", x: 2, y: 2, yaw: 0};
    const other = {id: "empty", archetype: "g1", x: 4, y: 4, yaw: 0};
    world.sync([carrier, other], []);
    world.stance(other.id, [4, 4, 0]);
    world.payload(carrier.id, 2);
    world.step(1 / 30);
    expect(world.room()).toBe(2); // a different robot is at its dock
    world.stance(carrier.id, [2.01, 2, 0]);
    world.step(1 / 30);
    expect(world.room()).toBe(0);
    await drain(1);
    expect(world.read(carrier.id)?.fallen).toBe(false);
    world.payload(carrier.id, 0);
    world.step(1 / 30);
    expect(world.room()).toBe(2);
    await drain();
    expect(world.error).toBeNull();
    expect(world.mergedS + world.droppedS).toBe(0);
  }));

test("three rejected fixture ticks release worker capacity and the next valid tick advances exactly once", () =>
  withWorldWorker(async (world, drain) => {
    const robot = { id: "g1", archetype: "g1", x: 1, y: 1, yaw: 0 };
    world.sync([robot], []);
    for (const dt of [.032, .028, .032]) {
      // The legacy module rejects all movers. The moving-box module must reject the negative half extent.
      world.step(dt, [{ id: "hazard-combi-door", from: [0,0,0,0], to: [0,0,0,.1],
        remaining: 1, parts: [[0,0,0,-1,1,1]] }]);
    }
    expect(world.room()).toBe(0);
    await drain();
    expect(world.error).toContain(world.movingBoxSupport ? "invalid moving box" : "cannot step moving fixtures");
    expect(world.read(robot.id)).toBeNull();
    expect(world.droppedS).toBeCloseTo(.092, 12);
    world.step(.032);
    await drain();
    expect(world.error).toBeNull();
    expect(world.mergedS).toBe(0);
    expect(world.droppedS).toBeCloseTo(.092, 12);
    const control = new WorldFleet(await bindings(), worldRobotModels());
    try {
      control.sync([robot], []);
      control.step(.032);
      expect(world.read(robot.id)).toEqual(control.read(robot.id)!);
    } finally { control.dispose(); }
  }));

test("a delayed prior-shift worker reply cannot restore retired readings or joints", async () => {
  // Exercise the real page-side mailbox with two ordered messages: an outstanding old tick, then the new tick.
  const url = URL.createObjectURL(new Blob([`
    let held;
    onmessage = ({data: m}) => {
      if (m.type === "init") postMessage({type: "ready"});
      if (m.type !== "tick") return;
      const id = m.roster[0].id;
      const reply = {type: "state", generation: m.generation, seq: m.seq, builds: 1, stepMs: 1,
        readings: {[id]: {yaw: 0}}, joints: {[id]: ["hip"]}, worst: null, firstFall: null};
      if (!held) { held = reply; return; }
      postMessage(held);
      postMessage(reply);
    };
  `], { type: "text/javascript" }));
  const world = new WorldWorkerFleet(url, "", {});
  const waitFor = async (condition: () => boolean) => {
    const deadline = performance.now() + 3000;
    while (!condition() && performance.now() < deadline) await Bun.sleep(1);
    expect(condition()).toBe(true);
  };
  const step = (id: string) => {
    world.sync([{ id, archetype: "optimus", x: 1, y: 1, yaw: 0 }], []);
    world.step(1 / 30);
  };
  try {
    await waitFor(() => Number.isFinite(world.room()));
    step("previous");
    world.reset();
    step("current");
    await waitFor(() => world.read("current") !== null);
    expect(world.figureJoints("current")).toEqual(["hip"]);
    expect(world.read("previous")).toBeNull();
    expect(world.figureJoints("previous")).toEqual([]);
  } finally {
    world.dispose();
    URL.revokeObjectURL(url);
  }
});

test("a same-generation worker reply for a removed robot cannot resurrect its reading or leak commands", async () => {
  const url = URL.createObjectURL(new Blob([`
    let held;
    onmessage = ({data: m}) => {
      if (m.type === "init") postMessage({type: "ready"});
      if (m.type !== "tick") return;
      const readings = Object.fromEntries(m.roster.map(r => [r.id, {yaw: 0, cmdCount: m.commands.length}]));
      const joints = Object.fromEntries(m.roster.map(r => [r.id, ["hip"]]));
      const reply = {type: "state", generation: m.generation, seq: m.seq, builds: 1, stepMs: 1,
        readings, joints, worst: null, firstFall: null};
      if (!held) { held = reply; return; }
      postMessage(held);
      postMessage(reply);
    };
  `], { type: "text/javascript" }));
  const world = new WorldWorkerFleet(url, "", {});
  const waitFor = async (condition: () => boolean) => {
    const deadline = performance.now() + 3000;
    while (!condition() && performance.now() < deadline) await Bun.sleep(1);
    expect(condition()).toBe(true);
  };
  try {
    await waitFor(() => Number.isFinite(world.room()));
    world.sync([
      { id: "kept", archetype: "optimus", x: 1, y: 1, yaw: 0 },
      { id: "swapped", archetype: "g1", x: 2, y: 1, yaw: 0 },
    ], []);
    world.command("kept", 0.2, 0, 0);
    world.command("swapped", 0.3, 0, 0);
    world.step(1 / 30);
    // Remove "swapped" on the same generation while tick 1 is still in flight.
    world.sync([{ id: "kept", archetype: "optimus", x: 1, y: 1, yaw: 0 }], []);
    world.step(1 / 30);
    await waitFor(() => (world.read("kept") as {cmdCount?: number} | null)?.cmdCount === 1);
    expect(world.read("swapped")).toBeNull();
    expect(world.figureJoints("swapped")).toEqual([]);
  } finally {
    world.dispose();
    URL.revokeObjectURL(url);
  }
});

test("a paused body swap retires its world pose before the next camera exposure and delayed read", async () => {
  const world = new WorldFleet(await bindings(), worldRobotModels());
  const late = new DelayedWorldPhysics(world, 2);
  const fleet = new CommissaryFleetController(undefined, "service");
  const id = "optimus-01", peer = "g1-01";
  fleet.useWorldPhysics(late);
  try {
    const step = () => fleet.step(1 / 30, IDLE).robots.find(r => r.id === id)!;
    const current = () => fleet.snapshot().robots.find(r => r.id === id)!;
    const opening = step();
    expect(opening.joints.physics).toBe("frankensim-world");
    expect(opening.joints.world_root).toBeDefined();
    const other = late.read(peer);
    expect(other).not.toBeNull();
    fleet.setRobotArchetype(id, "optimus");
    expect(current().joints).toEqual(opening.joints);
    fleet.setRobotArchetype(id, "g1");
    const waiting = current();
    expect(waiting.joints.physics).toBeUndefined();
    expect(waiting.joints.world_root).toBeUndefined();
    expect(waiting.joints.world_settled).toBeUndefined();
    expect(waiting.joints.leg_angles_rad).toBeUndefined();
    expect(late.read(id)).toBeNull();
    expect(world.read(id)).toBeNull();
    expect(late.read(peer)).toBe(other);
    const fresh = step();
    expect(fresh.joints.physics).toBe("frankensim-world");
    expect(fresh.joints.leg_angles_rad).toEqual(world.read(id)?.angles);
    expect(fresh.joints.world_root?.[2]).toEqual(world.read(id)?.t[2]);
    expect(fresh.joints.world_root?.[2]).not.toEqual(opening.joints.world_root?.[2]);
    fleet.removeRobot(id);
    expect(late.has(id)).toBe(false);
    expect(late.read(id)).toBeNull();
    expect(late.read(peer)).not.toBeNull();
    fleet.useWorldPhysics(null);
    const planar = fleet.snapshot().robots.find(r => r.id === peer)!;
    expect(planar.joints.physics).toBeUndefined();
    expect(planar.joints.world_root).toBeUndefined();
  } finally { late.dispose(); }
});

test("restarting the same crew rebuilds its cold native state after walking with a load", async () => {
  const fleet = new CommissaryFleetController(undefined, "service");
  const world = new WorldFleet(await bindings(), worldRobotModels());
  const id = "optimus-01";
  fleet.useWorldPhysics(world);
  try {
    const opening = fleet.step(1 / 30, IDLE).robots.find(r => r.id === id)!;
    const openingTime = world.timeS;
    fleet.setPayload(id, 2.13, [0.15, 0.25, 0.3]);
    fleet.setGoalWaypoint(id, "receiving_dock_entry");
    let carrying = opening;
    for (let i = 0; i < 100; i++) carrying = fleet.step(1 / 30, IDLE).robots.find(r => r.id === id)!;
    expect(carrying.payload?.mass_kg).toBe(2.13);
    expect(Math.hypot(carrying.pose_blender_m.x - opening.pose_blender_m.x,
      carrying.pose_blender_m.y - opening.pose_blender_m.y)).toBeGreaterThan(0.1);
    fleet.startServiceShift("hybrid");
    expect(world.read(id)).toBeNull();
    expect(world.timeS).toBeNull();
    const first = fleet.step(1 / 30, IDLE).robots.find(r => r.id === id)!;
    expect(world.timeS).toBe(openingTime);
    expect(first.pose_blender_m).toEqual(opening.pose_blender_m);
    expect(first.joints.leg_angles_rad).toEqual(opening.joints.leg_angles_rad);
    expect(first.payload).toBeUndefined();
    expect(first.goal_pos_m).toEqual(opening.goal_pos_m);
  } finally {
    world.dispose();
  }
});

/** Send robots to waypoints on the service fleet, standing in FrankenSim's world, and step until each is there or
 * `budgetS` runs out. Returns each robot's distance left, the time it took, and its last reading. */
async function walkFleet(goals: Record<string, string>, budgetS: number) {
  const fleet = new CommissaryFleetController(undefined, "service");
  fleet.useWorldPhysics(new WorldFleet(await bindings(), worldRobotModels()));
  for (const [id, wp] of Object.entries(goals)) fleet.setGoalWaypoint(id, wp);
  const goalOf = (id: string) => BUILTIN_COMMISSARY.waypoints.find((w) => w.node === goals[id])!.pos_m;
  const arrived = new Map<string, number>();
  let packet = fleet.snapshot();
  for (let k = 1; k <= budgetS * 30 && arrived.size < Object.keys(goals).length; k++) {
    packet = fleet.step(1 / 30, IDLE as never);
    for (const r of packet.robots) {
      if (!(r.id in goals) || arrived.has(r.id)) continue;
      if (Math.hypot(r.pose_blender_m.x - goalOf(r.id)[0], r.pose_blender_m.y - goalOf(r.id)[1]) < 0.15) arrived.set(r.id, k / 30);
    }
  }
  return Object.keys(goals).map((id) => {
    const r = packet.robots.find((x) => x.id === id)!, reading = fleet.worldPhysics!.read(id)!;
    const left = Math.hypot(r.pose_blender_m.x - goalOf(id)[0], r.pose_blender_m.y - goalOf(id)[1]);
    console.log(`${id} -> ${goals[id]}: ${arrived.has(id) ? `there in ${arrived.get(id)!.toFixed(1)} s` : "not there"}, ` +
      `${left.toFixed(3)} m off; ${reading.controller.stepsTaken} steps, QP failures ${reading.controller.qpFailures}, ` +
      `fallen ${reading.fallen}, bumper ${reading.bumper.forceN.toFixed(0)} N`);
    // The packet is the world's: its pose and every joint, arms included.
    expect(r.joints.physics).toBe("frankensim-world");
    expect(r.pose_blender_m.x).toBeCloseTo(reading.station[0], 9);
    expect(Object.keys(r.joints.leg_angles_rad ?? {}).length).toBeGreaterThan(12);
    return { id, left, arrivedS: arrived.get(id), reading };
  });
}

test("replanning the same rinse dock preserves spent corrections but requires fresh support", () => {
  const fleet = new CommissaryFleetController(undefined, "service");
  const id = "optimus-01", robot = fleet.robots.find(r => r.id === id)!;
  const goal: Vec3 = [2.587, 18.278, 0];
  const dock = {yaw: Math.PI / 2, toleranceM: .020, retryEmptyStance: true};
  fleet.setTaskPath(id, [goal], "Wash", dock);
  const retry = robot.task?.retry;
  if (!retry) throw new Error("Missing retry state for the rinse approach");
  const stance: Vec3 = [goal[0], goal[1] + .01, dock.yaw];
  Object.assign(retry, {attempts: 3, returns: 1, stance, stillS: 1.98, centredS: 1});
  fleet.setTaskPath(id, [[2.5, 18, 0], goal], "Wash", dock);
  expect(robot.task?.retry).toEqual({attempts: 3, returns: 1, stillS: 0, centredS: 0});
  fleet.setTaskPath(id, [[goal[0] + .2, goal[1], 0]], "Wash", dock);
  expect(robot.task?.retry).toEqual({attempts: 0, returns: 0, stillS: 0, centredS: 0});
  fleet.setTaskPath(id, [goal], "Carry", {yaw: dock.yaw, toleranceM: dock.toleranceM});
  expect(robot.task?.retry).toBeUndefined();
});

test("a loaded heading retry requires continuous support, stays bounded and keeps the actual goal", async () => {
  const id = "optimus-01", dt = 1 / 30;
  const world = new WorldFleet(await bindings(), worldRobotModels());
  try {
    world.sync([{ id, archetype: "optimus", x: 0, y: 0, yaw: 0 }], []);
    for (let i = 0; i < 90; i++) world.step(dt);
    const r = world.read(id)!;
    const goal: Vec3 = [...r.station, Math.PI - .01];
    const miss = { ...r, yaw: -Math.PI + .037 };
    const state: LoadedHeading = { stillS: 0 };
    const observe = (sample: WorldRobotReading | null) => retryLoadedHeading(state, goal, .020, sample, dt);
    const feet = r.controller.feet.map((f, i) => i ? f : { ...f, fz: 0 });
    for (const invalid of [null, { ...miss, fallen: true }, { ...miss, controller: { ...r.controller, feet } },
      { ...miss, yawRate: .06 }, { ...miss, vxBody: .03 }, { ...miss, yaw: goal[2] + .034 },
      { ...miss, yaw: goal[2] - .07 }, { ...miss, yaw: NaN },
      { ...miss, station: [goal[0] + .021, goal[1]] as [number, number] }]) {
      for (let i = 0; i < 29; i++) expect(observe(miss)).toBe(goal);
      expect(observe(invalid)).toBe(goal);
      expect(state.stillS).toBe(0);
    }
    for (let i = 0; i < 30; i++) observe(miss);
    const aim = state.aim!;
    expect(aim.slice(0, 2)).toEqual(r.station);
    expect(aim[2]).toBeCloseTo(goal[2] - .017, 12);
    expect(goal[2]).toBe(Math.PI - .01);
    for (let i = 0; i < 60; i++) expect(observe({ ...r, yaw: goal[2] - .05 })).toBe(aim);
  } finally {
    world.dispose();
  }
});

test("loaded wet-floor stance reset breaks widened arm-on yaw and 6-step dock deadlocks without disturbing board lowering", async () => {
  const id = "optimus-01", dt = 1 / 30;
  const world = new WorldFleet(await bindings(), worldRobotModels());
  try {
    world.sync([{ id, archetype: "optimus", x: 0, y: 0, yaw: 0 }], []);
    for (let i = 0; i < 90; i++) world.step(dt);
    const r = world.read(id)!;
    const goal: Vec3 = [r.station[0], r.station[1], Math.PI / 2];

    // Exact Linux D2 sink stall geometry: d = 17.2 mm <= 20 mm, yawErr = +69.2 mrad (outside
    // TASK_DOCK_YAW_RAD = 35 mrad and retryLoadedHeading's 60 mrad cap, inside control.rs's 150 mrad hold).
    const linuxYawStall: WorldRobotReading = {
      ...r,
      station: [goal[0] + 0.0168, goal[1] - 0.0036],
      yaw: goal[2] + 0.0692,
    };
    const state: LoadedStanceReset = { stillS: 0, resets: 0 };
    const liftedFeet = r.controller.feet.map((f, i) => i ? f : { ...f, fz: 0 });
    const swingingFeet = r.controller.feet.map((f, i) => i ? f : { ...f, plan: [0, 0, 0] as [number, number, number] });
    for (const invalid of [
      null,
      { ...linuxYawStall, fallen: true },
      { ...linuxYawStall, vxBody: 0.03 },
      { ...linuxYawStall, yawRate: 0.06 },
      { ...linuxYawStall, controller: { ...r.controller, feet: liftedFeet } },
      { ...linuxYawStall, controller: { ...r.controller, feet: swingingFeet } },
      { ...linuxYawStall, station: [goal[0] + 0.26, goal[1]] as [number, number] },
      { ...linuxYawStall, yaw: goal[2] + 0.26 },
      { ...r, station: [goal[0], goal[1]] as [number, number], yaw: goal[2] },
    ]) {
      for (let i = 0; i < 29; i++) expect(shouldResetLoadedStance(state, goal, 0.020, linuxYawStall, dt)).toBe(false);
      expect(shouldResetLoadedStance(state, goal, 0.020, invalid, dt)).toBe(false);
      expect(state.stillS).toBe(0);
    }
    // Changing stepsTaken mid-wait resets the timer (robot is actively stepping).
    const afterStep: WorldRobotReading = {
      ...linuxYawStall,
      controller: { ...r.controller, stepsTaken: r.controller.stepsTaken + 1 },
    };
    for (let i = 0; i < 20; i++) expect(shouldResetLoadedStance(state, goal, 0.020, linuxYawStall, dt)).toBe(false);
    expect(shouldResetLoadedStance(state, goal, 0.020, afterStep, dt)).toBe(false);
    expect(state.stillS).toBe(0);

    // 1.0 s of quiet planted support at +69.2 mrad triggers reset #1 without mutating goal.
    for (let i = 0; i < 29; i++) expect(shouldResetLoadedStance(state, goal, 0.020, afterStep, dt)).toBe(false);
    expect(shouldResetLoadedStance(state, goal, 0.020, afterStep, dt)).toBe(true);
    expect(state.resets).toBe(1);
    expect(state.stillS).toBe(0);

    // 28.4 mm position deadlock (after 6-step cap) triggers reset #2 after 1.0 s.
    const posStall: WorldRobotReading = { ...afterStep, station: [goal[0] - 0.0206, goal[1] + 0.0196], yaw: goal[2] };
    for (let i = 0; i < 29; i++) expect(shouldResetLoadedStance(state, goal, 0.020, posStall, dt)).toBe(false);
    expect(shouldResetLoadedStance(state, goal, 0.020, posStall, dt)).toBe(true);
    expect(state.resets).toBe(2);

    // Unsettled (`standing: false`, e.g. yaw_left >= 0.006 after 6-step cap) waits full 1.5 s (> 0.4 s sink time).
    const unsettledStall: WorldRobotReading = { ...afterStep, controller: { ...afterStep.controller, standing: false } };
    for (let i = 0; i < 44; i++) expect(shouldResetLoadedStance(state, goal, 0.020, unsettledStall, dt)).toBe(false);
    expect(shouldResetLoadedStance(state, goal, 0.020, unsettledStall, dt)).toBe(true);
    expect(state.resets).toBe(3);

    // Hard 3-reset cap prevents infinite retries on an obstructed dock.
    for (let i = 0; i < 90; i++) expect(shouldResetLoadedStance(state, goal, 0.020, afterStep, dt)).toBe(false);

    // Tight 8 mm board dock: once entered (`docked = true`), drifting to 12 mm with valid yaw/standing
    // stays inside the 20 mm boardDockHeld lowering band and does NOT reset the stance.
    const boardState: LoadedStanceReset = { stillS: 0, resets: 0 };
    const enteredBoard: WorldRobotReading = { ...r, station: [goal[0] + 0.004, goal[1]], yaw: goal[2] };
    expect(shouldResetLoadedStance(boardState, goal, 0.008, enteredBoard, dt)).toBe(false);
    expect(boardState.docked).toBe(true);
    const loweringDrift: WorldRobotReading = { ...r, station: [goal[0] + 0.012, goal[1]], yaw: goal[2] + 0.010 };
    for (let i = 0; i < 90; i++) expect(shouldResetLoadedStance(boardState, goal, 0.008, loweringDrift, dt)).toBe(false);
    expect(boardState.resets).toBe(0);
    // Leaving the 20 mm band or exceeding 35 mrad yaw on the board DOES trigger a reset.
    const boardYawSlip: WorldRobotReading = { ...loweringDrift, yaw: goal[2] + 0.050 };
    for (let i = 0; i < 29; i++) expect(shouldResetLoadedStance(boardState, goal, 0.008, boardYawSlip, dt)).toBe(false);
    expect(shouldResetLoadedStance(boardState, goal, 0.008, boardYawSlip, dt)).toBe(true);
    expect(boardState.resets).toBe(1);
  } finally {
    world.dispose();
  }
});

test("Optimus corrects a missed wet rinse stance only after a supported stop, without moving the dock", async () => {
  // Station measured in the 07c2b7bc cold minestrone run with two delayed readings.
  const id = "optimus-01", yaw = Math.PI / 2, dt = 1 / 30;
  const goal: Vec3 = [2.587, 18.278, yaw], tolerance = .020;
  const world = new WorldFleet(await bindings(), worldRobotModels(), null, {floorZones: parseFloorZones("shift")});
  world.sync([{id, archetype: "optimus", x: 2.635104, y: 18.254791, yaw}], []);
  world.command(id, 0, 0, 0);
  for (let i = 0; i < 90; i++) world.step(dt);
  const measured = () => {
    const robot = world.read(id);
    if (!robot) throw new Error("Lost the Optimus world reading during the wet approach");
    return robot;
  };
  const reading = measured();
  const distance = (p: readonly number[]) => Math.hypot(p[0]! - goal[0], p[1]! - goal[1]);
  expect(distance(reading.station)).toBeGreaterThan(tolerance);
  const retry: StanceRetry = {stillS: 0, attempts: 0};
  const sample = (r: WorldRobotReading | null) => correctMissedStance(retry, goal, tolerance, r, dt);
  const {feet} = reading.controller;
  const lifted = feet.map((foot, i) => i ? foot : {...foot, fz: 0});
  for (const rejected of [null, {...reading, station: [goal[0], goal[1]] as [number, number]}, {...reading, fallen: true},
    {...reading, vxBody: .03}, {...reading, yawRate: .06}, {...reading, controller: {...reading.controller, feet: lifted}}]) {
    for (let i = 0; i < 59; i++) sample(reading);
    expect(sample(rejected)).toEqual(goal);
    expect(retry.stillS).toBe(0);
  }
  for (let i = 0; i < 61; i++) sample(reading);
  expect(retry.attempts).toBe(1);
  const first = retry.stance;
  if (!first) throw new Error("Expected a corrective stance after two seconds of planted support");
  expect(distance(first)).toBeCloseTo(tolerance / 2, 10);
  expect(first[0]).toBeLessThan(goal[0]);
  expect(first[1]).toBeGreaterThan(goal[1]);
  const missed = {...retry};
  const slipped = {...retry};
  const held = {...reading, station: [goal[0], goal[1]] as [number, number]};
  // The same near-edge station is too marginal to start a long reach,
  // but is no reason to move the feet under an already working arm.
  const edge = {...reading, station: [goal[0], goal[1] - .019] as [number, number]};
  const arriving: StanceRetry = {stillS: 0, attempts: 0};
  for (let i = 0; i < 61; i++) correctMissedStance(arriving, goal, tolerance, edge, dt);
  expect(arriving.attempts).toBe(1);
  expect(arriving.stance![1]).toBeCloseTo(goal[1] + tolerance / 2, 10);
  const observe = (r: WorldRobotReading) => correctMissedStance(slipped, goal, tolerance, r, dt);
  for (let i = 0; i < 29; i++) expect(observe(held)).toEqual(first);
  expect(observe(edge)).toEqual(first);
  expect(slipped.centredS).toBe(0);
  for (let i = 0; i < 31; i++) expect(observe(held)).toEqual(first);
  expect(slipped.centredS).toBeGreaterThanOrEqual(1);
  for (let i = 0; i < 90; i++) expect(observe(edge)).toEqual(first);
  expect(slipped.stillS).toBe(0);
  for (let i = 0; i < 59; i++) observe(reading);
  expect(slipped.returns).toBeUndefined();
  expect(observe(held)).toEqual(first);
  for (let i = 0; i < 61; i++) observe(reading);
  expect(slipped).toMatchObject({returns: 1, attempts: 0});
  expect(slipped.stance).toBeUndefined();
  for (let cycle = 0; cycle < 5; cycle++) {
    for (let i = 0; i < 61; i++) observe(reading);
    for (let i = 0; i < 31; i++) observe(held);
    for (let i = 0; i < 61; i++) observe(reading);
  }
  expect(slipped.returns).toBe(3);
  expect(slipped.attempts).toBe(3);
  for (let i = 0; i < 300; i++) {
    const stance = sample(measured());
    expect(distance(stance)).toBeLessThanOrEqual(tolerance + 1e-12);
    world.stance(id, stance);
    world.step(dt);
    expect(measured().fallen).toBe(false);
  }
  expect(goal).toEqual([2.587, 18.278, yaw]);
  expect(distance(measured().station)).toBeLessThan(tolerance);
  world.dispose();
  // A persistent miss must not keep resetting the gait indefinitely.
  for (let i = 0; i < 300; i++) correctMissedStance(missed, goal, tolerance, reading, dt);
  expect(missed.attempts).toBe(3);
  expect(distance(missed.stance!)).toBeCloseTo(tolerance / 2, 10);
}, 60_000);

test("a wet board correction respects the true dock and stops sampling once the tray is held", async () => {
  const fleet = new CommissaryFleetController(undefined, "service");
  const id = "optimus-01", dt = 1 / 30, yaw = Math.PI / 2;
  const robot = fleet.robots.find(r => r.id === id)!;
  fleet.robots = [robot];
  robot.pose = {t: [2.241005, 18.249083, 0], q: [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)]};
  robot.yaw_rad = yaw;
  const world = new WorldFleet(await bindings(), worldRobotModels(), null, {floorZones: parseFloorZones("shift")});
  fleet.useWorldPhysics(world);
  try {
    const goal: Vec3 = [2.232979, 18.254539, 0];
    fleet.setTaskPath(id, [goal], "board", {yaw, toleranceM: .008, retryEmptyStance: true});
    const retry = robot.task?.retry;
    if (!retry) throw new Error("Missing empty stance correction at the tray dock");
    let arrived = false;
    for (let i = 0; i < 30 * 30; i++) {
      fleet.step(dt, IDLE);
      if (i === 59) expect(retry.attempts).toBe(0);
      if (fleet.isTaskDocked(id)) {
        const {station} = world.read(id)!;
        expect(Math.hypot(station[0] - goal[0], station[1] - goal[1])).toBeLessThanOrEqual(.008);
        arrived = true;
        break;
      }
    }
    expect(arrived).toBe(true);
    expect(robot.goal_pos_m).toEqual(goal);
    expect(retry.attempts).toBeLessThanOrEqual(3);
    // On the two-tick wet shift the last correction left 4.374 mm
    // error. That reading can start a reach only after the final
    // attempt and a full second of uninterrupted support.
    const reading = world.read(id)!;
    const spent: StanceRetry = {attempts: 2, stillS: 0};
    const aim: Vec3 = [goal[0], goal[1], yaw];
    const sample = (error: number) => correctMissedStance(spent, aim, .008,
      {...reading, station: [goal[0] + error, goal[1]]}, dt);
    for (let i = 0; i < 45; i++) sample(.004374);
    expect(spent.centredS).toBe(0);
    expect(spent.attempts).toBe(2);
    for (let i = 0; i < 30; i++) sample(.0061);
    expect(spent.centredS).toBe(0);
    expect(spent.attempts).toBe(3);
    // Even with all corrections spent, a fresh reach cannot start just
    // anywhere inside the 8 mm dock.
    for (let i = 0; i < 31; i++) sample(.0061);
    expect(spent.centredS).toBe(0);
    for (let i = 0; i < 29; i++) sample(.004374);
    expect(spent.centredS).toBeLessThan(1);
    correctMissedStance(spent, aim, .008, null, dt);
    expect(spent.centredS).toBe(0);
    for (let i = 0; i < 31; i++) sample(.004374);
    expect(spent.centredS).toBeGreaterThanOrEqual(1);
    expect(spent.attempts).toBe(3);
    // A working arm may use the full dock. A brief miss interrupts
    // docking, but only a sustained one should start another placement.
    const placed = spent.stance;
    if (!placed) throw new Error("Expected a third corrective placement at the board");
    // The world takes an aim within 6 mm of the reached stance for the same place. A shift at four ticks of delay stopped
    // 6.6 mm off, was told to aim 4 mm past the centre, never stepped and never got its reach.
    expect(Math.hypot(placed[0] - aim[0], placed[1] - aim[1])).toBeGreaterThan(BIPED_PLACEMENT_RESOLUTION_M);
    for (let i = 0; i < 90; i++) sample(.0079);
    expect(spent.stillS).toBe(0);
    for (let i = 0; i < 59; i++) sample(.0081);
    expect(sample(.0079)).toEqual(placed);
    expect(spent.stillS).toBe(0);
    expect(spent.returns).toBeUndefined();
    for (let i = 0; i < 61; i++) sample(.0081);
    expect(spent).toMatchObject({returns: 1, attempts: 0, stance: undefined, centredS: 0});
    // A delayed task update can leave the empty approach installed for
    // several frames after the load sensor first reports the pickup.
    fleet.setPayload(id, 2.165518, [.32, .14, 0], true);
    // Preserve a pending sample from the last empty reading. Neither a
    // quiet loaded reading nor a shift in balance may finish that retry.
    retry.stillS = 2 - dt;
    const beforeLoad = {...retry};
    for (let i = 0; i < 90; i++) fleet.step(dt, IDLE);
    expect(robot.task?.retry).toEqual(beforeLoad);
    expect(robot.goal_pos_m).toEqual(goal);
    expect(fleet.worldFall).toBeNull();
  } finally {
    fleet.useWorldPhysics(null);
  }
}, 60_000);

test.each([30, 32])("Optimus recentres at the washed-tray dock with the arm engaged at %i Hz", async hz => {
  const id = "optimus-01", yaw = Math.PI / 2, dt = 1 / hz;
  const world = new WorldFleet(await bindings(), worldRobotModels());
  try {
    world.sync([{id, archetype: "optimus", x: 2.23386854, y: 18.24573014, yaw}], []);
    world.command(id, 0, 0, 0);
    world.posture(id, {"left.shoulder.pitch": -.9, "left.elbow": 1.1});
    for (let i = 0; i < 3 * hz; i++) world.step(dt);
    const stopped = world.read(id)!;
    // Dry zero-delay approach before the first hover. Replay the
    // measured displacement relative to the settled feet.
    const goal: Vec3 = [stopped.station[0] - .0009754, stopped.station[1] + .0088093, yaw];
    const distance = (p: readonly number[]) => Math.hypot(p[0]! - goal[0], p[1]! - goal[1]);
    expect(distance(stopped.station)).toBeGreaterThan(.008);
    const retry: StanceRetry = {attempts: 2, stillS: 0};
    const sample = (r: WorldRobotReading | null) => correctMissedStance(retry, goal, .008, r, dt);
    for (const interrupted of [null, {...stopped, vxBody: .03}, {...stopped, controller: {
      ...stopped.controller, feet: stopped.controller.feet.map((foot, i) => i ? foot : {...foot, fz: 0}),
    }}]) {
      for (let i = 0; i < 2 * hz - 1; i++) expect(sample(stopped)).toEqual(goal);
      expect(sample(interrupted)).toEqual(goal);
      expect(retry.stillS).toBe(0);
    }
    for (let i = 0; i < 2 * hz + 1; i++) sample(stopped);
    const aim = sample(stopped);
    expect(distance(aim)).toBeGreaterThan(.006);
    expect(distance(aim)).toBeLessThan(.008);
    expect(retry.attempts).toBe(3);
    expect(retry.centredS).toBe(0);
    // A new aim alone cannot grant the reach. Require the world to
    // move the feet and then hold its measured station for a second.
    for (let i = 0; i < 12 * hz && (retry.centredS ?? 0) < 1; i++) {
      world.stance(id, sample(world.read(id)));
      world.step(dt);
    }
    const placed = world.read(id)!;
    expect(retry.centredS, JSON.stringify({retry, aim, residualM: distance(placed.station),
      steps: placed.controller.stepsTaken, fallen: placed.fallen})).toBeGreaterThanOrEqual(1);
    expect(distance(placed.station)).toBeLessThanOrEqual(.006);
    expect(placed.controller.stepsTaken).toBeGreaterThan(stopped.controller.stepsTaken);
    expect(placed.fallen).toBe(false);
    expect(placed.controller.qpFailures).toBe(0);
    expect(retry.attempts).toBe(3);
  } finally {
    world.dispose();
  }
});

test("G1 checks the measured feet before accepting a nearby planar dock", async () => {
  const fleet = new CommissaryFleetController(undefined, "service");
  const world = new WorldFleet(await bindings(), worldRobotModels());
  const robot = fleet.robots.find(r => r.id === "g1-01");
  if (!robot) throw new Error("Missing G1 in the service roster");
  fleet.robots = [robot];
  fleet.useWorldPhysics(new DelayedWorldPhysics(world, 3));
  try {
    const dt = 1 / 30;
    fleet.step(dt, IDLE);
    const reading = world.read(robot.id);
    if (!reading) throw new Error("Missing G1 station after the first tick");
    const [x, y] = reading.station;
    // Start each approach with the planar proposal 80 mm from the goal.
    // Only the goal moves. The physical robot keeps its original footing.
    const approach = (forward: number, across: number) => {
      const goal: Vec3 = [x + forward, y + across, 0];
      fleet.setTaskPath(robot.id, [goal], "aisle", {yaw: 0, toleranceM: .008});
      robot.pose.t = [goal[0] - .08, goal[1], 0];
      fleet.step(dt, IDLE);
      return fleet["worldDocking"].has(robot.id);
    };
    expect(approach(.25, 0)).toBe(false);
    expect(approach(0, .25)).toBe(false);
    expect(approach(.12, .10)).toBe(false);
    expect(approach(.14, 0)).toBe(true);
    expect(world.read(robot.id)?.controller.qpFailures).toBe(0);
  } finally {
    fleet.useWorldPhysics(null);
  }
});

test("each service robot docks at a station to the meal's tightest tolerance and holds it, walking in FrankenSim's world", async () => {
  // Meal tasks dock within a tolerance and 0.035 rad of a heading, then stand still (`isTaskDocked`); the tightest are
  // 8 mm for a humanoid at a cold shelf or a delivery and 12 mm for the arm-dog. Optimus walks 1.02 m and the G1
  // 1.54 m, each turning to its dock heading, then steps its feet onto the dock; the quad-arm trots 0.8 m toward the
  // receiving dock, then crawls onto it.
  const fleet = new CommissaryFleetController(undefined, "service");
  fleet.useWorldPhysics(new WorldFleet(await bindings(), worldRobotModels()));
  const docks: Record<string, { path: [number, number, number][]; yaw: number }> = {
    "optimus-01": { path: [[5.75, 2.633, 0]], yaw: Math.PI },
    "g1-01": { path: [[13.839, 9.1, 0]], yaw: Math.PI / 2 },
    // Alongside the south wall: facing it from 0.6 m, its arm would reach into the wall.
    "quad-arm-01": { path: [[7.362, 0.8, 0]], yaw: 0 },
  };
  const tolerance = (id: string) => (id.startsWith("quad-arm") ? 0.012 : 0.008);
  for (const [id, d] of Object.entries(docks)) fleet.setTaskPath(id, d.path, "dock test", { yaw: d.yaw, toleranceM: tolerance(id) });
  const docked = new Map<string, number>();
  for (let k = 1; k <= 25 * 30 && docked.size < 3; k++) {
    fleet.step(1 / 30, IDLE as never);
    for (const id of Object.keys(docks)) if (!docked.has(id) && fleet.isTaskDocked(id)) docked.set(id, k / 30);
  }
  // Then, after 3 s to settle (a humanoid's centre of mass sways for a couple of seconds after its last step), two more
  // seconds: it holds the dock (`isTaskDocked`, which also asks it to be still, on at least 80 % of the ticks) and never
  // steps off it.
  for (let k = 0; k < 90; k++) fleet.step(1 / 30, IDLE as never);
  const held = new Map(Object.keys(docks).map((id) => [id, 0]));
  for (let k = 0; k < 60; k++) {
    fleet.step(1 / 30, IDLE as never);
    for (const id of Object.keys(docks)) if (fleet.isTaskDocked(id)) held.set(id, held.get(id)! + 1);
  }
  const packet = fleet.snapshot();
  for (const id of Object.keys(docks)) {
    const r = packet.robots.find((x) => x.id === id)!, reading = fleet.worldPhysics!.read(id)!, goal = docks[id]!.path.at(-1)!;
    const off = Math.hypot(r.pose_blender_m.x - goal[0], r.pose_blender_m.y - goal[1]);
    console.log(`${id}: docked ${docked.has(id) ? `in ${docked.get(id)!.toFixed(1)} s` : "never"}; 5 s later ${(off * 1e3).toFixed(1)} mm ` +
      `and ${(Math.abs(Math.atan2(Math.sin(r.pose_blender_m.yaw - docks[id]!.yaw), Math.cos(r.pose_blender_m.yaw - docks[id]!.yaw))) * 1e3).toFixed(1)} mrad off, ` +
      `docked ${fleet.isTaskDocked(id)} (holding ${r.mission_leg}, v ${Math.hypot(r.velocity.linear_mps[0], r.velocity.linear_mps[1]).toFixed(3)} m/s, ` +
      `yaw rate ${r.velocity.angular_rps[2].toFixed(3)}); docked on ${held.get(id)}/60 ticks of the last 2 s; ` +
      `${reading.controller.stepsTaken} steps, QP failures ${reading.controller.qpFailures}`);
    expect(r.joints.physics).toBe("frankensim-world");
    expect(r.pose_blender_m.x).toBeCloseTo(reading.station[0], 9);
    expect(reading.fallen).toBe(false);
    expect(reading.controller.qpFailures).toBe(0);
    expect(docked.has(id)).toBe(true);
    expect(held.get(id)!).toBeGreaterThanOrEqual(48);
    expect(off).toBeLessThan(tolerance(id));
  }
}, 300_000);

test("the G1 walks its 15.7 m service route through two corners to the combi staging entry", async () => {
  const [g1] = await walkFleet({ "g1-01": "combi_staging_north_entry" }, 75);
  expect(g1!.reading.fallen).toBe(false);
  expect(g1!.reading.controller.qpFailures).toBe(0);
  expect(g1!.arrivedS).toBeDefined();
}, 600_000);

test("the service robots stand and walk among the kitchen's fixtures under their own control", async () => {
  const b = await bindings();
  const fleet = new WorldFleet(b, worldRobotModels());
  const map = BUILTIN_COMMISSARY;
  const spawns = [
    { id: "optimus-01", archetype: "optimus", x: 6.20, y: 3.55, yaw: Math.atan2(3.077 - 3.55, 4.872 - 6.20) },
    { id: "g1-01", archetype: "g1", x: 12.30, y: 9.20, yaw: 0 },
    { id: "quad-arm-01", archetype: "quad-arm", x: 6.95, y: 1.55, yaw: 0 },
  ];
  const t0 = performance.now();
  fleet.sync(spawns, map.service_static_aabbs ?? map.static_aabbs);
  const buildMs = performance.now() - t0;
  const start = new Map(spawns.map((s) => [s.id, fleet.read(s.id)!]));
  for (const s of spawns) {
    const r = start.get(s.id)!;
    expect(r.fallen).toBe(false);
    expect(r.controller.qpFailures).toBe(0);
  }
  // Two seconds of walking forward at 0.3 m/s, then one standing.
  let stepMs = 0, steps = 0;
  for (let k = 0; k < 90; k++) {
    for (const s of spawns) fleet.command(s.id, k < 60 ? 0.3 : 0, 0, 0);
    fleet.step(1 / 30);
    stepMs += fleet.lastStepMs;
    steps++;
  }
  for (const s of spawns) {
    const a = start.get(s.id)!, r = fleet.read(s.id)!;
    const moved = Math.hypot(r.t[0] - a.t[0], r.t[1] - a.t[1]);
    console.log(`${s.id}: walked ${moved.toFixed(3)} m, yaw ${(r.yaw - a.yaw).toFixed(3)} rad, height ${r.t[2].toFixed(3)} m, ` +
      `steps ${r.controller.stepsTaken}, QP failures ${r.controller.qpFailures}, bumper ${r.bumper.forceN.toFixed(1)} N`);
    expect(r.fallen).toBe(false);
    expect(moved).toBeGreaterThan(0.35);
    expect(r.controller.qpFailures).toBe(0);
    expect(r.controller.stepsTaken).toBeGreaterThan(2);
  }
  expect(fleet.narrowphaseErrors()).toBe(0);
  console.log(`world build ${buildMs.toFixed(0)} ms; ${steps} ticks of 1/30 s, mean ${(stepMs / steps).toFixed(2)} ms per tick ` +
    `(${(stepMs / steps * 30 / 1000).toFixed(2)} s per simulated second) for three robots`);
  fleet.dispose();
}, 120_000);

test("the arm-dog walks with its empty arm folded over its body, and works it at its dock", async () => {
  const fleet = new CommissaryFleetController(undefined, "service");
  fleet.useWorldPhysics(new WorldFleet(await bindings(), worldRobotModels()));
  // The task layer's arm on the way to the next pickup, lowered along the back with the elbow folded down (the meal's).
  const lowered = [-0.111, -0.121, -1.361, 0.028, -0.099, -0.006];
  fleet.setWorkArmCommand("quad-arm-01", { angles: lowered, opening: 0.33 });
  fleet.setGoalWaypoint("quad-arm-01", "receiving_dock_entry");
  const read = () => fleet.worldPhysics!.read("quad-arm-01")!;
  const shoulder = () => read().angles["arm.shoulder.pitch"]!;
  fleet.step(1 / 30, IDLE as never);
  let walkingSamples = 0, worstWalking = 0, walkingFor = 0;
  const trail = [read().station];
  // Walking 8 s: folded as it rests (`quadArmCommand(0)`: shoulder 2.1 rad), not lowered toward the task's -0.121, once
  // it has been walking a second (setting off, its travel takes half a second to tell from stepping in place).
  for (let k = 0; k < 8 * 30; k++) {
    fleet.step(1 / 30, IDLE as never);
    expect(read().fallen).toBe(false);
    // Its speed over the last half second (the station moves only as feet land).
    const at = read().station, back = trail[Math.max(0, trail.length - 15)]!;
    trail.push(at);
    const speed = Math.hypot(at[0] - back[0], at[1] - back[1]) / 0.5;
    walkingFor = speed > 0.1 ? walkingFor + 1 / 30 : 0;
    if (walkingFor > 1) {
      walkingSamples++;
      worstWalking = Math.max(worstWalking, Math.abs(shoulder() - 2.1));
    }
  }
  // Then docked where it stands, as for a pickup (the meal's 12 mm, crawled onto): there it works the arm as the task
  // layer has it.
  const here = read().station;
  fleet.setTaskPath("quad-arm-01", [[here[0], here[1], 0]], "Pick up", { toleranceM: 0.012 });
  let docked = 0;
  for (let k = 0; k < 20 * 30 && docked < 2.5; k++) {
    fleet.step(1 / 30, IDLE as never);
    expect(read().fallen).toBe(false);
    docked = fleet.isTaskDocked("quad-arm-01") ? docked + 1 / 30 : 0;
  }
  expect(docked).toBeGreaterThanOrEqual(2.5);
  console.log(`arm-dog walking: ${walkingSamples} samples, shoulder at most ${worstWalking.toFixed(3)} rad off its fold; ` +
    `docked, shoulder ${shoulder().toFixed(3)} (task ${lowered[1]})`);
  expect(walkingSamples).toBeGreaterThan(30);
  expect(worstWalking).toBeLessThan(0.15);
  expect(Math.abs(shoulder() - lowered[1]!)).toBeLessThan(0.05);
  // Sent on from its dock with the arm still out as the task layer has it: it stands and folds the arm first, and only
  // then sets off (trotting off with it out, folding it on the way, it lurched and fell backing from the work surface).
  fleet.setGoalWaypoint("quad-arm-01", "spine_mid_junction");
  const from = read().station, steps0 = read().controller.stepsTaken;
  let movedUnfolded = 0, stepsUnfolded = 0, walked = 0, foldedAtS: number | undefined;
  for (let k = 0; k < 10 * 30; k++) {
    fleet.step(1 / 30, IDLE as never);
    expect(read().fallen).toBe(false);
    const at = read().station, off = Math.hypot(at[0] - from[0], at[1] - from[1]);
    if (foldedAtS === undefined && quadArmFolded(read().angles)) foldedAtS = k / 30;
    if (foldedAtS === undefined) {
      movedUnfolded = Math.max(movedUnfolded, off);
      stepsUnfolded = read().controller.stepsTaken - steps0;
    }
    walked = off;
  }
  console.log(`arm-dog sent on with its arm out: folded in ${foldedAtS?.toFixed(1)} s, having moved ` +
    `${(movedUnfolded * 1e3).toFixed(0)} mm in ${stepsUnfolded} steps; then ${walked.toFixed(2)} m in 10 s`);
  expect(foldedAtS).toBeDefined();
  expect(foldedAtS!).toBeLessThan(3);
  // Not a step before it is folded (its station, the body's rest over its feet, moves 17 mm with the arm itself;
  // setting off with the arm out it took 6 steps and 67 mm before the arm was folded).
  expect(stepsUnfolded).toBe(0);
  expect(movedUnfolded).toBeLessThan(0.03);
  expect(walked).toBeGreaterThan(0.5);
}, 300_000);

test.each([0, 1, 2, 3])("the empty arm-dog backs away from the pasta counter without a strike (%i ticks late)", async delay => {
  // Seed 102's dry delivery stance. The 46 cm retreat starts outside
  // crawl range, with the holding cabinet beside the left hind thigh.
  const id = "quad-arm-01", x = 13.549334, y = 9.532499, goalX = x - .46;
  const fleet = new CommissaryFleetController(undefined, "service");
  const dog = fleet.robots.find(r => r.id === id)!;
  fleet.robots = [dog];
  dog.pose.t = [x, y, 0];
  dog.yaw_rad = 0;
  const fixtures = JSON.parse(readFileSync(new URL("../static/kitchen/world/fixture_twins.json", import.meta.url), "utf-8"));
  const world = new WorldFleet(await bindings(), worldRobotModels(), fixtures);
  fleet.useWorldPhysics(delay ? new DelayedWorldPhysics(world, delay) : world);
  // Check the actual physics on every step, including contacts the delayed
  // controller hasn't seen yet. Keep the counter work pose requested.
  const read = () => world.read(id)!;
  const working = [.205, 1.182, -1.253, 0, .071, 0];
  fleet.setTaskPath(id, [[x, y, 0]], "Set down", {yaw: 0, toleranceM: .012});
  fleet.setWorkArmCommand(id, {angles: working, opening: .33});
  // Setup, measured apart from the retreat: docked on its place in the counter's work pose, never falling or touching
  // anything, and standing still there for 0.5 s before the retreat is sent. With crate 09959477's module that took
  // 3.6-3.7 s and two docking steps; from crate df72957a it takes 5.1-5.2 s and three.
  let setupTicks = 0, still = 0;
  for (; setupTicks < 6 * 30 && still < 15; setupTicks++) {
    fleet.step(1 / 30, IDLE as never);
    const r = read();
    expect(r.fallen).toBe(false);
    expect(r.bumper.forceN).toBe(0);
    const stationary = fleet.isTaskDocked(id) && !quadArmFolded(r.angles) && Math.hypot(r.vxBody, r.vyBody) < .01 &&
      Math.abs(r.yawRate) < .02 && Math.abs(r.angles["arm.shoulder.pitch"]! - working[1]!) < .05;
    still = stationary ? still + 1 : 0;
  }
  console.log(`arm-dog set up at the pasta counter (${delay} ticks late): still on its place after ` +
    `${(setupTicks / 30).toFixed(2)} s, ${read().controller.stepsTaken} docking steps`);
  expect(still).toBe(15);
  expect(fleet.isTaskDocked(id)).toBe(true);
  expect(quadArmFolded(read().angles)).toBe(false);
  const before = read().controller.stepsTaken;
  fleet.setTaskPath(id, [[goalX, y, 0]], "Clear the work surface", {yaw: 0, toleranceM: .035});
  let docked = 0, peakN = 0, driftM = 0, folded = false;
  for (let k = 0; k < 20 * 30 && docked < 30; k++) {
    fleet.step(1 / 30, IDLE as never);
    const r = read();
    expect(r.fallen).toBe(false);
    folded ||= quadArmFolded(r.angles);
    if (!folded) expect(r.controller.stepsTaken).toBe(before);
    peakN = Math.max(peakN, r.bumper.forceN);
    driftM = Math.max(driftM, Math.abs(r.station[1] - y));
    docked = fleet.isTaskDocked(id) ? docked + 1 : 0;
  }
  expect(peakN).toBe(0);
  expect(driftM).toBeLessThan(.035);
  expect(folded).toBe(true);
  expect(read().controller.stepsTaken).toBeGreaterThan(before);
  expect(docked).toBe(30);
  expect(Math.hypot(read().station[0] - goalX, read().station[1] - y)).toBeLessThan(.035);
  expect(Math.abs(read().angles["arm.shoulder.pitch"]! - working[1]!)).toBeLessThan(.05);

  // The seated hand and straight backstep both cleared in the original
  // failure. Continue until the dog turns and reaches the idle aisle.
  const stepClear = () => {
    fleet.step(1 / 30, IDLE as never);
    const r = read();
    expect(r.fallen).toBe(false);
    if (r.bumper.with === "static") expect(r.bumper.forceN).toBeLessThan(COLLISION_N);
    return r;
  };
  const map = fleet.map;
  const floor = new KitchenWalkMap(map.room_width_m, map.room_depth_m, map.static_aabbs, .30, 1.85);
  const station = () => fleet.worldPhysics!.read(id)!.station;
  const next = () => clearDockTurn(station(), 0, ARCHETYPE_CATALOG["quad-arm"]!, floor, .065);
  for (let i = 0; i < 8; i++) {
    const p = next();
    if (!p) break;
    fleet.setTaskPath(id, [[...p, 0]], "Clear the range before turning", {yaw: 0, toleranceM: .035, faceDockOnApproach: true});
    const left = () => Math.hypot(station()[0] - p[0], station()[1] - p[1]);
    for (let k = 0; k < 10 * 30 && left() > .065; k++) expect(Math.abs(stepClear().yaw)).toBeLessThan(.035);
    expect(left()).toBeLessThanOrEqual(.065);
  }
  expect(next()).toBeUndefined();
  fleet.setWorkArmCommand(id, undefined);
  // Resume normal travel on D0's first idle heading at t = 250.03 s.
  const [startX, startY] = station(), heading = -2.032;
  fleet.setTaskPath(id, [[startX + 1.5 * Math.cos(heading), startY + 1.5 * Math.sin(heading), 0]], "Idle aisle");
  let turned = false;
  for (let k = 0; k < 20 * 30 && read().station[1] > 8.50; k++) {
    if (Math.abs(stepClear().yaw - heading) < .10) turned = true;
  }
  expect(turned).toBe(true);
  expect(read().station[1]).toBeLessThanOrEqual(8.50);
}, 30000);

test("the arm-dog with the vegetable tray gets its dock at the sink, whose worktop the planar sweep holds its hull out of", async () => {
  // Its place 0.70 m from the middle of the tray's spot in the sink, from the last stop of its route. In the shift it
  // stood 23 mm short of it and marked time: the planar proposal was put back 0.34 m from the dock on every step.
  const id = "quad-arm-01", x = 2.089, y = 18.22, kg = 2.22;
  const kitchen = (name: string) => JSON.parse(readFileSync(new URL("../static/kitchen/" + name, import.meta.url), "utf-8"));
  const site = "assets/commissary_catering_3200.";
  const fleet = new CommissaryFleetController(manifestFromKitchenFiles(kitchen(site + "site_metadata.json"), kitchen(site + "scene3d.v1.json")), "service");
  const dog = fleet.robots.find(r => r.id === id)!;
  fleet.robots = [dog];
  dog.pose.t = [x, y - .65, 0];
  dog.yaw_rad = Math.PI / 2;
  const world = new WorldFleet(await bindings(), worldRobotModels(), kitchen("world/fixture_twins.json"));
  fleet.useWorldPhysics(world);
  // The page's scene sweeps every link itself, and the planar drive then carries the whole hull, neck and stowed arm too.
  fleet.setMotionAcceptance(start => new Map(start.robots.map(r => [r.id, 1])), {coldRoomDoors: true, articulatedRobots: true});
  fleet.setPayload(id, kg, [0, -.07, 1.23]);
  fleet.setTaskPath(id, [[x, y - .65, 0], [x, y, 0]], "Vegetables to the sink", {yaw: Math.PI / 2, toleranceM: .012, faceDockOnApproach: true});
  let docked = 0, ticks = 0, proposedM = 0;
  const stance = world.stance.bind(world);
  world.stance = (who, target, fresh) => {
    const station = world.read(id)?.station;
    if (station) proposedM = Math.max(proposedM, Math.hypot(station[0] - dog.pose.t[0], station[1] - dog.pose.t[1]));
    stance(who, target, fresh);
  };
  for (; ticks < 30 * 30 && docked < 30; ticks++) {
    fleet.step(1 / 30, IDLE as never);
    const r = world.read(id)!;
    expect(r.fallen).toBe(false);
    expect(r.bumper.forceN).toBe(0);
    docked = fleet.isTaskDocked(id) ? docked + 1 : 0;
  }
  const at = world.read(id)!.station;
  console.log(`arm-dog at the sink after ${(ticks / 30).toFixed(1)} s: ${(Math.hypot(at[0] - x, at[1] - y) * 1000).toFixed(1)} mm from its place, ` +
    `docked ${docked} ticks; the planar proposal was up to ${(proposedM * 1000).toFixed(0)} mm from its feet`);
  expect(docked).toBe(30);
  // The planar proposal still stands clear of the worktop, beyond the reach the dock is given within.
  expect(proposedM).toBeGreaterThan(.25);
}, 120000);

test("the arm-dog crawls onto a dock 25 cm off with its empty arm folded, and works the arm once there", async () => {
  const fleet = new CommissaryFleetController(undefined, "service");
  fleet.useWorldPhysics(new WorldFleet(await bindings(), worldRobotModels()));
  fleet.setGoalWaypoint("quad-arm-01", "receiving_dock_entry");
  const read = () => fleet.worldPhysics!.read("quad-arm-01")!;
  for (let k = 0; k < 6 * 30; k++) fleet.step(1 / 30, IDLE as never);
  // The meal's 12 mm dock for clearing the work surface, handed 18 cm behind and 18 cm to the right of where it stands
  // (within the 30 cm the arm-dog crawls), with the task layer's arm working over the counter (the meal's angles when it
  // fell there: crawling with the arm following them, its hind feet came within 3 cm of each other).
  const here = read(), c = Math.cos(here.yaw), s = Math.sin(here.yaw);
  const goal: [number, number] = [here.station[0] - 0.18 * c + 0.18 * s, here.station[1] - 0.18 * s - 0.18 * c];
  const working = [0.205, 1.182, -1.253, 0, 0.071, 0];
  fleet.setWorkArmCommand("quad-arm-01", { angles: working, opening: 0.33 });
  fleet.setTaskPath("quad-arm-01", [[goal[0], goal[1], 0]], "Clear the work surface", { yaw: here.yaw, toleranceM: 0.012 });
  let farSamples = 0, farUnfolded = 0, docked = 0;
  for (let k = 0; k < 25 * 30 && docked < 2.5; k++) {
    fleet.step(1 / 30, IDLE as never);
    expect(read().fallen).toBe(false);
    const at = read().station;
    // Clear of the 5 cm within which the arm may leave its fold (the arm takes a moment to move).
    if (Math.hypot(goal[0] - at[0], goal[1] - at[1]) > 0.08) {
      farSamples++;
      if (!quadArmFolded(read().angles)) farUnfolded++;
    }
    docked = fleet.isTaskDocked("quad-arm-01") ? docked + 1 / 30 : 0;
  }
  const shoulder = read().angles["arm.shoulder.pitch"]!;
  console.log(`arm-dog crawling 25 cm onto its dock: ${farUnfolded} of ${farSamples} samples beyond 8 cm with the arm out ` +
    `of its fold; docked ${docked.toFixed(1)} s, shoulder ${shoulder.toFixed(3)} (task ${working[1]})`);
  expect(farSamples).toBeGreaterThan(15);
  expect(farUnfolded).toBe(0);
  expect(docked).toBeGreaterThanOrEqual(2.5);
  expect(Math.abs(shoulder - working[1]!)).toBeLessThan(0.05);
}, 300_000);

test("the arm-dog stands at a loose dock, as the meal's 35 mm clearing and parking docks ask, and holds it", async () => {
  const fleet = new CommissaryFleetController(undefined, "service");
  fleet.useWorldPhysics(new WorldFleet(await bindings(), worldRobotModels()));
  fleet.setGoalWaypoint("quad-arm-01", "receiving_dock_entry");
  for (let k = 0; k < 6 * 30; k++) fleet.step(1 / 30, IDLE as never);
  // A 35 mm dock where it is, facing as it walked: crawled onto, as every dock is (left to the trot, it circled one).
  const here = fleet.worldPhysics!.read("quad-arm-01")!;
  fleet.setTaskPath("quad-arm-01", [[here.station[0], here.station[1], 0]], "Park", { yaw: here.yaw, toleranceM: 0.035 });
  let docked = 0, firstDockedS: number | undefined;
  for (let k = 0; k < 20 * 30 && docked < 3; k++) {
    fleet.step(1 / 30, IDLE as never);
    expect(fleet.worldPhysics!.read("quad-arm-01")!.fallen).toBe(false);
    docked = fleet.isTaskDocked("quad-arm-01") ? docked + 1 / 30 : 0;
    if (docked > 0 && firstDockedS === undefined) firstDockedS = k / 30;
  }
  const r = fleet.snapshot().robots.find((x) => x.id === "quad-arm-01")!;
  console.log(`arm-dog at a 35 mm dock: docked from ${firstDockedS?.toFixed(1)} s, held ${docked.toFixed(1)} s; ` +
    `${(Math.hypot(r.pose_blender_m.x - here.station[0], r.pose_blender_m.y - here.station[1]) * 1e3).toFixed(0)} mm off`);
  expect(docked).toBeGreaterThanOrEqual(3);
}, 300_000);

test("a robot the world holds on its place to stand proposes no walk to the scene, inside its dock's tolerance", async () => {
  expect(await initKitchenWasm()).not.toBeNull();
  const fleet = new CommissaryFleetController(undefined, "service");
  const b = await bindings();
  let native!: KitchenWorldHandle;
  const world = new WorldFleet({ KitchenWorld: class extends b.KitchenWorld {
    constructor(...args: ConstructorParameters<typeof b.KitchenWorld>) { super(...args); native = this; }
  } }, worldRobotModels());
  fleet.useWorldPhysics(world);
  fleet.setGoalWaypoint("quad-arm-01", "receiving_dock_entry");
  for (let k = 0; k < 6 * 30; k++) fleet.step(1 / 30, IDLE as never);
  // An 8 mm dock `ahead` of where it stands now, facing as it stands.
  const dockAhead = (ahead: number) => {
    const r = fleet.snapshot().robots.find((x) => x.id === "quad-arm-01")!, yaw = r.pose_blender_m.yaw;
    const at: [number, number] = [r.pose_blender_m.x + ahead * Math.cos(yaw), r.pose_blender_m.y + ahead * Math.sin(yaw)];
    fleet.setTaskPath("quad-arm-01", [[at[0], at[1], 0]], "Pick up", { yaw, toleranceM: 0.008 });
    return at;
  };
  const docked = (seconds: number) => {
    let held = 0;
    for (let k = 0; k < 20 * 30 && held < seconds; k++) {
      fleet.step(1 / 30, IDLE as never);
      held = fleet.isTaskDocked("quad-arm-01") ? held + 1 / 30 : 0;
    }
    return held;
  };
  dockAhead(0);
  expect(docked(2)).toBeGreaterThanOrEqual(2);
  // Its dock moved 7.2 mm ahead of it: inside the 8 mm, past the 80 % at which a robot on its feet re-centres, short of
  // the 12 mm at which the world steps a foot back onto its place. The world holds it standing there; the scene must be
  // shown it standing too (shown a re-centring step every tick, never taken, the meal waited on it for good).
  const at = dockAhead(0.0072);
  let worst = 0, proposals = 0;
  fleet.setMotionAcceptance((start, proposed) => {
    const a = start.robots.find((r) => r.id === "quad-arm-01")!, b = proposed.robots.find((r) => r.id === "quad-arm-01")!;
    expect(proposed.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    const actual = world.read("quad-arm-01")!;
    expect([b.pose_blender_m.x, b.pose_blender_m.y]).toEqual(actual.station);
    expect(b.velocity.linear_mps).toEqual([actual.vxBody, actual.vyBody, 0]);
    expect(b.velocity.angular_rps[2]).toBe(actual.yawRate);
    expect(b.mechanics.contact.bumper_force_n).toBe(actual.bumper.forceN);
    expect(b.contact_point_world_m ?? null).toEqual(actual.bumper.forceN > 1 ? actual.bumper.point : null);
    if (fleet.isTaskDocked("quad-arm-01")) {
      worst = Math.max(worst, Math.hypot(b.pose_blender_m.x - a.pose_blender_m.x, b.pose_blender_m.y - a.pose_blender_m.y));
      proposals++;
    }
    return new Map();
  });
  const held = docked(3);
  const r = fleet.snapshot().robots.find((x) => x.id === "quad-arm-01")!;
  console.log(`arm-dog at an 8 mm dock moved 7.2 mm: ${(Math.hypot(r.pose_blender_m.x - at[0], r.pose_blender_m.y - at[1]) * 1e3).toFixed(1)} ` +
    `mm off, docked ${held.toFixed(1)} s; largest step proposed while docked ${(worst * 1e6).toFixed(1)} µm (${proposals} ticks)`);
  expect(held).toBeGreaterThanOrEqual(3);
  expect(proposals).toBeGreaterThan(60);
  // (Asked to re-centre, it proposed 112 µm a tick.)
  expect(worst).toBeLessThan(1e-5);

  // A real carton dropped from above its back must register at the same resting station.
  const base = world.read("quad-arm-01")!.t;
  native.add_prop_box("carton", 0.5, 0.075, 0.065, 0.035, base[0], base[1], base[2] + 0.4, 1, 0, 0, 0, 0.5);
  let contactTicks = 0;
  fleet.setMotionAcceptance((_a, proposal) => {
    const actual = world.read("quad-arm-01")!;
    if (fleet.isTaskDocked("quad-arm-01") && actual.bumper.forceN > 1) {
      const robot = proposal.robots.find((r) => r.id === "quad-arm-01")!;
      expect(robot.mechanics.contact.bumper_force_n).toBe(actual.bumper.forceN);
      expect(robot.contact_point_world_m).toEqual(actual.bumper.point);
      expect(robot.wm_fusion.shield_active).toBe(true);
      contactTicks++;
    }
    return new Map();
  });
  for (let k = 0; k < 120; k++) fleet.step(1 / 30, IDLE as never);
  expect(contactTicks).toBeGreaterThan(0);
  expect(world.narrowphaseErrors()).toBe(0);
  world.dispose();
}, 300_000);

test("the arm-dog standing at its dock but turned too far to crawl onto it turns to it, and only then", () => {
  const stopped = [0, 0, 0] as const;
  // The shift's: 23 mm off its dock, 33° turned from it, its route done (it slid there keeping its heading).
  expect(quadTurnToDock(0.023, -0.577, stopped)).toBeCloseTo(-0.3, 9);
  expect(quadTurnToDock(0.023, 0.577, stopped)).toBeCloseTo(0.3, 9);
  // Turned near enough to crawl on: the dock takes it from there.
  expect(quadTurnToDock(0.023, 0.2, stopped)).toBeNull();
  // Out of the dock's reach: the route brings it nearer first.
  expect(quadTurnToDock(0.5, 0.577, stopped)).toBeNull();
  // The route still moving it (walking, or turning it itself): the route's command stands.
  expect(quadTurnToDock(0.1, 0.577, [0.05, 0, 0])).toBeNull();
  expect(quadTurnToDock(0.1, 0.577, [0, 0, 0.2])).toBeNull();
  // Turning it slowly, past the route's own deadband in the world (0.04 rad/s), is still the route's.
  expect(quadTurnToDock(0.1, 0.577, [0, 0, 0.045])).toBeNull();
  // Below the route's deadband on every axis, the route is done.
  expect(quadTurnToDock(0.1, 0.577, [0.01, 0.01, 0.03])).toBeCloseTo(0.3, 9);
});

test("the kitchen draws each world robot's links exactly where the world has them, mid-stride", async () => {
  const fleet = new CommissaryFleetController(undefined, "service");
  const world = new WorldFleet(await bindings(), worldRobotModels());
  fleet.useWorldPhysics(world);
  for (const [id, wp] of Object.entries({ "optimus-01": "walkin_cooler_apron", "g1-01": "combi_staging_south_exit", "quad-arm-01": "receiving_dock_entry" })) {
    fleet.setGoalWaypoint(id, wp);
  }
  let packet = fleet.snapshot();
  for (let k = 0; k < 75; k++) packet = fleet.step(1 / 30, IDLE as never);
  const cad = new KitchenCadFleet();
  cad.sync(packet.robots, packet.focal_robot, null, false);
  cad.group.updateMatrixWorld(true);
  for (const r of packet.robots) {
    const poses = world.linkPoses(r.id), vis = cad.visuals.get(r.id)!;
    let compared = 0, worst = 0;
    for (const { link, node } of vis.posed) {
      const name = r.archetype_id !== "g1" ? link.name : link.name === "base" ? "pelvis"
        : G1_JOINTS.find((j) => j.type === "revolute" && figureJointName("g1", j.name) === link.name)?.child;
      const pose = name ? poses.get(name) : undefined;
      if (!pose) continue;
      const v = node.getWorldPosition(new Vector3());
      worst = Math.max(worst, Math.hypot(v.x - pose[0]!, -v.z - pose[1]!, v.y - pose[2]!));
      compared++;
    }
    console.log(`${r.id}: ${compared} drawn links against the world's, worst ${(worst * 1e3).toFixed(3)} mm`);
    expect(compared).toBeGreaterThan(10);
    expect(worst).toBeLessThan(0.001);
  }
}, 300_000);

test("a load put in a robot's hands weighs on its feet, and it stands holding it", async () => {
  const b = await bindings();
  for (const archetype of ["g1", "optimus", "quad-arm"]) {
    const fleet = new WorldFleet(b, worldRobotModels());
    fleet.sync([{ id: archetype, archetype, x: 0, y: 0, yaw: 0 }], []);
    // The floor's push on the feet, averaged over a second (a robot that shifts its feet to rebalance a load has some in
    // the air at any instant; over a step cycle they carry its weight).
    const feet = (r: WorldRobotReading) => r.controller.feet.reduce((a, f) => a + f.fz, 0);
    const averaged = () => {
      let sum = 0;
      for (let k = 0; k < 30; k++) {
        fleet.step(1 / 30);
        sum += feet(fleet.read(archetype)!);
      }
      return sum / 30;
    };
    fleet.step(0.5);
    const empty = averaged();
    // Two 3 kg stockpot handles for a humanoid; a 2 kg hotel pan in the arm-dog's jaw (its 30 N·m arm motors cannot
    // hold 6 kg out at reach, as the arm of a real one of its size cannot).
    const kg = archetype === "quad-arm" ? 2 : 6;
    fleet.payload(archetype, kg);
    fleet.step(1);
    const held = averaged(), loaded = fleet.read(archetype)!;
    console.log(`${archetype}: feet carry ${empty.toFixed(1)} N empty, ${held.toFixed(1)} N holding ${kg} kg (1 s means; ` +
      `+${(held - empty).toFixed(1)} N, ${kg} kg weighs ${(kg * 9.80665).toFixed(1)} N); fallen ${loaded.fallen}, ` +
      `steps ${loaded.controller.stepsTaken}, QP failures ${loaded.controller.qpFailures}`);
    expect(loaded.fallen).toBe(false);
    expect(loaded.controller.qpFailures).toBe(0);
    expect(Math.abs(held - empty - kg * 9.80665)).toBeLessThan(0.05 * kg * 9.80665 + 0.02 * empty);
    // Set down, it settles (the arm-dog's unloaded arm lifts and it shifts its feet) and stands on its own weight again.
    fleet.payload(archetype, 0);
    fleet.step(1);
    const unloaded = averaged();
    expect(fleet.read(archetype)!.fallen).toBe(false);
    expect(Math.abs(unloaded - empty)).toBeLessThan(0.05 * empty);
    fleet.dispose();
  }
}, 300_000);

test("Optimus bent over the washed tray in one hand keeps its balance over its soles where it stands, read as late as on the page", async () => {
  const id = "optimus-01", dt = 1 / 30, fleet = new CommissaryFleetController(undefined, "service");
  const inner = new WorldFleet(await bindings(), worldRobotModels());
  fleet.useWorldPhysics(new DelayedWorldPhysics(inner, 2));
  try {
    // The waist and the left arm as it holds the tray until it has straightened up; the right arm is free.
    fleet.armPosture = robot => robot === id ? { "waist.yaw": 0, "waist.pitch": -.23, "left.shoulder.pitch": 1.3, "left.shoulder.roll": -.155,
      "left.shoulder.yaw": .114, "left.elbow": .538 } : null;
    let ahead = -Infinity, stood = 0;
    const run = (seconds: number) => {
      for (let i = 0; i < seconds / dt; i++) {
        fleet.setPayload(id, 2.2174, [.62, .16, 1.05], true);
        fleet.step(dt, IDLE as never);
        const r = inner.read(id)!, [left, right] = r.controller.feet;
        expect(r.fallen, `on its feet after ${stood} standing ticks`).toBe(false);
        if (!r.controller.standing || !fleet.isTaskDocked(id)) continue;
        stood++;
        const dx = r.controller.dcm[0] - (left!.at[0] + right!.at[0]) / 2, dy = r.controller.dcm[1] - (left!.at[1] + right!.at[1]) / 2;
        ahead = Math.max(ahead, dx * Math.cos(r.yaw) + dy * Math.sin(r.yaw));
      }
    };
    // Up the middle aisle with the tray: it stops, waits, and walks on a metre, as behind a robot in its way.
    for (const [path, seconds] of [[[[7.6, 4.2, 0], [7.6, 5.2, 0]], 22], [[[7.6, 6.2, 0]], 14], [[[7.6, 7.2, 0]], 14]] as [Vec3[], number][]) {
      fleet.setTaskPath(id, path, "Carry washed produce to the board", { yaw: Math.PI / 2, toleranceM: .035 });
      run(seconds);
    }
    console.log(`stood ${stood} ticks, capture point at most ${(ahead * 1e3).toFixed(0)} mm ahead of its feet's middle`);
    expect(stood).toBeGreaterThan(300);
    // The sole ends 95 mm ahead of its middle.
    expect(ahead).toBeLessThan(.095);
  } finally {
    fleet.useWorldPhysics(null);
  }
}, 300_000);

test("an Optimus hand closing in the world makes no contacts among its own fingers", async () => {
  // A hand's palm and finger hulls are coarser than the fingers: curled, they pressed into one another (eight contacts
  // a pair, 900 culled in one substep) until the world was told they do not collide with one another.
  const fleet = new WorldFleet(await bindings(), worldRobotModels());
  fleet.sync([{ id: "optimus", archetype: "optimus", x: 0, y: 0, yaw: 0 }], []);
  const fist: Record<string, number> = {};
  for (const name of fleet.figureJoints("optimus")) {
    if (/^left\.hand\.(index|middle|ring|little)\./.test(name)) fist[name] = -1.2;
    else if (/^left\.hand\.thumb\./.test(name)) fist[name] = -0.8;
  }
  expect(Object.keys(fist).length).toBeGreaterThan(8);
  fleet.posture("optimus", fist);
  let handPairs = 0;
  for (let k = 0; k < 30; k++) {
    fleet.step(1 / 30);
    const pairs = fleet.diagnostics().pairs ?? [];
    handPairs += pairs.filter(([p]) => p.split(" | ").every((l) => /left\.(hand\.|wrist\.yaw)/.test(l))).length;
  }
  const r = fleet.read("optimus")!;
  console.log(`optimus fist: index pip ${r.angles["left.hand.index.pip"]!.toFixed(2)} rad, hand-internal contact pairs seen ${handPairs}, fallen ${r.fallen}`);
  expect(r.angles["left.hand.index.pip"]!).toBeLessThan(-0.8);
  expect(handPairs).toBe(0);
  expect(r.fallen).toBe(false);
  fleet.dispose();
}, 120_000);

test("contact counts and impulse survive three ticks per draw, delayed controls and a world rebuild", () =>
  withWorldWorker(async (worker, drain) => {
    const fleet = new WorldFleet(await bindings(), worldRobotModels());
    const g1 = { id: "g1", archetype: "g1", x: 0, y: 0, yaw: 0 };
    const wall = { id: "wall-test", min_m: [.7, -1, 0] as const, max_m: [.8, 1, 2] as const };
    const dt = 1 / 30, shift = new SafetyTally();
    const lag = new DelayedWorldPhysics(fleet, 3);
    let events = 0, peak = 0, impulse = 0, touching = false, sparse = 0, seen = false, stale = 0;
    try {
      for (const world of [lag, worker]) {
        world.sync([g1], [wall]);
        world.command("g1", .3, 0, 0);
      }
      const opening = fleet.read(g1.id);
      if (!opening) throw Error("missing G1 at placement");
      for (let tick = 1; tick <= 144; ++tick) {
        worker.step(dt);
        lag.step(dt);
        const reading = fleet.read(g1.id), delayed = lag.read(g1.id);
        if (!reading || !delayed) throw Error(`missing G1 reading at tick ${tick}`);
        const b = reading.bumper;
        if (delayed.bumper.forceN !== b.forceN) stale++;
        const active = b.with !== "self" && b.forceN >= COLLISION_N;
        if (active && !touching) events++;
        touching = active;
        if (b.with !== "self") {
          peak = Math.max(peak, b.forceN);
          impulse += b.impulseNs;
        }
        // A three-tick-old packet steers the robot. Only the current solver tick measures impact.
        const robot = { id: g1.id, pose_blender_m: { x: reading.t[0], y: reading.t[1], yaw: reading.yaw },
          velocity: { linear_mps: [reading.vxBody, reading.vyBody], angular_rps: [0, 0, reading.yawRate] },
          mechanics: { contact: { bumper_force_n: delayed.bumper.forceN } } };
        const sample = packetSafetySample(tick * dt, robot, [robot], () => .2, [], [], b);
        expect([sample.contact_n, sample.contact_peak_n, sample.contact_link, sample.contact_with,
          sample.contact_impulse_ns, sample.substep_s]).toEqual([b.lastN, b.forceN, b.link, b.with, b.impulseNs, b.substepS]);
        shift.observe(dt, [{ id: g1.id, ...sample }]);
        if (tick % 3 !== 0) continue;
        if (active && !seen) sparse++;
        seen = active;
        await drain();
        const stats = worldContactStats(worker, [g1.id]);
        expect(stats).toEqual(worldContactStats(fleet, [g1.id]));
        expect(stats.g1?.since_spawn).toEqual({ ticks: tick, contacts: events, peak_n: peak, impulse_ns: impulse });
      }
      expect(stale).toBeGreaterThan(0);
      expect(events).toBeGreaterThan(sparse);
      expect(impulse).toBeGreaterThan(0);
      expect(shift.report().byRobot.g1).toMatchObject({ collisionEvents: events, contactImpulseNs: impulse });
      expect(opening.bumper.sinceSpawn.ticks).toBe(0);
      const before = fleet.read(g1.id)?.bumper.sinceSpawn;
      expect(before).toMatchObject({ ticks: 144, contacts: events, peakN: peak, impulseNs: impulse });
      fleet.sync([g1], []);
      expect(fleet.builds).toBe(2);
      expect(fleet.read(g1.id)?.bumper.sinceSpawn).toEqual(before);
      fleet.retire(g1.id);
      fleet.sync([g1], []);
      expect(fleet.read(g1.id)?.bumper.sinceSpawn).toEqual(opening.bumper.sinceSpawn);
      worker.reset();
      worker.sync([g1], []);
      worker.step(dt);
      await drain();
      expect(worldContactStats(worker, [g1.id]).g1?.since_spawn)
        .toEqual({ ticks: 1, contacts: 0, peak_n: 0, impulse_ns: 0 });
    } finally { lag.dispose(); }
  }), 60_000);

test("a robot walking into a wall: the bumper reads every substep of each tick, with the tick's impulse and substep", async () => {
  const fleet = new WorldFleet(await bindings(), worldRobotModels());
  // A wall 0.7 m ahead of the G1, walked into at 0.3 m/s.
  const wall = { id: "wall-test", min_m: [0.7, -1, 0] as const, max_m: [0.8, 1, 2] as const };
  fleet.sync([{ id: "g1", archetype: "g1", x: 0, y: 0, yaw: 0 }], [wall]);
  fleet.command("g1", 0.3, 0, 0);
  const boxes: FloorBox[] = [{ id: wall.id, min: [0.7, -1], max: [0.8, 1] }];
  const radius = () => ARCHETYPE_CATALOG.g1!.collision_radius_m;
  let hit: SafetySample | null = null, impulse = 0, k = 0;
  while (!hit && ++k <= 8 * 30) {
    fleet.step(1 / 30);
    const r = fleet.read("g1")!;
    // Read again within the tick: the same reading (the world's bumper is taken once a step).
    expect(fleet.read("g1")!.bumper).toEqual(r.bumper);
    expect(r.bumper.forceN).toBeGreaterThanOrEqual(r.bumper.with === "self" ? 0 : r.bumper.lastN);
    impulse += r.bumper.impulseNs;
    const s = sampleFromWorld(k / 30, "g1", new Map([["g1", r]]), radius, boxes);
    expect([s.contact_peak_n, s.contact_n, s.contact_impulse_ns, s.substep_s])
      .toEqual([r.bumper.forceN, r.bumper.lastN, r.bumper.impulseNs, r.bumper.substepS]);
    if (s.contact_peak_n >= COLLISION_N && s.contact_with === "static") hit = s;
  }
  expect(hit).not.toBeNull();
  const s = hit!;
  console.log(`G1 into a wall: ${s.contact_peak_n.toFixed(1)} N on its ${s.contact_link} after ${(k / 30).toFixed(2)} s ` +
    `(${s.contact_n.toFixed(1)} N at the tick's end), ${s.contact_impulse_ns.toFixed(3)} N·s that tick, ` +
    `${impulse.toFixed(3)} N·s so far, read in a ${(s.substep_s * 1000).toFixed(0)} ms substep`);
  expect(s.substep_s).toBe(WORLD_SUBSTEP_S);
  expect(s.contact_impulse_ns).toBeGreaterThan(0);
  expect(s.contact_link).not.toBeNull();
  // The KPI shows the tick's peak, and its tooltip the impulse and the substep.
  const kpi = contactKpi(s, false);
  expect(kpi.text).toBe(`${s.contact_peak_n.toFixed(0)} N`);
  expect(kpi.tone).toBe("hit");
  expect(kpi.title).toContain(`${s.contact_impulse_ns.toFixed(2)} N·s this tick`);
  expect(kpi.title).toContain("4 ms substep");
  // getStats carries the same per robot.
  expect(worldContactStats(fleet, ["g1", "nobody"])).toEqual({ g1: { contact_peak_n: s.contact_peak_n,
    contact_n: s.contact_n, contact_with: "static", contact_link: s.contact_link,
    contact_impulse_ns: s.contact_impulse_ns, substep_s: WORLD_SUBSTEP_S,
    since_spawn: { ticks: k, contacts: 1, peak_n: s.contact_peak_n, impulse_ns: impulse } } });
  fleet.dispose();
}, 300_000);

test("coupled drivetrains require native support and preserve heat only for continuing robots", async () => {
  const b = await bindings();
  const models = worldRobotModels();
  const g1 = { id: "g", archetype: "g1", x: 0, y: 0, yaw: 0, spawnSeq: 1 };
  const off = new WorldFleet(b, models);
  try {
    expect(off.substepS).toBe(WORLD_SUBSTEP_S);
    off.sync([g1], []);
    off.step(1 / 30);
    expect(off.motorDuty()).toEqual([]);
  } finally {
    off.dispose();
  }
  // Only the installed legacy module can exercise the compatibility check. A requested
  // candidate must run the coupled solve, even if someone passed a stale bundle path.
  if (!candidate && !b.KitchenWorld.prototype.install_drivetrains) {
    expect(() => new WorldFleet(b, models, null, { drivetrains: true })).toThrow("no coupled drivetrains");
    return;
  }
  const fleet = new WorldFleet(b, models, null, { drivetrains: true });
  try {
    fleet.sync([g1], []);
    fleet.command(g1.id, .3, 0, 0);
    for (let i = 0; i < 10; i++) fleet.step(1 / 30);
    const first = fleet.motorDuty()[0]!;
    expect(first.motors).toHaveLength(12);
    expect(first.motors.filter(m => m.motor.includes("ankle"))).toHaveLength(4);
    expect(first.motors.every(m => m.timeS > .8)).toBe(true);
    expect(first.motors.some(m => m.windingC > 25)).toBe(true);
    fleet.sync([g1], [{ id: "wall-test", min_m: [3, -1, 0], max_m: [3.1, 1, 2] }]);
    const [saved, next] = fleet.motorDuty();
    expect(saved).toEqual(first);
    for (const [i, m] of next!.motors.entries()) {
      expect(m.motor).toBe(first.motors[i]!.motor);
      expect(m.peakC).toBeGreaterThanOrEqual(first.motors[i]!.windingC);
    }
    fleet.sync([{ ...g1, spawnSeq: 2 }], []);
    const replacement = fleet.motorDuty()[2]!;
    fleet.reset();
    expect(fleet.motorDuty()).toEqual([]);
    fleet.sync([g1], []);
    expect(fleet.motorDuty()[0]!.motors).toEqual(replacement.motors);
  } finally {
    fleet.dispose();
  }
}, 30_000);

test("coupled service robots settle at their starting headings and walk for two seconds", async () => {
  const b = await bindings();
  if (!candidate && !b.KitchenWorld.prototype.install_drivetrains) {
    expect(() => new WorldFleet(b, worldRobotModels(), null, { drivetrains: true })).toThrow("no coupled drivetrains");
    return;
  }
  const crew = new CommissaryFleetController(undefined, "service");
  const robots = crew.robots.map(r => ({
    id: r.id, archetype: r.archetype_id, x: r.pose.t[0], y: r.pose.t[1], yaw: r.yaw_rad,
  }));
  const fixtures = JSON.parse(readFileSync(new URL("../static/kitchen/world/fixture_twins.json", import.meta.url), "utf8"));
  const world = new WorldFleet(b, worldRobotModels(), fixtures, {
    drivetrains: true, torqueReadback: true, floorZones: parseFloorZones("shift"),
  });
  try {
    world.sync(robots, []);
    expect(world.motorDuty().map(d => d.id)).toEqual(["optimus-01", "g1-01", "quad-arm-01"]);
    for (let i = 0; i <= 8; i++) {
      for (const { id, x, y } of robots) {
        const r = world.read(id)!;
        expect(r.fallen, id).toBe(false);
        expect(r.controller.qpFailures, id).toBe(0);
        if (i === 8) expect(Math.hypot(r.t[0] - x, r.t[1] - y), id).toBeGreaterThan(0.1);
        else world.command(id, 0.25, 0, 0);
      }
      if (i < 8) world.step(0.25);
    }
  } finally {
    world.dispose();
  }
}, 60_000);

test("a torque sink shares the physical read with getStats and retains the first build across a rebuild", async () => {
  const shift: NonNullable<WorldRobotReading["torque"]> = {};
  let steps = 0;
  const fleet = new WorldFleet(await bindings(), worldRobotModels(), null, { torqueReadback: true },
    (_world, id, archetype, span, joints) => {
      expect(id).toBe("g1");
      expect(span).toBeGreaterThan(0);
      expect(span).toBeLessThan(.04);
      addJointTorques(shift, archetype, joints);
      steps++;
    });
  try {
    const robot = { id: "g1", archetype: "g1", x: 0, y: 0, yaw: 0 };
    fleet.sync([robot], []);
    expect(steps).toBe(0);
    fleet.command("g1", .3, 0, 0);
    for (let k = 0; k < 30; k++) fleet.step(1 / 30);
    const first = fleet.read("g1")!.torque!;
    expect(shift).toEqual(first);
    expect(first["left.knee"]!.energyJ).toBeGreaterThan(0);
    fleet.sync([robot], [{ id: "wall-test", min_m: [3, -1, 0], max_m: [3.1, 1, 2] }]);
    expect(fleet.builds).toBe(2);
    expect(fleet.read("g1")!.torque).toEqual({});
    expect(steps).toBe(30);
    fleet.step(1 / 30);
    const second = fleet.read("g1")!.torque!;
    expect(steps).toBe(31);
    for (const [name, a] of Object.entries(first)) {
      const b = second[name]!;
      expect(shift[name]).toEqual({ effortNm: a.effortNm, peakNm: Math.max(a.peakNm, b.peakNm),
        peakRatio: Math.max(a.peakRatio, b.peakRatio), overS: a.overS + b.overS, energyJ: a.energyJ + b.energyJ });
    }
  } finally {
    fleet.dispose();
  }
}, 30_000);

test("with the torque readback on, each robot's joints report what they delivered, and getStats carries it", async () => {
  const b = await bindings();
  const plain = new WorldFleet(b, worldRobotModels());
  const fleet = new WorldFleet(b, worldRobotModels(), null, { torqueReadback: true });
  for (const f of [plain, fleet]) {
    f.sync([{ id: "g1", archetype: "g1", x: 0, y: 0, yaw: 0 }], []);
    f.command("g1", 0.3, 0, 0);
    for (let k = 0; k < 60; k++) f.step(1 / 30);
  }
  // The readback only reads: the same motion either way.
  expect(fleet.read("g1")!.t).toEqual(plain.read("g1")!.t);
  expect(plain.read("g1")!.torque).toBeUndefined();
  const t = fleet.read("g1")!.torque!;
  const knee = t["left.knee"]!, ankle = t["left.ankle.pitch"]!;
  console.log(`G1 walking 2 s, delivered: left knee peak ${knee.peakNm.toFixed(1)} N·m (${(100 * knee.peakRatio).toFixed(1)} % ` +
    `of ${knee.effortNm} N·m, ${knee.energyJ.toFixed(1)} J), left ankle pitch peak ${ankle.peakNm.toFixed(1)} N·m ` +
    `(${(100 * ankle.peakRatio).toFixed(1)} % of ${ankle.effortNm} N·m)`);
  expect(knee.effortNm).toBe(139);
  expect(knee.peakNm).toBeGreaterThan(10);
  expect(knee.peakRatio).toBeCloseTo(knee.peakNm / 139, 12);
  expect(knee.energyJ).toBeGreaterThan(0);
  expect(Object.keys(t)).toHaveLength(29);
  expect(worldTorqueStats(fleet, ["g1"])).toEqual({ g1: t });
  expect(worldTorqueStats(plain, ["g1"])).toEqual({});
  plain.dispose();
  fleet.dispose();
}, 300_000);

test("a G1 slips crossing a wet patch of the world's floor and not the dry floor, and getStats carries it", async () => {
  const b = await bindings(), models = worldRobotModels();
  const patch: FloorZone = { id: "patch", bounds: [0.6, -1, 1.8, 1], mu: 0.14, outer: 0.05, width: 0.1, smooth: false };
  if (!("take_stances" in b.KitchenWorld.prototype)) {
    // A module built before the crate had floor zones: asking it for them is refused, never quietly a dry floor.
    expect(() => new WorldFleet(b, models, null, { floorZones: [patch] })).toThrow("no floor zones");
    expect(() => new WorldFleet(b, models, null, { slipReadback: true })).toThrow("slip");
    return;
  }
  const sunk = { dry: noSlip(), wet: noSlip() };
  const fleets = {
    plain: new WorldFleet(b, models),
    dry: new WorldFleet(b, models, null, { slipReadback: true }, undefined, (_id, _archetype, s) => addStance(sunk.dry, s)),
    wet: new WorldFleet(b, models, null, { floorZones: [patch], slipReadback: true }, undefined,
      (_id, _archetype, s) => addStance(sunk.wet, s)),
  };
  for (const f of Object.values(fleets)) {
    f.sync([{ id: "g1", archetype: "g1", x: 0, y: 0, yaw: 0 }], []);
    f.command("g1", 0.5, 0, 0);
    for (let k = 0; k < 150; k++) f.step(1 / 30);
  }
  const dry = fleets.dry.read("g1")!.slip!, wet = fleets.wet.read("g1")!.slip!;
  const line = (name: string, t: SlipTotals) => console.log(`G1 at 0.5 m/s for 5 s, ${name}: ${t.stances} stances, ${t.slips} slips ` +
    `past ${SLIP_M * 1e3} mm, farthest ${(t.maxSlipM * 1e3).toFixed(1)} mm, slid ${(t.slideM * 1e3).toFixed(1)} mm, friction use ` +
    `to ${t.peakUse.toFixed(2)}, lowest friction ${t.minMu}`);
  line("dry floor", dry);
  line("wet patch", wet);
  // The readback only reads: the dry floor's walk is the plain world's.
  expect(fleets.dry.read("g1")!.t).toEqual(fleets.plain.read("g1")!.t);
  expect(fleets.plain.read("g1")!.slip).toBeUndefined();
  expect(dry.stances).toBeGreaterThan(5);
  expect(dry.slips).toBe(0);
  expect(dry.minMu).toBeCloseTo(0.78, 12);
  expect(wet.slips).toBeGreaterThan(0);
  expect(wet.maxSlipM).toBeGreaterThan(SLIP_M);
  expect(wet.minMu).toBeCloseTo(0.14, 12);
  expect(worldSlipStats(fleets.wet, ["g1", "nobody"])).toEqual({ g1: wet });
  expect(worldSlipStats(fleets.plain, ["g1"])).toEqual({});
  // The sink has each stance once it ends, the present ones when the run does: the same totals.
  fleets.dry.endStances();
  fleets.wet.endStances();
  expect(sunk.dry).toEqual(dry);
  expect(sunk.wet).toEqual(wet);
  for (const f of Object.values(fleets)) f.dispose();
}, 300_000);

test("the page's address turns the world's readbacks and floor zones on", () => {
  const from = (q: string) => worldOptionsFrom(new URLSearchParams(q));
  expect(from("")).toEqual({ torqueReadback: false, floorZones: [], slipReadback: false });
  expect(from("torques=1&slip=1")).toEqual({ torqueReadback: true, floorZones: [], slipReadback: true });
  const zones = from("floorzones=sink=0.14");
  expect(zones.slipReadback).toBe(true);
  expect(zones.floorZones!.map((z) => [z.id, z.mu])).toEqual([["sink", 0.14]]);
});

test("a point of a robot's figure link weighs what the world's own link weighs there", async () => {
  const b = await bindings();
  let native!: KitchenWorldHandle;
  const watched = { KitchenWorld: class extends b.KitchenWorld {
    constructor(...args: ConstructorParameters<typeof b.KitchenWorld>) { super(...args); native = this; }
  } };
  for (const archetype of ["g1", "optimus", "quad-arm"]) {
    const fleet = new WorldFleet(watched, worldRobotModels());
    fleet.sync([{ id: "r", archetype, x: 1, y: 2, yaw: 0.7 }], []);
    for (let k = 0; k < 30; k++) fleet.step(1 / 30);
    expect(fleet.effectiveMass("r", "no such link", [1, 2, 1], [1, 0, 0])).toBeNull();
    expect(fleet.effectiveMass("nobody", "base", [1, 2, 1], [1, 0, 0])).toBeNull();
    if (!native.point_effective_mass) {
      // A module built before the export: the reading is refused, never guessed.
      expect(() => fleet.effectiveMass("r", "base", [1, 2, 1], [1, 0, 0])).toThrow("no point_effective_mass");
      fleet.dispose();
      continue;
    }
    const masses = new Map<string, number>();
    for (const [link, pose] of fleet.linkPoses("r")) {
      const figure = figureLinkOf(archetype, link);
      if (!figure) continue;
      const [x, y, z] = [pose[0]!, pose[1]!, pose[2]!];
      const kg = fleet.effectiveMass("r", figure, [x, y, z], [1, 0, 0])!;
      expect(kg, `${archetype} ${figure}`).toBe(native.point_effective_mass("r", link, x, y, z, 1, 0, 0));
      expect(kg > 0 && Number.isFinite(kg), `${archetype} ${figure}: ${kg} kg`).toBe(true);
      masses.set(figure, kg);
    }
    expect(masses.size).toBeGreaterThan(10);
    const ordered = [...masses].sort((p, q) => p[1] - q[1]), light = ordered[0]!, heavy = ordered.at(-1)!;
    console.log(`${archetype}: ${masses.size} links, ${light[0]} ${light[1].toFixed(3)} kg to ${heavy[0]} ${heavy[1].toFixed(2)} kg`);
    // Different links weigh differently: a mapping that sent every name to one link would not.
    expect(heavy[1]).toBeGreaterThan(5 * light[1]);
    fleet.dispose();
  }
}, 60_000);

test("WorldFleet ignores non-finite step durations and base velocity commands", async () => {
  const fleet = new WorldFleet(await bindings(), worldRobotModels());
  try {
    fleet.sync([{ id: "g1", archetype: "g1", x: 4, y: 4, yaw: 0 }], []);
    fleet.step(1 / 30);
    const before = fleet.read("g1")!;
    fleet.command("g1", Number.NaN, 0, 0);
    fleet.command("g1", 0, Number.POSITIVE_INFINITY, 0);
    fleet.step(Number.NaN);
    fleet.step(Number.POSITIVE_INFINITY);
    fleet.step(-1);
    const after = fleet.read("g1")!;
    expect(after.station).toEqual(before.station);
    expect(after.fallen).toBe(false);
    expect(after.station.every(Number.isFinite)).toBe(true);
  } finally {
    fleet.dispose();
  }
}, 30_000);

test("WorldWorkerFleet and world_worker ignore non-finite step durations without poisoning droppedS or worldT", async () => {
  const url = URL.createObjectURL(new Blob([`
    const held = [];
    onmessage = ({data: m}) => {
      if (m.type === "init") { postMessage({type: "ready", movingBoxSupport: true}); return; }
      if (m.type !== "tick") return;
      if (!Number.isFinite(m.dt) || m.dt <= 0) {
        postMessage({type: "error", generation: m.generation, seq: m.seq, message: "non-finite dt: " + m.dt});
        return;
      }
      held.push(m);
      if (held.length === 3) {
        for (const req of held.splice(0)) {
          postMessage({
            type: "state", generation: req.generation, seq: req.seq, builds: 1, stepMs: 1,
            readings: {}, joints: {}, worst: {ms: 1, dt: req.dt, diag: {contacts: 0, splits: 0, culled: 0, narrowphaseErrors: 0}},
            firstFall: null,
          });
        }
      }
    };
  `], { type: "text/javascript" }));
  const world = new WorldWorkerFleet(url, "", {});
  const waitFor = async (condition: () => boolean) => {
    const deadline = performance.now() + 3000;
    while (!condition() && performance.now() < deadline) await Bun.sleep(1);
    expect(condition()).toBe(true);
  };
  try {
    await waitFor(() => Number.isFinite(world.room()));
    // Free-slot calls with non-finite or non-positive dt must be ignored before posting.
    world.step(Number.POSITIVE_INFINITY);
    world.step(Number.NaN);
    world.step(0);
    world.step(-1 / 30);
    expect(world.room()).toBe(3);
    expect(world.droppedS).toBe(0);
    expect(world.mergedS).toBe(0);

    // Saturate MAX_IN_FLIGHT = 3 and ensure non-finite dt does not poison droppedS/mergedS.
    world.step(1 / 30);
    world.step(1 / 30);
    world.step(1 / 30);
    world.step(Number.POSITIVE_INFINITY);
    world.step(Number.NaN);
    await waitFor(() => world.room() === 3);
    expect(world.error).toBeNull();
    expect(world.droppedS).toBe(0);
    expect(world.mergedS).toBe(0);
    expect(Number.isFinite(world.worst?.dt)).toBe(true);
  } finally {
    world.dispose();
    URL.revokeObjectURL(url);
  }

  // Also verify world_worker.ts directly ignores a malformed non-finite dt tick without latching worst.dt or worldT.
  const workerPath = fileURLToPath(new URL("./kitchen/world_worker.ts", import.meta.url));
  const bindingsUrl = new URL("../static/kitchen/world/frob_kitchen_world.js", import.meta.url).href;
  const raw = new Worker(workerPath, { type: "module" });
  const replies: Array<{ type: string; seq?: number; worst?: { dt: number; ms: number }; readings?: Record<string, unknown> }> = [];
  raw.onmessage = (e) => replies.push(e.data);
  const singleRoster = [{ id: "g1", archetype: "g1", x: 4, y: 4, yaw: 0 }];
  try {
    raw.postMessage({ type: "init", url: bindingsUrl, models: worldRobotModels(), fixtures: null, options: {} });
    await waitFor(() => replies.some((r) => r.type === "ready"));
    raw.postMessage({ type: "tick", generation: 0, seq: 1, dt: Number.POSITIVE_INFINITY, roster: singleRoster, commands: [], postures: [], payloads: [], stances: [] });
    await waitFor(() => replies.some((r) => r.type === "state" && r.seq === 1));
    const afterInf = replies.find((r) => r.type === "state" && r.seq === 1)!;
    expect(Number.isFinite(afterInf.worst?.dt)).toBe(true);
    expect(afterInf.worst?.dt).toBe(0);
    raw.postMessage({ type: "tick", generation: 0, seq: 2, dt: 1 / 30, roster: singleRoster, commands: [], postures: [], payloads: [], stances: [] });
    await waitFor(() => replies.some((r) => r.type === "state" && r.seq === 2));
    const afterFinite = replies.find((r) => r.type === "state" && r.seq === 2)!;
    expect(Number.isFinite(afterFinite.worst?.dt)).toBe(true);
    expect(afterFinite.worst?.dt).toBeCloseTo(1 / 30, 8);
  } finally {
    raw.terminate();
  }
}, 30_000);

test("retire flushes active stances and current-build motor duty before dropping a member", async () => {
  const b = await bindings();
  const models = worldRobotModels();
  const g1 = { id: "g", archetype: "g1", x: 1, y: 1, yaw: 0, spawnSeq: 1 };

  // Active foot stances must reach stanceSink when a robot is retired before sync rebuilds or empties the roster.
  if (b.KitchenWorld.prototype.take_stances) {
    const flushed: Array<{ id: string; archetype: string; loadedS: number }> = [];
    const fleet = new WorldFleet(
      b, models, null, { slipReadback: true }, undefined,
      (id, archetype, s) => flushed.push({ id, archetype, loadedS: s.loadedS }),
    );
    try {
      fleet.sync([g1], []);
      fleet.step(1 / 30);
      expect(fleet.read(g1.id)?.slip?.stances ?? 0).toBeGreaterThan(0);
      const beforeRetire = flushed.length;
      fleet.retire(g1.id);
      expect(flushed.length).toBeGreaterThan(beforeRetire);
      expect(flushed.slice(beforeRetire).every((e) => e.id === g1.id && e.archetype === "g1")).toBe(true);
      const afterRetire = flushed.length;
      // Retiring twice or syncing an empty roster afterwards must not flush the same stances again.
      fleet.retire(g1.id);
      fleet.sync([], []);
      expect(flushed.length).toBe(afterRetire);
    } finally {
      fleet.dispose();
    }
  }

  // Current-build motor duty must be preserved in completedDrives across retire() without duplication.
  if (candidate || b.KitchenWorld.prototype.install_drivetrains) {
    const fleet = new WorldFleet(b, models, null, { drivetrains: true });
    try {
      fleet.sync([g1], []);
      fleet.command(g1.id, 0.3, 0, 0);
      for (let i = 0; i < 6; i++) fleet.step(1 / 30);
      const beforeRetire = fleet.motorDuty();
      expect(beforeRetire).toHaveLength(1);
      expect(beforeRetire[0]!.id).toBe(g1.id);
      fleet.retire(g1.id);
      expect(fleet.motorDuty()).toEqual(beforeRetire);
      fleet.retire(g1.id);
      fleet.sync([], []);
      expect(fleet.motorDuty()).toEqual(beforeRetire);
    } finally {
      fleet.dispose();
    }
  } else {
    // Exercise the same retire() path against a wrapped KitchenWorld even on a legacy module without drivetrains.
    const row = new Float64Array([1.0, 42.5, 43.0, 0.1, 0.2, 0.0]);
    const wrapped: KitchenWorldBindings = {
      KitchenWorld: class extends b.KitchenWorld {
        override install_drivetrains() {}
        override motor_names() { return ["left_hip"]; }
        override motor_duty() { return row; }
      },
    };
    const fleet = new WorldFleet(wrapped, models, null, { drivetrains: true });
    try {
      fleet.sync([g1], []);
      fleet.step(1 / 30);
      const beforeRetire = fleet.motorDuty();
      expect(beforeRetire).toHaveLength(1);
      expect(beforeRetire[0]!.motors[0]!.windingC).toBeCloseTo(42.5, 9);
      fleet.retire(g1.id);
      expect(fleet.motorDuty()).toEqual(beforeRetire);
      fleet.retire(g1.id);
      fleet.sync([], []);
      expect(fleet.motorDuty()).toEqual(beforeRetire);
    } finally {
      fleet.dispose();
    }
  }
}, 30_000);

test("setScenario('wet_skid') resets world physics and kinematics, isTaskDocked handles non-world retry, and lifecycle helpers clean stale state", async () => {
  const b = await bindings(), models = worldRobotModels(), dt = 1 / 30;
  const fleet = new CommissaryFleetController(undefined, "service");
  const world = new WorldFleet(b, models);
  fleet.useWorldPhysics(world);
  try {
    // 1. Step world robots so worldFleet holds live bodies far from the wet_skid lane, then switch scenario.
    for (let i = 0; i < 15; i++) fleet.step(dt, IDLE);
    fleet.setScenario("wet_skid");
    const afterTeleport = new Map(fleet.robots.map((r) => [r.id, [...r.pose.t] as Vec3]));
    for (const r of fleet.robots) {
      expect(r.linear_vel_mps).toEqual([0, 0, 0]);
      expect(r.angular_vel_rps).toEqual([0, 0, 0]);
      expect(r.roll_rad).toBe(0);
      expect(r.pitch_rad).toBe(0);
      expect(r.joints.physics).toBeUndefined();
    }
    // Stepping after setScenario('wet_skid') must keep world robots at the new lane instead of snapping back.
    fleet.step(dt, IDLE);
    for (const r of fleet.robots) {
      const start = afterTeleport.get(r.id)!;
      expect(Math.hypot(r.pose.t[0] - start[0], r.pose.t[1] - start[1])).toBeLessThan(0.15);
    }

    // 2. stepWorld removes worldDocking, loadedStanceReset, and worldFolding for ids absent from worldFleet.
    fleet["worldDocking"].set("ghost-bot", [1, 2, 0]);
    fleet["loadedStanceReset"].set("ghost-bot", { stillS: 0.5, resets: 1 });
    fleet["worldFolding"].set("ghost-bot", 0.4);
    fleet.step(dt, IDLE);
    expect(fleet["worldDocking"].has("ghost-bot")).toBe(false);
    expect(fleet["loadedStanceReset"].has("ghost-bot")).toBe(false);
    expect(fleet["worldFolding"].has("ghost-bot")).toBe(false);

    // 3. isTaskDocked: active world empty biped still requires centredForReach; loaded or planar must not deadlock.
    const g1 = fleet.robots.find((r) => r.id === "g1-01")!;
    const goal: Vec3 = [g1.pose.t[0], g1.pose.t[1], 0];
    fleet.setTaskPath("g1-01", [goal], "soup-water", { yaw: g1.yaw_rad, toleranceM: 0.05, retryEmptyStance: true });
    g1.task!.holding = true;
    g1.linear_vel_mps = [0, 0, 0];
    g1.angular_vel_rps = [0, 0, 0];
    g1.joints.world_settled = true;
    // Planted negative: empty g1 in worldFleet with centredS=0 is NOT docked yet.
    expect(fleet.isTaskDocked("g1-01")).toBe(false);
    // Loaded g1 does not run correctMissedStance, so isTaskDocked must not deadlock.
    fleet.setPayload("g1-01", 1.5);
    expect(fleet.isTaskDocked("g1-01")).toBe(true);
    fleet.setPayload("g1-01", 0);
    expect(fleet.isTaskDocked("g1-01")).toBe(false);
    // Switching to planar mode (useWorldPhysics(null)) clears worldCoastUnwind and allows planar docking.
    fleet.setWorldCoastUnwind("optimus-01", [-0.1, 0]);
    expect(fleet.robots.find((r) => r.id === "optimus-01")!.worldCoastUnwind).toEqual([-0.1, 0]);
    fleet.useWorldPhysics(null);
    expect(fleet.robots.find((r) => r.id === "optimus-01")!.worldCoastUnwind).toBeUndefined();
    expect(fleet.isTaskDocked("g1-01")).toBe(true);

    // 4. Optimus legContactRelief is cleared by setPayload(kg > 0) and by attaching a world fleet.
    const opt = fleet.robots.find((r) => r.id === "optimus-01")!;
    fleet.setLegContactRelief("optimus-01", { leg: "left", normal: [0, 0, 1] });
    expect(opt.legContactRelief).toBeDefined();
    fleet.setPayload("optimus-01", 2.0);
    expect(opt.legContactRelief).toBeUndefined();
    fleet.setPayload("optimus-01", 0);
    fleet.setLegContactRelief("optimus-01", { leg: "right", normal: [0, 0, 1] });
    expect(opt.legContactRelief).toBeDefined();
    const world2 = new WorldFleet(b, models);
    fleet.useWorldPhysics(world2);
    expect(opt.legContactRelief).toBeUndefined();
    fleet.useWorldPhysics(null);

    // 5. setRobotArchetype sanitizes incompatible task flags while preserving goal & path.
    const swapFleet = new CommissaryFleetController();
    const swapId = swapFleet.robots[0]!.id;
    const swapRobot = swapFleet.robots[0]!;
    swapFleet.setRobotArchetype(swapId, "optimus");
    swapFleet.setTaskPath(swapId, [[6.2, 5.0, 0]], "prep", {
      yaw: 0,
      toleranceM: 0.05,
      faceDockOnApproach: true,
      retryEmptyStance: true,
      balanceReach: true,
    });
    swapFleet.setRobotArchetype(swapId, "ackermann");
    expect(swapRobot.task?.faceDockOnApproach).toBe(false);
    expect(swapRobot.task?.retry).toBeUndefined();
    expect(swapRobot.task?.balanceReach).toBeUndefined();
    expect(swapRobot.task?.holding).toBe(false);
    expect(swapRobot.goal_pos_m).toEqual([6.2, 5.0, 0]);

    swapFleet.setTaskPath(swapId, [[6.2, 5.0, 0]], "back-in", {
      yaw: Math.PI,
      toleranceM: 0.05,
      reverseApproach: true,
    });
    expect(swapRobot.task?.reverseWaypoint).toBe(0);
    swapFleet.setRobotArchetype(swapId, "mecanum");
    expect(swapRobot.task?.reverseWaypoint).toBeUndefined();

    // 6. Patrol scenario switches immediately refresh wm_fusion.min_clearance_m.
    const patrol = new CommissaryFleetController(undefined, "patrol");
    patrol.setScenario("squeeze");
    for (const r of patrol.robots) expect(Number.isFinite(r.wm_fusion.min_clearance_m)).toBe(true);
  } finally {
    fleet.useWorldPhysics(null);
  }
}, 45_000);

test("WorldFleet.sync rolls back cleanly on setup failure, and WorldWorkerFleet guards dispose and preserves merged moving-fixture sweeps", async () => {
  const b = await bindings(), models = worldRobotModels();
  // 1. WorldFleet.sync rollback on throw: frees failed KitchenWorld, clears members/key so exact retry succeeds.
  let shouldFail = true, freedCount = 0;
  const flakyBindings: KitchenWorldBindings = {
    KitchenWorld: class extends b.KitchenWorld {
      private controllers = 0;
      override add_controller(id: string) {
        if (shouldFail && ++this.controllers === 2) throw new Error("injected controller setup failure");
        return super.add_controller(id);
      }
      override free() {
        freedCount++;
        return super.free();
      }
    },
  };
  const r1 = { id: "g1-01", archetype: "g1", x: 1, y: 2, yaw: 0 };
  const r2 = { id: "optimus-01", archetype: "optimus", x: 3, y: 2, yaw: 0 };
  const flaky = new WorldFleet(flakyBindings, models);
  try {
    expect(() => flaky.sync([r1, r2], [])).toThrow("injected controller setup failure");
    expect(freedCount).toBe(1);
    expect(flaky.has(r1.id)).toBe(false);
    expect(flaky.has(r2.id)).toBe(false);
    expect(flaky.read(r1.id)).toBeNull();
    expect(() => flaky.command(r1.id, 0, 0, 0)).not.toThrow();

    // Retry with the exact same arguments must rebuild cleanly instead of hitting a poisoned key cache.
    shouldFail = false;
    flaky.sync([r1, r2], []);
    expect(flaky.has(r1.id)).toBe(true);
    expect(flaky.has(r2.id)).toBe(true);
    expect(flaky.read(r1.id)).not.toBeNull();
    expect(flaky.read(r2.id)).not.toBeNull();
  } finally {
    flaky.dispose();
  }

  // 2. WorldWorkerFleet: preserve merged moving-fixture endpoints under backpressure and fail fast after dispose().
  const posted: Array<Record<string, unknown>> = [];
  let terminated = 0;
  let activeStub: { onmessage: ((e: { data: unknown }) => void) | null } | null = null;
  const origWorker = globalThis.Worker;
  globalThis.Worker = class {
    onmessage: ((e: { data: unknown }) => void) | null = null;
    onerror: ((e: unknown) => void) | null = null;
    onmessageerror: (() => void) | null = null;
    constructor() { activeStub = this; }
    postMessage(msg: Record<string, unknown>) { posted.push(msg); }
    terminate() { terminated++; }
  } as unknown as typeof Worker;
  try {
    const wf = new WorldWorkerFleet("worker.js", "world.js", models);
    activeStub!.onmessage!({ data: { type: "ready", movingBoxSupport: true } });
    wf.sync([r1], []);
    const dt = 1 / 30;
    const motion = (fromY: number, toY: number) => ({
      id: "hazard-speedrack-aisle" as const,
      from: [7.0, fromY, 0, 0] as [number, number, number, number],
      to: [7.0, toY, 0, 0] as [number, number, number, number],
      remaining: 5,
      parts: [[0, 0, 0.5, 0.3, 0.4, 0.5] as const],
    });
    // Fill MAX_IN_FLIGHT = 3 ticks.
    wf.step(dt);
    wf.step(dt);
    wf.step(dt);
    const beforeMerged = posted.length;
    // Two backpressured ticks merge dt and moving sweep [0 -> 0.1 -> 0.2].
    wf.step(dt, [motion(0, 0.1)]);
    wf.step(dt, [motion(0.1, 0.2)]);
    expect(posted.length).toBe(beforeMerged);
    // Ack seq 1 so the next tick flushes the merged sweep + final segment [0.2 -> 0.3].
    activeStub!.onmessage!({
      data: {
        type: "state", generation: 0, seq: 1, stepMs: 2, builds: 1,
        worst: null, firstFall: null, readings: {}, joints: { [r1.id]: ["left.knee"] },
      },
    });
    wf.step(dt, [motion(0.2, 0.3)]);
    expect(posted.length).toBe(beforeMerged + 1);
    const flushed = posted.at(-1)!;
    expect(flushed.dt as number).toBeCloseTo(3 * dt, 10);
    const rows = flushed.moving as Float64Array;
    expect(rows).toBeInstanceOf(Float64Array);
    expect(rows[8]).toBeCloseTo(0, 10); // earliest merged `from.y`
    expect(rows[12]).toBeCloseTo(0.3, 10); // latest `to.y`

    // Also verify flushing with empty `moving` after a merged sweep still carries the merged interval.
    wf.step(dt, [motion(1.0, 1.15)]);
    activeStub!.onmessage!({
      data: {
        type: "state", generation: 0, seq: 2, stepMs: 2, builds: 1,
        worst: null, firstFall: null, readings: {}, joints: { [r1.id]: ["left.knee"] },
      },
    });
    wf.step(dt, []);
    const flushedStop = posted.at(-1)!;
    const stopRows = flushedStop.moving as Float64Array;
    expect(stopRows[8]).toBeCloseTo(1.0, 10);
    expect(stopRows[12]).toBeCloseTo(1.15, 10);

    // Dispose must terminate, clear roster/joints/readings, and throw on room()/step()/reset().
    const countBeforeDispose = posted.length;
    wf.dispose();
    expect(terminated).toBe(1);
    expect(wf.has(r1.id)).toBe(false);
    expect(wf.figureJoints(r1.id)).toEqual([]);
    expect(wf.read(r1.id)).toBeNull();
    expect(() => wf.room()).toThrow("disposed");
    expect(() => wf.step(dt)).toThrow("disposed");
    expect(() => wf.reset()).toThrow("disposed");
    expect(posted.length).toBe(countBeforeDispose);
  } finally {
    globalThis.Worker = origWorker;
  }
}, 45_000);

test("backpressured moving-fixture flush caps step dt at MAX_MERGED_S and preserves physical linear and wrapped angular velocity", () => {
  const origWorker = globalThis.Worker;
  const posted: Array<Record<string, unknown>> = [];
  let activeStub: { onmessage: ((ev: { data: unknown }) => void) | null } | null = null;
  class StubWorker {
    onmessage: ((ev: { data: unknown }) => void) | null = null;
    onerror: ((ev: unknown) => void) | null = null;
    onmessageerror: ((ev: unknown) => void) | null = null;
    constructor() { activeStub = this; }
    postMessage(msg: Record<string, unknown>) { posted.push(msg); }
    terminate() {}
  }
  globalThis.Worker = StubWorker as unknown as typeof Worker;
  try {
    const wf = new WorldWorkerFleet("stub-worker.js", "stub-world.js", {});
    activeStub!.onmessage!({ data: { type: "ready", movingBoxSupport: true } });
    wf.sync([{ id: "optimus-01", archetype: "optimus", x: 1, y: 1, yaw: 0 }], []);

    const dt = 0.03;
    // Fill MAX_IN_FLIGHT (3) slots so subsequent ticks backpressure.
    wf.step(dt);
    wf.step(dt);
    wf.step(dt);
    expect(wf.room()).toBe(0);

    const wrap = (a: number) => Math.atan2(Math.sin(a), Math.cos(a));
    const speedMps = 1.0;
    const omegaRps = 0.6;
    const yaw0 = 3.10; // crosses +pi -> -pi during the 7 backpressured+flush ticks
    const stepMotion = (k: number) => {
      const t0 = k * dt, t1 = (k + 1) * dt;
      const y0 = wrap(yaw0 + omegaRps * t0);
      const y1 = y0 + omegaRps * dt;
      return {
        id: "hazard-speedrack-aisle" as const,
        from: [speedMps * t0, 0, 0, y0] as [number, number, number, number],
        to: [speedMps * t1, 0, 0, y1] as [number, number, number, number],
        remaining: 10,
        parts: [[0, 0, 0.5, 0.3, 0.4, 0.5] as const],
      };
    };

    const beforeBackpressure = posted.length;
    // 6 backpressured ticks = 0.18 s total (0.10 s merged into pendingDt, 0.08 s dropped).
    for (let k = 0; k < 6; k++) wf.step(dt, [stepMotion(k)]);
    expect(posted.length).toBe(beforeBackpressure);
    expect(wf.mergedS).toBeCloseTo(0.10, 12);
    expect(wf.droppedS).toBeCloseTo(0.08, 12);

    // Ack seq 1 to open one slot, then feed tick k=6 (0.03 s more => 0.21 s total).
    activeStub!.onmessage!({
      data: {
        type: "state", generation: 0, seq: 1, stepMs: 2, builds: 1,
        worst: null, firstFall: null, readings: {}, joints: {},
      },
    });
    wf.step(dt, [stepMotion(6)]);
    expect(posted.length).toBe(beforeBackpressure + 1);

    const flushed = posted.at(-1)!;
    const sentDt = flushed.dt as number;
    expect(sentDt).toBeCloseTo(0.10, 12);
    expect(sentDt + wf.droppedS).toBeCloseTo(7 * dt, 12);

    const rows = flushed.moving as Float64Array;
    expect(rows).toBeInstanceOf(Float64Array);
    expect(rows.length).toBe(15);
    const fromX = rows[7]!, toX = rows[11]!;
    const fromYaw = rows[10]!, toYaw = rows[14]!;
    expect(toX).toBeCloseTo(speedMps * 7 * dt, 12);
    expect((toX - fromX) / sentDt).toBeCloseTo(speedMps, 9);
    expect((toYaw - fromYaw) / sentDt).toBeCloseTo(omegaRps, 9);
    wf.dispose();
  } finally {
    globalThis.Worker = origWorker;
  }
});

test("WorldFleet.sync drains placement-settle bumper contacts to NO_BUMP instead of leaking them on pre-step read", async () => {
  const fleet = new WorldFleet(await bindings(), worldRobotModels());
  try {
    // Place a static wall right next to spawn so the 0.5 s drop-settle generates real bumper contact.
    const wall = { id: "wall-settle-probe", min_m: [0.05, -1, 0] as const, max_m: [0.25, 1, 2] as const };
    fleet.sync([{ id: "g1", archetype: "g1", x: 0, y: 0, yaw: 0 }], [wall]);
    const preStep = fleet.read("g1")!;
    expect(preStep).not.toBeNull();
    expect(preStep.bumper.forceN).toBe(0);
    expect(preStep.bumper.impulseNs).toBe(0);
    expect(preStep.bumper.link).toBeNull();
    expect(preStep.bumper.with).toBeNull();
    expect(preStep.bumper.sinceSpawn).toEqual({ ticks: 0, contacts: 0, peakN: 0, impulseNs: 0, touching: false });
  } finally {
    fleet.dispose();
  }
});

test("Clear the drainboard steps stay inside BIPED_STANCE_KEEP_M and loaded precision reset/recovery holds fresh worker readback", () =>
  withWorldWorker(async (world, drain) => {
    // 1. Drainboard clearance step bound: from the trailing edge of the 55 mm arrival circle,
    //    every step (including the final step for sweep.radius = 0.9287 m) stays strictly below 0.25 m.
    const arrivalM = 0.055;
    const bipedStanceKeepM = 0.25;
    for (const radius of [0.30, 0.54, 0.72, 0.9287, 1.10, 1.38]) {
      let advanced = 0;
      let steps = 0;
      while (advanced < radius - 1e-6) {
        const next = nextDrainboardStepM(advanced, radius);
        const jump = next - advanced;
        expect(jump).toBeGreaterThan(0);
        expect(jump + arrivalM).toBeLessThan(bipedStanceKeepM);
        advanced = next;
        steps++;
        expect(steps).toBeLessThan(20);
      }
      expect(advanced).toBeCloseTo(radius, 9);
    }

    // 2. Loaded precision recovery just outside BIPED_STANCE_KEEP_M (0.27 m) and 1-tick stance-reset
    //    pulses keep WorldWorkerFleet.room() === 0 until the worker acknowledges, whereas corridor travel
    //    and unloading restore MAX_IN_FLIGHT = 3 pipelining.
    const fleet = new CommissaryFleetController(undefined, "service");
    fleet.useWorldPhysics(world);
    const id = "optimus-01";
    const robot = fleet.robots.find(r => r.id === id)!;
    fleet.setPayload(id, 2.2173869, [.32, .14, 0], true);

    // 2a. Loaded precision dock perturbed 0.27 m past goal (> 0.25 m keep band, < 0.65 m fresh band):
    //     stance target is null (recovering), yet holdFresh keeps room() === 0 so 2x draws cannot pipeline 3 stale ticks.
    fleet.setTaskPath(id, [[robot.pose.t[0] + 0.27, robot.pose.t[1], 0]], "Clear the drainboard", {
      yaw: robot.yaw_rad, toleranceM: .02, faceDockOnApproach: true,
    });
    fleet.step(OPTICAL_STEP_S, IDLE);
    expect(world.room()).toBe(0);
    await drain(1);

    // 2b. Explicit 1-tick loaded stance reset pulse (stance(id, null, true)) also holds room() === 0.
    world.stance(id, null, true);
    world.step(OPTICAL_STEP_S);
    expect(world.room()).toBe(0);
    await drain(1);

    // 2c. Leaving precision docking for corridor travel restores pipelining (room() === 2 after 1 step).
    fleet.setTaskPath(id, [[robot.pose.t[0] + 1.0, robot.pose.t[1], 0]], "travel");
    fleet.step(OPTICAL_STEP_S, IDLE);
    expect(world.room()).toBe(2);
    await drain();

    // 2d. Unloading even during a precision approach restores pipelining (room() === 2 after 1 step).
    fleet.setPayload(id, 0, [0, 0, 0], false);
    fleet.setTaskPath(id, [[robot.pose.t[0] + 0.27, robot.pose.t[1], 0]], "Clear the drainboard", {
      yaw: robot.yaw_rad, toleranceM: .02, faceDockOnApproach: true,
    });
    fleet.step(OPTICAL_STEP_S, IDLE);
    expect(world.room()).toBe(2);
    await drain();
    expect(world.error).toBeNull();
    expect(world.mergedS + world.droppedS).toBe(0);
  }));

test("urdfJointDamping derives viscous damping from each robot's own URDF limits and refuses missing data", () => {
  const base = worldRobotModels(), spot = spotWorldModel();
  for (const [name, model] of Object.entries({ ...base, spot })) {
    const jointNames = [...model.urdf.matchAll(/<joint\b[^>]*name="([^"]+)"[^>]*type="revolute"/g)].map((m) => m[1]!);
    expect(jointNames.length, name).toBeGreaterThan(10);
    const kd = urdfJointDamping(model.urdf, jointNames);
    expect(kd.length).toBe(6 + jointNames.length);
    for (let i = 0; i < 6; i++) expect(kd[i]).toBe(0);
    for (let k = 0; k < jointNames.length; k++) {
      expect(Number.isFinite(kd[6 + k])).toBe(true);
      expect(kd[6 + k]).toBeGreaterThan(0);
    }
  }
  // Exact spot-checks against Unitree G1's knee (139 N·m / 20 rad/s) and Spot's hip (44.88 N·m / 12 rad/s).
  expect(urdfJointDamping(base.g1!.urdf, ["left_knee_joint"])[6]).toBeCloseTo(139 / 20, 9);
  expect(urdfJointDamping(spot.urdf, ["fore.left.hip"])[6]).toBeCloseTo(44.88 / 12, 9);
  const dynUrdf = `<robot name='t'><joint name='j1' type='revolute'><dynamics damping='3.25'/></joint></robot>`;
  expect(urdfJointDamping(dynUrdf, ["j1"])[6]).toBeCloseTo(3.25, 12);
  const emptyUrdf = `<robot name="t"><joint name="j1" type="revolute"></joint></robot>`;
  expect(() => urdfJointDamping(emptyUrdf, ["j1"])).toThrow("missing positive effort/velocity limits or dynamics damping");
});

test("archetype change restores controller after a fall, and brief interrupted falls do not remove the controller", async () => {
  const b = await bindings();
  const fleet = new WorldFleet(b, worldRobotModels(), null, {
    floorZones: [{ id: "oil", bounds: [-4, -4, 4, 4], mu: 0.05, outer: 0.1, width: 0.1, smooth: false }],
  });
  try {
    const dt = 1 / 30;
    fleet.sync([{ id: "worker-1", archetype: "g1", x: 10, y: 0, yaw: 0 }], []);
    const rawWorld = (fleet as unknown as { world: { body_q: (id: string) => Float64Array } }).world;
    const realBodyQ = rawWorld.body_q.bind(rawWorld);
    let forceFallen = true;
    rawWorld.body_q = (id: string) => {
      const q = Float64Array.from(realBodyQ(id));
      if (forceFallen && id === "worker-1") q[2] = 0.1;
      return q;
    };
    // 0.40 s fallen, 1 upright tick, 0.40 s fallen => 0.80 s cumulative, never 0.50 s continuous.
    for (let i = 0; i < 12; i++) fleet.step(dt);
    expect(fleet.isDamped("worker-1")).toBe(false);
    forceFallen = false;
    fleet.step(dt);
    expect(fleet.isDamped("worker-1")).toBe(false);
    forceFallen = true;
    for (let i = 0; i < 12; i++) fleet.step(dt);
    expect(fleet.isDamped("worker-1")).toBe(false);
    for (let i = 0; i < 6; i++) fleet.step(dt);
    expect(fleet.isDamped("worker-1")).toBe(true);
    rawWorld.body_q = realBodyQ;

    // Swapping archetype at the same id restores a fresh controller that stands and walks.
    fleet.sync([{ id: "worker-1", archetype: "quad-arm", x: 10, y: 0, yaw: 0 }], []);
    expect(fleet.isDamped("worker-1")).toBe(false);
    const s0 = fleet.read("worker-1")!;
    expect(s0.fallen).toBe(false);
    fleet.command("worker-1", 0.3, 0, 0);
    for (let i = 0; i < 60; i++) fleet.step(dt);
    const s1 = fleet.read("worker-1")!;
    expect(s1.fallen).toBe(false);
    expect(fleet.isDamped("worker-1")).toBe(false);
    expect(Math.hypot(s1.station[0] - s0.station[0], s1.station[1] - s0.station[1])).toBeGreaterThan(0.2);
  } finally {
    fleet.dispose();
  }
}, 90_000);

test.each(["optimus", "g1", "quad-arm"] as const)(
  "fallen %s switches to damped joints, lies within 5 cm over 20 s, tolerates post-cutout calls, and walks again after crew restart",
  async (archetype) => {
    const b = await bindings();
    const stances: StanceReading[] = [];
    const fleet = new WorldFleet(
      b,
      worldRobotModels(),
      null,
      {
        floorZones: [{ id: "oil", bounds: [-4, -4, 4, 4], mu: 0.05, outer: 0.1, width: 0.1, smooth: false }],
        torqueReadback: true,
        slipReadback: true,
      },
      undefined,
      (_id, _arch, s) => stances.push(s),
    );
    try {
      fleet.sync([{ id: archetype, archetype, x: 0, y: 0, yaw: 0 }], []);
      const dt = 1 / 30;
      let fellAtS = -1, dampedAtS = -1;
      for (let i = 0; i < 360; i++) {
        fleet.command(archetype, i % 60 < 30 ? 1.0 : -1.0, 0, i % 40 < 20 ? 0.8 : -0.8);
        fleet.step(dt);
        const r = fleet.read(archetype)!;
        if (fellAtS < 0 && r.fallen) fellAtS = i * dt;
        if (fleet.isDamped(archetype)) { dampedAtS = i * dt; break; }
      }
      expect(fellAtS).toBeGreaterThanOrEqual(0);
      expect(fleet.isDamped(archetype)).toBe(true);
      expect(dampedAtS - fellAtS).toBeGreaterThanOrEqual(WORLD_FALLEN_DAMP_S - dt);

      // Post-cutout calls must not call into the removed controller or throw, while read still carries pose, angles, bumper and fallen.
      const beforeCalls = fleet.read(archetype)!;
      expect(beforeCalls.fallen).toBe(true);
      expect(beforeCalls.controller.standing).toBe(false);
      expect(beforeCalls.controller.feet.every((f) => !f.stance && f.fz === 0 && f.plan === null)).toBe(true);
      expect(Object.keys(beforeCalls.angles).length).toBeGreaterThan(10);
      fleet.command(archetype, 0.8, 0.2, 0.5);
      fleet.posture(archetype, { "left.shoulder.pitch": 0.6, "arm.shoulder.pitch": 0.6 });
      fleet.stance(archetype, [1, 1, 0]);
      fleet.payload(archetype, 2.0, 0.1);
      fleet.payload(archetype, 0, 0);
      expect(fleet.diagnostics().robots?.[0]?.[3]).toBe(true);

      // Within 5 s of the switch, the fallen robot lies still: < 5 cm of travel over the next 20 s even under an active walk command.
      for (let i = 0; i < Math.round(5 / dt); i++) fleet.step(dt);
      const r0 = fleet.read(archetype)!;
      expect(r0.fallen).toBe(true);
      let maxDispM = 0;
      for (let i = 0; i < Math.round(20 / dt); i++) {
        fleet.command(archetype, 0.5, 0, 0);
        fleet.step(dt);
        const r = fleet.read(archetype)!;
        maxDispM = Math.max(maxDispM, Math.hypot(r.t[0] - r0.t[0], r.t[1] - r0.t[1]));
      }
      const r1 = fleet.read(archetype)!;
      expect(r1.fallen).toBe(true);
      expect(r1.controller.qpFailures).toBe(beforeCalls.controller.qpFailures);
      expect(r1.controller.stepsTaken).toBe(beforeCalls.controller.stepsTaken);
      expect(stances.length).toBeGreaterThan(0);
      expect(maxDispM).toBeLessThan(0.05);

      // After a crew restart (outside the oil zone), the same robot gets its controller back and stands and walks again.
      fleet.reset();
      fleet.sync([{ id: archetype, archetype, x: 10, y: 0, yaw: 0 }], []);
      expect(fleet.isDamped(archetype)).toBe(false);
      const s0 = fleet.read(archetype)!;
      expect(s0.fallen).toBe(false);
      fleet.command(archetype, 0.3, 0, 0);
      for (let i = 0; i < Math.round(3 / dt); i++) fleet.step(dt);
      const s1 = fleet.read(archetype)!;
      expect(s1.fallen).toBe(false);
      expect(fleet.isDamped(archetype)).toBe(false);
      expect(Math.hypot(s1.station[0] - s0.station[0], s1.station[1] - s0.station[1])).toBeGreaterThan(0.35);
    } finally {
      fleet.dispose();
    }
  },
  180_000,
);

test("Optimus falling next to the kitchen sink worktop with fixture twins settles within 5 cm over 20 s", async () => {
  const b = await bindings();
  const fixtures: FixtureTwinAsset = JSON.parse(
    readFileSync(new URL("../static/kitchen/world/fixture_twins.json", import.meta.url), "utf8"),
  );
  const fleet = new WorldFleet(b, worldRobotModels(), fixtures, {
    floorZones: [{ id: "oil", bounds: [1, 14, 6, 19.5], mu: 0.05, outer: 0.1, width: 0.1, smooth: false }],
  });
  try {
    fleet.sync([{ id: "optimus-01", archetype: "optimus", x: 3.2, y: 16.9, yaw: Math.PI }], []);
    const dt = 1 / 30;
    for (let i = 0; i < 360 && !fleet.isDamped("optimus-01"); i++) {
      fleet.command("optimus-01", i % 60 < 30 ? 1.0 : -1.0, 0, i % 40 < 20 ? 0.6 : -0.6);
      fleet.step(dt);
    }
    expect(fleet.isDamped("optimus-01")).toBe(true);
    for (let i = 0; i < Math.round(5 / dt); i++) fleet.step(dt);
    const r0 = fleet.read("optimus-01")!;
    let maxDispM = 0;
    for (let i = 0; i < Math.round(20 / dt); i++) {
      fleet.command("optimus-01", 0.5, 0, 0);
      fleet.step(dt);
      const r = fleet.read("optimus-01")!;
      maxDispM = Math.max(maxDispM, Math.hypot(r.t[0] - r0.t[0], r.t[1] - r0.t[1]));
    }
    expect(fleet.read("optimus-01")!.fallen).toBe(true);
    expect(maxDispM).toBeLessThan(0.05);
  } finally {
    fleet.dispose();
  }
}, 180_000);
