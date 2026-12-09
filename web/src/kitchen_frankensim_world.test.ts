import { expect, test } from "bun:test";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { addRobot, readContacts, readControllerState, type KitchenWorldHandle } from "./kitchen/frankensim_world";
import { robotUrdfs } from "./kitchen/robot_urdf";

// The Rust world's tests import these same URDFs, so the two sides check one description of each robot.
// `UPDATE=1 bun test src/kitchen_frankensim_world.test.ts` rewrites them after a figure changes.
const fixtures = new URL("../../apps/kitchen_world_wasm/tests/fixtures/", import.meta.url);

test("each kitchen robot's URDF matches the world crate's fixture", () => {
  for (const r of Object.values(robotUrdfs())) {
    const urdfPath = new URL(`${r.id}.urdf`, fixtures), hullPath = new URL(`${r.id}.hulls.json`, fixtures);
    if (process.env.UPDATE === "1") {
      mkdirSync(fixtures, { recursive: true });
      writeFileSync(urdfPath, r.urdf + "\n");
      writeFileSync(hullPath, JSON.stringify(r.hulls) + "\n");
    }
    expect(readFileSync(urdfPath, "utf8")).toBe(r.urdf + "\n");
    const reference: typeof r.hulls = JSON.parse(readFileSync(hullPath, "utf8"));
    expect(Object.keys(r.hulls).sort()).toEqual(Object.keys(reference).sort());
    for (const [link, vertices] of Object.entries(r.hulls)) {
      const expected = reference[link]!;
      expect(vertices.length, link).toBe(expected.length);
      for (const [i, vertex] of vertices.entries()) {
        const point = expected[i]!;
        expect(point, link).toHaveLength(3);
        expect(vertex, link).toHaveLength(3);
        // Hull coordinates are metres. Rotating the same metre-scale link on arm64 and x86-64
        // can round the last binary64 bit differently, including near a coordinate origin.
        for (const axis of [0, 1, 2] as const) {
          expect(typeof point[axis], link).toBe("number");
          expect(Math.abs(vertex[axis] - point[axis]), `${link} vertex ${i} axis ${axis}`).toBeLessThanOrEqual(Number.EPSILON);
        }
      }
    }
  }
});

test("robot masses: G1 from Unitree's URDF, Optimus from its segments, the quad-arm from its card", () => {
  const r = robotUrdfs();
  expect(r.g1!.massKg).toBeGreaterThan(30);
  expect(r.g1!.massKg).toBeLessThan(40);
  // 63 kg of segments plus 50 g for each link that carries none.
  expect(r.optimus!.massKg).toBeGreaterThan(63);
  expect(r.optimus!.massKg).toBeLessThan(65.5);
  expect(r["quad-arm"]!.massKg).toBeCloseTo(32, 0);
  for (const robot of Object.values(r)) {
    expect(robot.urdf).toContain("<robot");
    expect((robot.urdf.match(/type="revolute"/g) ?? []).length).toBeGreaterThan(6);
    for (const pts of Object.values(robot.hulls)) expect(pts.length).toBeGreaterThanOrEqual(4);
  }
});

// The shipped wasm32 package (web/static/kitchen/world, built from apps/kitchen_world_wasm): the three robots stand
// under a pose hold, and pans of every collider route (a box, a cylinder and a convex hull) rest on a counter.
test("the shipped world package stands the robots and rests props on a counter", async () => {
  const pkg = new URL("../static/kitchen/world/", import.meta.url);
  const b = await import(new URL("frob_kitchen_world.js", pkg).href);
  b.initSync({ module: new WebAssembly.Module(readFileSync(new URL("frob_kitchen_world_bg.wasm", pkg))) });
  const w: KitchenWorldHandle = new b.KitchenWorld(0.002, 0, 0, -9.81);
  w.add_floor(0, 0.9);
  const ids = Object.values(robotUrdfs()).map((r, i) => {
    addRobot(w, r.id, r, i * 1.5, 0, 0);
    const q = w.body_q(r.id), n = w.body_v(r.id).length;
    const kp = Float64Array.from({ length: n }, (_, k) => (k < 6 ? 0 : 800));
    w.set_joint_targets(r.id, q, kp, kp.map((k) => 2 * Math.sqrt(k * 0.3)));
    return r.id;
  });
  w.add_static_box(0.6, 0.3, 0.45, 0, 2, 0.45, 1, 0, 0, 0, 0.5);
  w.add_prop_box("tray", 1.0, 0.12, 0.1, 0.02, -0.35, 2, 1.0, 1, 0, 0, 0, 0.3);
  w.add_prop_cylinder("pan", 1.2, 0.13, 0.03, 0, 2, 1.0, 1, 0, 0, 0, 0.3);
  const bowl: number[] = [];
  for (let k = 0; k < 8; k++) {
    const a = (k / 8) * 2 * Math.PI;
    bowl.push(0.08 * Math.cos(a), 0.08 * Math.sin(a), -0.04, 0.12 * Math.cos(a), 0.12 * Math.sin(a), 0.04);
  }
  w.add_prop_hull("bowl", 0.6, Float64Array.from(bowl), 0.35, 2, 1.0, 1, 0, 0, 0, 0.4);
  const z0 = ids.map((id) => w.body_q(id)[2]!);
  w.step(0.2);
  expect(readContacts(w).length).toBeGreaterThan(0);
  w.step(1.3);
  ids.forEach((id, i) => expect(Math.abs(w.body_q(id)[2]! - z0[i]!)).toBeLessThan(0.005));
  expect(w.body_q("tray")[2]!).toBeCloseTo(0.92, 3);
  expect(w.body_q("pan")[2]!).toBeCloseTo(0.93, 3);
  expect(w.body_q("bowl")[2]!).toBeCloseTo(0.94, 3);
  expect(w.narrowphase_error_count()).toBe(0);
  w.free();
}, 60_000);

// Whole-body control in the shipped package: each robot gets a controller (FrankenSim mass matrix, bias forces and
// dual active-set QP every 4 ms) and stands on its own feet, its base held only by what the floor pushes back.
test("the shipped world package balances the three robots under whole-body control", async () => {
  const pkg = new URL("../static/kitchen/world/", import.meta.url);
  const b = await import(new URL("frob_kitchen_world.js", pkg).href);
  b.initSync({ module: new WebAssembly.Module(readFileSync(new URL("frob_kitchen_world_bg.wasm", pkg))) });
  const w: KitchenWorldHandle = new b.KitchenWorld(0.002, 0, 0, -9.80665);
  w.add_floor(0, 0.8);
  const ids = Object.values(robotUrdfs()).map((r, i) => {
    addRobot(w, r.id, r, i * 1.5, 0, 0);
    w.add_controller(r.id);
    return r.id;
  });
  w.step_controlled(0.5);
  const start = ids.map((id) => Array.from(w.body_q(id).subarray(0, 3)));
  const t0 = performance.now();
  w.step_controlled(2.0);
  const wallPerSimSecond = (performance.now() - t0) / 2000;
  ids.forEach((id, i) => {
    const q = w.body_q(id), s = readControllerState(w, id);
    // Balance on the centre of mass: settled over the support, the DCM on its reference. The base may move a few
    // centimetres as a humanoid bends its knees.
    expect(Math.hypot(s.dcm[0] - s.dcmRef[0], s.dcm[1] - s.dcmRef[1])).toBeLessThan(0.03);
    expect(Math.hypot(s.comVel[0], s.comVel[1])).toBeLessThan(0.01);
    expect(Math.hypot(q[0]! - start[i]![0]!, q[1]! - start[i]![1]!)).toBeLessThan(0.06);
    expect(Math.abs(q[2]! - start[i]![2]!)).toBeLessThan(0.04);
    expect(s.qpFailures).toBe(0);
    expect(s.feet.every((f) => f.stance)).toBe(true);
  });
  console.log(`three controlled robots standing: ${wallPerSimSecond.toFixed(2)} s wall per simulated s (wasm, Bun)`);
  w.free();
}, 120_000);
