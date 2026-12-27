import { Box3, BufferGeometry, Float32BufferAttribute, Matrix4, Mesh, type Object3D, Quaternion, Raycaster, Vector3 } from "three";
import type { MealDock } from "./meal_service";
import { receivingPan } from "./meal_soup_transfer";
import { paintPrismaticSurface, positiveColumns } from "./stockpot_finish";
import { HotPanCarry } from "./meal_hot_carry";
import type { StaffFrame, StaffMotionProposal } from "./kitchen_staff";
import type { RigidPose } from "./spatial_contacts";

const density = 1000, gravity = 9.80665;
const up = new Vector3(0, 1, 0);
type Discharge = { kg: number; at: Vector3; velocity: Vector3 };

/** Hydrostatic overflow of the catalog straight-sided half GN into free flight.
 * The original pan has a 3 mm bottom, a 4 mm folded lip and an 18 mm interior inset. */
export class ServingPan {
  readonly mouth: ReturnType<typeof receivingPan>;
  private readonly centre: Vector3;
  private readonly half: [number, number, number];
  private readonly inner: Vector3[];
  private readonly outer: Vector3[];
  private readonly footprint: Vector3[];

  constructor(private readonly pan: Object3D) {
    const g = this.mouth = receivingPan(pan);
    const height = g.capacityKg / (4 * g.hx * g.hz * density);
    this.centre = g.lip.clone().addScaledVector(up, -0.004 - height / 2);
    this.half = [g.hx, height / 2, g.hz];
    this.inner = [];
    this.outer = [];
    this.footprint = [];
    for (const [x, z] of [[-1, -1], [1, -1], [1, 1], [-1, 1]] as const) {
      this.footprint.push(new Vector3(x * g.hx, 0, z * g.hz));
      // The rolled return begins 16 mm inboard of the true outside edge.
      this.inner.push(g.lip.clone().add(new Vector3(x * (g.hx + 0.002), 0, z * (g.hz + 0.002))));
      this.outer.push(g.lip.clone().add(new Vector3(x * (g.hx + 0.018), 0, z * (g.hz + 0.018))));
    }
  }

  /** Exactly integrate the clipped cuboid in its local axes. Choosing the largest
   * gravity component keeps sections well conditioned even with the pan on edge. */
  private below(level: number, n: number[]) {
    let axis = 0;
    for (let i = 1; i < 3; i++) if (Math.abs(n[i]!) > Math.abs(n[axis]!)) axis = i;
    const a = (axis + 1) % 3, b = (axis + 2) % 3;
    const columns = [[-1, -1], [1, -1], [1, 1], [-1, 1]].map(([sx, sz]) => {
      const x = sx! * this.half[a]!, z = sz! * this.half[b]!;
      return { x, z, h: this.half[axis]! + (level - n[a]! * x - n[b]! * z) / Math.abs(n[axis]!) };
    });
    return Math.max(0, positiveColumns(columns, 0).v - positiveColumns(columns, 2 * this.half[axis]!).v) * density;
  }

  /** The still liquid below the lowest folded edge at this inclination. */
  retainedAt(q: Quaternion) {
    const n = up.clone().applyQuaternion(q.clone().invert());
    const rim = Math.min(...this.inner.map((p, i) => Math.max(p.dot(n), this.outer[i]!.dot(n))));
    return this.below(rim - this.centre.dot(n), n.toArray());
  }
  private surfaceLevel(kg: number, n: number[]) {
    const span = this.half.reduce((s, half, i) => s + half * Math.abs(n[i]!), 0);
    let lo = -span, hi = span;
    for (let i = 0; i < 28; i++) {
      const middle = (lo + hi) / 2;
      if (this.below(middle, n) < kg) lo = middle; else hi = middle;
    }
    return (lo + hi) / 2;
  }
  /** Render the same horizontal plane that drives the jets, inside the tilted steel. */
  paint(kg: number) {
    const name = "free surface in the tipped soup hotel";
    const q = this.pan.getWorldQuaternion(new Quaternion()), n = up.clone().applyQuaternion(q.invert());
    let surface = this.pan.getObjectByName(name);
    if (kg <= 1e-6 || n.y > 1 - 1e-9) {
      if (surface) surface.visible = false;
      return false;
    }
    if (!surface) {
      const levelFood = this.pan.getObjectByName("soup-serving-surface");
      if (!(levelFood instanceof Mesh)) throw new Error("Serving pan has no liquid material");
      const geometry = new BufferGeometry();
      // A plane cuts a rectangular prism in at most six sides.
      for (const attribute of ["position", "normal"]) geometry.setAttribute(attribute, new Float32BufferAttribute(6 * 3 * 3, 3));
      surface = new Mesh(geometry, levelFood.material);
      surface.name = name; surface.userData.liquid = true; surface.frustumCulled = false;
      this.pan.add(surface);
    }
    if (!(surface instanceof Mesh)) throw new Error("Hotel free surface is not a mesh");
    surface.visible = true;
    const floor = this.centre.clone().addScaledVector(up, -this.half[1]!);
    const level = this.surfaceLevel(kg, n.toArray()) + this.centre.dot(n);
    paintPrismaticSurface(surface.geometry, this.footprint, floor, 2 * this.half[1]!, n, level);
    return true;
  }

  discharge(stockKg: number, dt: number, trial?: PanPose): Discharge[] {
    if (!(stockKg > 0 && dt > 0) || !Number.isFinite(stockKg + dt)) return [];
    this.pan.updateWorldMatrix(true, false);
    const q = trial?.q ?? this.pan.getWorldQuaternion(new Quaternion());
    const origin = trial?.origin ?? this.pan.getWorldPosition(new Vector3());
    const world = (p: Vector3) => p.clone().applyQuaternion(q).add(origin);
    const centre = world(this.centre);
    const v = up.clone().applyQuaternion(q.clone().invert());
    if (v.y >= 1 - 1e-12 && stockKg <= this.mouth.capacityKg) return [];
    const n = v.toArray();
    const inside = this.inner.map(world);
    const outside = this.outer.map(world);
    const barriers = inside.map((p, i) => Math.max(p.y, outside[i]!.y));
    const spillLevel = Math.min(...barriers) - centre.y;
    const available = stockKg - this.below(spillLevel, n);
    if (available <= 1e-10) return [];
    let level = this.surfaceLevel(stockKg, n) + centre.y;
    if (stockKg > this.mouth.capacityKg) {
      // Clipping the interior prism saturates at its rated capacity. Surplus stock
      // stands above the folded rim and supplies a finite head even at zero roll.
      const [hx, hy, hz] = this.half;
      const projectedArea = 4 * (hy * hz * Math.abs(v.x) + hx * hz * Math.abs(v.y) + hx * hy * Math.abs(v.z));
      const extraHead = (stockKg - this.mouth.capacityKg) / (density * projectedArea);
      level = Math.max(level, spillLevel + centre.y) + extraHead;
    }
    const streams: Discharge[] = [];
    for (let i = 0; i < 4; i++) {
      let a = i, b = (i + 1) % 4;
      if (barriers[a]! > barriers[b]!) [a, b] = [b, a];
      const head = level - barriers[a]!, rise = barriers[b]! - barriers[a]!;
      if (head <= 0) continue;
      const wet = rise > 1e-12 ? Math.min(1, head / rise) : 1;
      const length = inside[a]!.distanceTo(inside[b]!);
      // Integrate the ordinary rectangular sharp-crested weir along the two
      // sides of a low corner. Separate jets can land in different receivers.
      for (let j = 0; j < 4; j++) {
        const t = wet * (j + 0.5) / 4, h = Math.max(0, head - t * rise);
        const kg = (2 / 3) * 0.64 * density * Math.sqrt(2 * gravity) * h ** 1.5 * length * wet / 4 * dt;
        const at = outside[a]!.clone().lerp(outside[b]!, t);
        const velocity = at.clone().sub(inside[a]!.clone().lerp(inside[b]!, t));
        velocity.y = 0;
        velocity.normalize().multiplyScalar(0.45 * Math.sqrt(2 * gravity * h));
        streams.push({ kg, at, velocity });
      }
    }
    const weight = streams.reduce((s, p) => s + p.kg, 0);
    if (weight > available) for (const p of streams) p.kg *= available / weight;
    return streams;
  }
}

type FinishPhase = "grip" | "raise" | "over-bowl" | "pour" | "level" | "return" | "seat" | "clear" | "withdraw" | "done";
type PanPose = { origin: Vector3; q: Quaternion };

/** Level the base about its lowest corner without pushing that corner through the worktop. */
export function levelHotelAtCorner(pose: PanPose, feet: readonly Vector3[], supportY: number): PanPose | undefined {
  let low = Infinity, high = -Infinity, pivot: Vector3 | undefined;
  for (const foot of feet) {
    const y = foot.clone().applyQuaternion(pose.q).y + pose.origin.y;
    if (y < low) { low = y; pivot = foot; }
    high = Math.max(high, y);
  }
  if (!pivot || high - low <= .0005 || low > supportY + .015) return;
  const q = new Quaternion().setFromUnitVectors(up.clone().applyQuaternion(pose.q), up).multiply(pose.q);
  const point = pivot.clone().applyQuaternion(pose.q).add(pose.origin);
  // Leave finger control enough room to level the opposite flange before descending again.
  point.y = Math.max(point.y, supportY + .003);
  return {q, origin:point.sub(pivot.clone().applyQuaternion(q))};
}

/** Find the closest level set-down on the fitted worktop. The cook can miss
 * the lowering target by 8 mm, toward the aisle where the marine edge rolls up. */
export function flatHotelSeat(origin: Vector3, rotation: Quaternion, steel: Box3, dock: MealDock, support: Object3D) {
  const normal = new Vector3(Math.cos(dock.yaw), 0, -Math.sin(dock.yaw));
  const height = dock.work[2], down = new Vector3(0, -1, 0), ray = new Raycaster();
  ray.layers.mask = support.layers.mask;
  const corners: Vector3[] = [];
  for (const x of [steel.min.x, steel.max.x]) for (const z of [steel.min.z, steel.max.z]) {
    corners.push(new Vector3(x, steel.min.y, z).applyQuaternion(rotation).add(origin));
  }
  for (let step = 0; step <= 10; step++) {
    const inset = step * .008;
    const onFlat = corners.every(corner => {
      ray.set(corner.clone().addScaledVector(normal, inset - .008).setY(height + .10), down);
      const hit = ray.intersectObject(support, false)[0];
      return hit?.face && Math.abs(hit.point.y - height) < .0001 &&
        hit.face.normal.clone().transformDirection(support.matrixWorld).y > .99999;
    });
    if (onFlat) return origin.clone().addScaledVector(normal, inset);
  }
  return undefined;
}

/** A cook staggers both hands on the folded rim. Both accepted hands
 * turn the corner above the receiver. The hotel returns to its own original seat. */
export class ServingPanAction {
  private readonly carry: HotPanCarry;
  private readonly original: PanPose;
  private readonly seat: PanPose;
  private readonly foundSeat: boolean;
  private readonly supportHeightM: number;
  private readonly axis: Vector3;
  private readonly corner: Vector3;
  private readonly flow: ServingPan;
  private readonly localGripAxis: Vector3;
  private readonly solidCorners: Vector3[] = [];
  private readonly baseCorners: Vector3[];
  private readonly railTop: number;
  private readonly obstructions: Box3[];
  private readonly towardCook: Vector3;
  private phase: FinishPhase = "grip";
  private waypoint?: PanPose;
  private revision = 0;
  private dish = 0;
  private returning = false;
  private stockKg = 0;
  private pourAngle = 0;
  private lastMeter = -Infinity;

  constructor(readonly source: Object3D, private readonly bowls: readonly {shell: Object3D; height: number; radius: number}[], readonly worker: string,
    dock: MealDock, support?: Object3D, obstructions: readonly Object3D[] = []) {
    this.towardCook = new Vector3(-Math.cos(dock.yaw), 0, Math.sin(dock.yaw));
    this.original = this.pose();
    this.carry = new HotPanCarry(source, "serve");
    const g = this.carry.grips();
    const downhill = g.left.clone().sub(g.right).normalize();
    this.axis = up.clone().cross(downhill).normalize();
    const local = downhill.applyQuaternion(this.original.q.clone().invert());
    this.localGripAxis = local.clone();
    this.flow = new ServingPan(source);
    const mouth = this.flow.mouth;
    this.railTop = source.localToWorld(mouth.lip.clone()).y;
    this.obstructions = obstructions.filter(n=>n.visible).map(n=>new Box3().setFromObject(n,true));
    source.updateWorldMatrix(true, true);
    source.traverseVisible(n => {
      if (!(n instanceof Mesh) || n.userData.liquid) return;
      if (!n.geometry.boundingBox) n.geometry.computeBoundingBox();
      const box = n.geometry.boundingBox!;
      for (const x of [box.min.x,box.max.x]) for (const y of [box.min.y,box.max.y]) for (const z of [box.min.z,box.max.z]) {
        this.solidCorners.push(source.worldToLocal(n.localToWorld(new Vector3(x,y,z))));
      }
    });
    const floor = Math.min(...this.solidCorners.map(p => p.y));
    this.baseCorners = this.solidCorners.filter(p => p.y <= floor + 0.001);
    // The full hotel can arrive resting on one low edge. Level the empty base,
    // then lower it onto the flat sheet clear of the worktable's raised edge.
    const resting = new Quaternion().setFromUnitVectors(up.clone().applyQuaternion(this.original.q), up)
      .multiply(this.original.q);
    this.supportHeightM = dock.work[2] - floor;
    // Aim inside the 2 mm support band. A goal exactly on the nominal plane
    // tries to lower the first corner further after the steel has arrested it.
    const origin = this.original.origin.clone().setY(this.supportHeightM + 0.001);
    const flat = support ? flatHotelSeat(origin, resting, new Box3().setFromPoints(this.solidCorners), dock, support) : origin;
    this.foundSeat = flat !== undefined;
    this.seat = { q: resting, origin: flat ?? origin };
    this.corner = mouth.lip.clone().add(new Vector3(Math.sign(local.x) * (mouth.hx + 0.018), 0, Math.sign(local.z) * (mouth.hz + 0.018)));
  }
  private pose(): PanPose {
    return { origin: this.source.getWorldPosition(new Vector3()), q: this.source.getWorldQuaternion(new Quaternion()) };
  }
  get held() { return this.phase !== "grip" && this.phase !== "clear" && this.phase !== "withdraw" && !this.done; }
  get step() { return this.phase; }
  get done() { return this.phase === "done"; }
  private lifted(from: PanPose): PanPose {
    return { origin: from.origin.clone().addScaledVector(up, 0.17), q: from.q.clone() };
  }
  private atBowl(angle: number): PanPose {
    const q = new Quaternion().setFromAxisAngle(this.axis, angle).multiply(this.original.q);
    const dish = this.bowls[this.dish]!;
    // Tip over the near third of the ceramic opening. Reaching across its
    // centre at full tilt puts the upper flange beyond the cook's right hand.
    const mouth = dish.shell.localToWorld(new Vector3(0, dish.height + 0.035, 0))
      .addScaledVector(this.towardCook, dish.radius / 3);
    const origin = mouth.clone().sub(this.corner.clone().applyQuaternion(q));
    const bounds = new Box3().setFromPoints(this.solidCorners.map(p=>p.clone().applyQuaternion(q).add(origin)));
    const rimY = dish.shell.localToWorld(new Vector3(0, dish.height, 0)).y;
    // Lift before sliding over the whole bench. Once at the family, retain
    // clearance above any pan, rack or metal utensil within the tipped footprint.
    const crossing = this.phase === "over-bowl" || this.phase === "level";
    const top = this.obstructions.reduce((high, b) => crossing ||
      (b.min.x < bounds.max.x + 0.025 && b.max.x > bounds.min.x - 0.025 &&
       b.min.z < bounds.max.z + 0.025 && b.max.z > bounds.min.z - 0.025)
      ? Math.max(high,b.max.y) : high, Math.max(this.railTop, rimY));
    origin.y += Math.max(0,top + 0.016 - bounds.min.y);
    if (angle > 0) {
      const jets = this.flow.discharge(this.stockKg, 1 / 30, { origin, q });
      const kg = jets.reduce((s, j) => s + j.kg, 0);
      if (kg > 0) {
        const land = new Vector3();
        for (const jet of jets) {
          const t = Math.sqrt(2 * Math.max(0, jet.at.y - rimY) / gravity);
          land.addScaledVector(jet.at.clone().addScaledVector(jet.velocity, t), jet.kg / kg);
        }
        origin.x += mouth.x - land.x;
        origin.z += mouth.z - land.z;
      }
    }
    return { q, origin };
  }
  private meterAngle(stockKg: number, stillNeededKg: number) {
    const here = this.pose(), present = this.localGripAxis.clone().applyQuaternion(here.q);
    const gripAtRest = this.localGripAxis.clone().applyQuaternion(this.original.q);
    const predicted = (angle: number) => new Quaternion()
      .setFromUnitVectors(present, gripAtRest.clone().applyAxisAngle(this.axis, angle)).multiply(here.q);
    const emptying = this.dish === this.bowls.length - 1 && stockKg < 0.025;
    // Re-evaluate the *accepted* flange inclination. A two-hand carry does not
    // command twist about the line between the two actual grips. Aim for a
    // declining flow as the outstanding family weight (including flight) shrinks.
    const sample = 1 / 30, wanted = sample * Math.min(0.065, Math.max(0, stillNeededKg) / 1.4);
    let lo = 0, hi = emptying ? 2.10 : 1.72;
    for (let i = 0; i < 26; i++) {
      const angle = (lo + hi) / 2;
      const q = predicted(angle);
      // To empty the last folded lip, turn the accepted pan past vertical.
      // It can rotate about the grip line even when both wrists reach their sites.
      const more = emptying ? up.clone().applyQuaternion(q).y > -0.11 || this.flow.retainedAt(q) > 1e-9
        : this.flow.discharge(stockKg, sample, { origin: here.origin, q }).reduce((sum, jet) => sum + jet.kg, 0) < wanted;
      if (more) lo = angle; else hi = angle;
    }
    return hi;
  }
  private goal(): PanPose {
    if (this.phase === "raise") return this.lifted(this.original);
    if (this.phase === "return") return this.lifted(this.seat);
    if (this.phase === "over-bowl" || this.phase === "level") return this.atBowl(0);
    if (this.phase === "pour") return this.atBowl(this.pourAngle);
    return this.phase === "grip" ? this.original : this.seat;
  }
  private switchTo(next: FinishPhase) { this.phase = next; this.waypoint = undefined; this.revision++; }
  private reached(a: PanPose, b: PanPose, toleranceM = 0.012) {
    const from = this.carry.gripsAt(a.origin, a.q), to = this.carry.gripsAt(b.origin, b.q);
    return Math.max(from.left.distanceTo(to.left), from.right.distanceTo(to.right)) < toleranceM;
  }
  private target() {
    if (this.waypoint) return this.waypoint;
    const here = this.pose(), goal = this.goal();
    if (this.phase === "seat") {
      const floorY = this.supportHeightM + this.baseCorners[0]!.y;
      const level = levelHotelAtCorner(here, this.baseCorners, floorY);
      if (level) return this.waypoint = level;
    }
    const distance = here.origin.distanceTo(goal.origin), angle = here.q.angleTo(goal.q);
    const stepAngle = this.phase === "pour" ? 0.045 : 0.12;
    const t = Math.min(1, 0.045 / Math.max(1e-8, distance), stepAngle / Math.max(1e-8, angle));
    return this.waypoint = { origin: here.origin.lerp(goal.origin, t), q: here.q.slerp(goal.q, t) };
  }
  private handTargets() {
    const point = this.target(), g = this.carry.gripsAt(point.origin, point.q);
    if (this.phase === "clear" || this.phase === "withdraw" || this.done) {
      const back = this.phase === "clear" ? 0 : -0.28;
      const offset = new Vector3(back, 0.145, 0).applyQuaternion(this.original.q);
      g.right.add(offset); g.left.add(offset);
    }
    return g;
  }
  plan(ordinal: number) {
    const g = this.handTargets();
    const stancePoint = g.right.clone().lerp(g.left, 0.5);
    if (this.phase === "grip" || this.phase === "raise" || this.phase === "return" ||
      this.phase === "seat" || this.phase === "clear" || this.phase === "withdraw") {
      // Approach the back flange around the vacant outside corner. Standing
      // square to the pan puts the rear forearm down through its sidewall.
      const returning = this.phase !== "grip" && this.phase !== "raise";
      // Give the trailing forearm room outside the wall before setting the empty
      // pan down. Once its weight is on the steel the cook releases both flanges.
      stancePoint.addScaledVector(new Vector3(0, 0, -1).applyQuaternion(this.original.q), returning ? 0.19 : 0.13);
    }
    if (this.phase === "over-bowl" || this.phase === "pour" || this.phase === "level") {
      // Keep the elbow on the aisle side of a raised bail while tipping. As the
      // wrist passes its far edge, step back in to keep both flange grips in reach.
      const forward = new Vector3(1, 0, 0).applyQuaternion(this.original.q);
      forward.setY(0).normalize();
      const across = new Vector3(-forward.z, 0, forward.x);
      const toCenter = new Vector3(), size = new Vector3();
      let backstep = 0;
      for (const obstruction of this.obstructions) {
        if (obstruction.max.y <= this.railTop + 0.020) continue;
        obstruction.getCenter(toCenter).sub(g.right);
        obstruction.getSize(size);
        const halfWidth = 0.5 * (Math.abs(across.x) * size.x + Math.abs(across.z) * size.z);
        const halfDepth = 0.5 * (Math.abs(forward.x) * size.x + Math.abs(forward.z) * size.z);
        const depth = toCenter.dot(forward);
        if (Math.abs(toCenter.dot(across)) <= halfWidth + 0.080 && Math.abs(depth) <= halfDepth + 0.120) {
          backstep = Math.max(backstep, Math.min(0.085, depth + halfDepth));
        }
      }
      stancePoint.addScaledVector(forward, -backstep);
    }
    return { key: ["soup-pan", this.phase, "soup", ordinal].join("/") + "@" + this.revision,
      toolId: "soup-pan" as const, target: g.right, leftTarget: g.left, held: this.held,
      stancePoint, gesture: "touch" as const,
      preserveGripDuringWalk: this.held || this.phase === "clear" || this.phase === "withdraw" };
  }
  update(f: StaffFrame, ordinal: number, airborne: number, stockKg: number, familyNeedKg: number, onSteel?: () => boolean) {
    if (this.done || f.staff_id !== this.worker || f.phase !== "working" ||
      !Number.isFinite(f.time_s) || !Number.isFinite(airborne) ||
      !Number.isFinite(stockKg) || !Number.isFinite(familyNeedKg)) return;
    this.stockKg = stockKg;
    const here = this.pose();
    if (this.phase === "clear" || this.phase === "withdraw") {
      const sites = this.handTargets(), right = f.sockets.pinch_grip_R, left = f.sockets.grip_L;
      if (sites.right.distanceTo(new Vector3(right[0], right[2], -right[1])) < 0.021 &&
        sites.left.distanceTo(new Vector3(left[0], left[2], -left[1])) < 0.021)
        this.switchTo(this.phase === "clear" ? "withdraw" : "done");
      return;
    }
    if (!this.carry.atGrip(f)) return;
    if (this.phase === "grip") { this.dish = Math.floor(ordinal / 5); this.switchTo("raise"); return; }
    if (this.phase === "pour" && (ordinal >= 25 || this.dish !== Math.floor(ordinal / 5))) {
      this.returning = ordinal >= 25;
      this.switchTo("level"); return;
    }
    if (this.phase === "pour" && f.time_s - this.lastMeter >= 0.20) {
      this.lastMeter = f.time_s;
      const angle = this.meterAngle(stockKg, familyNeedKg - airborne);
      if (Math.abs(this.pourAngle - angle) > 1e-8) {
        this.pourAngle = angle;
        this.waypoint = undefined; this.revision++;
      }
    }
    if (this.phase === "seat" && here.origin.distanceTo(this.seat.origin) < 0.007 &&
      this.baseCorners.every(p => {
        const actualY = p.clone().applyQuaternion(here.q).y + here.origin.y;
        const seatedY = p.clone().applyQuaternion(this.seat.q).y + this.supportHeightM;
        return Math.abs(actualY - seatedY) < 0.002;
      }) && onSteel?.()) { this.switchTo("clear"); return; }
    if (!this.waypoint || !this.reached(here, this.waypoint)) return;
    if (this.phase === "seat") {
      // A wrist can reach the last intermediate waypoint while the base still
      // hovers 10 mm over the steel. Keep lowering toward the actual seat.
      // The collision solver may accept a low corner after the final wrist
      // target was issued. Replan from the weight-bearing pose on that tick.
      const correction = levelHotelAtCorner(here, this.baseCorners, this.supportHeightM + this.baseCorners[0]!.y);
      if (correction || this.waypoint.origin.distanceToSquared(this.seat.origin) > 1e-12 ||
        this.waypoint.q.angleTo(this.seat.q) > 1e-6) {
        this.waypoint = correction; this.revision++;
      }
      return;
    }
    const goal = this.goal();
    // Both accepted hands have approached the current waypoint. During a pour,
    // send the remaining bounded steps all the way to the metered flange sites:
    // a 12 mm wrist error can leave the entire surface below the folded lip.
    const atGoal = this.phase === "pour"
      ? this.reached(this.waypoint, goal, 1e-6)
      : this.reached(here, goal);
    if (!atGoal) { this.waypoint = undefined; this.revision++; return; }
    if (this.phase === "raise") this.switchTo("over-bowl");
    else if (this.phase === "over-bowl") {
      this.pourAngle = this.meterAngle(stockKg, familyNeedKg - airborne);
      this.lastMeter = f.time_s;
      this.switchTo("pour");
    }
    else if (this.phase === "level" && airborne < 1e-8) {
      if (this.returning || ordinal >= 25) this.switchTo("return");
      else { this.dish = Math.floor(ordinal / 5); this.switchTo("over-bowl"); }
    } else if (this.phase === "return") {
      // Level the steel while both flanges are still above the table. If the
      // first corner touches on a slope the next downward stroke wedges it.
      const heights = this.baseCorners.map(p => p.clone().applyQuaternion(here.q).y);
      if (this.foundSeat && Math.max(...heights) - Math.min(...heights) < 0.0005) this.switchTo("seat");
      else if (this.waypoint.q.angleTo(this.seat.q) > 1e-6) {
        this.waypoint = undefined; this.revision++;
      }
    }
  }
  physical(proposals: readonly StaffMotionProposal[]) {
    const actor = this.held && proposals.find(p => p.staff_id === this.worker);
    return { id: "soup-pan", mesh: this.source, holder: this.held ? this.worker : null,
      motion: actor ? this.carry.motion(actor, this.phase !== "return" && this.phase !== "seat") : undefined };
  }
  accept(pose: RigidPose) {
    const at = new Vector3(pose.p[0], pose.p[2], -pose.p[1]);
    const q = new Quaternion(pose.q[0], pose.q[2], -pose.q[1], pose.q[3]);
    const world = new Matrix4().compose(at, q, new Vector3(1, 1, 1));
    if (this.source.parent) world.premultiply(this.source.parent.matrixWorld.clone().invert());
    world.decompose(this.source.position, this.source.quaternion, this.source.scale);
    this.source.updateWorldMatrix(false, true);
  }
}
