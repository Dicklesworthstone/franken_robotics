import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { Vector3 } from "three";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import { ConvexHull } from "three/examples/jsm/math/ConvexHull.js";
import { G1_LINKS } from "./figures/g1_model";
import { g1CollisionHull } from "./g1_collision_hulls";
import { addRobot, readContacts, readLinkPoses, type KitchenWorldHandle } from "./kitchen/frankensim_world";
import { g1Urdf } from "./kitchen/robot_urdf";

test("G1 hulls enclose every decoded mesh vertex within 26 points per link", async () => {
  const pack = readFileSync(new URL("../static/figures/g1.bin", import.meta.url));
  await MeshoptDecoder.ready;
  const robot = g1Urdf();
  expect(robot.urdf).not.toContain("<box ");
  const used = new Set<string>();
  for (const link of Object.values(G1_LINKS)) {
    const xml = robot.urdf.split(`<link name="${link.name}">`)[1]?.split("</link>")[0];
    if (!xml) throw new Error(`G1 URDF missing ${link.name}`);
    const names = [...xml.matchAll(/<mesh filename="([^"]+)"/g)].map((m) => m[1]!);
    expect(names.length, link.name).toBe(link.meshes.length);
    let count = 0;
    for (const [i, mesh] of link.meshes.entries()) {
      const name = names[i]!;
      used.add(name);
      const baked = robot.hulls[name]!;
      count += baked.length;
      const q = new Uint16Array(mesh.verts * 4);
      MeshoptDecoder.decodeVertexBuffer(new Uint8Array(q.buffer), mesh.verts, 8, pack.subarray(mesh.at, mesh.at + mesh.vbytes));
      const pos = new Float32Array(mesh.verts * 3);
      for (let j = 0; j < mesh.verts; j++) for (const a of [0, 1, 2] as const) {
        pos[3 * j + a] = mesh.centre[a] + (q[4 * j + a]! / 65535 - 0.5) * mesh.size[a];
      }
      // Exercise the generator on real inputs too. Its full-resolution bake can differ from a fit to the display mesh.
      const sole = link.name.endsWith("_ankle_roll_link");
      for (const points of [baked, g1CollisionHull(pos, sole)]) {
        expect(points.length, name).toBeLessThanOrEqual(26);
        const hull = new ConvexHull().setFromPoints(points.map((p) => new Vector3(...p)));
        // Reconstruct the faces independently. A box or an inward approximation should each fail this test.
        const volume = hull.faces.reduce((sum, f) => sum + f.area * f.constant / 3, 0);
        expect(volume, name).toBeGreaterThan(0);
        expect(volume, name).toBeLessThan(mesh.size[0] * mesh.size[1] * mesh.size[2]);
        const p = new Vector3();
        let outside = -Infinity;
        for (let j = 0; j < pos.length; j += 3) {
          p.set(pos[j]!, -pos[j + 2]!, pos[j + 1]!);
          for (const face of hull.faces) outside = Math.max(outside, face.normal.dot(p) - face.constant);
        }
        expect(outside, mesh.file).toBeLessThanOrEqual(0);
        if (sole) {
          const floor = Math.min(...points.map((v) => v[2]));
          const tread = points.filter((v) => v[2] === floor);
          expect(tread.length).toBeGreaterThanOrEqual(4);
          expect(tread.length).toBeLessThanOrEqual(6);
        }
      }
    }
    expect(count, link.name).toBeLessThanOrEqual(26);
  }
  expect(used.size).toBe(34);
  expect(used.size).toBe(Object.keys(robot.hulls).length);
});

test("G1 hull generation refuses incomplete or flat input", () => {
  expect(() => g1CollisionHull(new Float32Array([0, 0, 0, 1, 1]), false)).toThrow("finite extents");
  expect(() => g1CollisionHull(new Float32Array([0, 0, 0, 1, 1, 0]), true)).toThrow("finite extents");
});

async function g1World(g: number): Promise<KitchenWorldHandle> {
  const pkg = new URL("../static/kitchen/world/", import.meta.url);
  const b = await import(new URL("frob_kitchen_world.js", pkg).href);
  b.initSync({ module: new WebAssembly.Module(readFileSync(new URL("frob_kitchen_world_bg.wasm", pkg))) });
  return new b.KitchenWorld(0.002, 0, 0, -g);
}

test("the G1 toe clears a probe in the old box corner but contacts it at tread height", async () => {
  for (const height of [0.015, -0.025]) {
    const world = await g1World(9.80665);
    try {
      addRobot(world, "g1", g1Urdf(), 0, 0, 0);
      const foot = "g1/left_ankle_roll_link";
      const [x, y, z] = readLinkPoses(world).get(foot)!;
      // In the initial stance the ankle frame is level. A 6 mm cube above the toe used to hit the box.
      world.add_static_box(0.003, 0.003, 0.003, x + 0.13, y, z + height, 1, 0, 0, 0, 0.8);
      world.step(0.002);
      const index = world.link_names().indexOf(foot);
      const hits = readContacts(world).filter((c) => c.linkA === -1 && c.linkB === index);
      if (height > 0) expect(hits).toHaveLength(0);
      else expect(hits.some((c) => c.distance < 0 && c.force[0] > 0)).toBe(true);
      expect(world.narrowphase_error_count()).toBe(0);
    } finally {
      world.free();
    }
  }
});

test("the shipped G1 stands on four to six contacts per sole and the floor carries its weight", async () => {
  const g = 9.80665;
  const world = await g1World(g);
  try {
    const robot = g1Urdf();
    world.add_floor(0, 0.8);
    addRobot(world, "g1", robot, 0, 0, 0);
    const feet = world.link_names().flatMap((n, i) => n.endsWith("_ankle_roll_link") ? [i] : []);
    expect(feet.length).toBe(2);
    // Same 10 s stiff pose hold and last 2 s force window as world.rs::the_g1_stands_on_flat_feet.
    const start = world.body_q("g1");
    const kp = Float64Array.from({ length: world.body_v("g1").length }, (_, k) => k < 6 ? 0 : 800);
    world.set_joint_targets("g1", start, kp, kp.map((k) => 2 * Math.sqrt(k * 0.3)));
    let peak = 0, low = Infinity, high = 0, force = 0, samples = 0;
    for (let k = 0; k < 5000; k++) {
      world.step(0.002);
      const contacts = readContacts(world);
      for (const foot of feet) {
        const patch = contacts.filter((c) => c.linkA === -1 && c.linkB === foot);
        for (const c of patch) peak = Math.max(peak, -c.distance);
        if (k > 4000) {
          low = Math.min(low, patch.filter((c) => c.force[0] > 0).length);
          high = Math.max(high, patch.length);
          for (const c of patch) force += c.force[0] * c.normal[2];
        }
      }
      if (k > 4000) samples++;
    }
    const end = world.body_q("g1");
    const drift = Math.hypot(end[0]! - start[0]!, end[1]! - start[1]!);
    const ratio = force / samples / (robot.massKg * g);
    console.log(`G1 soles: ${low}–${high} contacts, ${(peak * 1000).toFixed(4)} mm peak penetration, ${(drift * 1000).toFixed(3)} mm drift, ${(ratio * 100).toFixed(3)}% weight`);
    expect(low).toBeGreaterThanOrEqual(4);
    expect(high).toBeLessThanOrEqual(6);
    expect(Math.abs(ratio - 1)).toBeLessThan(0.01);
    expect(drift).toBeLessThan(0.01);
    expect(peak).toBeLessThan(0.001);
    expect(world.narrowphase_error_count()).toBe(0);
  } finally {
    world.free();
  }
}, 60_000);
