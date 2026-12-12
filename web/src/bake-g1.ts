/**
 * Bakes the Unitree G1 for the figures from Unitree's own description of it: `g1_29dof_rev_1_0.urdf` and the STL
 * meshes beside it, in robots/g1_description of github.com/unitreerobotics/unitree_ros (BSD-3-Clause).
 *
 *   bun src/bake-g1.ts <g1_description directory> <unitree_ros commit>
 *
 * Every mesh is welded, simplified to within ERROR of its surface, turned into the figures' axes (x forward, y up,
 * z right, from the URDF's x forward, y left, z up), quantized to 16 bits across its own box and compressed with
 * meshoptimizer. It writes
 *   static/figures/g1.bin           the meshes, one after another, fetched by their content hash;
 *   static/figures/g1-LICENSE.txt   Unitree's licence, which travels with them;
 *   src/figures/g1_model.ts         the joints, inertias, mesh locations and link-local collision hulls.
 */
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { MeshoptEncoder, MeshoptSimplifier } from "meshoptimizer";
import { g1CollisionHull } from "./g1_collision_hulls";

type V3 = [number, number, number];
const ROBOT = "g1_29dof_rev_1_0";
/** Meshes not baked: the chest's wordmark, which the robots in Unitree's product photographs do not carry. */
const LEAVE_OUT = new Set(["logo_link.STL"]);
/** How far a simplified surface may stray from Unitree's, in metres. */
const ERROR = 0.0007;

const [dirArg, commitArg] = process.argv.slice(2);
if (!dirArg || !commitArg) throw new Error("usage: bun src/bake-g1.ts <g1_description directory> <unitree_ros commit>");
const [dir, commit] = [dirArg, commitArg];
const web = resolve(import.meta.dir, "..");
// Comments hold a floating base joint and a world link, for MuJoCo; they are not part of the robot.
const urdf = readFileSync(join(dir, `${ROBOT}.urdf`), "utf8").replace(/<!--[\s\S]*?-->/g, "");
await Promise.all([MeshoptSimplifier.ready, MeshoptEncoder.ready]);
// Pruning, which drops loose pieces smaller than ERROR (the heads of tiny screws), is marked experimental.
MeshoptSimplifier.useExperimentalFeatures = true;

/* ---------- The URDF ---------- */

const attr = (tag: string | undefined, name: string) => tag?.match(new RegExp(`\\b${name}="([^"]*)"`))?.[1];
const nums = (s: string | undefined, n = 3) => {
  const v = (s ?? "").trim().split(/\s+/).filter(Boolean).map(Number);
  return (v.length ? v : Array<number>(n).fill(0)) as V3;
};
const tagOf = (body: string, name: string) => body.match(new RegExp(`<${name}\\b[^>]*>`))?.[0];

interface Joint {
  name: string;
  type: string;
  parent: string;
  child: string;
  xyz: V3;
  rpy: V3;
  axis?: V3;
  limit?: { lower: number; upper: number; effort: number; velocity: number };
}
const joints: Joint[] = [];
for (const [, open, body] of urdf.matchAll(/<joint\b([^>]*)>([\s\S]*?)<\/joint>/g)) {
  const origin = tagOf(body!, "origin");
  const axis = tagOf(body!, "axis");
  const limit = tagOf(body!, "limit");
  joints.push({
    name: attr(open, "name")!,
    type: attr(open, "type")!,
    parent: attr(tagOf(body!, "parent"), "link")!,
    child: attr(tagOf(body!, "child"), "link")!,
    xyz: nums(attr(origin, "xyz")),
    rpy: nums(attr(origin, "rpy")),
    axis: axis ? nums(attr(axis, "xyz")) : undefined,
    limit: limit ? { lower: +attr(limit, "lower")!, upper: +attr(limit, "upper")!, effort: +attr(limit, "effort")!, velocity: +attr(limit, "velocity")! } : undefined,
  });
}

interface Visual {
  file: string;
  mat: "alloy" | "graphite";
  xyz: V3;
  rpy: V3;
}
interface Link {
  name: string;
  mass: number;
  com: V3;
  /** ixx, ixy, ixz, iyy, iyz, izz about the centre of mass, in the link's URDF frame. */
  inertia: number[];
  visuals: Visual[];
}
const links: Link[] = [];
for (const [, open, body = ""] of urdf.matchAll(/<link\b([^>]*?)(?:\/>|>([\s\S]*?)<\/link>)/g)) {
  const name = attr(open, "name");
  const inertial = body.match(/<inertial>([\s\S]*?)<\/inertial>/)?.[1];
  const I = inertial ? tagOf(inertial, "inertia") : undefined;
  const visuals: Visual[] = [];
  for (const [, v] of body.matchAll(/<visual>([\s\S]*?)<\/visual>/g)) {
    const file = attr(tagOf(v!, "mesh"), "filename")?.replace(/^.*\//, "");
    if (!file || LEAVE_OUT.has(file)) continue;
    const material = attr(tagOf(v!, "material"), "name");
    const origin = tagOf(v!, "origin");
    visuals.push({ file, mat: material === "dark" ? "graphite" : "alloy", xyz: nums(attr(origin, "xyz")), rpy: nums(attr(origin, "rpy")) });
  }
  links.push({
    name: name!,
    mass: inertial ? +attr(tagOf(inertial, "mass"), "value")! : 0,
    com: nums(attr(inertial ? tagOf(inertial, "origin") : undefined, "xyz")),
    inertia: ["ixx", "ixy", "ixz", "iyy", "iyz", "izz"].map((k) => +(attr(I, k) ?? 0)),
    visuals,
  });
}

/* ---------- The meshes ---------- */

/** A binary STL's triangles, welded where corners coincide, in the figures' axes. */
function readStl(path: string) {
  const buf = readFileSync(path);
  const n = buf.readUInt32LE(80);
  if (buf.length !== 84 + 50 * n) throw new Error(`${path} is not a binary STL`);
  const index = new Map<string, number>();
  const pos: number[] = [];
  const tri = new Uint32Array(n * 3);
  for (let t = 0; t < n; t++)
    for (let k = 0; k < 3; k++) {
      const o = 84 + 50 * t + 12 + 12 * k;
      const [x, y, z] = [buf.readFloatLE(o), buf.readFloatLE(o + 4), buf.readFloatLE(o + 8)];
      const key = `${Math.round(x * 1e7)},${Math.round(y * 1e7)},${Math.round(z * 1e7)}`;
      let i = index.get(key);
      if (i === undefined) {
        i = pos.length / 3;
        index.set(key, i);
        // URDF (x forward, y left, z up) to the figures (x forward, y up, z right): a proper turn, so faces keep
        // their winding.
        pos.push(x, z, -y);
      }
      tri[3 * t + k] = i;
    }
  return { pos: new Float32Array(pos), tri, source: n };
}

interface Baked {
  file: string;
  hull: V3[];
  /** Centre and size of its box, in its link's frame and the figures' axes. */
  centre: V3;
  size: V3;
  verts: number;
  tris: number;
  source: number;
  vertex: Uint8Array;
  index: Uint8Array;
}
function bake(file: string): Baked {
  const { pos, tri, source } = readStl(join(dir, "meshes", file));
  const hull = g1CollisionHull(pos, file.endsWith("_ankle_roll_link.STL"));
  const [simple] = MeshoptSimplifier.simplify(tri, pos, 3, 0, ERROR, ["ErrorAbsolute", "Prune"]);
  const [remap, verts] = MeshoptEncoder.reorderMesh(simple, true, true);
  const p = new Float32Array(verts * 3);
  for (let i = 0; i < remap.length; i++) if (remap[i] !== 0xffffffff) p.set(pos.subarray(3 * i, 3 * i + 3), 3 * remap[i]!);
  const lo: V3 = [Infinity, Infinity, Infinity];
  const hi: V3 = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < verts; i++)
    for (let a = 0; a < 3; a++) {
      lo[a] = Math.min(lo[a]!, p[3 * i + a]!);
      hi[a] = Math.max(hi[a]!, p[3 * i + a]!);
    }
  const size = hi.map((h, a) => h - lo[a]!) as V3;
  // Four 16-bit words a vertex, the last unused, so that a vertex is eight bytes as the codec wants.
  const q = new Uint16Array(verts * 4);
  for (let i = 0; i < verts; i++)
    for (let a = 0; a < 3; a++) q[4 * i + a] = size[a]! > 0 ? Math.round(((p[3 * i + a]! - lo[a]!) / size[a]!) * 65535) : 0;
  return {
    file,
    hull,
    centre: lo.map((l, a) => (l + hi[a]!) / 2) as V3,
    size,
    verts,
    tris: simple.length / 3,
    source,
    vertex: MeshoptEncoder.encodeVertexBuffer(new Uint8Array(q.buffer), verts, 8),
    index: MeshoptEncoder.encodeIndexBuffer(new Uint8Array(simple.buffer, simple.byteOffset, simple.byteLength), simple.length, 4),
  };
}

// The links form one tree: every link but the root is the child of exactly one joint, and every joint joins two links.
const named = new Set(links.map((l) => l.name));
const children = joints.map((j) => j.child);
if (joints.length !== links.length - 1 || new Set(children).size !== joints.length || joints.some((j) => !named.has(j.parent) || !named.has(j.child)))
  throw new Error(`${ROBOT}: ${links.length} links and ${joints.length} joints do not form a tree`);

const baked = new Map<string, Baked>();
for (const link of links) for (const v of link.visuals) if (!baked.has(v.file)) baked.set(v.file, bake(v.file));

/* ---------- Output ---------- */

const chunks: Uint8Array[] = [];
let offset = 0;
const placed = new Map<string, { at: number }>();
for (const [file, b] of baked) {
  placed.set(file, { at: offset });
  chunks.push(b.vertex, b.index);
  offset += b.vertex.length + b.index.length;
}
const bin = new Uint8Array(offset);
let o = 0;
for (const c of chunks) {
  bin.set(c, o);
  o += c.length;
}
const hash = createHash("sha256").update(bin).digest("hex").slice(0, 10);
const figures = join(web, "static", "figures");
mkdirSync(figures, { recursive: true });
writeFileSync(join(figures, "g1.bin"), bin);
writeFileSync(join(figures, "g1-LICENSE.txt"), `The Unitree G1 meshes in g1.bin are simplified from robots/g1_description of\nhttps://github.com/unitreerobotics/unitree_ros at ${commit}, under this licence:\n\n${readFileSync(join(dir, "..", "..", "LICENSE"), "utf8")}`);

const r = (v: number) => +v.toPrecision(12);
const v3 = (v: readonly number[]) => `[${v.map(r).join(", ")}]`;
/** To the micrometre: the boxes' centres and sizes need no more. */
const micron = (v: number) => Math.round(v * 1e6) / 1e6;
const lines: string[] = [];
lines.push(
  `// Generated by src/bake-g1.ts from Unitree's ${ROBOT}.urdf, unitreerobotics/unitree_ros at ${commit.slice(0, 12)}`,
  "// (BSD-3-Clause; static/figures/g1-LICENSE.txt). Do not edit: bake again.",
  "",
  'import type { V3 } from "./bodies";',
  "",
  "/** A joint as the URDF gives it: its frame from its parent's in metres and roll-pitch-yaw radians, x forward, y left, z up. */",
  "export interface G1Joint {",
  "  name: string;",
  '  type: "revolute" | "fixed";',
  "  parent: string;",
  "  child: string;",
  "  xyz: V3;",
  "  rpy: V3;",
  "  axis?: V3;",
  "  /** Radians, N·m and rad/s. */",
  "  limit?: { lower: number; upper: number; effort: number; velocity: number };",
  "}",
  "/** A mesh of a link, baked: its box in the link's frame in the figures' axes (x forward, y up, z right), and its bytes. */",
  "export interface G1Mesh {",
  "  file: string;",
  '  mat: "alloy" | "graphite";',
  "  centre: V3;",
  "  size: V3;",
  "  verts: number;",
  "  tris: number;",
  "  /** Where its vertices start in the pack, and how many bytes they and then its triangles take. */",
  "  at: number;",
  "  vbytes: number;",
  "  ibytes: number;",
  "}",
  "export interface G1Link {",
  "  name: string;",
  "  mass: number;",
  "  /** Centre of mass, and inertia about it (ixx, ixy, ixz, iyy, iyz, izz), in the link's URDF frame. */",
  "  com: V3;",
  "  inertia: [number, number, number, number, number, number];",
  "  meshes: G1Mesh[];",
  "}",
  "",
  `export const G1_SOURCE = "https://github.com/unitreerobotics/unitree_ros/tree/${commit}/robots/g1_description/${ROBOT}.urdf";`,
  `/** The meshes, ${(bin.length / 1024).toFixed(0)} KiB. */`,
  `export const G1_PACK = "/figures/g1.bin?v=${hash}";`,
  "",
  "export const G1_JOINTS: G1Joint[] = [",
  ...joints.map(
    (j) =>
      `  { name: "${j.name}", type: "${j.type}", parent: "${j.parent}", child: "${j.child}", xyz: ${v3(j.xyz)}, rpy: ${v3(j.rpy)}` +
      (j.axis ? `, axis: ${v3(j.axis)}` : "") +
      (j.limit ? `, limit: { lower: ${r(j.limit.lower)}, upper: ${r(j.limit.upper)}, effort: ${r(j.limit.effort)}, velocity: ${r(j.limit.velocity)} }` : "") +
      " },",
  ),
  "];",
  "",
  "export const G1_LINKS: Record<string, G1Link> = {",
);
for (const l of links) {
  const meshes = l.visuals.map((v) => {
    if (v.xyz.some(Boolean) || v.rpy.some(Boolean)) throw new Error(`${l.name}: a visual away from its link's origin is not baked`);
    const b = baked.get(v.file);
    const at = placed.get(v.file)?.at;
    if (!b || at === undefined) throw new Error(`${l.name}: missing mesh ${v.file} in G1 pack`);
    return `{ file: "${b.file}", mat: "${v.mat}", centre: ${v3(b.centre.map(micron))}, size: ${v3(b.size.map(micron))}, verts: ${b.verts}, tris: ${b.tris}, at: ${at}, vbytes: ${b.vertex.length}, ibytes: ${b.index.length} }`;
  });
  lines.push(`  ${l.name}: { name: "${l.name}", mass: ${r(l.mass)}, com: ${v3(l.com)}, inertia: ${v3(l.inertia)}, meshes: [${meshes.join(", ")}] },`);
}
lines.push("};", "", "/** Convex collision vertices from the full STLs in link-local URDF axes, before visual simplification. */",
  "export const G1_HULLS: Record<string, V3[]> = {");
for (const [file, b] of baked) lines.push(`  "${file}": ${JSON.stringify(b.hull)},`);
lines.push("};", "");
writeFileSync(join(web, "src", "figures", "g1_model.ts"), lines.join("\n"));

let tris = 0;
let source = 0;
for (const b of baked.values()) {
  tris += b.tris;
  source += b.source;
  console.log(`${b.file.padEnd(34)} ${String(b.source).padStart(7)} → ${String(b.tris).padStart(6)} triangles, ${((b.vertex.length + b.index.length) / 1024).toFixed(1)} KiB`);
}
console.log(`${baked.size} meshes: ${source} → ${tris} triangles, ${(bin.length / 1024).toFixed(0)} KiB in g1.bin, ${hash}`);
