import {Box3, BufferGeometry, Group, InstancedMesh, Line3, Matrix4, Mesh, Object3D, Quaternion, TorusGeometry, Triangle, Vector3} from "three";
import {cupProfile, type MealUtensil} from "./meal_utensils";
import {bowlAperture, type ServingVessels} from "./serving_ladle";

export interface ServingPastaReading {
  ordinal: number;
  withdrawnKg: number;
  heldKg: number;
  airborneKg: number;
  spilledKg: number;
  settledKgByBowl: readonly number[];
}

const gravity = 9.80665;
const up = new Vector3(0, 1, 0), unit = new Vector3(1, 1, 1);
const rimRadius = cupProfile[cupProfile.length - 1]![0], cupDepth = cupProfile[cupProfile.length - 1]![1];
// Nominal kinetic friction of oily cooked pasta on steel; the measured cup wall still holds an upright scoop.
const steelFriction = 0.18;
const foodFriction = 0.32;
export const pastaPourRoll = 1.9;
type ContactSample = {n: Vector3; point: Vector3; bowl: number; age: number};
type Piece = {
  p: Vector3; v: Vector3; w: Vector3; q: Quaternion; kg: number; layer: number;
  state: "held" | "air" | "dish" | "spill"; bowl: number;
  probes: Probe[];
  rest?: Placement;
  recent: ContactSample[];
};
type Probe = {offset: Vector3; radius: number};
type Placement = {frame: Object3D; local: Matrix4};
type Surface = {
  mesh: Mesh; bowl: number; matrix: Matrix4; bounds: Box3; triangles: {t: Triangle; n: Vector3; bounds: Box3}[];
  placement?: Placement;
  outwardOnly?: boolean;
};
type Hit = {at: number; n: Vector3; point?: Vector3; depth: number; bowl: number; interior: boolean; frame?: Object3D};

const sweepCenter = new Vector3(), sweepClosest = new Vector3(), sweepNormal = new Vector3();
const supportPt = new Vector3(), supportCl = new Vector3(), supportDiff = new Vector3();
const colBounds = new Box3(), colComRot = new Vector3(), colRel = new Vector3(), colCenter = new Vector3();

function sweepElbows(a: Piece, b: Piece, dt: number, reach: number, limit: number) {
  const delta = a.p.clone().sub(b.p), travel = a.v.clone().sub(b.v).multiplyScalar(dt), travel2 = travel.lengthSq();
  const near = travel2 ? Math.max(0, Math.min(limit, -delta.dot(travel) / travel2)) : 0;
  if (delta.clone().addScaledVector(travel, near).lengthSq() > 4 * reach * reach) return;
  let first: {at: number; n: Vector3; depth: number} | undefined;
  const d = new Vector3();
  for (const u of a.probes) for (const v of b.probes) {
    d.copy(delta).add(u.offset).sub(v.offset);
    const radius = u.radius + v.radius, d2 = d.lengthSq(), gap = d2 - radius * radius;
    const toward = -d.dot(travel);
    if (gap < -1e-9) {
      const distance = Math.sqrt(d2), depth = radius - distance;
      if (distance > 1e-10 && (!first || first.depth < depth)) first = {at:0, n:d.clone().divideScalar(distance), depth};
      continue;
    }
    if (toward <= 1e-13 || first?.at === 0) continue;
    const discriminant = toward * toward - travel2 * gap;
    if (discriminant <= 0) continue;
    // This form also resolves the roundoff-sensitive root at nearly touching contact.
    const at = Math.max(0, gap / (toward + Math.sqrt(discriminant)));
    if (at >= (first?.at ?? limit)) continue;
    first = {at, n:d.clone().addScaledVector(travel, at).normalize(), depth:0};
  }
  return first;
}

// Bound each straight section of the original curved tube separately. Every
// triangle of that CAD band lies in its sphere because all six vertices do.
function elbowBands(geometry: TorusGeometry): Probe[] {
  const {tubularSegments, radialSegments} = geometry.parameters, vertices = geometry.getAttribute("position");
  const bands: Probe[] = [];
  for (let k = 0; k < tubularSegments; k++) {
    const points: Vector3[] = [];
    for (let j = 0; j <= radialSegments; j++) for (let i = k; i <= k + 1; i++) {
      points.push(new Vector3().fromBufferAttribute(vertices, j * (tubularSegments + 1) + i));
    }
    const offset = new Box3().setFromPoints(points).getCenter(new Vector3());
    bands.push({offset, radius: Math.sqrt(Math.max(...points.map(p => p.distanceToSquared(offset))))});
  }
  return bands;
}

// Measure the elbow's center of mass and isotropic mass-normalized inertia directly
// from the rendered torus vertices so off-center impacts produce physical tipping torque.
function elbowMassProps(geometry: TorusGeometry) {
  const pos = geometry.getAttribute("position"), v = new Vector3(), com = new Vector3();
  for (let i = 0; i < pos.count; i++) com.add(v.fromBufferAttribute(pos, i));
  com.divideScalar(pos.count);
  let sumR2 = 0;
  for (let i = 0; i < pos.count; i++) sumR2 += v.fromBufferAttribute(pos, i).sub(com).lengthSq();
  const invI = 1 / ((2 / 3) * (sumR2 / pos.count));
  return {com, invI, tube: geometry.parameters.tube};
}

// Respect the twelve planar sides of the actual bent-steel cup.
function cupBed(p: Vector3) {
  const angle = Math.atan2(p.z, p.x), half = Math.PI / 12;
  const face = Math.floor((angle + half) / (2 * half)) * 2 * half;
  const nx = Math.cos(face), nz = Math.sin(face);
  const r = (nx * p.x + nz * p.z) / Math.cos(half);
  const i = cupProfile.findIndex(([radius]) => radius > r);
  const upper = i < 0 ? cupProfile.length - 1 : Math.max(1, i);
  const [r0, h0] = cupProfile[upper - 1]!, [r1, h1] = cupProfile[upper]!;
  const slope = (h1 - h0) / (r1 - r0);
  return {r, y: h0 + slope * (r - r0) - cupDepth, n: new Vector3(-slope * nx / Math.cos(half), 1, -slope * nz / Math.cos(half)).normalize()};
}

function surface(mesh: Mesh, bowl: number, outwardOnly = false): Surface {
  const matrix = new Matrix4(); matrix.elements.fill(NaN);
  return {mesh, bowl, matrix, bounds: new Box3(), triangles: [], outwardOnly};
}

function updateSurface(s: Surface) {
  const mesh = s.mesh;
  const owner = s.placement?.frame ?? mesh;
  owner.updateWorldMatrix(true, false);
  const world = s.placement ? owner.matrixWorld.clone().multiply(s.placement.local) : mesh.matrixWorld;
  if (world.equals(s.matrix)) return;
  s.matrix.copy(world);
  const g: BufferGeometry = mesh.geometry, pos = g.getAttribute("position"), indices = g.index;
  s.triangles.length = 0; s.bounds.makeEmpty();
  const vertex = (i: number) => new Vector3().fromBufferAttribute(pos, indices ? indices.getX(i) : i).applyMatrix4(s.matrix);
  for (let i = 0; i + 2 < (indices?.count ?? pos.count); i += 3) {
    const t = new Triangle(vertex(i), vertex(i + 1), vertex(i + 2));
    // The ceramic lathe repeats its pole around all 32 sectors. A zero-area
    // pole face has no separating plane; its adjoining fan triangles do.
    if (t.getArea() < 1e-14) continue;
    const bounds = new Box3().setFromPoints([t.a, t.b, t.c]);
    s.triangles.push({t, n: t.getNormal(new Vector3()), bounds}); s.bounds.union(bounds);
  }
}

// Conservative advancement against every face, edge and vertex of the actual mesh:
// the closest point supplies a separating plane and its gap bounds the safe advance.
function sweepTriangle(from: Vector3, travel: Vector3, radius: number, tri: Triangle, triNormal: Vector3, outwardOnly: boolean, limit: number) {
  sweepCenter.copy(from);
  let at = 0;
  for (let i = 0; i < 16; i++) {
    tri.closestPointToPoint(sweepCenter, sweepClosest);
    sweepNormal.subVectors(sweepCenter, sweepClosest);
    const distance = sweepNormal.length();
    if (distance < 1e-12) sweepNormal.copy(triNormal); else sweepNormal.multiplyScalar(1 / distance);
    if (outwardOnly && sweepNormal.dot(triNormal) <= 0) return;
    const closing = -travel.dot(sweepNormal);
    if (distance < radius - 1e-6) return {at, n: sweepNormal.clone(), point: sweepClosest.clone(), depth: radius - distance};
    if (closing <= 1e-11) return;
    if (distance <= radius + 1e-6) return {at, n: sweepNormal.clone(), point: sweepClosest.clone(), depth: 0};
    at += (distance - radius) / closing;
    if (at > limit) return;
    sweepCenter.copy(from).addScaledVector(travel, at);
  }
  // Gently grazing a sharp edge can converge slowly; stop at the last proven safe point.
  return {at, n: sweepNormal.clone(), point: sweepClosest.clone(), depth: 0};
}

/** Can the measured contact normals and their Coulomb tangents resist gravity?
 * An elbow wedged between two others may be supported although neither face alone can hold it. */
export function pastaContactsSupportWeight(normals: Vector3[]) {
  if (normals.some(n => Math.hypot(n.x, n.z) <= foodFriction * n.y)) return true;
  if (normals.length < 2) return false;
  // A unit virtual displacement d separates gravity from every admissible reaction
  // exactly when d.y < 0 and d·n >= sin(atan(mu)) for every contact normal n.
  // Minimize d.y over those spherical caps: its minimum is at the south pole,
  // at the lowest point of one boundary circle, or at a crossing of two circles.
  const cos = 1 / Math.hypot(1, foodFriction), sin = foodFriction * cos;
  const down = new Vector3(0, -1, 0);
  const separates = (d: Vector3) => d.y < -1e-12 && normals.every(n => d.dot(n) >= sin - 1e-12);
  if (separates(down)) return false;
  for (let i = 0; i < normals.length; i++) {
    const n = normals[i]!, horizontal = Math.hypot(n.x, n.z);
    if (horizontal > 1e-12) {
      const lowest = down.clone().addScaledVector(n, n.y).multiplyScalar(cos / horizontal).addScaledVector(n, sin);
      if (separates(lowest)) return false;
    }
    for (let j = 0; j < i; j++) {
      const other = normals[j]!, denominator = 1 + n.dot(other);
      if (denominator < 2 * sin * sin) continue;
      const axis = n.clone().cross(other), length = axis.length();
      if (length < 1e-12) continue;
      const middle = n.clone().add(other).multiplyScalar(sin / denominator);
      axis.multiplyScalar(Math.sqrt(Math.max(0, 1 - middle.lengthSq())) / length);
      if (separates(middle.clone().add(axis)) || separates(middle.sub(axis))) return false;
    }
  }
  return true;
}

/** A shared contact transmits the same force in opposite directions. Positive forces
 * at actual interfaces must balance the two weights at once before either elbow rests. */
export function pastaPairSupportsWeight(a: Vector3[], b: Vector3[], between: Vector3[], massA: number, massB: number) {
  if (!a.length || !b.length || !between.length || !pastaContactsSupportWeight([...a, ...b])) return false;
  const opposite = between.map(n => n.clone().negate());
  if (!pastaContactsSupportWeight([...a, ...between]) || !pastaContactsSupportWeight([...b, ...opposite])) return false;
  const rays: {a: Vector3; b: Vector3; inverseNorm: number; load: number}[] = [];
  const zero = new Vector3();
  const add = (normals: Vector3[], body: "a" | "b" | "both") => {
    for (const n of normals) {
      const reference = Math.abs(n.x) <= Math.abs(n.y) && Math.abs(n.x) <= Math.abs(n.z)
        ? new Vector3(1,0,0) : Math.abs(n.y) <= Math.abs(n.z) ? up : new Vector3(0,0,1);
      const u = n.clone().cross(reference).normalize(), v = n.clone().cross(u);
      // Every generator is inside the measured Coulomb cone. An inscribed octagon
      // can miss a marginal rest, but any positive combination is a realizable force.
      for (let i = 0; i < 8; i++) {
        const angle = i * Math.PI / 4;
        const force = n.clone().addScaledVector(u, foodFriction * Math.cos(angle))
          .addScaledVector(v, foodFriction * Math.sin(angle));
        const first = body === "b" ? zero : force;
        const second = body === "a" ? zero : body === "b" ? force : force.clone().negate();
        rays.push({a:first, b:second, inverseNorm:1/(first.lengthSq()+second.lengthSq()), load:0});
      }
    }
  };
  add(a, "a"); add(b, "b"); add(between, "both");
  const scale = Math.max(massA, massB);
  const restA = up.clone().multiplyScalar(massA / scale), restB = up.clone().multiplyScalar(massB / scale);
  for (let pass = 0; pass < 256; pass++) {
    for (const ray of rays) {
      const load = Math.max(-ray.load, (restA.dot(ray.a) + restB.dot(ray.b)) * ray.inverseNorm);
      ray.load += load;
      restA.addScaledVector(ray.a, -load); restB.addScaledVector(ray.b, -load);
    }
    if (restA.lengthSq() + restB.lengthSq() <= 1e-14) return true;
  }
  return false;
}

function solveNormalEquations6(cols: Float64Array[], active: number[], b: readonly number[]): number[] | null {
  const k = active.length;
  const m = new Float64Array(k * (k + 1));
  for (let i = 0; i < k; i++) {
    const ci = cols[active[i]!]!;
    for (let j = i; j < k; j++) {
      const cj = cols[active[j]!]!;
      let sum = 0;
      for (let d = 0; d < 6; d++) sum += ci[d]! * cj[d]!;
      m[i * (k + 1) + j] = sum;
      m[j * (k + 1) + i] = sum;
    }
    m[i * (k + 1) + i]! += 1e-14;
    let rhs = 0;
    for (let d = 0; d < 6; d++) rhs += ci[d]! * b[d]!;
    m[i * (k + 1) + k] = rhs;
  }
  for (let p = 0; p < k; p++) {
    let best = p, maxV = Math.abs(m[p * (k + 1) + p]!);
    for (let r = p + 1; r < k; r++) {
      const v = Math.abs(m[r * (k + 1) + p]!);
      if (v > maxV) { maxV = v; best = r; }
    }
    if (maxV < 1e-15) return null;
    if (best !== p) {
      for (let c = p; c <= k; c++) {
        const tmp = m[p * (k + 1) + c]!;
        m[p * (k + 1) + c] = m[best * (k + 1) + c]!;
        m[best * (k + 1) + c] = tmp;
      }
    }
    const piv = m[p * (k + 1) + p]!;
    for (let r = p + 1; r < k; r++) {
      const factor = m[r * (k + 1) + p]! / piv;
      for (let c = p + 1; c <= k; c++) m[r * (k + 1) + c]! -= factor * m[p * (k + 1) + c]!;
    }
  }
  const s = new Array<number>(k).fill(0);
  for (let i = k - 1; i >= 0; i--) {
    let sum = m[i * (k + 1) + k]!;
    for (let j = i + 1; j < k; j++) sum -= m[i * (k + 1) + j]! * s[j]!;
    s[i] = sum / m[i * (k + 1) + i]!;
  }
  return s;
}

/** Can positive Coulomb reactions at the measured contact offsets `r = contact - COM`
 * (within a finite tube contact patch `patchRadius`) balance both gravity and zero net torque? */
export function pastaContactsSupportWrench(
  contacts: readonly {r: Vector3; n: Vector3}[],
  scaleL: number,
  patchRadius: number,
): boolean {
  if (!contacts.length || !(scaleL > 0)) return false;
  const unique: {r: Vector3; n: Vector3}[] = [];
  for (const c of contacts) {
    if (!unique.some(u => u.n.dot(c.n) > 0.999 && u.r.distanceToSquared(c.r) < 0.0004 ** 2)) unique.push(c);
  }
  const cols: Float64Array[] = [];
  const u = new Vector3(), v = new Vector3(), f = new Vector3(), rp = new Vector3();
  const pushCol = (r: Vector3, force: Vector3) => {
    const col = new Float64Array(6);
    col[0] = force.x; col[1] = force.y; col[2] = force.z;
    col[3] = (r.y * force.z - r.z * force.y) / scaleL;
    col[4] = (r.z * force.x - r.x * force.z) / scaleL;
    col[5] = (r.x * force.y - r.y * force.x) / scaleL;
    cols.push(col);
  };
  for (const {r, n} of unique) {
    u.copy(up).addScaledVector(n, -n.y);
    if (u.lengthSq() > 1e-12) u.normalize();
    else {
      const ref = Math.abs(n.x) <= Math.abs(n.z) ? new Vector3(1, 0, 0) : new Vector3(0, 0, 1);
      u.crossVectors(n, ref).normalize();
    }
    v.crossVectors(n, u);
    const corners = patchRadius > 0 ? 4 : 1;
    for (let c = 0; c < corners; c++) {
      rp.copy(r);
      if (patchRadius > 0) {
        if (c === 0) rp.addScaledVector(u, patchRadius);
        else if (c === 1) rp.addScaledVector(u, -patchRadius);
        else if (c === 2) rp.addScaledVector(v, patchRadius);
        else rp.addScaledVector(v, -patchRadius);
      }
      for (let i = 0; i < 8; i++) {
        const ang = i * Math.PI / 4;
        f.copy(n).addScaledVector(u, foodFriction * Math.cos(ang)).addScaledVector(v, foodFriction * Math.sin(ang));
        pushCol(rp, f);
      }
    }
  }
  const nCols = cols.length;
  const b = [0, 1, 0, 0, 0, 0] as const;
  const x = new Float64Array(nCols);
  const inActive = new Uint8Array(nCols);
  const active: number[] = [];
  const res = new Float64Array([0, 1, 0, 0, 0, 0]);
  for (let outer = 0; outer < 48; outer++) {
    let r2 = 0;
    for (let d = 0; d < 6; d++) r2 += res[d]! * res[d]!;
    if (r2 <= 1e-10) return true;
    let bestJ = -1, bestW = 1e-9;
    for (let j = 0; j < nCols; j++) {
      if (inActive[j]) continue;
      const cj = cols[j]!;
      const w = cj[0]! * res[0]! + cj[1]! * res[1]! + cj[2]! * res[2]! +
        cj[3]! * res[3]! + cj[4]! * res[4]! + cj[5]! * res[5]!;
      if (w > bestW) { bestW = w; bestJ = j; }
    }
    if (bestJ < 0) return false;
    inActive[bestJ] = 1;
    active.push(bestJ);
    for (let inner = 0; inner < 24; inner++) {
      const s = solveNormalEquations6(cols, active, b);
      if (!s) { inActive[active.pop()!] = 0; break; }
      let minS = Infinity;
      for (let i = 0; i < s.length; i++) if (s[i]! < minS) minS = s[i]!;
      if (minS > 0) {
        x.fill(0);
        for (let i = 0; i < active.length; i++) x[active[i]!] = s[i]!;
        break;
      }
      let alpha = Infinity;
      for (let i = 0; i < active.length; i++) {
        if (s[i]! <= 0) {
          const xi = x[active[i]!]!;
          const ratio = xi / (xi - s[i]!);
          if (ratio < alpha) alpha = ratio;
        }
      }
      for (let i = 0; i < active.length; i++) {
        const idx = active[i]!;
        x[idx] = x[idx]! + alpha * (s[i]! - x[idx]!);
      }
      for (let i = active.length - 1; i >= 0; i--) {
        const idx = active[i]!;
        if (x[idx]! <= 1e-13) {
          x[idx] = 0;
          inActive[idx] = 0;
          active.splice(i, 1);
        }
      }
      if (!active.length) break;
    }
    for (let d = 0; d < 6; d++) res[d] = b[d]!;
    for (let i = 0; i < active.length; i++) {
      const idx = active[i]!, xi = x[idx]!, ci = cols[idx]!;
      for (let d = 0; d < 6; d++) res[d]! -= ci[d]! * xi;
    }
  }
  let r2 = 0;
  for (let d = 0; d < 6; d++) r2 += res[d]! * res[d]!;
  return r2 <= 1e-10;
}

/** Cooked elbows move against the ladle, one another and surveyed serving surfaces.
 * The dish receives mass only when its ceramic or supported food arrests a fall. */
export class ServingPasta {
  readonly root = new Group();
  private readonly held: InstancedMesh;
  private readonly airborne: InstancedMesh;
  private readonly outside: InstancedMesh;
  private readonly radius: number;
  private readonly bands: Probe[];
  private readonly probeReach: number;
  private readonly comLocal: Vector3;
  private readonly invI: number;
  private readonly patchRadius: number;
  private piecesPerKg = 0;
  private readonly pieces: Piece[] = [];
  private readonly dishes = [0, 0, 0, 0, 0];
  private bowls: ReturnType<typeof bowlAperture>[] = [];
  private surfaces: Surface[] = [];
  private bowlBounds: Box3[] = [];
  private bowlSurfaces: Surface[][] = [];
  private readonly rim: Object3D;
  private prior?: {at: Vector3; q: Quaternion; time: number};
  private taken = 0;
  private spilled = 0;
  private lastScoop = -Infinity;
  private pourStroke?: Line3;
  lastLanding?: {bowl: number; world: Vector3};

  constructor(tool: MealUtensil, private readonly vessels: () => ServingVessels, private readonly cooked: InstancedMesh) {
    this.rim = tool.mesh.getObjectByName("pour_target")!;
    const positions = cooked.geometry.getAttribute("position"), v = new Vector3();
    let radius = 0;
    for (let i = 0; i < positions.count; i++) radius = Math.max(radius, v.fromBufferAttribute(positions, i).length());
    this.radius = radius;
    if (!(cooked.geometry instanceof TorusGeometry)) throw new Error("Missing cooked elbow tube");
    this.bands = elbowBands(cooked.geometry);
    this.probeReach = Math.max(...this.bands.map(p => p.offset.length() + p.radius));
    const props = elbowMassProps(cooked.geometry);
    this.comLocal = props.com;
    this.invI = props.invI;
    // Soft cooked macaroni tube contact patch radius derived directly from the CAD tube radius.
    this.patchRadius = props.tube * 0.75;
    this.held = new InstancedMesh(cooked.geometry, cooked.material, Math.ceil(cooked.instanceMatrix.count / 25));
    this.airborne = new InstancedMesh(cooked.geometry, cooked.material, this.held.instanceMatrix.count);
    this.outside = new InstancedMesh(cooked.geometry, cooked.material, cooked.instanceMatrix.count);
    this.held.name = "spoonful-pasta"; this.outside.name = "cooked macaroni at the family bowls";
    this.airborne.name = "macaroni in flight";
    this.root.name = "Cooked macaroni service";
    this.root.add(this.outside, this.airborne);
    for (const m of [this.held, this.airborne, this.outside]) { m.frustumCulled = false; m.userData.liquid = true; }
    this.reset();
  }

  reset() {
    this.pieces.length = this.surfaces.length = this.bowls.length = 0;
    this.bowlBounds.length = this.bowlSurfaces.length = 0;
    this.dishes.fill(0); this.taken = this.spilled = this.piecesPerKg = 0; this.prior = undefined; this.lastScoop = -Infinity;
    this.lastLanding = undefined;
    this.pourStroke = undefined;
    this.held.count = this.airborne.count = this.outside.count = 0; this.held.removeFromParent();
  }

  get active() { return this.taken > 0; }

  /** Choose a stroke over the lowest occupied part of the dish once per loaded ladle. */
  servingOffset(ordinal: number, sweepRadius: number, released: number) {
    if (!this.pourStroke) {
      const bowl = Math.min(this.dishes.length - 1, Math.floor(ordinal / 5));
      const deposited = this.pieces.filter(p => p.state === "dish" && p.bowl === bowl && p.rest)
        .map(p => new Vector3().setFromMatrixPosition(p.rest!.local));
      const sector = 2 * Math.PI / 5, facets = this.bowls[bowl]!.segments;
      // The rolling cup passes a noodle over a strip as wide as the projected
      // steel mouth in the roll plane, extended by the physical elbow radius.
      const width = rimRadius * Math.abs(Math.cos(pastaPourRoll)) + this.radius;
      const edge = (a: number) => new Vector3(sweepRadius * Math.cos(a), 0, sweepRadius * Math.sin(a));
      let bestPeak = Infinity, bestFill = Infinity;
      const under = new Vector3(), closest = new Vector3();
      for (let i = 0; i < facets; i++) {
        const angle = ordinal % 5 * sector + i * 2 * Math.PI / facets;
        // Sweep across the receiving bowl so pasta can settle in its open centre.
        const path = new Line3(edge(angle), edge(angle + Math.PI));
        let peak = 0, fill = 0;
        for (const food of deposited) {
          under.set(food.x, 0, food.z);
          path.closestPointToPoint(under, true, closest);
          const overlap = Math.max(0, 1 - under.distanceToSquared(closest) / (width * width));
          const height = overlap * (food.y + this.radius);
          peak = Math.max(peak, height);
          fill += height;
        }
        if (peak < bestPeak || peak === bestPeak && fill < bestFill) {
          this.pourStroke = path;
          bestPeak = peak;
          bestFill = fill;
        }
      }
    }
    return this.pourStroke!.at(released, new Vector3());
  }

  reading(ordinal: number): ServingPastaReading {
    let heldKg = 0, airborneKg = 0;
    for (const p of this.pieces) {
      if (p.state === "held") heldKg += p.kg;
      if (p.state === "air") airborneKg += p.kg;
    }
    return {ordinal, withdrawnKg: this.taken, heldKg, airborneKg, spilledKg: this.spilled, settledKgByBowl: [...this.dishes]};
  }

  /** Called only with accepted steel immersed in funded food of serving temperature. */
  scoop(time: number, kg: number, stockKg: number) {
    if (!Number.isFinite(time) || !Number.isFinite(kg) || !Number.isFinite(stockKg) ||
      !(kg > 1e-8 && stockKg > 0 && this.cooked.count && time > this.lastScoop) ||
      this.pieces.some(p => p.state === "held" || p.state === "air")) return false;
    // A raw shift can lose elbows while draining; use the actual settled hotel
    // population and mass at the first scoop, including a partially served opening.
    if (!this.piecesPerKg) this.piecesPerKg = this.cooked.count / stockKg;
    const count = Math.max(1, Math.round((this.taken + kg) * this.piecesPerKg) - Math.round(this.taken * this.piecesPerKg));
    if (count > this.held.instanceMatrix.count || this.pieces.length + count > this.outside.instanceMatrix.count) return false;
    this.lastScoop = time;
    this.pourStroke = undefined;
    if (!this.bowls.length) {
      const {bowls, obstructions} = this.vessels();
      this.bowls = bowls.map(bowlAperture);
      if (this.bowls.length !== this.dishes.length) throw new Error("Missing family macaroni bowls");
      this.surfaces = this.bowls.map((b, i) => surface(b.shell, i));
      this.bowlBounds = this.bowls.map(() => new Box3());
      this.bowlSurfaces = this.bowls.map((_, i) => [this.surfaces[i]!]);
      for (const node of obstructions ?? []) node.traverse(c => {
        if (c instanceof Mesh && !c.userData.liquid && !(c instanceof InstancedMesh)) this.surfaces.push(surface(c, -1));
      });
    }
    for (let i = 0; i < count; i++) {
      const a = i * Math.PI * (3 - Math.sqrt(5)), layer = Math.floor(i / 12) * this.radius * 1.3;
      const r = (rimRadius - this.radius * 1.6) * Math.sqrt(((i % 12) + 0.5) / 12);
      const p = new Vector3(r * Math.cos(a), 0, r * Math.sin(a));
      p.y = cupBed(p).y + this.radius + layer;
      this.pieces.push({p, v: new Vector3(), w: new Vector3(), q: new Quaternion().setFromAxisAngle(up, a)
        .multiply(new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), Math.PI / 2)),
        kg: kg / count, state: "held", layer, bowl: -1, probes: [], recent: []});
    }
    this.taken += kg;
    this.prior = {at: this.rim.getWorldPosition(new Vector3()), q: this.rim.getWorldQuaternion(new Quaternion()), time};
    this.draw(); return true;
  }

  private comWorld(piece: Piece) {
    return piece.p.clone().add(this.comLocal.clone().applyQuaternion(piece.q));
  }

  private rotatePiece(piece: Piece, dt: number) {
    const speed = piece.w.length();
    if (speed <= 1e-12) return;
    const angle = Math.min(speed * dt, 0.08);
    const comBefore = this.comWorld(piece);
    const dq = new Quaternion().setFromAxisAngle(piece.w.clone().divideScalar(speed), angle);
    piece.q.premultiply(dq).normalize();
    piece.p.copy(comBefore).sub(this.comLocal.clone().applyQuaternion(piece.q));
    piece.probes = this.bands.map(b => ({offset: b.offset.clone().applyQuaternion(piece.q), radius: b.radius}));
  }

  private collision(piece: Piece, dt: number): Hit | undefined {
    const from = piece.p;
    const hasW = piece.w.lengthSq() > 1e-16;
    if (hasW) colComRot.copy(this.comLocal).applyQuaternion(piece.q);
    colBounds.makeEmpty();
    const nProbes = piece.probes.length;
    const swept: {start: Vector3; travel: Vector3; radius: number; minX: number; minY: number; minZ: number; maxX: number; maxY: number; maxZ: number}[] = [];
    for (let i = 0; i < nProbes; i++) {
      const p = piece.probes[i]!;
      const start = new Vector3(from.x + p.offset.x, from.y + p.offset.y, from.z + p.offset.z);
      let vx = piece.v.x, vy = piece.v.y, vz = piece.v.z;
      if (hasW) {
        colRel.subVectors(p.offset, colComRot);
        vx += piece.w.y * colRel.z - piece.w.z * colRel.y;
        vy += piece.w.z * colRel.x - piece.w.x * colRel.z;
        vz += piece.w.x * colRel.y - piece.w.y * colRel.x;
      }
      const tx = vx * dt, ty = vy * dt, tz = vz * dt, r = p.radius;
      const minX = (tx < 0 ? start.x + tx : start.x) - r;
      const maxX = (tx > 0 ? start.x + tx : start.x) + r;
      const minY = (ty < 0 ? start.y + ty : start.y) - r;
      const maxY = (ty > 0 ? start.y + ty : start.y) + r;
      const minZ = (tz < 0 ? start.z + tz : start.z) - r;
      const maxZ = (tz > 0 ? start.z + tz : start.z) + r;
      if (minX < colBounds.min.x) colBounds.min.x = minX;
      if (minY < colBounds.min.y) colBounds.min.y = minY;
      if (minZ < colBounds.min.z) colBounds.min.z = minZ;
      if (maxX > colBounds.max.x) colBounds.max.x = maxX;
      if (maxY > colBounds.max.y) colBounds.max.y = maxY;
      if (maxZ > colBounds.max.z) colBounds.max.z = maxZ;
      swept.push({start, travel: new Vector3(tx, ty, tz), radius: r, minX, minY, minZ, maxX, maxY, maxZ});
    }
    let first: Hit | undefined;
    const scanSurface = (s: Surface) => {
      if (!s.bounds.intersectsBox(colBounds)) return;
      for (const {t, n: triN, bounds: box} of s.triangles) {
        if (!colBounds.intersectsBox(box)) continue;
        const bMin = box.min, bMax = box.max;
        for (let k = 0; k < nProbes; k++) {
          const probe = swept[k]!;
          if (probe.maxX < bMin.x || probe.minX > bMax.x ||
              probe.maxY < bMin.y || probe.minY > bMax.y ||
              probe.maxZ < bMin.z || probe.minZ > bMax.z) continue;
          const hit = sweepTriangle(probe.start, probe.travel, probe.radius, t, triN, Boolean(s.outwardOnly), first?.at ?? 1);
          if (!hit || first && hit.at >= first.at) continue;
          colCenter.copy(from).addScaledVector(piece.v, dt * hit.at);
          const dish = this.bowls[s.bowl], local = dish?.shell.worldToLocal(colCenter);
          // A supported pile can rise above the visible lip. An impact on the
          // outside of the ceramic, or on adjacent steel, cannot credit the dish.
          const interior = Boolean(dish && local && (local.y < dish.height || s.placement) &&
            Math.hypot(local.x, local.z) + this.radius <= dish.radius * Math.cos(Math.PI / dish.segments));
          first = {...hit, bowl: s.bowl, interior, frame: s.placement?.frame ?? s.mesh};
        }
      }
    };
    for (let b = 0; b < this.bowlSurfaces.length; b++) {
      if (!this.bowlBounds[b]!.intersectsBox(colBounds)) continue;
      const list = this.bowlSurfaces[b]!;
      for (let i = 0; i < list.length; i++) scanSurface(list[i]!);
    }
    for (let i = 0; i < this.surfaces.length; i++) {
      const s = this.surfaces[i]!;
      if (s.bowl < 0) scanSurface(s);
    }
    for (let k = 0; k < nProbes; k++) {
      const probe = swept[k]!;
      const startBottom = probe.start.y - probe.radius;
      const endBottom = startBottom + probe.travel.y;
      if (endBottom < 0 && probe.travel.y < 0) {
        const at = Math.max(0, -startBottom / probe.travel.y);
        if (at <= (first?.at ?? 1)) {
          const point = probe.start.clone().addScaledVector(probe.travel, at);
          point.y = 0;
          first = {at, n: up.clone(), point, depth: Math.max(0, -startBottom), bowl: -1, interior: false};
        }
      }
    }
    return first;
  }

  private supportContacts(piece: Piece, bowl: number, tol = 2e-5) {
    const normals: Vector3[] = [];
    const contacts: {r: Vector3; n: Vector3}[] = [];
    const com = this.comWorld(piece);
    const keep = (n: Vector3) => {
      if (!normals.some(other => other.dot(n) > 0.99999)) normals.push(n);
    };
    const list = bowl >= 0 && bowl < this.bowlSurfaces.length ? this.bowlSurfaces[bowl]! : this.surfaces;
    for (let si = 0; si < list.length; si++) {
      const s = list[si]!;
      if (s.bowl !== bowl || s.bounds.distanceToPoint(piece.p) > this.probeReach + tol) continue;
      for (const {t, n: triN, bounds} of s.triangles) {
        if (bounds.distanceToPoint(piece.p) > this.probeReach + tol) continue;
        for (const {offset, radius} of piece.probes) {
          supportPt.copy(piece.p).add(offset);
          const reach = radius + tol;
          if (bounds.distanceToPoint(supportPt) > reach) continue;
          t.closestPointToPoint(supportPt, supportCl);
          supportDiff.subVectors(supportPt, supportCl);
          const d2 = supportDiff.lengthSq();
          if (d2 <= reach * reach && d2 > 1e-15) {
            const n = supportDiff.clone().multiplyScalar(1 / Math.sqrt(d2));
            if (s.outwardOnly && n.dot(triN) <= 0) continue;
            keep(n);
            contacts.push({r: supportCl.clone().sub(com), n});
          }
        }
      }
    }
    if (bowl === -1) {
      for (const {offset, radius} of piece.probes) {
        if (piece.p.y + offset.y - radius <= tol) {
          const n = up.clone();
          keep(n);
          contacts.push({r: new Vector3(piece.p.x + offset.x - com.x, -com.y, piece.p.z + offset.z - com.z), n});
        }
      }
    }
    return {normals, contacts};
  }

  private supportNormals(piece: Piece, bowl: number) {
    return this.supportContacts(piece, bowl).normals;
  }

  private settle(p: Piece, hit: Hit) {
    p.v.set(0, 0, 0);
    p.w.set(0, 0, 0);
    p.recent.length = 0;
    if (hit.interior) {
      this.lastLanding = {bowl: hit.bowl, world: p.p.clone()};
      p.state = "dish"; p.bowl = hit.bowl;
      this.dishes[hit.bowl]! += p.kg;
    } else {p.state = "spill"; this.spilled += p.kg;}
    const frame = hit.interior ? this.bowls[hit.bowl]!.shell : hit.frame ?? this.root;
    const world = new Matrix4().compose(p.p, p.q, unit);
    p.rest = {frame, local: frame.matrixWorld.clone().invert().multiply(world)};
    // Spilled food is solid too. An elbow resting on the counter must support
    // the rest of a missed scoop at its original rendered tube surface.
    const support = surface(this.outside, p.bowl, true);
    support.placement = p.rest;
    updateSurface(support); this.surfaces.push(support);
    if (p.bowl >= 0 && p.bowl < this.bowlSurfaces.length) {
      this.bowlSurfaces[p.bowl]!.push(support);
      this.bowlBounds[p.bowl]!.union(support.bounds);
    }
  }

  private settleBracedPairs(pairs: Map<Piece, Set<Piece>>, anchors: Map<Piece, Set<number>>) {
    let settled = false;
    for (const [a, touched] of pairs) {
      if (a.state !== "air" || a.v.lengthSq() > .14 ** 2) continue;
      for (const b of touched) {
        if (b.state !== "air" || b.v.lengthSq() > .14 ** 2 ||
            a.p.distanceToSquared(b.p) > (2 * this.probeReach) ** 2) continue;
        const between: Vector3[] = [];
        for (const pa of a.probes) for (const pb of b.probes) {
          const normal = a.p.clone().add(pa.offset).sub(b.p).sub(pb.offset);
          const length = normal.length();
          if (length <= 1e-9 || length > pa.radius + pb.radius + .00002) continue;
          normal.divideScalar(length);
          if (!between.some(n => n.dot(normal) > .99999)) between.push(normal);
        }
        if (!between.length) continue;
        for (const [id, dish] of this.bowls.entries()) {
          if (!anchors.get(a)?.has(id) || !anchors.get(b)?.has(id)) continue;
          const inside = (p: Piece) => {
            const local = dish.shell.worldToLocal(p.p.clone());
            return local.y >= -this.radius && Math.hypot(local.x, local.z) + this.radius <=
              dish.radius * Math.cos(Math.PI / dish.segments);
          };
          if (!inside(a) || !inside(b)) continue;
          const first = this.supportNormals(a, id), second = this.supportNormals(b, id);
          if (!pastaPairSupportsWeight(first, second, between, a.kg, b.kg)) continue;
          this.settle(a, {at:0, n:first[0]!, depth:0, bowl:id, interior:true, frame:dish.shell});
          this.settle(b, {at:0, n:second[0]!, depth:0, bowl:id, interior:true, frame:dish.shell});
          settled = true;
          break;
        }
        if (a.state !== "air") break;
      }
    }
    return settled;
  }

  private settleJammedSingle(flying: Piece[], accepted: Map<Piece, Vector3>, acceptedW: Map<Piece, Vector3>, dt: number, lastHits: Map<Piece, Hit>) {
    let settled = false;
    for (const p of flying) {
      if (p.state !== "air") continue;
      const hit = lastHits.get(p);
      if (!hit) continue;
      const vAcc = accepted.get(p)!.length() / dt;
      const wAcc = acceptedW.get(p)!.length() * this.probeReach / dt;
      if (vAcc > 0.14 || wAcc > 0.14) continue;
      const {normals, contacts} = this.supportContacts(p, hit.bowl);
      const comNow = this.comWorld(p);
      const allNormals = [...normals];
      const allContacts = [...contacts];
      for (const c of p.recent) {
        if (c.bowl !== hit.bowl) continue;
        if (!p.probes.some(pr => supportPt.copy(p.p).add(pr.offset).distanceTo(c.point) <= pr.radius + 6e-4)) continue;
        if (!allNormals.some(other => other.dot(c.n) > 0.99999)) allNormals.push(c.n);
        allContacts.push({r: c.point.clone().sub(comNow), n: c.n});
      }
      if ((pastaContactsSupportWeight([hit.n]) || pastaContactsSupportWeight(allNormals)) &&
          pastaContactsSupportWrench(allContacts, this.radius, this.patchRadius)) {
        this.settle(p, hit);
        settled = true;
      }
    }
    return settled;
  }

  private advanceAir(flying: Piece[], dt: number) {
    if (!flying.length) return;
    const accepted = new Map<Piece, Vector3>(), acceptedW = new Map<Piece, Vector3>();
    const pairs = new Map<Piece, Set<Piece>>(), anchors = new Map<Piece, Set<number>>(), lastHits = new Map<Piece, Hit>();
    for (const p of flying) {
      p.v.y -= gravity * dt / 2;
      accepted.set(p, new Vector3());
      acceptedW.set(p, new Vector3());
      for (let k = p.recent.length - 1; k >= 0; k--) {
        const c = p.recent[k]!;
        c.age += dt;
        if (c.age > 0.06 || !p.probes.some(pr => supportPt.copy(p.p).add(pr.offset).distanceTo(c.point) <= pr.radius + 6e-4)) {
          p.recent.splice(k, 1);
        }
      }
    }
    let remaining = dt;
    const eventLimit = 16 * flying.length;
    // Every mobile piece advances to the same first event. A leading piece can
    // strike ceramic in the middle of a fall, immediately changing the fate of
    // a following elbow even when their starting velocities were identical.
    for (let count = 0; remaining > 1e-8; count++) {
      if (count === eventLimit) {
        const freed = this.settleBracedPairs(pairs, anchors) ||
          this.settleJammedSingle(flying, accepted, acceptedW, dt, lastHits);
        if (!freed) break;
        // A braced pair or wrench-balanced wedged piece has become stationary.
        // Continue the same substep so unrelated food in free flight keeps the whole gravity interval.
        count = 0; pairs.clear(); anchors.clear();
      }
      let first: {piece: Piece; hit: Hit; other?: Piece} | undefined;
      for (let i = 0; i < flying.length; i++) {
        const p = flying[i]!;
        if (p.state !== "air") continue;
        const hit = this.collision(p, remaining);
        if (hit && (!first || hit.at < first.hit.at)) first = {piece:p,hit};
        for (let j = 0; j < i; j++) {
          const b = flying[j]!;
          if (b.state !== "air") continue;
          const pair = sweepElbows(p, b, remaining, this.probeReach, first?.hit.at ?? 1);
          if (pair && (!first || pair.at < first.hit.at)) first = {piece:p,other:b,hit:{...pair,bowl:-1,interior:false}};
        }
      }
      const interval = remaining * (first?.hit.at ?? 1);
      if (interval > 0) for (const p of flying) if (p.state === "air") {
        p.p.addScaledVector(p.v, interval); accepted.get(p)!.addScaledVector(p.v, interval);
        acceptedW.get(p)!.addScaledVector(p.w, interval);
        this.rotatePiece(p, interval);
      }
      remaining -= interval;
      if (!first) break;
      const {piece:p,hit,other} = first;
      if (other) {
        const relative = p.v.clone().sub(other.v), vn = Math.min(0, relative.dot(hit.n));
        const tangent = relative.addScaledVector(hit.n, -relative.dot(hit.n));
        const friction = Math.min(tangent.length(), -foodFriction * vn);
        const change = hit.n.clone().multiplyScalar(-vn).addScaledVector(tangent.normalize(), -friction);
        const share = other.kg / (p.kg + other.kg);
        p.v.addScaledVector(change, share);
        p.p.addScaledVector(hit.n, (hit.depth + 0.000002) * share);
        if (!pairs.has(p)) pairs.set(p, new Set());
        pairs.get(p)!.add(other);
        other.v.addScaledVector(change, share - 1);
        other.p.addScaledVector(hit.n, (hit.depth + 0.000002) * (share - 1));
        if (p.v.lengthSq() <= 0.14 ** 2 && other.v.lengthSq() <= 0.14 ** 2 && anchors.has(p) && anchors.has(other)) {
          this.settleBracedPairs(pairs, anchors);
        }
        continue;
      }
      // Rigid-body contact impulse at the measured contact point: off-center hits
      // impart physical tipping torque instead of freezing cantilevered elbows in place.
      const com = this.comWorld(p);
      const hitPoint = hit.point ?? p.p;
      const r = hitPoint.clone().sub(com);
      const vc = p.v.clone().add(p.w.clone().cross(r));
      const vn = Math.min(0, vc.dot(hit.n));
      const rn = r.clone().cross(hit.n);
      const invMn = 1 + this.invI * rn.lengthSq();
      const jn = -vn / invMn;
      const tangent = vc.clone().addScaledVector(hit.n, -vc.dot(hit.n));
      const vt = tangent.length();
      const impulse = hit.n.clone().multiplyScalar(jn);
      if (vt > 1e-12) {
        const tHat = tangent.divideScalar(vt);
        const rt = r.clone().cross(tHat);
        const invMt = 1 + this.invI * rt.lengthSq();
        const jt = Math.min(vt / invMt, foodFriction * jn);
        impulse.addScaledVector(tHat, -jt);
      }
      p.v.add(impulse);
      p.w.add(r.clone().cross(impulse).multiplyScalar(this.invI));
      p.p.addScaledVector(hit.n, hit.depth + 0.000002);
      lastHits.set(p, hit);
      const prev = p.recent.find(c => c.bowl === hit.bowl && c.point.distanceToSquared(hitPoint) < 0.0005 ** 2);
      if (prev) { prev.n.copy(hit.n); prev.point.copy(hitPoint); prev.age = 0; }
      else p.recent.push({n: hit.n.clone(), point: hitPoint.clone(), bowl: hit.bowl, age: 0});
      if (hit.interior) {
        if (!anchors.has(p)) anchors.set(p, new Set());
        anchors.get(p)!.add(hit.bowl);
        if (p.v.lengthSq() <= 0.14 ** 2 && pairs.size && anchors.size >= 2) {
          this.settleBracedPairs(pairs, anchors);
          if (p.state !== "air") continue;
        }
      }
      if (p.v.lengthSq() > 0.14 ** 2 || p.w.length() * this.probeReach > 0.14) continue;
      const {normals, contacts} = this.supportContacts(p, hit.bowl);
      const comNow = this.comWorld(p);
      const allNormals = [...normals];
      const allContacts = [...contacts];
      for (const c of p.recent) {
        if (c.bowl !== hit.bowl) continue;
        if (!p.probes.some(pr => supportPt.copy(p.p).add(pr.offset).distanceTo(c.point) <= pr.radius + 6e-4)) continue;
        if (!allNormals.some(other => other.dot(c.n) > 0.99999)) allNormals.push(c.n);
        allContacts.push({r: c.point.clone().sub(comNow), n: c.n});
      }
      if ((pastaContactsSupportWeight([hit.n]) || pastaContactsSupportWeight(allNormals)) &&
          pastaContactsSupportWrench(allContacts, this.radius, this.patchRadius)) {
        this.settle(p, hit);
      }
    }
    for (const p of flying) {
      if (p.state !== "air") continue;
      if (remaining > 1e-8) p.v.copy(accepted.get(p)!).divideScalar(dt);
      p.v.y -= gravity * dt / 2;
      p.w.multiplyScalar(Math.exp(-8 * dt));
    }
  }

  observe(time: number) {
    const old = this.prior;
    if (!old || !Number.isFinite(time) || time <= old.time) return;
    const at = this.rim.getWorldPosition(new Vector3()), q = this.rim.getWorldQuaternion(new Quaternion());
    const duration = time - old.time;
    this.prior = {at, q, time};
    const mobile = this.pieces.filter(p => p.state === "held" || p.state === "air");
    if (!mobile.length) {this.draw(); return;}
    for (const b of this.bowlBounds) b.makeEmpty();
    for (const s of this.surfaces) {
      updateSurface(s);
      if (s.bowl >= 0 && s.bowl < this.bowlBounds.length) this.bowlBounds[s.bowl]!.union(s.bounds);
    }
    const steps = Math.max(1, Math.ceil(duration * 120)), dt = duration / steps;
    for (let i = 1; i <= steps; i++) {
      const fraction = i / steps, rim = old.at.clone().lerp(at, fraction);
      const priorRim = old.at.clone().lerp(at, (i - 1) / steps);
      const rotation = old.q.clone().slerp(q, fraction), was = old.q.clone().slerp(q, (i - 1) / steps);
      const localG = new Vector3(0, -gravity, 0).applyQuaternion(rotation.clone().invert());
      const flying = mobile.filter(p => p.state === "air");
      this.advanceAir(flying, dt);
      for (const p of mobile) {
        if (p.state === "held") {
          const from = p.p.clone().applyQuaternion(was).add(priorRim);
          const bed = cupBed(p.p), normalLoad = Math.max(0, -localG.dot(bed.n));
          const force = localG.clone().addScaledVector(bed.n, -localG.dot(bed.n));
          p.v.projectOnPlane(bed.n);
          p.v.addScaledVector(force, dt);
          const speed = p.v.length();
          if (speed) p.v.multiplyScalar(Math.max(0, 1 - steelFriction * normalLoad * dt / speed));
          const start = p.p.clone(), distance = p.v.length() * dt;
          p.p.addScaledVector(p.v, dt);
          p.p.y = cupBed(p.p).y + this.radius + p.layer;
          // Crossing the bend between two steel bands cannot create the energy
          // needed to climb the next, steeper wall.
          const change = p.p.distanceTo(start);
          if (change > distance + 1e-9) {
            p.p.lerp(start, 1 - distance / change);
            p.p.y = cupBed(p.p).y + this.radius + p.layer;
          }
          p.v.subVectors(p.p, start).multiplyScalar(1 / dt);
          if (cupBed(p.p).r < rimRadius) continue;
          const outlet = p.p.clone().applyQuaternion(rotation).add(rim);
          // Two curved elbows cannot occupy the same exit at once. The leading
          // solid must fall clear before its neighbour can cross the steel.
          if (mobile.some(other => other.state === "air" &&
              other.p.distanceToSquared(outlet) < 4 * this.probeReach ** 2)) {
            p.p.copy(start); p.v.set(0, 0, 0); continue;
          }
          p.p.copy(outlet);
          p.v.subVectors(p.p, from).multiplyScalar(1 / dt);
          p.q.premultiply(rotation); p.state = "air"; p.w.set(0, 0, 0); p.recent.length = 0;
          p.probes = this.bands.map(b => ({offset: b.offset.clone().applyQuaternion(p.q), radius: b.radius}));
        }
      }
    }
    this.draw();
  }

  private draw() {
    const matrix = new Matrix4();
    this.held.count = this.airborne.count = this.outside.count = 0;
    for (const p of this.pieces) {
      matrix.compose(p.p, p.q, unit);
      if (p.state === "held") this.held.setMatrixAt(this.held.count++, matrix);
      else if (p.state === "air") this.airborne.setMatrixAt(this.airborne.count++, matrix);
      else {
        if (p.rest) matrix.multiplyMatrices(p.rest.frame.matrixWorld, p.rest.local);
        this.outside.setMatrixAt(this.outside.count++, matrix);
      }
    }
    if (this.held.count && !this.held.parent) this.rim.add(this.held);
    if (!this.held.count) this.held.removeFromParent();
    this.held.instanceMatrix.needsUpdate = this.airborne.instanceMatrix.needsUpdate = this.outside.instanceMatrix.needsUpdate = true;
  }
}
