import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { Box3, Matrix4, Vector3 } from "three";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import { named, roster } from "./figures/archetypes";
import { isMesh, makers, type Body, type V3 } from "./figures/bodies";
import { envelope, frames } from "./figures/envelope";
import { g1, g1Card, g1Legs } from "./figures/g1";
import { G1_JOINTS, G1_LINKS, G1_PACK } from "./figures/g1_model";
import { addPack, meshesFor, meshesReady, meshSolid, solid } from "./figures/three-kit";

const walk = g1(false);
const idle = g1(true);
const PERIOD = walk.cycle!;
const SIDES = ["left", "right"] as const;
const figName = (joint: string) => joint.replace(/_joint$/, "").replace(/_/g, ".");
/** The figures' axis and sign a URDF axis becomes: (x, y, z) is (x, z, −y). */
function figAxis(a: V3) {
  const f = [a[0], a[2], -a[1]];
  const i = f.findIndex((v) => Math.abs(v) > 0.5);
  return { axis: "xyz"[i]!, sign: Math.sign(f[i]!) };
}
const index = (b: Body, name: string) => {
  const i = b.links.findIndex((l) => l.name === name);
  if (i < 0) throw new Error(`no link ${name}`);
  return i;
};
const times = (n: number) => Array.from({ length: n }, (_, k) => (k / n) * PERIOD);

test("the G1 is registered as a named humanoid of 29 joints, last on the stage and in the makers", () => {
  expect(named.at(-1)).toMatchObject({ id: "g1", of: "humanoid", name: "Unitree G1", dof: 29 });
  expect(roster.at(-1)!.id).toBe("g1");
  expect(Object.keys(makers).at(-1)).toBe("g1");
  expect(makers.g1!().links).toHaveLength(walk.links.length);
});

test("every joint is Unitree's: where the URDF puts it, about the URDF's axis, 29 of them actuated", () => {
  const active = walk.links.filter((l) => l.joint !== "free" && l.joint !== "fixed" && !l.passive).map((l) => l.name);
  const count = (re: RegExp) => active.filter((n) => re.test(n)).length;
  expect(count(/\.(hip|knee|ankle)\b/)).toBe(12);
  expect(count(/^waist\./)).toBe(3);
  expect(count(/\.(shoulder|elbow|wrist)\b/)).toBe(14);
  expect(active).toHaveLength(29);
  const revolute = G1_JOINTS.filter((j) => j.type === "revolute");
  expect(revolute.map((j) => figName(j.name)).sort()).toEqual([...active].sort());
  for (const j of revolute) {
    const link = walk.links[index(walk, figName(j.name))]!;
    expect({ joint: j.name, axis: link.joint }).toEqual({ joint: j.name, axis: figAxis(j.axis!).axis as "x" | "y" | "z" });
    const want = [j.xyz[0], j.xyz[2], -j.xyz[1]];
    for (let a = 0; a < 3; a++) expect(Math.abs(link.at[a]! - want[a]!)).toBeLessThan(1e-12);
  }
});

test("it stands 1.32 m tall, as Unitree gives it, and a little lower on its walking knees", () => {
  expect(Math.abs(envelope(idle).height - 1.32)).toBeLessThan(0.005);
  const h = envelope(walk).height;
  expect(h).toBeGreaterThan(1.28);
  expect(h).toBeLessThan(1.32);
});

test("its soles stay flat, never sink into the floor, and the one on the floor stays put", () => {
  for (const b of [walk, idle]) {
    const f = frames(b);
    // pose() draws the body where it stands; it walks forward by its travel.
    const soles = (t: number) => {
      const world = f.pose(t, new Matrix4().makeTranslation(b.travel?.(t).x ?? 0, 0, 0));
      return SIDES.map((s) => {
        const m = world[index(b, `${s}.ankle.roll`)]!;
        return { at: new Vector3(0, -g1Legs.SOLE, 0).applyMatrix4(m), up: new Vector3().setFromMatrixColumn(m, 1) };
      });
    };
    for (const t of times(160)) {
      const now = soles(t);
      const next = soles(t + 1e-3);
      for (const [i, s] of now.entries()) {
        expect(s.up.y).toBeGreaterThan(1 - 1e-9);
        expect(s.at.y).toBeGreaterThan(-1e-9);
        // A sole on the floor is still on it, and has not slid, a millisecond on.
        if (s.at.y < 1e-9 && next[i]!.at.y < 1e-9) expect(s.at.distanceTo(next[i]!.at)).toBeLessThan(1e-7);
      }
      expect(Math.min(...now.map((s) => s.at.y))).toBeLessThan(1e-9);
    }
  }
});

test("every joint stays inside Unitree's limits all the way round the walk", () => {
  for (const b of [walk, idle])
    for (const j of G1_JOINTS.filter((x) => x.type === "revolute")) {
      const link = b.links[index(b, figName(j.name))]!;
      const { sign } = figAxis(j.axis!);
      for (const t of times(80)) {
        const q = link.turn!(t) * sign;
        expect({ joint: j.name, t, inside: q >= j.limit!.lower && q <= j.limit!.upper }).toEqual({ joint: j.name, t, inside: true });
      }
    }
});

test("the legs mirror each other half a cycle apart, and the hands swing clear of the thighs", () => {
  const f = frames(walk);
  const inPelvis = (t: number, name: string) => {
    const world = f.pose(t, new Matrix4());
    return new Vector3().applyMatrix4(world[0]!.clone().invert().multiply(world[index(walk, name)]!));
  };
  for (const t of times(40)) {
    const l = inPelvis(t, "left.ankle.roll");
    const r = inPelvis(t + PERIOD / 2, "right.ankle.roll");
    expect(l.distanceTo(new Vector3(r.x, r.y, -r.z))).toBeLessThan(1e-9);
    for (const s of SIDES) {
      const hand = Math.abs(inPelvis(t, `${s}.hand`).z);
      const thigh = Math.abs(inPelvis(t, `${s}.hip.yaw`).z);
      expect(hand - thigh).toBeGreaterThan(0.06);
    }
  }
});

test("Unitree's meshes decode to the boxes the model gives, and solid() draws them once their pack has loaded", async () => {
  // Other consumers can load the real pack in this process first. Exercise the complete
  // cold-to-warm transition in a fresh module registry in that case.
  if (meshesReady(idle) && process.env.FROB_G1_COLD_TEST !== "1") {
    const child = Bun.spawn([process.execPath, "test", "--test-name-pattern", "Unitree's meshes decode", import.meta.path], {
      env: {...process.env, FROB_G1_COLD_TEST: "1"}, stdout: "inherit", stderr: "inherit",
    });
    expect(await child.exited).toBe(0);
    return;
  }
  const pelvis = G1_LINKS.pelvis!.meshes[0]!;
  const s = meshSolid("g1", "pelvis");
  // Before the pack loads, a mesh is drawn as its box.
  expect(meshesReady(idle)).toBe(false);
  const box = new Box3().setFromBufferAttribute(solid(s, pelvis.size).getAttribute("position") as never);
  for (const [a, k] of (["x", "y", "z"] as const).entries()) expect(Math.abs(box.max[k] - pelvis.size[a]! / 2)).toBeLessThan(1e-6);

  const bin = new Uint8Array(readFileSync(join(import.meta.dir, "..", "static", "figures", "g1.bin")));
  expect(G1_PACK).toBe(`/figures/g1.bin?v=${createHash("sha256").update(bin).digest("hex").slice(0, 10)}`);
  const all = Object.values(G1_LINKS).flatMap((l) => l.meshes);
  expect(all.reduce((n, m) => n + m.vbytes + m.ibytes, 0)).toBe(bin.length);
  await MeshoptDecoder.ready;
  addPack("g1", bin, MeshoptDecoder);
  expect(meshesReady(idle)).toBe(true);
  await meshesFor(walk);

  for (const m of all) {
    const geo = solid(meshSolid("g1", m.file.replace(/\.stl$/i, "")), m.size);
    const pos = geo.getAttribute("position");
    const normal = geo.getAttribute("normal");
    expect({ file: m.file, n: pos.count, uv: geo.getAttribute("uv").count }).toEqual({ file: m.file, n: m.tris * 3, uv: m.tris * 3 });
    const b = new Box3().setFromBufferAttribute(pos as never);
    for (const [a, k] of (["x", "y", "z"] as const).entries()) {
      const tol = 2e-6 + m.size[a]! / 65535;
      expect({ file: m.file, k, lo: Math.abs(b.min[k] + m.size[a]! / 2) < tol, hi: Math.abs(b.max[k] - m.size[a]! / 2) < tol }).toEqual({ file: m.file, k, lo: true, hi: true });
    }
    for (let i = 0; i < normal.count; i++) expect(Math.abs(Math.hypot(normal.getX(i), normal.getY(i), normal.getZ(i)) - 1)).toBeLessThan(1e-4);
  }
}, 30_000);

test("every mesh of the URDF is drawn once, and the depth camera is the head's only lens", () => {
  const parts = idle.links.flatMap((l) => l.parts);
  const drawn = parts.filter((p) => isMesh(p.s)).map((p) => p.s);
  expect(new Set(drawn).size).toBe(drawn.length);
  expect(drawn).toHaveLength(Object.values(G1_LINKS).reduce((n, l) => n + l.meshes.length, 0));
  const lenses = idle.links.flatMap((l) => l.parts.filter((p) => p.m === "lens").map((p) => ({ link: l.name, coarse: p.coarse })));
  expect(lenses).toEqual([{ link: "head", coarse: true }]);
  // The visor's ring of light and its bar, in Unitree's blue.
  expect(idle.links[index(idle, "head")]!.parts.filter((p) => p.m === "led").length).toBeGreaterThan(30);
});

test("the physics card weighs Unitree's links where they stand", () => {
  const mass = Object.values(G1_LINKS).reduce((m, l) => m + l.mass, 0);
  expect(Math.abs(g1Card.massKg - mass)).toBeLessThan(1e-9);
  expect(g1Card.massKg).toBeGreaterThan(33);
  expect(g1Card.massKg).toBeLessThan(36);
  const [x, y, z] = g1Card.centreOfMassM;
  expect(y).toBeGreaterThan(0.6);
  expect(y).toBeLessThan(0.8);
  expect(Math.abs(x)).toBeLessThan(0.05);
  expect(Math.abs(z)).toBeLessThan(1e-3);
  expect(g1Card.inertiaYaw).toBeGreaterThan(0.2);
  expect(g1Card.inertiaYaw).toBeLessThan(1.5);
  const active = walk.links.filter((l) => l.joint !== "free" && l.joint !== "fixed").map((l) => l.name);
  expect(Object.keys(g1Card.joints).sort()).toEqual(active.sort());
  expect(g1Card.joints["left.knee"]).toEqual({ effort: 139, velocity: 20 });
  expect(g1Card.nominalSpeed).toBeCloseTo(walk.speed, 12);
  expect(g1Card.maxSpeed).toBe(2);
});
