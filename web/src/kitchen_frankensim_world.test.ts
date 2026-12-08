import { expect, test } from "bun:test";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { robotUrdfs } from "./kitchen/robot_urdf";

// The Rust world's tests import these same URDFs, so the two sides check one description of each robot.
// `UPDATE=1 bun test src/kitchen_frankensim_world.test.ts` rewrites them after a figure changes.
const fixtures = new URL("../../apps/kitchen_world_wasm/tests/fixtures/", import.meta.url);

test("each kitchen robot's URDF matches the world crate's fixture", () => {
  mkdirSync(fixtures, { recursive: true });
  for (const r of Object.values(robotUrdfs())) {
    const urdfPath = new URL(`${r.id}.urdf`, fixtures), hullPath = new URL(`${r.id}.hulls.json`, fixtures);
    const hulls = JSON.stringify(r.hulls);
    if (process.env.UPDATE || !existsSync(urdfPath)) {
      writeFileSync(urdfPath, r.urdf + "\n");
      writeFileSync(hullPath, hulls + "\n");
    }
    expect(readFileSync(urdfPath, "utf8")).toBe(r.urdf + "\n");
    expect(readFileSync(hullPath, "utf8")).toBe(hulls + "\n");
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
