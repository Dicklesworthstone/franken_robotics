import {Box3, BufferGeometry, Group, InstancedMesh, Matrix4, Mesh, Object3D, Quaternion, TorusGeometry, Triangle, Vector3} from "three";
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
type Piece = {
  p: Vector3; v: Vector3; q: Quaternion; kg: number; layer: number;
  state: "held" | "air" | "dish" | "spill"; bowl: number;
  quietS: number; quietOrigin: Vector3;
  probes: Probe[];
};
type Probe = {offset: Vector3; radius: number};
type Surface = {
  mesh: Mesh; bowl: number; matrix: Matrix4; bounds: Box3; triangles: {t: Triangle; bounds: Box3}[];
  placement?: {dish: Object3D; local: Matrix4};
};
type Hit = {at: number; n: Vector3; depth: number; bowl: number; interior: boolean};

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

function surface(mesh: Mesh, bowl: number): Surface {
  const matrix = new Matrix4(); matrix.elements.fill(NaN);
  return {mesh, bowl, matrix, bounds: new Box3(), triangles: []};
}

function updateSurface(s: Surface) {
  const mesh = s.mesh;
  const owner = s.placement?.dish ?? mesh;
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
    s.triangles.push({t, bounds}); s.bounds.union(bounds);
  }
}

// Conservative advancement against every face, edge and vertex of the actual mesh:
// the closest point supplies a separating plane and its gap bounds the safe advance.
function sweepTriangle(from: Vector3, travel: Vector3, radius: number, tri: Triangle, limit: number) {
  const center = from.clone(), closest = new Vector3(), n = new Vector3();
  let at = 0;
  for (let i = 0; i < 16; i++) {
    tri.closestPointToPoint(center, closest);
    n.subVectors(center, closest);
    const distance = n.length();
    if (distance < 1e-12) tri.getNormal(n); else n.multiplyScalar(1 / distance);
    const closing = -travel.dot(n);
    if (distance < radius - 1e-6) return {at, n, depth: radius - distance};
    if (closing <= 1e-11) return;
    if (distance <= radius + 1e-6) return {at, n, depth: 0};
    at += (distance - radius) / closing;
    if (at > limit) return;
    center.copy(from).addScaledVector(travel, at);
  }
  // Gently grazing a sharp edge can converge slowly; stop at the last proven safe point.
  return {at, n, depth: 0};
}

/** Can the measured contact normals and their Coulomb tangents resist gravity?
 * An elbow wedged between two others may be supported although neither face alone can hold it. */
function supportsWeight(normals: Vector3[]) {
  const residual = new Vector3(0, -1, 0);
  for (let i = 0; i < 24; i++) {
    for (const n of normals) {
      const normalImpulse = Math.max(0, -residual.dot(n));
      if (normalImpulse === 0) continue;
      residual.addScaledVector(n, normalImpulse);
      const tangent = residual.length();
      if (tangent) residual.multiplyScalar(Math.max(0, 1 - foodFriction * normalImpulse / tangent));
    }
    if (residual.lengthSq() < 1e-8) return true;
  }
  return false;
}

/** Equal-mass cooked elbow parcels. The bounding sphere encloses every actual cooked CAD vertex.
 * Airborne pieces hit the moving receiver geometry and previously deposited pieces before a bowl is credited. */
export class ServingPasta {
  readonly root = new Group();
  private readonly held: InstancedMesh;
  private readonly outside: InstancedMesh;
  private readonly radius: number;
  private readonly bands: Probe[];
  private readonly probeReach: number;
  private piecesPerKg = 0;
  private readonly pieces: Piece[] = [];
  private readonly dishes = [0, 0, 0, 0, 0];
  private bowls: ReturnType<typeof bowlAperture>[] = [];
  private surfaces: Surface[] = [];
  private readonly rim: Object3D;
  private prior?: {at: Vector3; q: Quaternion; time: number};
  private taken = 0;
  private spilled = 0;
  private lastScoop = -Infinity;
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
    this.held = new InstancedMesh(cooked.geometry, cooked.material, Math.ceil(cooked.instanceMatrix.count / 25));
    this.outside = new InstancedMesh(cooked.geometry, cooked.material, cooked.instanceMatrix.count);
    this.held.name = "spoonful-pasta"; this.outside.name = "cooked macaroni at the family bowls";
    this.root.name = "Cooked macaroni service";
    this.root.add(this.outside);
    for (const m of [this.held, this.outside]) { m.frustumCulled = false; m.userData.liquid = true; }
    this.reset();
  }

  reset() {
    this.pieces.length = this.surfaces.length = this.bowls.length = 0;
    this.dishes.fill(0); this.taken = this.spilled = this.piecesPerKg = 0; this.prior = undefined; this.lastScoop = -Infinity;
    this.lastLanding = undefined;
    this.held.count = this.outside.count = 0; this.held.removeFromParent();
  }

  get active() { return this.taken > 0; }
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
    if (!(kg > 1e-8 && stockKg > 0 && this.cooked.count && time > this.lastScoop) ||
      this.pieces.some(p => p.state === "held" || p.state === "air")) return false;
    // A raw shift can lose elbows while draining; use the actual settled hotel
    // population and mass at the first scoop, including a partially served opening.
    if (!this.piecesPerKg) this.piecesPerKg = this.cooked.count / stockKg;
    const count = Math.max(1, Math.round((this.taken + kg) * this.piecesPerKg) - Math.round(this.taken * this.piecesPerKg));
    if (count > this.held.instanceMatrix.count || this.pieces.length + count > this.outside.instanceMatrix.count) return false;
    this.lastScoop = time;
    if (!this.bowls.length) {
      const {bowls, obstructions} = this.vessels();
      this.bowls = bowls.map(bowlAperture);
      if (this.bowls.length !== this.dishes.length) throw new Error("Missing family macaroni bowls");
      this.surfaces = this.bowls.map((b, i) => surface(b.shell, i));
      for (const node of obstructions ?? []) node.traverse(c => {
        if (c instanceof Mesh && !c.userData.liquid && !(c instanceof InstancedMesh)) this.surfaces.push(surface(c, -1));
      });
    }
    for (let i = 0; i < count; i++) {
      const a = i * Math.PI * (3 - Math.sqrt(5)), layer = Math.floor(i / 12) * this.radius * 1.3;
      const r = (rimRadius - this.radius * 1.6) * Math.sqrt(((i % 12) + 0.5) / 12);
      const p = new Vector3(r * Math.cos(a), 0, r * Math.sin(a));
      p.y = cupBed(p).y + this.radius + layer;
      this.pieces.push({p, v: new Vector3(), q: new Quaternion().setFromAxisAngle(up, a)
        .multiply(new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), Math.PI / 2)),
        kg: kg / count, state: "held", layer, bowl: -1, quietS: 0, quietOrigin: new Vector3(), probes: []});
    }
    this.taken += kg;
    this.prior = {at: this.rim.getWorldPosition(new Vector3()), q: this.rim.getWorldQuaternion(new Quaternion()), time};
    this.draw(); return true;
  }

  private collision(piece: Piece, travel: Vector3): Hit | undefined {
    const from = piece.p, end = from.clone().add(travel);
    const bounds = new Box3().setFromPoints([from, end]).expandByScalar(this.probeReach);
    const swept = piece.probes.map(p => {
      const start = from.clone().add(p.offset), finish = end.clone().add(p.offset);
      return {start, radius: p.radius, box: new Box3().setFromPoints([start, finish]).expandByScalar(p.radius)};
    });
    let first: Hit | undefined;
    for (const s of this.surfaces) {
      if (!s.bounds.intersectsBox(bounds)) continue;
      for (const {t, bounds: box} of s.triangles) {
        if (!bounds.intersectsBox(box)) continue;
        for (const probe of swept) {
          if (!probe.box.intersectsBox(box)) continue;
          const hit = sweepTriangle(probe.start, travel, probe.radius, t, first?.at ?? 1);
          if (!hit || first && hit.at >= first.at) continue;
          const center = from.clone().addScaledVector(travel, hit.at);
          const dish = this.bowls[s.bowl], local = dish?.shell.worldToLocal(center);
          // A supported pile can rise above the visible lip. An impact on the
          // outside of the ceramic, or on adjacent steel, cannot credit the dish.
          const interior = Boolean(dish && local && (local.y < dish.height || s.placement) &&
            Math.hypot(local.x, local.z) + this.radius <= dish.radius * Math.cos(Math.PI / dish.segments));
          first = {...hit, bowl: s.bowl, interior};
        }
      }
    }
    const bottom = Math.min(...piece.probes.map(p => p.offset.y - p.radius));
    if (end.y + bottom < 0 && travel.y < 0) {
      const at = Math.max(0, -(from.y + bottom) / travel.y);
      if (at <= (first?.at ?? 1)) first = {at, n: up, depth: Math.max(0,-bottom-from.y), bowl: -1, interior: false};
    }
    return first;
  }

  private supportNormals(piece: Piece, bowl: number) {
    const result: Vector3[] = [];
    const keep = (n: Vector3) => {
      if (!result.some(other => other.dot(n) > 0.99999)) result.push(n);
    };
    for (const s of this.surfaces) {
      if (s.bowl !== bowl || s.bounds.distanceToPoint(piece.p) > this.probeReach + 2e-5) continue;
      for (const {t,bounds} of s.triangles) {
        if (bounds.distanceToPoint(piece.p) > this.probeReach + 2e-5) continue;
        for (const {offset, radius} of piece.probes) {
          const point = piece.p.clone().add(offset), reach = radius + 2e-5;
          if (bounds.distanceToPoint(point) > reach) continue;
          const n = point.clone().sub(t.closestPointToPoint(point, new Vector3()));
          if (n.lengthSq() <= reach * reach && n.lengthSq() > 1e-15) keep(n.normalize());
        }
      }
    }
    return result;
  }

  observe(time: number) {
    const old = this.prior;
    if (!old || time <= old.time) return;
    const at = this.rim.getWorldPosition(new Vector3()), q = this.rim.getWorldQuaternion(new Quaternion());
    const duration = time - old.time;
    this.prior = {at, q, time};
    if (!this.pieces.some(p => p.state === "held" || p.state === "air")) {this.draw(); return;}
    for (const s of this.surfaces) updateSurface(s);
    const steps = Math.max(1, Math.ceil(duration * 120)), dt = duration / steps;
    for (let i = 1; i <= steps; i++) {
      const fraction = i / steps, rim = old.at.clone().lerp(at, fraction);
      const priorRim = old.at.clone().lerp(at, (i - 1) / steps);
      const rotation = old.q.clone().slerp(q, fraction), was = old.q.clone().slerp(q, (i - 1) / steps);
      const localG = new Vector3(0, -gravity, 0).applyQuaternion(rotation.clone().invert());
      for (const p of this.pieces) {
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
          if (this.pieces.some(other => other.state === "air" && other.p.distanceToSquared(outlet) < 4 * this.radius ** 2)) {
            p.p.copy(start); p.v.set(0, 0, 0); continue;
          }
          p.p.copy(outlet);
          p.v.subVectors(p.p, from).multiplyScalar(1 / dt);
          p.q.premultiply(rotation); p.state = "air";
          p.probes = this.bands.map(b => ({offset: b.offset.clone().applyQuaternion(p.q), radius: b.radius}));
          continue;
        }
        if (p.state !== "air") continue;
        p.v.y -= gravity * dt / 2;
        let remaining = dt;
        const normals: Vector3[] = [];
        const acceptedTravel = new Vector3();
        let loadBearing = false;
        for (let contact = 0; contact < 5 && remaining > 1e-8; contact++) {
          const step = p.v.clone().multiplyScalar(remaining), hit = this.collision(p, step);
          if (!hit) {p.p.add(step); remaining = 0; break;}
          acceptedTravel.addScaledVector(step, hit.at);
          p.p.addScaledVector(step, hit.at).addScaledVector(hit.n, hit.depth + 0.000002);
          remaining *= 1 - hit.at;
          const vn = Math.min(0, p.v.dot(hit.n));
          p.v.addScaledVector(hit.n, -vn);
          const tangent = p.v.length();
          if (tangent) p.v.multiplyScalar(Math.max(0, 1 + foodFriction * vn / tangent));
          normals.push(hit.n);
          loadBearing ||= hit.n.y > 0.05;
          if (p.v.lengthSq() > 0.14 ** 2) continue;
          // The individual face impulses of a wedged tube may cycle even after its
          // accepted centre stops moving. Require sustained contact under gravity
          // in the same micron-scale neighbourhood before putting that contact island to sleep.
          const resting = supportsWeight(normals) || supportsWeight(this.supportNormals(p, hit.bowl)) ||
            loadBearing && p.quietS >= 0.20;
          if (!resting) continue;
          p.v.set(0, 0, 0);
          if (hit.interior) {
            const dish = this.bowls[hit.bowl]!.shell;
            this.lastLanding = {bowl: hit.bowl, world: p.p.clone()};
            p.state = "dish"; p.bowl = hit.bowl;
            dish.worldToLocal(p.p); p.q.premultiply(dish.getWorldQuaternion(new Quaternion()).invert());
            // Once resting, its full toroidal tube (including the hole) supports
            // incoming food at exactly the matrix used for the rendered instance.
            const support = surface(this.outside, hit.bowl);
            support.placement = {dish, local: new Matrix4().compose(p.p, p.q, unit)};
            updateSurface(support); this.surfaces.push(support);
            this.dishes[hit.bowl]! += p.kg;
          } else {p.state = "spill"; this.spilled += p.kg;}
          break;
        }
        if (p.state === "air") {
          // A tight cluster can exhaust the contact iterations without admitting
          // a measurable step. Discard velocity from rejected time; otherwise a
          // stationary, supported elbow keeps integrating gravitational energy.
          if (remaining > 1e-8) p.v.copy(acceptedTravel).divideScalar(dt);
          p.v.y -= gravity * dt / 2;
          if (!loadBearing || p.p.distanceToSquared(p.quietOrigin) > 0.0001 ** 2) {
            p.quietOrigin.copy(p.p); p.quietS = 0;
          } else p.quietS += dt;
        }
      }
    }
    this.draw();
  }

  private draw() {
    const matrix = new Matrix4();
    this.held.count = this.outside.count = 0;
    for (const p of this.pieces) {
      matrix.compose(p.p, p.q, unit);
      if (p.state === "held") this.held.setMatrixAt(this.held.count++, matrix);
      else {
        if (p.state === "dish") matrix.premultiply(this.bowls[p.bowl]!.shell.matrixWorld);
        this.outside.setMatrixAt(this.outside.count++, matrix);
      }
    }
    if (this.held.count && !this.held.parent) this.rim.add(this.held);
    if (!this.held.count) this.held.removeFromParent();
    this.held.instanceMatrix.needsUpdate = this.outside.instanceMatrix.needsUpdate = true;
  }
}
