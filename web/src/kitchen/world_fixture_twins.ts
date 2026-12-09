/**
 * The kitchen's fixtures as FrankenSim's world holds them: compact solid boxes built from the same contact solids the
 * scene's own contact layer registers from the kitchen's glTF (`SpatialContactWorld.addFixturesFromGltf`): every
 * counter, shelf, stand, appliance body and cold-room panel, where before each fixture stood in the world as one solid
 * bounding box (a shelf with its bays filled, no counters at all).
 *
 * The contact layer's solids are mostly loose triangles (a non-convex CAD mesh is kept as its triangles) with a few
 * thousand convex parts. They are voxelized at `voxelM` (surfaces, and the inside of each convex part), the voxels
 * merged greedily into boxes, and each box then shrunk back onto the geometry inside it, so a flat face lands where the
 * CAD has it rather than on the voxel grid. A sheet thinner than `minThicknessM` is given that thickness about its
 * middle. Boxes wholly above `maxZ` (hoods, ceiling, overhead services) are left out: no robot reaches them.
 */
import { Mesh, Vector3, type Object3D } from "three";
import { ConvexHull } from "three/addons/math/ConvexHull.js";
import { meshSolids } from "./spatial_contacts";

export interface FixtureTwin {
  /** The fixture's id in the scene's contact layer. */
  id: string;
  /** Boxes as `[minX, minY, minZ, maxX, maxY, maxZ]` sextets, kitchen frame (z up) [m]. */
  boxes: number[];
}

export interface FixtureTwinOptions {
  voxelM?: number;
  minThicknessM?: number;
  maxZ?: number;
}

type V3 = readonly [number, number, number];

/** The fixture solids of a glTF root, walked as `SpatialContactWorld.addFixturesFromGltf` walks it. */
export function fixtureSolidsOf(
  root: Object3D,
  options: { exclude?: RegExp; skip?: (node: Object3D) => boolean; fixtureId?: (node: Object3D) => string } = {},
): Map<string, V3[][]> {
  const exclude = options.exclude ?? /floor|pvc_strip/i;
  const skip = (node: Object3D) => exclude.test(node.name) || (options.skip?.(node) ?? false);
  root.updateMatrixWorld(true);
  const out = new Map<string, V3[][]>();
  for (const node of root.children) {
    if (skip(node)) continue;
    const solids: V3[][] = [];
    const walk = (child: Object3D) => {
      if (skip(child)) return;
      if (child instanceof Mesh && !("isSkinnedMesh" in child)) {
        for (const s of meshSolids(child)) if (s.kind === "hull") solids.push(s.points as V3[]);
      }
      for (const c of child.children) walk(c);
    };
    walk(node);
    if (!solids.length) continue;
    const id = options.fixtureId ? options.fixtureId(node) : node.name;
    const list = out.get(id);
    if (list) list.push(...solids);
    else out.set(id, solids);
  }
  return out;
}

const CHUNK = 32;
const SURFACE = 1, INSIDE = 2;

/** Build each fixture's twin. Deterministic: the same solids give the same boxes in the same order. */
export function buildFixtureTwins(fixtures: Map<string, V3[][]>, options: FixtureTwinOptions = {}): FixtureTwin[] {
  const h = options.voxelM ?? 0.01, minT = options.minThicknessM ?? 0.002, maxZ = options.maxZ ?? 2.2;
  const twins: FixtureTwin[] = [];
  for (const id of [...fixtures.keys()].sort()) {
    const boxes = twinOf(fixtures.get(id)!, h, minT, maxZ);
    if (boxes.length) twins.push({ id, boxes });
  }
  return twins;
}

interface Geom {
  /** A triangle (9 numbers) or an axis-aligned box (6 numbers: a flat part ConvexHull could not close). */
  tri?: Float64Array;
  box?: Float64Array;
  lo: V3;
  hi: V3;
}

function twinOf(solids: V3[][], h: number, minT: number, maxZ: number): number[] {
  const geoms: Geom[] = [];
  const insides: { planes: Float64Array; lo: V3; hi: V3 }[] = [];
  for (const pts of solids) {
    if (pts.length === 3) {
      geoms.push(triGeom(pts[0]!, pts[1]!, pts[2]!));
      continue;
    }
    const faces = hullFaces(pts);
    if (!faces) {
      const lo = [0, 1, 2].map((k) => Math.min(...pts.map((p) => p[k]!))) as unknown as V3;
      const hi = [0, 1, 2].map((k) => Math.max(...pts.map((p) => p[k]!))) as unknown as V3;
      geoms.push({ box: Float64Array.of(...lo, ...hi), lo, hi });
      continue;
    }
    for (const t of faces.tris) geoms.push(triGeom(t[0], t[1], t[2]));
    insides.push({ planes: faces.planes, lo: faces.lo, hi: faces.hi });
  }
  // Voxels, chunk by chunk (fixtures span up to the room; most of it is empty).
  const chunks = new Map<string, { at: [number, number, number]; v: Uint8Array; geoms: number[] }>();
  const chunkOf = (cx: number, cy: number, cz: number) => {
    const key = `${cx},${cy},${cz}`;
    let c = chunks.get(key);
    if (!c) {
      c = { at: [cx, cy, cz], v: new Uint8Array(CHUNK * CHUNK * CHUNK), geoms: [] };
      chunks.set(key, c);
    }
    return c;
  };
  const mark = (i: number, j: number, k: number, bit: number) => {
    const c = chunkOf(Math.floor(i / CHUNK), Math.floor(j / CHUNK), Math.floor(k / CHUNK));
    const li = i - c.at[0] * CHUNK, lj = j - c.at[1] * CHUNK, lk = k - c.at[2] * CHUNK;
    c.v[(lk * CHUNK + lj) * CHUNK + li]! |= bit;
  };
  const kTop = Math.floor(maxZ / h) + 1;
  const range = (lo: V3, hi: V3) => [
    [Math.floor(lo[0] / h), Math.floor(hi[0] / h)],
    [Math.floor(lo[1] / h), Math.floor(hi[1] / h)],
    [Math.floor(lo[2] / h), Math.min(kTop, Math.floor(hi[2] / h))],
  ] as const;
  const center = new Float64Array(3), half = [h / 2, h / 2, h / 2] as const;
  geoms.forEach((g, gi) => {
    if (g.lo[2]! > maxZ) return;
    const [[i0, i1], [j0, j1], [k0, k1]] = range(g.lo, g.hi);
    const seen = new Set<object>();
    for (let k = k0; k <= k1; k++) for (let j = j0; j <= j1; j++) for (let i = i0; i <= i1; i++) {
      center[0] = (i + 0.5) * h; center[1] = (j + 0.5) * h; center[2] = (k + 0.5) * h;
      if (g.tri && !triBoxOverlap(center, half, g.tri)) continue;
      mark(i, j, k, SURFACE);
      const c = chunkOf(Math.floor(i / CHUNK), Math.floor(j / CHUNK), Math.floor(k / CHUNK));
      if (!seen.has(c)) {
        seen.add(c);
        c.geoms.push(gi);
      }
    }
  });
  for (const { planes, lo, hi } of insides) {
    if (lo[2]! > maxZ) continue;
    const [[i0, i1], [j0, j1], [k0, k1]] = range(lo, hi);
    for (let k = k0; k <= k1; k++) for (let j = j0; j <= j1; j++) for (let i = i0; i <= i1; i++) {
      // A voxel wholly inside every face plane is inside the part (one crossing a face is marked as surface above).
      const x = (i + 0.5) * h, y = (j + 0.5) * h, z = (k + 0.5) * h;
      let inside = true;
      for (let p = 0; p < planes.length && inside; p += 4) {
        const r = h / 2 * (Math.abs(planes[p]!) + Math.abs(planes[p + 1]!) + Math.abs(planes[p + 2]!));
        if (planes[p]! * x + planes[p + 1]! * y + planes[p + 2]! * z - planes[p + 3]! > -r) inside = false;
      }
      if (inside) mark(i, j, k, INSIDE);
    }
  }
  // Greedy boxes per chunk, each shrunk onto the geometry inside it.
  const out: number[] = [];
  const keys = [...chunks.keys()].sort((a, b) => {
    const pa = a.split(",").map(Number), pb = b.split(",").map(Number);
    return pa[2]! - pb[2]! || pa[1]! - pb[1]! || pa[0]! - pb[0]!;
  });
  const lo = new Float64Array(3), hi = new Float64Array(3), blo = new Float64Array(3), bhi = new Float64Array(3);
  for (const key of keys) {
    const c = chunks.get(key)!, v = c.v, done = new Uint8Array(v.length);
    const at = (i: number, j: number, k: number) => (k * CHUNK + j) * CHUNK + i;
    const free = (i: number, j: number, k: number) => v[at(i, j, k)]! !== 0 && !done[at(i, j, k)];
    for (let k = 0; k < CHUNK; k++) for (let j = 0; j < CHUNK; j++) for (let i = 0; i < CHUNK; i++) {
      if (!free(i, j, k)) continue;
      let i1 = i;
      while (i1 + 1 < CHUNK && free(i1 + 1, j, k)) i1++;
      let j1 = j;
      grow: while (j1 + 1 < CHUNK) {
        for (let x = i; x <= i1; x++) if (!free(x, j1 + 1, k)) break grow;
        j1++;
      }
      let k1 = k;
      growZ: while (k1 + 1 < CHUNK) {
        for (let y = j; y <= j1; y++) for (let x = i; x <= i1; x++) if (!free(x, y, k1 + 1)) break growZ;
        k1++;
      }
      // Interior voxels count whole; geometry counts where it lies inside the box.
      lo.fill(Infinity);
      hi.fill(-Infinity);
      for (let z = k; z <= k1; z++) for (let y = j; y <= j1; y++) for (let x = i; x <= i1; x++) {
        const a = at(x, y, z);
        done[a] = 1;
        if (v[a]! & INSIDE && !(v[a]! & SURFACE)) {
          const g = [x + c.at[0] * CHUNK, y + c.at[1] * CHUNK, z + c.at[2] * CHUNK];
          for (let d = 0; d < 3; d++) {
            lo[d] = Math.min(lo[d]!, g[d]! * h);
            hi[d] = Math.max(hi[d]!, (g[d]! + 1) * h);
          }
        }
      }
      blo[0] = (i + c.at[0] * CHUNK) * h; blo[1] = (j + c.at[1] * CHUNK) * h; blo[2] = (k + c.at[2] * CHUNK) * h;
      bhi[0] = (i1 + 1 + c.at[0] * CHUNK) * h; bhi[1] = (j1 + 1 + c.at[1] * CHUNK) * h; bhi[2] = (k1 + 1 + c.at[2] * CHUNK) * h;
      for (const gi of c.geoms) {
        const g = geoms[gi]!;
        if (g.hi[0]! < blo[0]! || g.lo[0]! > bhi[0]! || g.hi[1]! < blo[1]! || g.lo[1]! > bhi[1]! || g.hi[2]! < blo[2]! || g.lo[2]! > bhi[2]!) continue;
        if (g.box) {
          for (let d = 0; d < 3; d++) {
            const a = Math.max(g.box[d]!, blo[d]!), b = Math.min(g.box[d + 3]!, bhi[d]!);
            if (a > b) break;
            if (d === 2) for (let e = 0; e < 3; e++) {
              lo[e] = Math.min(lo[e]!, Math.max(g.box[e]!, blo[e]!));
              hi[e] = Math.max(hi[e]!, Math.min(g.box[e + 3]!, bhi[e]!));
            }
          }
        } else clipTriangleBounds(g.tri!, blo, bhi, lo, hi);
      }
      if (!(lo[0]! <= hi[0]!)) continue;
      for (let d = 0; d < 3; d++) {
        if (hi[d]! - lo[d]! < minT) {
          const m = (hi[d]! + lo[d]!) / 2;
          lo[d] = m - minT / 2;
          hi[d] = m + minT / 2;
        }
      }
      if (lo[2]! > maxZ) continue;
      // (+ 0: no negative zeros, which JSON cannot keep.)
      for (let d = 0; d < 3; d++) out.push(Math.round(lo[d]! * 1e4) / 1e4 + 0);
      for (let d = 0; d < 3; d++) out.push(Math.round(hi[d]! * 1e4) / 1e4 + 0);
    }
  }
  return mergeSeams(out);
}

/** Join boxes that meet face to face with the same cross-section (a flat face split at chunk seams), until none do. */
function mergeSeams(flat: number[]): number[] {
  let boxes: number[][] = [];
  for (let i = 0; i < flat.length; i += 6) boxes.push(flat.slice(i, i + 6));
  for (let pass = 0, merged = true; merged && pass < 8; pass++) {
    merged = false;
    for (let a = 0; a < 3; a++) {
      const o = [0, 1, 2].filter((d) => d !== a);
      const key = (b: number[], at: number) => `${b[o[0]!]},${b[o[0]! + 3]},${b[o[1]!]},${b[o[1]! + 3]},${at}`;
      boxes.sort((x, y) => x[a]! - y[a]!);
      const ending = new Map<string, number[]>();
      const keep: number[][] = [];
      for (const b of boxes) {
        const prev = ending.get(key(b, b[a]!));
        if (prev) {
          ending.delete(key(prev, prev[a + 3]!));
          prev[a + 3] = b[a + 3]!;
          ending.set(key(prev, prev[a + 3]!), prev);
          merged = true;
          continue;
        }
        keep.push(b);
        ending.set(key(b, b[a + 3]!), b);
      }
      boxes = keep;
    }
  }
  boxes.sort((x, y) => x[2]! - y[2]! || x[1]! - y[1]! || x[0]! - y[0]! || x[5]! - y[5]! || x[4]! - y[4]! || x[3]! - y[3]!);
  return boxes.flat();
}

function triGeom(a: V3, b: V3, c: V3): Geom {
  const tri = Float64Array.of(a[0], a[1], a[2], b[0], b[1], b[2], c[0], c[1], c[2]);
  return {
    tri,
    lo: [Math.min(a[0], b[0], c[0]), Math.min(a[1], b[1], c[1]), Math.min(a[2], b[2], c[2])],
    hi: [Math.max(a[0], b[0], c[0]), Math.max(a[1], b[1], c[1]), Math.max(a[2], b[2], c[2])],
  };
}

const hullVec = new Vector3();
/** The faces of a convex part as triangles, and its face planes (n · p ≤ d inside); null for a flat part. */
function hullFaces(pts: V3[]): { tris: [V3, V3, V3][]; planes: Float64Array; lo: V3; hi: V3 } | null {
  let hull: ConvexHull;
  try {
    hull = new ConvexHull().setFromPoints(pts.map((p) => new Vector3(p[0], p[1], p[2])));
  } catch {
    return null;
  }
  if (!hull.faces.length) return null;
  const tris: [V3, V3, V3][] = [];
  const planes: number[] = [];
  for (const f of hull.faces) {
    const loop: V3[] = [];
    let e = f.edge;
    do {
      const p = e.head().point;
      loop.push([p.x, p.y, p.z]);
      e = e.next;
    } while (e !== f.edge);
    for (let k = 1; k + 1 < loop.length; k++) tris.push([loop[0]!, loop[k]!, loop[k + 1]!]);
    hullVec.copy(f.normal);
    // three's faces: `distanceToPoint(p) = normal · p − constant`, negative inside.
    planes.push(hullVec.x, hullVec.y, hullVec.z, f.constant);
  }
  const lo = [0, 1, 2].map((k) => Math.min(...pts.map((p) => p[k]!))) as unknown as V3;
  const hi = [0, 1, 2].map((k) => Math.max(...pts.map((p) => p[k]!))) as unknown as V3;
  return { tris, planes: Float64Array.from(planes), lo, hi };
}

/** Grow `lo`/`hi` by the part of a triangle inside the box `[blo, bhi]` (Sutherland-Hodgman against its six planes). */
function clipTriangleBounds(t: Float64Array, blo: Float64Array, bhi: Float64Array, lo: Float64Array, hi: Float64Array) {
  let poly: number[][] = [[t[0]!, t[1]!, t[2]!], [t[3]!, t[4]!, t[5]!], [t[6]!, t[7]!, t[8]!]];
  for (let d = 0; d < 3 && poly.length; d++) {
    for (const [bound, sign] of [[blo[d]!, 1], [bhi[d]!, -1]] as const) {
      const next: number[][] = [];
      for (let k = 0; k < poly.length; k++) {
        const p = poly[k]!, q = poly[(k + 1) % poly.length]!;
        const sp = sign * (p[d]! - bound), sq = sign * (q[d]! - bound);
        if (sp >= 0) next.push(p);
        if ((sp >= 0) !== (sq >= 0)) {
          const s = sp / (sp - sq);
          next.push([p[0]! + s * (q[0]! - p[0]!), p[1]! + s * (q[1]! - p[1]!), p[2]! + s * (q[2]! - p[2]!)]);
        }
      }
      poly = next;
      if (!poly.length) break;
    }
  }
  for (const p of poly) for (let d = 0; d < 3; d++) {
    lo[d] = Math.min(lo[d]!, p[d]!);
    hi[d] = Math.max(hi[d]!, p[d]!);
  }
}

/** Tomas Akenine-Möller's triangle/box overlap test (separating axes: the box's, the triangle's normal, nine crosses). */
function triBoxOverlap(c: Float64Array, hb: readonly [number, number, number], t: Float64Array): boolean {
  const v0 = [t[0]! - c[0]!, t[1]! - c[1]!, t[2]! - c[2]!];
  const v1 = [t[3]! - c[0]!, t[4]! - c[1]!, t[5]! - c[2]!];
  const v2 = [t[6]! - c[0]!, t[7]! - c[1]!, t[8]! - c[2]!];
  for (let d = 0; d < 3; d++) {
    const halfExtent = hb[d]!;
    if (Math.min(v0[d]!, v1[d]!, v2[d]!) > halfExtent || Math.max(v0[d]!, v1[d]!, v2[d]!) < -halfExtent) return false;
  }
  const e = [
    [v1[0]! - v0[0]!, v1[1]! - v0[1]!, v1[2]! - v0[2]!],
    [v2[0]! - v1[0]!, v2[1]! - v1[1]!, v2[2]! - v1[2]!],
    [v0[0]! - v2[0]!, v0[1]! - v2[1]!, v0[2]! - v2[2]!],
  ];
  const n = [e[0]![1]! * e[1]![2]! - e[0]![2]! * e[1]![1]!, e[0]![2]! * e[1]![0]! - e[0]![0]! * e[1]![2]!, e[0]![0]! * e[1]![1]! - e[0]![1]! * e[1]![0]!];
  const dn = n[0]! * v0[0]! + n[1]! * v0[1]! + n[2]! * v0[2]!;
  const rn = hb[0] * Math.abs(n[0]!) + hb[1] * Math.abs(n[1]!) + hb[2] * Math.abs(n[2]!);
  if (Math.abs(dn) > rn) return false;
  const vs = [v0, v1, v2];
  for (const ed of e) {
    for (let a = 0; a < 3; a++) {
      // Axis = unit_a × edge.
      const ax = a === 0 ? [0, -ed[2]!, ed[1]!] : a === 1 ? [ed[2]!, 0, -ed[0]!] : [-ed[1]!, ed[0]!, 0];
      let mn = Infinity, mx = -Infinity;
      for (const v of vs) {
        const p = ax[0]! * v[0]! + ax[1]! * v[1]! + ax[2]! * v[2]!;
        mn = Math.min(mn, p);
        mx = Math.max(mx, p);
      }
      const r = hb[0] * Math.abs(ax[0]!) + hb[1] * Math.abs(ax[1]!) + hb[2] * Math.abs(ax[2]!);
      if (mn > r || mx < -r) return false;
    }
  }
  return true;
}

export const _test = { triBoxOverlap, clipTriangleBounds, hullFaces, mergeSeams };
