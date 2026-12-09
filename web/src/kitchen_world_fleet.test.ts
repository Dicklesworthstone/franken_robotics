import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { Euler, Matrix4, Quaternion, Vector3 } from "three";
import { makers, type Body } from "./figures/bodies";
import { G1_JOINTS } from "./figures/g1_model";
import type { KitchenWorldBindings } from "./kitchen/frankensim_world";
import { BUILTIN_COMMISSARY, CommissaryFleetController } from "./kitchen/lie_fleet";
import { figureJointName, WorldFleet, type WorldRobotReading } from "./kitchen/world_fleet";
import { worldRobotModels } from "./kitchen/world_models";

// The shipped wasm32 package (web/static/kitchen/world, built from apps/kitchen_world_wasm).
async function bindings(): Promise<KitchenWorldBindings> {
  const pkg = new URL("../static/kitchen/world/", import.meta.url);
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
  for (const [i, link] of body.links.entries()) {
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

test("the fleet controller walks the service robots to their waypoints through FrankenSim's world", async () => {
  const b = await bindings();
  const fleet = new CommissaryFleetController(undefined, "service");
  fleet.useWorldPhysics(new WorldFleet(b, worldRobotModels()));
  const goals: Record<string, string> = {
    "optimus-01": "walkin_cooler_apron", "g1-01": "combi_staging_north_entry", "quad-arm-01": "carrier_packout_apron",
  };
  for (const [id, wp] of Object.entries(goals)) fleet.setGoalWaypoint(id, wp);
  const idle = { collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, source: "idle", frame_seq: 0, latency_ms: 0 };
  const goalOf = (id: string) => BUILTIN_COMMISSARY.waypoints.find((w) => w.node === goals[id])!.pos_m;
  let packet = fleet.snapshot();
  const start = new Map(packet.robots.map((r) => [r.id, Math.hypot(r.pose_blender_m.x - goalOf(r.id)[0], r.pose_blender_m.y - goalOf(r.id)[1])]));
  for (let k = 0; k < 360; k++) packet = fleet.step(1 / 30, idle as never);
  for (const r of packet.robots) {
    const left = Math.hypot(r.pose_blender_m.x - goalOf(r.id)[0], r.pose_blender_m.y - goalOf(r.id)[1]);
    const reading = fleet.worldPhysics!.read(r.id)!;
    console.log(`${r.id}: ${start.get(r.id)!.toFixed(2)} m from ${goals[r.id]} -> ${left.toFixed(2)} m in 12 s; ` +
      `${reading.controller.stepsTaken} steps, QP failures ${reading.controller.qpFailures}, fallen ${reading.fallen}`);
    expect(r.joints.physics).toBe("frankensim-world");
    expect(reading.fallen).toBe(false);
    expect(reading.controller.qpFailures).toBe(0);
    // The packet is the world's: its pose and every joint, arms included.
    expect(r.pose_blender_m.x).toBeCloseTo(reading.t[0], 9);
    expect(Object.keys(r.joints.leg_angles_rad ?? {}).length).toBeGreaterThan(12);
    expect(left).toBeLessThan(Math.max(0.6, 0.5 * start.get(r.id)!));
  }
}, 300_000);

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
