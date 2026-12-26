/**
 * Coplanar-surface audit: finds pairs of surfaces whose triangles are parallel, overlap and lie close enough
 * that a camera's depth buffer cannot keep them apart, and says which of them can show on screen.
 *
 * Pure geometry and render rules, no three.js: the driver (`tools/kitchen_demo/coplanar_audit.ts`) extracts
 * world-space triangles and render metadata from the running kitchen and hands them here.
 *
 * **When can two surfaces fight?** Take two parallel faces a world distance `d` apart, seen by a perspective
 * camera with near plane `n`, vertical field of view `fov`, `H` device pixels tall and a 24-bit depth buffer, at
 * distance `z`. Two errors decide which face wins a pixel:
 * - Depth quantisation. A unit of depth is `δ(z) = z² / (n · 2²⁴)` metres at distance `z`, and each face's
 *   depth rounds independently, so the two disagree by up to two units (`QUANT_UNITS`).
 * - Vertex snapping. The rasteriser snaps each vertex to a subpixel grid (8 bits on D3D11- and Metal-class
 *   GPUs; `SUBPIXEL_BITS`), which tilts each triangle's depth plane. Seen at angle θ from its normal, a face's
 *   depth changes `p(z) · tan θ` per pixel (`p(z) = 2 z tan(fov/2) / H` is a pixel's size at `z`), so snapping
 *   moves it by up to `p · tan θ / 2^bits`. Along the view ray the two faces are `d / cos θ` apart, so the
 *   snapping term needs `d > p · sin θ / 2^bits`, at most `p / 2^bits` at grazing angles.
 *
 * So a pair is safe for that camera at distance `z` when `d ≥ 2 δ(z) + p(z) / 2^bits`. Both terms grow with
 * `z`, so the test is made at the farthest distance at which the overlap still covers a pixel
 * (`z_vis = min(z_max, L · H / (2 tan(fov/2)))`, `L` the square root of the overlap's area): beyond it the
 * fight is smaller than a pixel. `z_max` is the farthest the camera's own placement lets it be from the pair.
 *
 * A polygon offset moves a face by `units` depth units and `factor` times its depth slope: units cover the
 * quantisation term, and a factor of at least `2^-bits` covers the snapping term at every angle.
 */

/** three.js side: 0 front, 1 back, 2 double. */
export type Side = 0 | 1 | 2;

export interface SurfaceMeta {
  /** Scene path of the mesh (and material group or instance). */
  path: string;
  /** Who builds it: fixture, robot, staff, meal, guide, props, hazard or other. */
  owner: string;
  side: Side;
  transparent: boolean;
  depthWrite: boolean;
  depthTest: boolean;
  /** Polygon offset factor and units, 0 when off. */
  offsetFactor: number;
  offsetUnits: number;
  /** three.js layer mask of the mesh. */
  layers: number;
  /** Material identity: two surfaces with equal `look` and no texture show the same colour where they fight. */
  look: string;
  textured: boolean;
  /** The mesh is a closed, consistently wound, outward solid (so a point can be inside it). */
  closed: boolean;
}

export interface CameraSpec {
  name: string;
  near: number;
  fovDeg: number;
  /** Device pixels across the vertical field of view. */
  heightPx: number;
  /** Layer mask the camera renders. */
  layers: number;
  /** Farthest distance from the camera to anything it can show [m]. */
  maxDistanceM: number;
  /**
   * Farthest distance from which it can look at a face that faces down [m]. A viewer below a face is inside the
   * room (an orbiting camera cannot go below the horizon), so this is at most the room's diagonal.
   */
  maxUpwardDistanceM?: number;
  /**
   * Lowest height the camera reaches above the floor [m]. A face that looks down can only be seen from below it, so
   * a face lower than this, looking down, is out of the camera's sight.
   */
  minHeightM?: number;
  /**
   * Depth buffer: `standard` 24-bit perspective depth, `log` three.js's logarithmic depth (written per fragment),
   * `reversed` reversed-Z into a 32-bit float buffer. Default `standard`.
   */
  depth?: "standard" | "log" | "reversed";
  /** Far plane [m]; needed for `log`. */
  far?: number;
  /**
   * A near plane that grows with the orbit distance: `near = max(near, nearScale · (z − nearScaleOffsetM))` for a
   * point at `z` (the orbit distance is at least the point's distance less the room's reach). 0 = fixed near plane.
   */
  nearScale?: number;
  nearScaleOffsetM?: number;
}

/** Depth units by which two independently rounded depths can disagree. */
export const QUANT_UNITS = 2;
/** Subpixel precision of vertex snapping on D3D11- and Metal-class GPUs. */
export const SUBPIXEL_BITS = 8;
const DEPTH_STEPS = 2 ** 24;

/** One depth unit at distance `z` [m]. */
export function depthUnitM(cam: CameraSpec, z: number) {
  switch (cam.depth ?? "standard") {
    case "log":
      // three.js: depth = log2(1 + z) / log2(far + 1), so dz = (1 + z) ln(far + 1) / 2^24.
      return ((1 + z) * Math.log((cam.far ?? 100) + 1)) / DEPTH_STEPS;
    case "reversed":
      // Reversed-Z float depth: depth = near / z, spaced by its 23-bit mantissa, so dz = z / 2^23.
      return z / 2 ** 23;
    default: {
      const near = Math.max(cam.near, (cam.nearScale ?? 0) * (z - (cam.nearScaleOffsetM ?? 0)));
      return (z * z) / (near * DEPTH_STEPS);
    }
  }
}

/** Size of one pixel at distance `z` [m]. */
export function pixelM(cam: CameraSpec, z: number) {
  return (2 * z * Math.tan((cam.fovDeg * Math.PI) / 360)) / cam.heightPx;
}

/**
 * Farthest distance at which an overlap of `areaM2` still covers a pixel, within the camera's reach; `upward` when
 * the faces can only be seen from below.
 */
export function visibleDistanceM(cam: CameraSpec, areaM2: number, upward = false) {
  const side = Math.sqrt(Math.max(areaM2, 0));
  const reach = upward ? Math.min(cam.maxDistanceM, cam.maxUpwardDistanceM ?? cam.maxDistanceM) : cam.maxDistanceM;
  return Math.min(reach, (side * cam.heightPx) / (2 * Math.tan((cam.fovDeg * Math.PI) / 360)));
}

/** Separation two faces need at distance `z` so that `cam` always draws the nearer one [m]. */
export function requiredSeparationM(cam: CameraSpec, z: number) {
  return QUANT_UNITS * depthUnitM(cam, z) + pixelM(cam, z) / 2 ** SUBPIXEL_BITS;
}

export interface PlanePairOptions {
  /** Largest gap between the faces that is considered [m]. */
  maxSeparationM: number;
  /** Largest angle between the faces [deg]. */
  maxAngleDeg: number;
  /** Smallest overlap per triangle pair counted [m²]. */
  minAreaM2: number;
  /** Spatial cell size [m]. */
  cellM?: number;
}

export interface PlanePair {
  a: number;
  b: number;
  /** The faces look the same way (stacked) rather than at each other (touching). */
  sameFacing: boolean;
  /** Unit normal of surface `a`'s overlapping faces, as authored (the way they face). */
  facingA: [number, number, number];
  /** Smallest and largest gap between the faces over the overlap [m]. */
  minSeparationM: number;
  maxSeparationM: number;
  /** Overlap area [m²]. */
  areaM2: number;
  /** Area-weighted centre of the overlap [m]. */
  at: [number, number, number];
  /** Triangle pairs that overlap. */
  triangles: number;
  /** For stacked faces, the surface whose face lies farther along their facing (the one in front). */
  outer: number;
}

/**
 * Pairs of surfaces whose triangles are parallel within `maxAngleDeg`, overlap with positive area and lie within
 * `maxSeparationM` of each other where they overlap. `positions` holds 9 world coordinates per triangle;
 * `surface[t]` is triangle `t`'s surface. Gaps are measured where the triangles are, not from the origin.
 */
export function findPlanePairs(
  positions: ArrayLike<number>,
  surface: ArrayLike<number>,
  options: PlanePairOptions,
): PlanePair[] {
  const count = surface.length;
  const cell = options.cellM ?? 0.5;
  const cosTol = Math.cos((options.maxAngleDeg * Math.PI) / 180);
  const sinTol = Math.sin((options.maxAngleDeg * Math.PI) / 180);
  // Unit normals (as authored and canonical), plane offsets and bounds per triangle.
  const normal = new Float64Array(count * 3), canon = new Float64Array(count * 3), flipped = new Uint8Array(count);
  const offset = new Float64Array(count), lo = new Float64Array(count * 3), hi = new Float64Array(count * 3);
  const valid = new Uint8Array(count);
  for (let t = 0; t < count; t++) {
    const o = t * 9;
    const ax = positions[o + 3]! - positions[o]!, ay = positions[o + 4]! - positions[o + 1]!, az = positions[o + 5]! - positions[o + 2]!;
    const bx = positions[o + 6]! - positions[o]!, by = positions[o + 7]! - positions[o + 1]!, bz = positions[o + 8]! - positions[o + 2]!;
    let nx = ay * bz - az * by, ny = az * bx - ax * bz, nz = ax * by - ay * bx;
    const len = Math.hypot(nx, ny, nz);
    if (!(len > 2 * options.minAreaM2)) continue;
    nx /= len; ny /= len; nz /= len;
    normal[t * 3] = nx; normal[t * 3 + 1] = ny; normal[t * 3 + 2] = nz;
    const big = Math.abs(nx) >= Math.abs(ny) && Math.abs(nx) >= Math.abs(nz) ? nx : Math.abs(ny) >= Math.abs(nz) ? ny : nz;
    const f = big < 0 ? -1 : 1;
    flipped[t] = big < 0 ? 1 : 0;
    canon[t * 3] = f * nx; canon[t * 3 + 1] = f * ny; canon[t * 3 + 2] = f * nz;
    offset[t] = f * (nx * positions[o]! + ny * positions[o + 1]! + nz * positions[o + 2]!);
    for (let k = 0; k < 3; k++) {
      const v0 = positions[o + k]!, v1 = positions[o + 3 + k]!, v2 = positions[o + 6 + k]!;
      lo[t * 3 + k] = Math.min(v0, v1, v2) - options.maxSeparationM;
      hi[t * 3 + k] = Math.max(v0, v1, v2) + options.maxSeparationM;
    }
    valid[t] = 1;
  }
  // Buckets: a spatial cell, a normal cell and a plane-offset bin measured from the spatial cell's centre.
  // Each triangle enters every bucket its tolerance box touches (normal within the angle, offset within the
  // bin's half width), so two triangles within tolerance always share the bucket of the lower-indexed one's own
  // cells, where the pair is taken once.
  const normalCell = 2 * Math.sin((options.maxAngleDeg * Math.PI) / 180) + 1e-6;
  const normalHalf = normalCell / 2;
  // Within one spatial cell the offsets of two faces at most `maxAngle` apart differ by their gap plus the tilt
  // over the cell's diagonal.
  const binHalf = options.maxSeparationM + cell * Math.sqrt(3) * sinTol + 1e-6;
  const bin = 2 * binHalf;
  const buckets = new Map<string, number[]>();
  const own = new Map<number, string[]>();
  const cellCentre = (i: number) => (i + 0.5) * cell;
  for (let t = 0; t < count; t++) {
    if (!valid[t]) continue;
    const c0 = [Math.floor(lo[t * 3]! / cell), Math.floor(lo[t * 3 + 1]! / cell), Math.floor(lo[t * 3 + 2]! / cell)];
    const c1 = [Math.floor(hi[t * 3]! / cell), Math.floor(hi[t * 3 + 1]! / cell), Math.floor(hi[t * 3 + 2]! / cell)];
    const n = [canon[t * 3]!, canon[t * 3 + 1]!, canon[t * 3 + 2]!];
    const absSorted = [Math.abs(n[0]!), Math.abs(n[1]!), Math.abs(n[2]!)].sort((u, v) => v - u);
    // Near a sign-flip seam (e.g. 45° diagonal with opposite-sign components), an adjacent normal within
    // maxAngleDeg can canonicalize to the antipodal hemisphere. Also bucket (-n, -offset) without adding it to `own`.
    const nearSignSeam = absSorted[0]! - absSorted[1]! <= 2 * normalHalf + 1e-6 || absSorted[0]! <= normalHalf + 1e-6;
    const keys: string[] = [];
    const insertOrientation = (nx: number, ny: number, nz: number, off: number, isOwn: boolean) => {
      const nLo = [Math.floor((nx - normalHalf) / normalCell), Math.floor((ny - normalHalf) / normalCell), Math.floor((nz - normalHalf) / normalCell)];
      const nHi = [Math.floor((nx + normalHalf) / normalCell), Math.floor((ny + normalHalf) / normalCell), Math.floor((nz + normalHalf) / normalCell)];
      const nOwn = [Math.floor(nx / normalCell), Math.floor(ny / normalCell), Math.floor(nz / normalCell)];
      for (let x = c0[0]!; x <= c1[0]!; x++) for (let y = c0[1]!; y <= c1[1]!; y++) for (let z = c0[2]!; z <= c1[2]!; z++) {
        // Signed distance of the triangle's plane from the spatial cell's centre, along this normal.
        const d = off - (nx * cellCentre(x) + ny * cellCentre(y) + nz * cellCentre(z));
        const dLo = Math.floor((d - binHalf) / bin), dHi = Math.floor((d + binHalf) / bin), dOwn = Math.floor(d / bin);
        for (let i = nLo[0]!; i <= nHi[0]!; i++) for (let j = nLo[1]!; j <= nHi[1]!; j++) for (let k = nLo[2]!; k <= nHi[2]!; k++) {
          for (let b = dLo; b <= dHi; b++) {
            const key = `${x},${y},${z}|${i},${j},${k}|${b}`;
            let list = buckets.get(key);
            if (!list) buckets.set(key, (list = []));
            if (list[list.length - 1] !== t) list.push(t);
            if (isOwn && i === nOwn[0] && j === nOwn[1] && k === nOwn[2] && b === dOwn) keys.push(key);
          }
        }
      }
    };
    insertOrientation(n[0]!, n[1]!, n[2]!, offset[t]!, true);
    if (nearSignSeam) insertOrientation(-n[0]!, -n[1]!, -n[2]!, -offset[t]!, false);
    own.set(t, keys);
  }
  const pairs = new Map<string, PlanePair>();
  const triA = new Float64Array(6), triB = new Float64Array(6);
  for (const [key, list] of buckets) {
    if (list.length < 2) continue;
    const [spatial] = key.split("|");
    const [sx, sy, sz] = spatial!.split(",").map(Number) as [number, number, number];
    list.sort((p, q) => lo[p * 3]! - lo[q * 3]!);
    for (let x = 0; x < list.length; x++) {
      const A = list[x]!;
      for (let y = x + 1; y < list.length; y++) {
        const C = list[y]!;
        if (lo[C * 3]! > hi[A * 3]!) break;
        if (surface[A] === surface[C]) continue;
        const [P, Q] = A < C ? [A, C] : [C, A];
        // Take the pair once: in the lower-indexed triangle's own normal and offset cells...
        if (!own.get(P)!.includes(key)) continue;
        // ...and in the spatial cell holding the low corner of the two bounds' intersection.
        let inside = true, cx = 0, cy = 0, cz = 0;
        for (let k = 0; k < 3; k++) {
          const l = Math.max(lo[P * 3 + k]!, lo[Q * 3 + k]!), h = Math.min(hi[P * 3 + k]!, hi[Q * 3 + k]!);
          if (l > h) { inside = false; break; }
          const c = Math.floor(l / cell);
          if (k === 0) cx = c; else if (k === 1) cy = c; else cz = c;
        }
        if (!inside || cx !== sx || cy !== sy || cz !== sz) continue;
        const dot = canon[P * 3]! * canon[Q * 3]! + canon[P * 3 + 1]! * canon[Q * 3 + 1]! + canon[P * 3 + 2]! * canon[Q * 3 + 2]!;
        if (Math.abs(dot) < cosTol) continue;
        const align = dot < 0 ? -1 : 1;
        const overlap = overlapOnPlane(positions, P, Q, canon, triA, triB);
        if (!overlap || overlap.area < options.minAreaM2) continue;
        // The gap at each corner of the overlap: distance from the point on P's plane to Q's plane.
        let minSep = Infinity, maxSep = 0;
        const qo = Q * 9;
        for (const pt of overlap.points) {
          const g = Math.abs(
            canon[Q * 3]! * (pt[0] - positions[qo]!) + canon[Q * 3 + 1]! * (pt[1] - positions[qo + 1]!) +
              canon[Q * 3 + 2]! * (pt[2] - positions[qo + 2]!),
          );
          minSep = Math.min(minSep, g);
          maxSep = Math.max(maxSep, g);
        }
        if (minSep > options.maxSeparationM) continue;
        const sa = surface[P]!, sb = surface[Q]!;
        const authoredDot = normal[P * 3]! * normal[Q * 3]! + normal[P * 3 + 1]! * normal[Q * 3 + 1]! + normal[P * 3 + 2]! * normal[Q * 3 + 2]!;
        const sameFacing = authoredDot >= 0;
        // Q's plane relative to the overlap on P's, along P's authored facing: positive means Q is in front.
        const facingSign = (flipped[P] ? -1 : 1) * align;
        const ahead = facingSign * (canon[Q * 3]! * (overlap.centroid[0] - positions[qo]!) +
          canon[Q * 3 + 1]! * (overlap.centroid[1] - positions[qo + 1]!) + canon[Q * 3 + 2]! * (overlap.centroid[2] - positions[qo + 2]!));
        const outer = ahead < 0 ? surface[Q]! : surface[P]!;
        const [s1, s2, first] = sa < sb ? [sa, sb, P] : [sb, sa, Q];
        const k = `${s1}:${s2}:${sameFacing ? "same" : "opposite"}`;
        const prev = pairs.get(k);
        const c = overlap.centroid;
        if (prev) {
          const w = prev.areaM2 + overlap.area;
          for (let i = 0; i < 3; i++) prev.at[i] = (prev.at[i]! * prev.areaM2 + c[i]! * overlap.area) / w;
          prev.areaM2 = w;
          prev.minSeparationM = Math.min(prev.minSeparationM, minSep);
          prev.maxSeparationM = Math.max(prev.maxSeparationM, maxSep);
          prev.triangles++;
        } else {
          pairs.set(k, {
            a: s1, b: s2, sameFacing,
            facingA: [normal[first * 3]!, normal[first * 3 + 1]!, normal[first * 3 + 2]!],
            minSeparationM: minSep, maxSeparationM: maxSep, areaM2: overlap.area, at: [c[0], c[1], c[2]], triangles: 1,
            outer,
          });
        }
      }
    }
  }
  return [...pairs.values()];
}

/** The overlap of triangles P and Q projected onto P's plane: its area, centroid and corners (on P's plane). */
function overlapOnPlane(
  positions: ArrayLike<number>,
  P: number,
  Q: number,
  canon: Float64Array,
  triA: Float64Array,
  triB: Float64Array,
): { area: number; centroid: [number, number, number]; points: [number, number, number][] } | null {
  const nx = canon[P * 3]!, ny = canon[P * 3 + 1]!, nz = canon[P * 3 + 2]!;
  // An orthonormal basis (u, w) of P's plane.
  const ax = Math.abs(nx) < 0.9 ? 1 : 0, ay = ax ? 0 : 1;
  let ux = ny * 0 - nz * ay, uy = nz * ax - nx * 0, uz = nx * ay - ny * ax;
  const ul = Math.hypot(ux, uy, uz);
  ux /= ul; uy /= ul; uz /= ul;
  const wx = ny * uz - nz * uy, wy = nz * ux - nx * uz, wz = nx * uy - ny * ux;
  const po = P * 9, qo = Q * 9;
  for (let c = 0; c < 3; c++) {
    const px = positions[po + 3 * c]!, py = positions[po + 3 * c + 1]!, pz = positions[po + 3 * c + 2]!;
    triA[2 * c] = ux * px + uy * py + uz * pz;
    triA[2 * c + 1] = wx * px + wy * py + wz * pz;
    const qx = positions[qo + 3 * c]!, qy = positions[qo + 3 * c + 1]!, qz = positions[qo + 3 * c + 2]!;
    triB[2 * c] = ux * qx + uy * qy + uz * qz;
    triB[2 * c + 1] = wx * qx + wy * qy + wz * qz;
  }
  const poly = clipTriangles(triA, triB);
  if (poly.length < 3) return null;
  let area = 0, cu = 0, cw = 0;
  for (let i = 0; i < poly.length; i++) {
    const [x0, y0] = poly[i]!, [x1, y1] = poly[(i + 1) % poly.length]!;
    const cross = x0 * y1 - x1 * y0;
    area += cross;
    cu += (x0 + x1) * cross;
    cw += (y0 + y1) * cross;
  }
  area /= 2;
  if (!(Math.abs(area) > 0)) return null;
  cu /= 6 * area;
  cw /= 6 * area;
  // Lift a point (u, w) of the plane back to 3D on P's plane.
  const pd = nx * positions[po]! + ny * positions[po + 1]! + nz * positions[po + 2]!;
  const lift = (u: number, w: number): [number, number, number] => [
    u * ux + w * wx + pd * nx, u * uy + w * wy + pd * ny, u * uz + w * wz + pd * nz,
  ];
  return { area: Math.abs(area), centroid: lift(cu, cw), points: [...poly.map(([u, w]) => lift(u, w)), lift(cu, cw)] };
}

/** Intersection of two 2D triangles (Sutherland–Hodgman), as a polygon. */
function clipTriangles(a: Float64Array, b: Float64Array): [number, number][] {
  let poly: [number, number][] = [[b[0]!, b[1]!], [b[2]!, b[3]!], [b[4]!, b[5]!]];
  // Clip against each edge of a, keeping the side of a's interior.
  const orient = (a[2]! - a[0]!) * (a[5]! - a[1]!) - (a[3]! - a[1]!) * (a[4]! - a[0]!) > 0 ? 1 : -1;
  for (let e = 0; e < 3 && poly.length; e++) {
    const x0 = a[2 * e]!, y0 = a[2 * e + 1]!, x1 = a[(2 * e + 2) % 6]!, y1 = a[(2 * e + 3) % 6]!;
    const side = (x: number, y: number) => orient * ((x1 - x0) * (y - y0) - (y1 - y0) * (x - x0));
    const next: [number, number][] = [];
    for (let i = 0; i < poly.length; i++) {
      const [px, py] = poly[i]!, [qx, qy] = poly[(i + 1) % poly.length]!;
      const sp = side(px, py), sq = side(qx, qy);
      if (sp >= 0) next.push([px, py]);
      if ((sp >= 0) !== (sq >= 0)) {
        const t = sp / (sp - sq);
        next.push([px + t * (qx - px), py + t * (qy - py)]);
      }
    }
    poly = next;
  }
  return poly;
}

/** Whether a face of this side is drawn when it faces (or faces away from) the viewer. */
function drawn(side: Side, facingViewer: boolean) {
  return side === 2 || (side === 0 && facingViewer) || (side === 1 && !facingViewer);
}

export type PairClass = "hidden" | "blended" | "resolved" | "unviewable" | "same-look" | "VISIBLE";

export interface ClassifiedPair extends PlanePair {
  class: PairClass;
  /** The camera that comes closest to (or past) fighting, and its numbers for this pair. */
  camera: string | null;
  requiredM: number;
  effectiveM: number;
  distanceM: number;
}

/**
 * Classify a pair against every camera:
 * - `hidden`: no camera draws both faces at once (layers, depth test, sidedness);
 * - `blended`: both faces are translucent and write no depth, so they blend in draw order and cannot fight;
 * - `resolved`: for every camera that draws both, the gap (plus any polygon offset) exceeds what it needs;
 * - `unviewable`: every side from which both could be seen is inside a closed solid (`inside(point)`);
 * - `same-look`: they fight, but with one untextured material, so the fight shows no difference;
 * - `VISIBLE`: they fight on screen.
 */
export function classifyPair(
  pair: PlanePair,
  surfaces: readonly SurfaceMeta[],
  cameras: readonly CameraSpec[],
  inside: (point: [number, number, number]) => boolean,
): ClassifiedPair {
  const A = surfaces[pair.a]!, B = surfaces[pair.b]!;
  const result = (cls: PairClass, cam: CameraSpec | null = null, required = 0, effective = pair.minSeparationM, z = 0) =>
    ({ ...pair, class: cls, camera: cam?.name ?? null, requiredM: required, effectiveM: effective, distanceM: z });
  if (!A.depthTest || !B.depthTest) return result("hidden");
  if (A.transparent && B.transparent && !A.depthWrite && !B.depthWrite) return result("blended");
  // Viewer sides from which both faces are drawn: +1 is the side surface a's faces look toward.
  const sides: (1 | -1)[] = [];
  for (const viewer of [1, -1] as const) {
    const aFaces = viewer === 1;
    const bFaces = pair.sameFacing ? aFaces : !aFaces;
    if (drawn(A.side, aFaces) && drawn(B.side, bFaces)) sides.push(viewer);
  }
  // A camera sees the pair from a side only if it can stand there: a face that looks down, below the camera's
  // lowest reach, is out of its sight.
  const reachable = (cam: CameraSpec, s: 1 | -1) => !(s * pair.facingA[1] < -0.2 && pair.at[1] < (cam.minHeightM ?? 0));
  const viewers = cameras.filter((c) =>
    (c.layers & A.layers) !== 0 && (c.layers & B.layers) !== 0 && sides.some((s) => reachable(c, s)));
  if (!sides.length || !viewers.length) return result("hidden");
  // Probe just beyond the farther face on each viewing side: inside a closed solid, nothing can look from there.
  const reach = pair.maxSeparationM + 0.002;
  const viewable = sides.filter((s) => {
    const f = pair.facingA;
    return !inside([pair.at[0] + s * f[0] * reach, pair.at[1] + s * f[1] * reach, pair.at[2] + s * f[2] * reach]);
  });
  let worst: { cam: CameraSpec; margin: number; required: number; effective: number; z: number } | null = null;
  for (const cam of viewers) {
    // The farthest a camera can be while looking at the faces from a side that draws both: from below (the
    // faces looking down at it) it is inside the room.
    const z = Math.max(cam.near, ...sides.filter((s) => reachable(cam, s))
      .map((s) => visibleDistanceM(cam, pair.areaM2, s * pair.facingA[1] < -0.2)));
    const required = requiredSeparationM(cam, z);
    const unit = depthUnitM(cam, z);
    const snap = pixelM(cam, z) / 2 ** SUBPIXEL_BITS;
    // A polygon offset pushes a face away from the viewer by `units` depth units plus `factor` times its depth
    // slope per pixel; the snapping error is 2^-bits of that slope, so a factor counts as factor · 2^bits snaps.
    // Logarithmic depth is written by the fragment shader, which polygon offset does not reach: offsets do
    // nothing. Under reversed-Z three.js r186 negates the factor but not the units, so units pull forward.
    const mode = cam.depth ?? "standard";
    const push = (m: SurfaceMeta) =>
      mode === "log" ? 0 : (mode === "reversed" ? -1 : 1) * m.offsetUnits * unit + m.offsetFactor * 2 ** SUBPIXEL_BITS * snap;
    // Stacked faces: the outer face should win, so pushing the inner face back widens the gap and pushing the
    // outer face back narrows it (past zero, the inner face shows through). Touching or coincident faces have no
    // inner one: any difference separates them.
    const inner = pair.outer === pair.a ? B : A, outer = pair.outer === pair.a ? A : B;
    const effective = pair.sameFacing && pair.minSeparationM > 1e-5
      ? pair.minSeparationM + push(inner) - push(outer)
      : pair.minSeparationM + Math.abs(push(A) - push(B));
    const margin = effective - required;
    if (!worst || margin < worst.margin) worst = { cam, margin, required, effective, z };
  }
  if (worst!.margin >= 0) return result("resolved", worst!.cam, worst!.required, worst!.effective, worst!.z);
  if (!viewable.length) return result("unviewable", worst!.cam, worst!.required, worst!.effective, worst!.z);
  if (A.look === B.look && !A.textured && !B.textured) return result("same-look", worst!.cam, worst!.required, worst!.effective, worst!.z);
  return result("VISIBLE", worst!.cam, worst!.required, worst!.effective, worst!.z);
}

/** A polygon offset that settles one surface's depth ties. */
export interface TieBreak {
  factor: number;
  units: number;
}

/**
 * Bias per level of a tie-break ladder. The units cover depth rounding; the factor covers vertex snapping at
 * grazing angles (it must be at least 2^-SUBPIXEL_BITS) while moving a face by only a twentieth of its depth
 * slope per pixel, so a thin part (a 2 mm blade above its board) is not pushed behind what it rests on.
 */
export const TIE_STEP: TieBreak = { factor: 0.05, units: 4 };

/**
 * A tie-break ladder for fighting pairs: which surfaces to push back, and how far, so that the right face of each
 * pair always wins. Biases add to a surface's own offset; a surface at level `k` is pushed back `k` steps.
 * - Stacked faces (looking the same way): the outer face wins; when they coincide, the smaller surface (the detail
 *   set into a housing: a label, handle or display window) wins.
 * - Touching faces (looking at each other): a double-sided open skin, drawn from behind, loses to a solid.
 * - A translucent face loses to an opaque one.
 * A loser sits one level below the deepest surface that beats it. A cycle (A over B over A) cannot be settled by
 * biases; it is reported for a geometric fix.
 */
export function planTieBreaks(pairs: readonly ClassifiedPair[], surfaces: readonly (SurfaceMeta & { areaM2: number })[]) {
  const beatenBy = new Map<number, Set<number>>();
  const win = (winner: number, loser: number) => {
    let s = beatenBy.get(loser);
    if (!s) beatenBy.set(loser, (s = new Set()));
    s.add(winner);
  };
  for (const p of pairs) {
    if (p.class !== "VISIBLE" && p.class !== "same-look") continue;
    const A = surfaces[p.a]!, B = surfaces[p.b]!;
    const aOpen = A.side === 2 && !A.closed, bOpen = B.side === 2 && !B.closed;
    if (A.transparent !== B.transparent) win(A.transparent ? p.b : p.a, A.transparent ? p.a : p.b);
    else if (!p.sameFacing && aOpen !== bOpen) win(aOpen ? p.b : p.a, aOpen ? p.a : p.b);
    else if (p.sameFacing && p.minSeparationM > 1e-5) win(p.outer, p.outer === p.a ? p.b : p.a);
    else {
      const smaller = A.areaM2 <= B.areaM2 ? p.a : p.b;
      win(smaller, smaller === p.a ? p.b : p.a);
    }
  }
  const level = new Map<number, number>();
  const onPath = new Set<number>();
  const cycles: number[][] = [];
  const depth = (s: number, trail: number[]): number => {
    const known = level.get(s);
    if (known !== undefined) return known;
    if (onPath.has(s)) {
      cycles.push([...trail, s]);
      return 0;
    }
    onPath.add(s);
    let d = 0;
    for (const w of beatenBy.get(s) ?? []) d = Math.max(d, depth(w, [...trail, s]) + 1);
    onPath.delete(s);
    level.set(s, d);
    return d;
  };
  const plan = new Map<number, TieBreak>();
  for (const s of beatenBy.keys()) {
    const d = depth(s, []);
    if (d > 0) plan.set(s, { factor: d * TIE_STEP.factor, units: d * TIE_STEP.units });
  }
  return { plan, cycles };
}

/** Closed solids for point-in-solid tests: a triangle range per closed surface, with its bounds. */
export class SolidIndex {
  private readonly solids: { start: number; end: number; lo: number[]; hi: number[] }[] = [];

  constructor(private readonly positions: ArrayLike<number>, ranges: readonly { start: number; end: number; closed: boolean }[]) {
    for (const r of ranges) {
      if (!r.closed || r.end <= r.start) continue;
      const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
      for (let i = r.start * 9; i < r.end * 9; i++) {
        const k = i % 3;
        lo[k] = Math.min(lo[k]!, positions[i]!);
        hi[k] = Math.max(hi[k]!, positions[i]!);
      }
      this.solids.push({ start: r.start, end: r.end, lo, hi });
    }
  }

  /** Whether the point is inside any closed solid: an odd number of crossings along a fixed oblique ray. */
  inside(p: [number, number, number]) {
    // An irrational direction keeps the ray off edges and vertices of axis-aligned meshes.
    const d = [0.5773502691896258, 0.5773502691896257 + 1e-3 * Math.SQRT2, 0.5773502691896258 - 1e-3 * Math.PI];
    const dl = Math.hypot(d[0]!, d[1]!, d[2]!);
    const dx = d[0]! / dl, dy = d[1]! / dl, dz = d[2]! / dl;
    const pos = this.positions;
    for (const s of this.solids) {
      if (p[0] < s.lo[0]! || p[1] < s.lo[1]! || p[2] < s.lo[2]! || p[0] > s.hi[0]! || p[1] > s.hi[1]! || p[2] > s.hi[2]!) continue;
      let crossings = 0;
      for (let t = s.start; t < s.end; t++) {
        const o = t * 9;
        const e1x = pos[o + 3]! - pos[o]!, e1y = pos[o + 4]! - pos[o + 1]!, e1z = pos[o + 5]! - pos[o + 2]!;
        const e2x = pos[o + 6]! - pos[o]!, e2y = pos[o + 7]! - pos[o + 1]!, e2z = pos[o + 8]! - pos[o + 2]!;
        const hx = dy * e2z - dz * e2y, hy = dz * e2x - dx * e2z, hz = dx * e2y - dy * e2x;
        const det = e1x * hx + e1y * hy + e1z * hz;
        if (Math.abs(det) < 1e-14) continue;
        const inv = 1 / det;
        const sx = p[0] - pos[o]!, sy = p[1] - pos[o + 1]!, sz = p[2] - pos[o + 2]!;
        const u = inv * (sx * hx + sy * hy + sz * hz);
        if (u < 0 || u > 1) continue;
        const qx = sy * e1z - sz * e1y, qy = sz * e1x - sx * e1z, qz = sx * e1y - sy * e1x;
        const v = inv * (dx * qx + dy * qy + dz * qz);
        if (v < 0 || u + v > 1) continue;
        if (inv * (e2x * qx + e2y * qy + e2z * qz) > 0) crossings++;
      }
      if (crossings % 2 === 1) return true;
    }
    return false;
  }
}

/** Whether an indexed triangle list is closed, consistently wound and encloses positive volume (every shell). */
export function isClosedOutward(position: ArrayLike<number>, index: ArrayLike<number> | null, weldM = 1e-5): boolean {
  const vertices = position.length / 3;
  if (vertices < 4) return false;
  const ids = new Int32Array(vertices);
  const welded = new Map<string, number>();
  const corners: number[] = [];
  for (let i = 0; i < vertices; i++) {
    const x = position[3 * i]!, y = position[3 * i + 1]!, z = position[3 * i + 2]!;
    const key = `${Math.round(x / weldM)},${Math.round(y / weldM)},${Math.round(z / weldM)}`;
    let id = welded.get(key);
    if (id === undefined) {
      id = welded.size;
      welded.set(key, id);
      corners.push(x, y, z);
    }
    ids[i] = id;
  }
  const n = welded.size;
  const parent = new Int32Array(n).map((_, i) => i);
  const root = (i: number): number => {
    while (parent[i] !== i) i = parent[i] = parent[parent[i]!]!;
    return i;
  };
  const edges = new Map<number, number>();
  const end = index ? index.length : vertices;
  const tris: number[] = [];
  for (let t = 0; t + 2 < end; t += 3) {
    const a = ids[index ? index[t]! : t]!, b = ids[index ? index[t + 1]! : t + 1]!, c = ids[index ? index[t + 2]! : t + 2]!;
    if (a === b || b === c || c === a) continue;
    tris.push(a, b, c);
    for (const k of [a * n + b, b * n + c, c * n + a]) edges.set(k, (edges.get(k) ?? 0) + 1);
    parent[root(a)] = root(b);
    parent[root(b)] = root(c);
  }
  if (!tris.length) return false;
  for (const [k, uses] of edges) {
    const from = Math.floor(k / n);
    if ((edges.get((k - from * n) * n + from) ?? 0) !== uses) return false;
  }
  const volume = new Map<number, number>();
  for (let t = 0; t < tris.length; t += 3) {
    const [a, b, c] = [tris[t]! * 3, tris[t + 1]! * 3, tris[t + 2]! * 3];
    const ax = corners[a]!, ay = corners[a + 1]!, az = corners[a + 2]!;
    const bx = corners[b]!, by = corners[b + 1]!, bz = corners[b + 2]!;
    const cx = corners[c]!, cy = corners[c + 1]!, cz = corners[c + 2]!;
    const v = (ax * (by * cz - bz * cy) - ay * (bx * cz - bz * cx) + az * (bx * cy - by * cx)) / 6;
    const r = root(tris[t]!);
    volume.set(r, (volume.get(r) ?? 0) + v);
  }
  for (const v of volume.values()) if (v < -1e-12) return false;
  return true;
}

export interface KitchenCameraOptions {
  /** Depth buffer for every camera (default `standard`, as the app renders today). */
  depth?: CameraSpec["depth"];
  /** Main camera near plane growing with orbit distance (0 = fixed, as today). */
  mainNearScale?: number;
}

/** The kitchen's cameras as the app configures them (`web/src/kitchen/app.ts`, `OrbitControls` up to 58 m). */
export function kitchenCameras(roomDiagonalM: number, overviewReachM: number, options: KitchenCameraOptions = {}): CameraSpec[] {
  const DEFAULT = 1, GUIDE = 2, INTERIOR = 4;
  const common = { depth: options.depth ?? "standard", maxUpwardDistanceM: roomDiagonalM } as const;
  return [
    // Overview, top plan, follow and station views: near 0.18 m, far 88 m, 42°, orbit out to `overviewReachM`, never
    // below 5 cm (the orbit stops 3° above the horizon of a target on or above the floor). The follow, eye and robot
    // cameras ride on robots, at least 15 cm up.
    {
      name: "main", near: 0.18, far: 88, fovDeg: 42, heightPx: 1350, layers: DEFAULT | GUIDE, maxDistanceM: overviewReachM,
      nearScale: options.mainNearScale ?? 0, nearScaleOffsetM: roomDiagonalM / 2, minHeightM: 0.05, ...common,
    },
    // Inspect follows a robot at near 0.08 m, 38°, and sees across the room.
    { name: "inspect", near: 0.08, far: 88, fovDeg: 38, heightPx: 1350, layers: DEFAULT | GUIDE, maxDistanceM: roomDiagonalM, minHeightM: 0.15, ...common },
    // The main camera in eye mode: near 0.045 m, 76°, the interior layer on.
    {
      name: "eye-view", near: 0.045, far: 88, fovDeg: 76, heightPx: 1350, layers: DEFAULT | GUIDE | INTERIOR,
      maxDistanceM: roomDiagonalM, minHeightM: 0.15, ...common,
    },
    // The robots' onboard cameras: 256² at near 0.04 m, far 45 m, 76°, the interior layer on, no guides.
    {
      name: "robot-eye", near: 0.04, far: 45, fovDeg: 76, heightPx: 256, layers: DEFAULT | INTERIOR,
      maxDistanceM: roomDiagonalM, minHeightM: 0.15, ...common,
    },
  ];
}
