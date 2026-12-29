import {
  Box3,
  BufferGeometry,
  DoubleSide,
  Float32BufferAttribute,
  Matrix4,
  Mesh,
  MeshStandardMaterial,
  Object3D,
  Quaternion,
  Vector3,
} from "three";
import type { StaffFrame, StaffHandGripFrame, StaffHeldHandFrame, StaffMotionProposal } from "./kitchen_staff";
import type { PhysicalProp } from "./meal_props";
import { stockpotOpening } from "./meal_pour";
import { kitchenLocalPoseFromThreeMatrix, type RigidPose, type Vec3 } from "./spatial_contacts";

const up = new Vector3(0, 1, 0), one = new Vector3(1, 1, 1), gravity = 9.80665, density = 1000;
const vector = (v: readonly number[]) => new Vector3(v[0], v[2], -v[1]!);
const rotation = (p: RigidPose) => new Quaternion(p.q[0], p.q[2], -p.q[1], p.q[3]);
const pose = (p: Vector3, q: Quaternion): RigidPose => ({ p: [p.x, -p.z, p.y], q: [q.x, -q.z, q.y, q.w] });
const transform = (v: Vector3, p: RigidPose) => v.clone().applyQuaternion(rotation(p)).add(vector(p.p));
const current = (n: Object3D) => {
  n.updateWorldMatrix(true, false);
  return kitchenLocalPoseFromThreeMatrix(n.matrixWorld);
};
function apply(n: Object3D, p: RigidPose) {
  const m = new Matrix4().compose(vector(p.p), rotation(p), one);
  if (n.parent) {
    n.parent.updateWorldMatrix(true, false);
    m.premultiply(n.parent.matrixWorld.clone().invert());
  }
  m.decompose(n.position, n.quaternion, n.scale);
  n.updateWorldMatrix(false, true);
}
function solidBounds(root: Object3D) {
  const bounds = new Box3();
  root.traverseVisible((n) => {
    if (n instanceof Mesh && !n.userData.liquid) {
      if (!n.geometry.boundingBox) n.geometry.computeBoundingBox();
      bounds.union(n.geometry.boundingBox!.clone().applyMatrix4(n.matrixWorld));
    }
  });
  return bounds;
}
function carrySize(bounds: Box3): [number, number, number] {
  const size = bounds.getSize(new Vector3());
  return [size.z, size.x, size.y];
}
type Section = { v: number; x: number; y: number; z: number };
const zero = (): Section => ({ v: 0, x: 0, y: 0, z: 0 });
type Column = { x: number; z: number; h: number };

/** Exact integrals of positive height above each triangle of the kettle floor.
 * The planar free surface is clipped against the actual twenty-sided bore. */
export function positiveColumns(vertices: Column[], offset: number): Section {
  const wet: Column[] = [];
  for (let i = 0; i < vertices.length; i++) {
    const a = vertices[i]!, b = vertices[(i + 1) % vertices.length]!, da = a.h - offset, db = b.h - offset;
    if (da >= 0) wet.push({ x: a.x, z: a.z, h: da });
    if ((da < 0 && db > 0) || (da > 0 && db < 0)) {
      const t = da / (da - db);
      wet.push({ x: a.x + t * (b.x - a.x), z: a.z + t * (b.z - a.z), h: 0 });
    }
  }
  const sum = zero(), a = wet[0];
  if (!a) return sum;
  for (let i = 1; i + 1 < wet.length; i++) {
    const b = wet[i]!,
      c = wet[i + 1]!,
      area = Math.abs((b.x - a.x) * (c.z - a.z) - (b.z - a.z) * (c.x - a.x)) / 2;
    const h = a.h + b.h + c.h;
    sum.v += area * h / 3;
    sum.x += area * ((a.x + b.x + c.x) * h + a.x * a.h + b.x * b.h + c.x * c.h) / 12;
    sum.z += area * ((a.z + b.z + c.z) * h + a.z * a.h + b.z * b.h + c.z * c.h) / 12;
    sum.y += area * (h * h + a.h * a.h + b.h * b.h + c.h * c.h) / 24;
  }
  return sum;
}

export interface RimHardware {
  produce: Object3D;
  produceLoad(): { kg: number; centre: Vector3; size_m: [number, number, number] };
  vegetableRack: Object3D;
  ingredientRack: Object3D;
}

/** Triangulate the level liquid plane inside the actual polygonal bore of a vessel. */
export function paintPrismaticSurface(
  geometry: BufferGeometry, footprint: readonly Vector3[], floor: Vector3,
  height: number, n: Vector3, level: number,
) {
  const outline: Vector3[] = [];
  const edge = (a: Vector3, b: Vector3) => {
    const da = a.dot(n) - level, db = b.dot(n) - level;
    if ((da < 0) === (db < 0)) return;
    const v = a.clone().lerp(b, da / (da - db));
    if (!outline.some((o) => o.distanceToSquared(v) < 1e-14)) outline.push(v);
  };
  for (let i = 0; i < footprint.length; i++) {
    const a = footprint[i]!.clone().add(floor), b = footprint[(i + 1) % footprint.length]!.clone().add(floor);
    const c = a.clone().addScaledVector(up, height), d = b.clone().addScaledVector(up, height);
    edge(a, b); edge(c, d); edge(a, c);
  }
  const middle = new Vector3();
  for (const v of outline) middle.add(v);
  if (outline.length) middle.divideScalar(outline.length);
  const tangent = Math.abs(n.x) < 0.8 ? new Vector3(1, 0, 0) : new Vector3(0, 1, 0);
  tangent.addScaledVector(n, -tangent.dot(n)).normalize();
  const bitangent = n.clone().cross(tangent);
  const angle = (v: Vector3) => {
    const r = v.clone().sub(middle);
    return Math.atan2(r.dot(bitangent), r.dot(tangent));
  };
  outline.sort((a, b) => angle(a) - angle(b));
  const position = geometry.getAttribute("position"), normal = geometry.getAttribute("normal");
  let j = 0;
  for (let i = 0; i < outline.length; i++) {
    for (const v of [middle, outline[i]!, outline[(i + 1) % outline.length]!]) {
      position.setXYZ(j, v.x, v.y, v.z);
      normal.setXYZ(j++, n.x, n.y, n.z);
    }
  }
  position.needsUpdate = true;
  normal.needsUpdate = true;
  geometry.setDrawRange(0, j);
}

/** Geometry and statics of the original 20 qt cylinder, its two original loop handles,
 * and the two steel rests actually clamped around the rim. */
export class StockpotFinish {
  readonly id = "stockpot-soup";
  readonly initial: RigidPose;
  readonly floor: Vector3;
  readonly opening: ReturnType<typeof stockpotOpening>;
  readonly height: number;
  readonly radius: number;
  readonly left: Vector3;
  readonly right: Vector3;
  readonly baseLeft: Vector3;
  readonly baseRight: Vector3;
  acceptedHandles?: { left: Vector3; right: Vector3 };
  heldFrame?: StaffHeldHandFrame;
  private readonly grateCentre: Vector3;
  private rangeSupported: boolean | null = null;
  private readonly footprint: Vector3[] = [];
  private readonly steelCentre: Vector3;
  private hardware?: RimHardware;
  private hardwareHome?: { node: Object3D; parent: Object3D; pose: RigidPose }[];
  private mounted?: { node: Object3D; parent: Object3D }[];
  private hardwareKg = 0;
  private steelAndHardware: Vector3;
  private readonly surface = new Mesh(
    new BufferGeometry(),
    new MeshStandardMaterial({ color: 0x994624, roughness: .3, side: DoubleSide }),
  );
  constructor(readonly pot: Object3D, gratePoint?: Vector3) {
    this.initial = current(pot);
    this.opening = stockpotOpening(pot, "20qt");
    this.grateCentre = gratePoint ? gratePoint.clone() : transform(this.opening.bottomLocal, this.initial);
    const mouth = this.opening.mouth.clone(), p = mouth.clone();
    p.y = this.opening.fixtureFloor + .012;
    this.floor = pot.worldToLocal(p);
    this.radius = this.opening.radius * .955;
    this.height = mouth.y - .006 - (this.opening.fixtureFloor + .012);
    for (let i = 0; i < 20; i++) {
      const a = i * Math.PI / 10;
      this.footprint.push(new Vector3(this.radius * Math.cos(a), 0, this.radius * Math.sin(a)));
    }
    let shell: Mesh | undefined;
    pot.traverseVisible((n) => {
      if (!shell && n instanceof Mesh && n.material.name === "brushed_ss304") shell = n;
    });
    if (!shell) throw new Error("Missing original stockpot rim and handles");
    shell.geometry.computeBoundingBox();
    const bounds = shell.geometry.boundingBox!, middle = bounds.getCenter(new Vector3());
    // Source _build_stockpot locates both loop grip sockets 10 mm inboard of the
    // outer handle ends and 46 mm below the rolled mouth.
    // The two 96 mm loops have 14 mm side rails spanning 34–48 mm
    // off-centre. Use the lower outer edge beside the two ingredient posts.
    const handle = (x: number, z: number, below: number) =>
      pot.worldToLocal(shell!.localToWorld(new Vector3(middle.x + x, bounds.max.y - below, z)));
    this.left = handle(-.041, bounds.min.z + .003, .056);
    this.right = handle(-.041, bounds.max.z - .010, .052);
    this.baseLeft = this.left.clone();
    this.baseRight = this.right.clone();
    // The thermal model supplies the 2.2 kg tare. Weight the original
    // uniform-gauge shell and handle triangles to locate that mass.
    this.steelCentre = new Vector3();
    const positions = shell.geometry.getAttribute("position"), index = shell.geometry.getIndex();
    const local = this.pot.matrixWorld.clone().invert().multiply(shell.matrixWorld);
    let area = 0;
    const vertex = (i: number) =>
      new Vector3().fromBufferAttribute(positions, index ? index.getX(i) : i).applyMatrix4(local);
    for (let i = 0; i < (index?.count ?? positions.count); i += 3) {
      const a = vertex(i),
        b = vertex(i + 1),
        c = vertex(i + 2),
        s = b.clone().sub(a).cross(c.clone().sub(a)).length() / 2;
      this.steelCentre.addScaledVector(a.add(b).add(c), s / 3);
      area += s;
    }
    this.steelCentre.divideScalar(area);
    this.steelAndHardware = this.steelCentre.clone();
    this.surface.name = "horizontal soup surface in tilted 20 qt kettle";
    this.surface.userData.liquid = true;
    this.surface.visible = false;
    this.surface.frustumCulled = false;
    this.surface.geometry.setAttribute(
      "position",
      new Float32BufferAttribute(new Float32Array(64 * 3 * 3), 3),
    );
    this.surface.geometry.setAttribute("normal", new Float32BufferAttribute(new Float32Array(64 * 3 * 3), 3));
    this.pot.add(this.surface);
  }
  bind(hardware: RimHardware) {
    this.hardware = hardware;
    const nodes = [hardware.vegetableRack, hardware.ingredientRack];
    this.hardwareHome = nodes.every((node) => node.parent)
      ? nodes.map((node) => ({ node, parent: node.parent!, pose: current(node) }))
      : undefined;
  }
  get bindings() {
    return this.hardware;
  }
  get assembly() {
    return Boolean(this.mounted);
  }
  mount() {
    if (this.mounted) return;
    if (!this.hardware) throw new Error("Kettle rim hardware was not registered");
    if (!this.hardwareHome) {
      this.hardwareHome = [this.hardware.vegetableRack, this.hardware.ingredientRack].map((node) => {
        if (!node.parent) throw new Error("Kettle rim hardware has no installed parent");
        return { node, parent: node.parent, pose: current(node) };
      });
    }
    this.mounted = [];
    let weight = 2.2;
    this.steelAndHardware.copy(this.steelCentre).multiplyScalar(weight);
    for (const node of [this.hardware.vegetableRack, this.hardware.ingredientRack]) {
      if (!node.parent) throw new Error("Kettle rim hardware has no installed parent");
      this.mounted.push({ node, parent: node.parent });
      this.pot.attach(node);
      node.traverseVisible((n) => {
        if (!(n instanceof Mesh) || n.userData.liquid) return;
        const g = n.geometry, p = g.getAttribute("position"), ix = g.getIndex();
        if (!p) return;
        // Signed tetrahedra give the material volume of each closed tube or pad.
        const origin = n.getWorldPosition(new Vector3()), m = n.matrixWorld;
        let volume = 0;
        const centre = new Vector3();
        const vertex = (i: number) =>
          new Vector3().fromBufferAttribute(p, ix ? ix.getX(i) : i).applyMatrix4(m).sub(origin);
        for (let i = 0; i < (ix?.count ?? p.count); i += 3) {
          const a = vertex(i), b = vertex(i + 1), c = vertex(i + 2), v = a.dot(b.clone().cross(c)) / 6;
          volume += v;
          centre.addScaledVector(a.add(b).add(c), v / 4);
        }
        if (Math.abs(volume) < 1e-12) return;
        const kg = Math.abs(volume) * (n.userData.soupPad ? 1100 : 7900);
        this.steelAndHardware.addScaledVector(
          this.pot.worldToLocal(centre.divideScalar(volume).add(origin)),
          kg,
        );
        weight += kg;
      });
    }
    this.steelAndHardware.divideScalar(weight);
    this.hardwareKg = weight - 2.2;
  }
  reset() {
    apply(this.pot, this.initial);
    this.rangeSupported = null;
    this.release();
    for (const row of this.hardwareHome ?? []) {
      if (row.node.parent !== row.parent) row.parent.attach(row.node);
      apply(row.node, row.pose);
    }
  }
  setRangeSupport(supported: boolean | null) {
    this.rangeSupported = supported;
  }
  release() {
    for (const row of this.mounted ?? []) row.parent.attach(row.node);
    this.mounted = undefined;
    this.acceptedHandles = undefined;
    this.heldFrame = undefined;
    this.left.copy(this.baseLeft);
    this.right.copy(this.baseRight);
    this.hardwareKg = 0;
    this.steelAndHardware.copy(this.steelCentre);
    this.surface.visible = false;
  }
  setCookGrips(leftLocalThree: Vector3, rightLocalThree: Vector3) {
    if (this.acceptedHandles) {
      this.left.copy(this.acceptedHandles.left);
      this.right.copy(this.acceptedHandles.right);
    } else {
      this.left.copy(leftLocalThree);
      this.right.copy(rightLocalThree);
    }
  }
  admitGrip(f: StaffFrame) {
    const leftW = vector(f.sockets.pinch_grip_L);
    const rightW = vector(f.sockets.pinch_grip_R);
    this.pot.updateWorldMatrix(true, false);
    this.acceptedHandles = {
      left: this.pot.worldToLocal(leftW.clone()),
      right: this.pot.worldToLocal(rightW.clone()),
    };
    this.left.copy(this.acceptedHandles.left);
    this.right.copy(this.acceptedHandles.right);
    const sL = f.sockets.pinch_grip_L, sR = f.sockets.pinch_grip_R;
    const span: Vec3 = [sL[0] - sR[0], sL[1] - sR[1], sL[2] - sR[2]];
    const middle: Vec3 = [0.5 * (sL[0] + sR[0]), 0.5 * (sL[1] + sR[1]), 0.5 * (sL[2] + sR[2])];
    this.heldFrame = {
      span,
      hand_L_q: [...f.bones.hand_L!.q],
      hand_R_q: [...f.bones.hand_R!.q],
      pot: {
        middle,
        rest: this.pose(),
        radius_m: this.opening.radius + 0.012,
        half_height_m: this.height * 0.5 + 0.020,
      },
    };
  }
  accept(p: RigidPose) {
    apply(this.pot, p);
  }
  pose() {
    return current(this.pot);
  }
  /** The F1521 pot-on-burner grade applies when the flat base covers the head on the physical range grate. */
  get onRing() {
    if (this.rangeSupported === false) return false;
    const seat = this.pot.worldToLocal(this.grateCentre.clone()).sub(this.opening.bottomLocal);
    const normal = up.clone().applyQuaternion(this.pot.getWorldQuaternion(new Quaternion()));
    // The range's star head has a 52 mm radius. The donor's twenty-sided flat base ends at 94% of rim radius.
    const headRadius = .052, baseApothem = this.opening.radius * .94 * Math.cos(Math.PI / 20);
    // The entire burner face must lie within the resting support tolerance of the physical grate plane.
    const maxGap = Math.abs(seat.y) + headRadius * Math.hypot(normal.x, normal.z);
    return normal.y > 0 && maxGap <= .002 && Math.hypot(seat.x, seat.z) + headRadius <= baseApothem;
  }
  hands(p: RigidPose) {
    return { leftTarget: transform(this.left, p), target: transform(this.right, p) };
  }
  gripError(f: StaffFrame, p = this.pose(), leftPinch = Boolean(this.acceptedHandles)) {
    const hands = this.hands(p);
    const leftSocket = leftPinch ? f.sockets.pinch_grip_L : f.sockets.grip_L;
    return Math.max(
      hands.target.distanceTo(vector(f.sockets.pinch_grip_R)),
      hands.leftTarget.distanceTo(vector(leftSocket)),
    );
  }
  fit(s: StaffMotionProposal, leftPinch = Boolean(this.acceptedHandles)) {
    const left = vector(leftPinch ? s.sockets_to.pinch_grip_L : s.sockets_to.grip_L),
      right = vector(s.sockets_to.pinch_grip_R),
      current = this.pose();
    const from = this.left.clone().sub(this.right), to = left.clone().sub(right);
    if (Math.abs(from.length() - to.length()) > .036) return current;
    const baseline = rotation(this.initial);
    from.applyQuaternion(baseline);
    // The opposed wrists pitch an upright vessel about the cook's fore-aft axis.
    // The measured grip height and lateral separation determine the entire tilt.
    const pitch = Math.atan2(from.y * to.z - from.z * to.y, from.y * to.y + from.z * to.z);
    const q = new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), pitch).multiply(baseline);
    const center = this.left.clone().add(this.right).multiplyScalar(.5).applyQuaternion(q);
    return pose(left.add(right).multiplyScalar(.5).sub(center), q);
  }
  /** Hold the selected lowest lip at the target. The two handles encode the actual
   * roll about the cook's fore-aft axis, rather than an elapsed animation phase. */
  over(aim: Vector3, angle: number, side: 1 | -1 = 1) {
    const q = new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), angle).multiply(rotation(this.initial));
    const e = this.edge(q, side);
    return pose(aim.clone().sub(e.local.clone().applyQuaternion(q)), q);
  }
  translated(offset: Vector3) {
    return pose(vector(this.initial.p).add(offset), rotation(this.initial));
  }
  private edge(q: Quaternion, side: 1 | -1 = 1) {
    const vertical = up.clone().applyQuaternion(q.clone().invert());
    let best = Infinity, local = new Vector3();
    for (const v of this.footprint) {
      // Fluid must clear both the pressed inner lip and the outer rolled edge.
      const inner = this.floor.clone().add(v).addScaledVector(up, this.height);
      const rolling = this.floor.clone().addScaledVector(v, .99 / .955).addScaledVector(
        up,
        this.height + .006,
      );
      const barrier = Math.max(inner.dot(vertical), rolling.dot(vertical));
      if (barrier < best - 1e-10 || Math.abs(best - barrier) < 1e-10 && side * (rolling.z - local.z) > 0) {
        best = barrier;
        local = rolling;
      }
    }
    return { level: best, local };
  }
  private columns(level: number, vertical: Vector3): Section {
    // The finish stops short of 90 degrees; the near vertical divisor remains positive.
    const vy = Math.max(1e-5, vertical.y), base = level - this.floor.dot(vertical);
    const verts = this.footprint.map((p) => ({
      x: p.x,
      z: p.z,
      h: (base - p.x * vertical.x - p.z * vertical.z) / vy,
    }));
    const lo = positiveColumns(verts, 0), hi = positiveColumns(verts, this.height);
    return { v: lo.v - hi.v, x: lo.x - hi.x, z: lo.z - hi.z, y: lo.y - hi.y - this.height * hi.v };
  }
  fluid(kg: number, p = this.pose()) {
    const q = rotation(p), vertical = up.clone().applyQuaternion(q.clone().invert());
    const extent = this.radius * Math.hypot(vertical.x, vertical.z);
    let lo = this.floor.dot(vertical) - extent,
      hi = this.floor.dot(vertical) + extent + this.height * vertical.y;
    for (let i = 0; i < 24; i++) {
      const mid = (lo + hi) / 2;
      if (this.columns(mid, vertical).v * density < kg) lo = mid;
      else hi = mid;
    }
    const level = (lo + hi) / 2, section = this.columns(level, vertical), edge = this.edge(q);
    const wet = section.v > 1e-10
      ? new Vector3(section.x, section.y, section.z).divideScalar(section.v)
      : new Vector3();
    const bottom = Math.min(...this.footprint.map((v) => this.floor.clone().add(v).dot(vertical)));
    return {
      level: level + vector(p.p).y,
      centre: transform(wet.add(this.floor), p),
      edge: transform(edge.local, p),
      head: level - edge.level,
      capacityKg: Math.max(0, this.columns(edge.level, vertical).v * density),
      bottomToLipM: edge.level - bottom,
      roll: Math.acos(Math.max(-1, Math.min(1, vertical.y))),
    };
  }
  flow(kg: number, dt: number) {
    const f = this.fluid(kg), head = Math.max(0, f.head);
    this.paint(kg, f.level);
    // A sub-0.2 mm film stays on the wet rolled edge. Its measured
    // geometric volume remains in the kettle at the end of the pour.
    if (head < .00020) return { kg: 0, fluid: f };
    // Finite free overflow over a rolled polygon edge. Its wetted width grows with head.
    const width = Math.min(2 * this.radius, 2 * Math.sqrt(2 * this.radius * head));
    const rate = (2 / 3) * .64 * width * Math.sqrt(2 * gravity) * head ** 1.5 * density;
    return { kg: Math.min(Math.max(0, kg - f.capacityKg), rate * dt), fluid: f };
  }
  /** Slice the actual twenty-sided bore in its current pose for the rendered free surface. */
  private paint(kg: number, worldLevel: number) {
    this.surface.visible = this.assembly && kg > 1e-6;
    if (!this.surface.visible) return;
    const p = this.pose(), q = rotation(p), n = up.clone().applyQuaternion(q.clone().invert());
    paintPrismaticSurface(this.surface.geometry, this.footprint, this.floor, this.height, n, worldLevel - vector(p.p).y);
  }
  load(kg: number) {
    const tare = 2.2 + this.hardwareKg,
      total = tare + kg,
      p = this.pose(),
      centre = transform(this.steelAndHardware, p);
    if (kg > 0) centre.lerp(this.fluid(kg, p).centre, kg / total);
    return { kg: total, centre, size_m: carrySize(solidBounds(this.pot)) };
  }
}

const kettleTasks = [
  "take-tray",
  "lift-tray",
  "back-tray",
  "along-tray",
  "arrive-tray",
  "present-tray",
  "seat-tray",
  "leave-tray",
  "retreat-aisle",
  "return-aisle",
  "front-kettle",
  "align-handles",
  "beside-handles",
  "outside-handles",
  "lower-outside-handles",
  "open-handles",
  "reach-kettle",
  "lift-kettle",
  "pull-kettle",
  "clear-kettle",
  "carry-hotel",
  "round-valve",
  "over-plate",
  "above-valve",
  "align-hotel",
  "tilt-kettle",
  "drain-kettle",
  "right-kettle",
  "above-plate",
  "leave-plate",
  "clear-valve",
  "return-hotel",
  "return-clear",
  "return-range",
  "back-kettle",
  "reseat-kettle",
  "open-release",
  "out-release",
  "lift-release",
  "release-kettle",
  "done",
] as const;
type Task = typeof kettleTasks[number];

interface CrossbarGripSpec {
  L: { localKitchen: Vec3; wristFlexRad: number; elbowSwivelRad: number; fingerFlex: readonly [number, number] };
  R: { localKitchen: Vec3; wristFlexRad: number; elbowSwivelRad: number; fingerFlex: readonly [number, number] };
  openFlex: { L: readonly [number, number]; R: readonly [number, number] };
  beside: { x: number; y: number };
  outside: { y: number; leftZ: number; rightZ: number };
  lower?: { y: number; leftZ: number; rightZ: number };
}

/**
 * Fitted open-crossbar bilateral pinch targets in pot-local kitchen axes `[x, y, z]`
 * for each donor rig (`p50`, `p95`, `p05`), keeping wrist flexion centered with ample ROM
 * headroom across lift, valve clearance, and 90° pour while preserving >5 mm bean-tray clearance.
 */
const KETTLE_CROSSBAR_GRIPS: Record<StaffFrame["preset"], CrossbarGripSpec> = {
  p50: {
    L: { localKitchen: [-0.01481, 0.18185, 0.20654], wristFlexRad: 0.85, elbowSwivelRad: 0.0, fingerFlex: [0.65, 0.57] },
    R: { localKitchen: [-0.01481, -0.18265, 0.21000], wristFlexRad: 0.85, elbowSwivelRad: -0.3, fingerFlex: [0.60, 0.56] },
    openFlex: { L: [0, 0], R: [0, 0] },
    beside: { x: -0.100, y: 0.110 },
    outside: { y: 0.110, leftZ: -0.022, rightZ: 0.055 },
  },
  p95: {
    L: { localKitchen: [-0.00291, 0.18431, 0.21928], wristFlexRad: -0.20, elbowSwivelRad: 0.75, fingerFlex: [0.85, 0.85] },
    R: { localKitchen: [-0.02114, -0.19109, 0.22390], wristFlexRad: 0.10, elbowSwivelRad: 1.35, fingerFlex: [0.82, 0.74] },
    openFlex: { L: [0.85, 0], R: [0.82, 0] },
    beside: { x: -0.075, y: 0.145 },
    outside: { y: 0.100, leftZ: -0.018, rightZ: 0.018 },
    lower: { y: 0.012, leftZ: -0.010, rightZ: 0.014 },
  },
  p05: {
    L: { localKitchen: [-0.01512, 0.18246, 0.20918], wristFlexRad: 0.80, elbowSwivelRad: -0.3, fingerFlex: [0.72, 0.70] },
    R: { localKitchen: [-0.02076, -0.18493, 0.20749], wristFlexRad: 0.65, elbowSwivelRad: 0.0, fingerFlex: [0.70, 0.60] },
    openFlex: { L: [0, 0], R: [0, 0] },
    beside: { x: -0.100, y: 0.155 },
    outside: { y: 0.155, leftZ: -0.022, rightZ: 0.055 },
  },
};

export class KettleFinishAction {
  private task: Task = "take-tray";
  private trayInitial?: RigidPose;
  private trayPark?: RigidPose;
  private trayOriginalGrip?: Vector3;
  private trayAccepted?: RigidPose;
  private roll = 0;
  private readonly maxRoll = Math.PI / 2 - .012;
  private residualBottom: number | null = null;
  private residualLip: number | null = null;
  private preset: StaffFrame["preset"] = "p50";
  private gripSamples = 0;
  private bilateralGripSamples = 0;
  private lostGripSteps = 0;
  private bilateralHeld = false;
  private reachSettle = 0;
  private releaseSettle = 0;
  private releaseHeldFrame?: StaffHeldHandFrame;
  private peakGripError = 0;
  private peakTilt = 0;
  constructor(readonly kettle: StockpotFinish, private pan: Object3D, private readonly trayRest: Vector3) {}
  reset() {
    if (this.trayInitial && this.kettle.bindings) apply(this.kettle.bindings.produce, this.trayInitial);
    this.trayInitial = this.trayPark = this.trayAccepted = this.trayOriginalGrip = undefined;
    this.preset = "p50";
    this.roll = 0;
    this.task = "take-tray";
    this.residualBottom = this.residualLip = null;
    this.gripSamples = this.bilateralGripSamples = this.lostGripSteps = this.peakGripError = this.peakTilt = 0;
    this.bilateralHeld = false;
    this.reachSettle = 0;
    this.releaseSettle = 0;
    this.releaseHeldFrame = undefined;
    this.kettle.reset();
  }
  private prepare() {
    if (this.task !== "take-tray" || this.trayInitial) return;
    const hardware = this.kettle.bindings, tray = hardware?.produce, handle = tray?.getObjectByName("meal_grip_cook");
    if (!hardware || !tray || !handle) {
      throw new Error("Stockpot finish requires the actual empty produce carrier and its cook handle");
    }
    const bb = solidBounds(tray), rack = solidBounds(hardware.vegetableRack);
    if (bb.max.x < rack.min.x || bb.min.x > rack.max.x || bb.max.z < rack.min.z || bb.min.z > rack.max.z) {
      // The cook already carried the GN off the kettle. Leave it on that surface
      // and approach the pot from the aisle beside the ladle's return stand.
      this.task = "retreat-aisle";
      return;
    }
    this.trayInitial = this.trayAccepted = current(tray);
    this.trayOriginalGrip = tray.worldToLocal(handle.getWorldPosition(new Vector3()));
    const center = bb.getCenter(new Vector3());
    // The emptied tray travels to its own clear patch on the fitted griddle.
    const shift = new Vector3(this.trayRest.x - center.x, this.trayRest.y + .0008 - bb.min.y, this.trayRest.z - center.z);
    this.trayPark = pose(vector(this.trayInitial.p).add(shift), rotation(this.trayInitial));
  }
  private trayStage() {
    return this.task.includes("tray");
  }
  private carriesTray() {
    return this.trayStage() && this.task !== "take-tray" && this.task !== "leave-tray";
  }
  private carriesPot() {
    return !this.trayStage() &&
      ![
        "retreat-aisle",
        "return-aisle",
        "front-kettle",
        "align-handles",
        "beside-handles",
        "outside-handles",
        "lower-outside-handles",
        "open-handles",
        "reach-kettle",
        "open-release",
        "out-release",
        "lift-release",
        "release-kettle",
        "done",
      ].includes(this.task);
  }
  private usesBilateralPinch() {
    return !this.trayStage() &&
      ![
        "retreat-aisle",
        "return-aisle",
        "front-kettle",
        "align-handles",
        "done",
      ].includes(this.task);
  }
  owns(id: string) {
    return id === "produce" && Boolean(this.trayInitial) ||
      this.kettle.assembly &&
        [this.kettle.id, "soup-tipping-rest", "soup-addition-tipping-rest"].includes(id);
  }
  private source() {
    return this.kettle.opening.mouth;
  }
  private trayGoal() {
    const start = this.trayInitial!, park = this.trayPark!, origin = vector(start.p), parked = vector(park.p);
    const dx = (n: number) => new Vector3(n, 0, 0);
    const raised = origin.clone().addScaledVector(up, .16), held = raised.clone().add(dx(-.30));
    const aisle = held.clone();
    aisle.z = (origin.z + parked.z) / 2;
    const end = held.clone();
    end.z = parked.z;
    const carrying = parked.clone().addScaledVector(up, .28);
    const xyz = this.task === "take-tray"
      ? origin
      : this.task === "lift-tray"
      ? raised
      : this.task === "back-tray"
      ? held
      : this.task === "along-tray"
      ? aisle
      : this.task === "arrive-tray"
      ? end
      : this.task === "present-tray"
      ? carrying
      : parked;
    return pose(xyz, rotation(start));
  }
  private rollProgress(start: number, span = this.maxRoll - start) {
    return Math.min(1, Math.max(0, (this.roll - start) / span));
  }
  private potGoal() {
    const k = this.kettle, lip = this.pan.getWorldPosition(new Vector3());
    const short = this.preset === "p05";
    if (short) {
      // Aim 60 mm farther along the opening, away from the parked ladle.
      // Lower the lip as the right loop rises, then bring it in only once
      // the clamped rests have rolled clear. Retrace this arc on righting.
      // Once clear of the ladle, move upstream of the fast stream so its
      // horizontal travel ends inside the hotel pan even at full tilt.
      lip.z += -.055 + .075 * this.rollProgress(.80, .40);
      lip.y += .65 - .38 * this.rollProgress(.15) - .06 * this.rollProgress(.60, .45);
      lip.x -= .011;
    } else if (this.preset === "p95") {
      // Taller cook holds the pouring lip higher so the lower left loop stays comfortably inside arm reach at full tilt.
      lip.x += .005;
      lip.y += .56 - .06 * this.rollProgress(.50);
      lip.z += .035;
    } else {
      // Above the ladle stand, ease the lip down to keep shoulder flexion and forearm clearance at full tilt.
      lip.x += .029;
      lip.y += .56 - .22 * this.rollProgress(.50);
      lip.z += .035;
    }
    if (this.task === "lift-kettle" || this.task === "back-kettle") {
      return k.translated(new Vector3(0, .19, 0));
    }
    if (this.task === "pull-kettle" || this.task === "return-range") {
      return k.translated(new Vector3(-.49, .21, 0));
    }
    if (this.task === "clear-kettle" || this.task === "return-clear") {
      return k.translated(new Vector3(-.49, .21, .33));
    }
    if (this.task === "carry-hotel" || this.task === "return-hotel") {
      return k.translated(new Vector3(-.49, .21, .62));
    }
    const valveZ = this.preset === "p95" ? 1.22 : 1.02;
    if (this.task === "round-valve" || this.task === "clear-valve") {
      return k.translated(new Vector3(-.49, .31, valveZ));
    }
    if (["over-plate", "leave-plate", "above-valve", "above-plate"].includes(this.task)) {
      const upright = k.over(lip, 0, -1);
      const raised = this.task === "above-valve" || this.task === "above-plate";
      // Keep both loops within reach while clearing the filler valve.
      const lift = short ? .44 : .49;
      return k.translated(
        new Vector3(
          upright.p[0] - k.initial.p[0] - (short ? .065 : 0),
          raised ? lift : .31,
          valveZ,
        ),
      );
    }
    if (this.task === "align-hotel" || this.task === "right-kettle") {
      return k.over(lip, this.task === "right-kettle" ? -this.roll : 0, -1);
    }
    if (this.task === "tilt-kettle" || this.task === "drain-kettle") return k.over(lip, -this.roll, -1);
    if (["open-release", "out-release", "lift-release", "release-kettle", "done"].includes(this.task)) {
      return k.pose();
    }
    return k.initial;
  }
  plan(preset?: StaffFrame["preset"]) {
    if (preset) this.preset = preset;
    this.prepare();
    const spec = KETTLE_CROSSBAR_GRIPS[this.preset];
    const leftPinch = this.usesBilateralPinch();
    if (leftPinch) {
      this.kettle.setCookGrips(vector(spec.L.localKitchen), vector(spec.R.localKitchen));
    } else if (!this.kettle.acceptedHandles) {
      this.kettle.setCookGrips(this.kettle.baseLeft, this.kettle.baseRight);
    }
    const pouring = ["align-hotel", "tilt-kettle", "drain-kettle", "right-kettle"].includes(this.task);
    let target: Vector3, leftTarget: Vector3 | undefined, stancePoint: Vector3;
    let gripFrame: { L?: StaffHandGripFrame; R?: StaffHandGripFrame; held?: StaffHeldHandFrame } | undefined;
    if (this.trayStage()) {
      const goal = this.trayGoal();
      target = transform(this.trayOriginalGrip!, goal);
      stancePoint = target.clone();
      stancePoint.x = this.task === "back-tray" || this.task === "along-tray" || this.task === "arrive-tray"
        ? this.source().x - .65
        : Math.min(this.source().x - .11, target.x + .04);
      if (this.preset === "p95" && (this.task === "take-tray" || this.task === "lift-tray")) {
        stancePoint.x -= .085;
      }
      stancePoint.z += .14;
      if (this.task === "leave-tray") target.add(new Vector3(-.28, .26, 0));
    } else if (this.task === "retreat-aisle" || this.task === "return-aisle") {
      stancePoint = this.source().clone().add(new Vector3(-.42, 0, .35));
      target = stancePoint.clone().add(new Vector3(-.19, .16, 0));
      if (this.task === "retreat-aisle") {
        stancePoint.z += .64;
        target.z += .64;
      }
    } else {
      const goal = this.potGoal();
      ({ target, leftTarget } = this.kettle.hands(goal));
      const openFrame = {
        L: { wrist_flex_rad: spec.L.wristFlexRad, elbow_swivel_rad: spec.L.elbowSwivelRad, finger_flex: spec.openFlex.L },
        R: { wrist_flex_rad: spec.R.wristFlexRad, elbow_swivel_rad: spec.R.elbowSwivelRad, finger_flex: spec.openFlex.R },
      };
      if (this.task === "open-release") {
        // Keep the seated wrist orientation steady while uncurling digits off both crossbars.
        gripFrame = { ...openFrame, held: this.releaseHeldFrame };
      } else if (this.task === "out-release") {
        // Mirror lower-outside-handles: slide clear of the handle struts before lifting.
        const lo = spec.lower ?? { y: 0, leftZ: spec.outside.leftZ, rightZ: spec.outside.rightZ };
        target.add(new Vector3(0, lo.y, lo.rightZ));
        leftTarget.add(new Vector3(0, lo.y, lo.leftZ));
        gripFrame = this.preset === "p95" ? { ...openFrame, held: this.releaseHeldFrame } : openFrame;
      } else if (this.task === "lift-release") {
        // Mirror outside-handles: lift vertically clear of the parked bean tray before pulling back.
        target.add(new Vector3(0, spec.outside.y, spec.outside.rightZ));
        leftTarget.add(new Vector3(0, spec.outside.y, spec.outside.leftZ));
        gripFrame = openFrame;
      } else if (this.task === "release-kettle" || this.task === "done") {
        // Mirror beside-handles and clear the adjacent soup-base can before workcell withdrawal.
        target.add(new Vector3(spec.beside.x - .06, spec.beside.y + .04, 0));
        leftTarget.add(new Vector3(spec.beside.x - .06, spec.beside.y + .04, 0));
        if (this.task === "release-kettle") gripFrame = openFrame;
      }
      const inAisle = [
        "pull-kettle",
        "clear-kettle",
        "carry-hotel",
        "round-valve",
        "clear-valve",
        "return-hotel",
        "return-clear",
        "return-range",
      ].includes(this.task);
      const plate = pouring || ["over-plate", "leave-plate", "above-plate", "above-valve"].includes(this.task);
      const towardPan = this.kettle.initial.p[1] - goal.p[1] + .023;
      const frontReach = this.preset === "p95" ? -.23 : -.135;
      const inAisleX = this.preset === "p95" ? -.745 : -.710;
      stancePoint = this.source().clone().add(
        // Leave room for the rim-mounted tipping rests as both hands pull the pot into the aisle.
        new Vector3(inAisle ? inAisleX : plate ? -.015 : frontReach, 0, towardPan),
      );
      if (pouring) {
        // Approach from the open end of the griddle and keep the rear elbow on
        // the aisle side of the fixed pot-filler valve as the wrists roll.
        if (this.preset === "p05") stancePoint.x += .030;
        stancePoint.z = (target.z + leftTarget.z) / 2 + (this.preset === "p50" ? .13 : .04);
      } else if (plate && this.preset === "p05") {
        // Stand closer and farther under the left loop so the shorter cook stays inside arm reach when lifting past the valve.
        stancePoint.x += .030;
        stancePoint.z -= .025;
      }
      if (this.task === "front-kettle" || this.task === "align-handles") {
        target.x = this.source().x - (this.task === "front-kettle" ? .486 : .286);
        target.y += .065;
        // Pass both gloves well above the parked carrier rims before lowering onto the loops.
        leftTarget.x = target.x;
        leftTarget.y += .065;
      } else if (this.task === "beside-handles") {
        target.add(new Vector3(spec.beside.x, spec.beside.y, spec.outside.rightZ));
        leftTarget.add(new Vector3(spec.beside.x, spec.beside.y, 0));
        gripFrame = openFrame;
      } else if (this.task === "outside-handles") {
        target.add(new Vector3(0, spec.outside.y, spec.outside.rightZ));
        leftTarget.add(new Vector3(0, spec.outside.y, spec.outside.leftZ));
        gripFrame = openFrame;
      } else if (this.task === "lower-outside-handles") {
        const lo = spec.lower ?? { y: 0, leftZ: spec.outside.leftZ, rightZ: spec.outside.rightZ };
        target.add(new Vector3(0, lo.y, lo.rightZ));
        leftTarget.add(new Vector3(0, lo.y, lo.leftZ));
        gripFrame = openFrame;
      } else if (this.task === "open-handles") {
        // Wrap the open thumb/index jaw around both open crossbars before closing onto steel.
        if (this.preset === "p95") {
          target.add(new Vector3(0, 0, .006));
          gripFrame = {
            L: openFrame.L,
            R: { ...openFrame.R, finger_flex: [spec.R.fingerFlex[0], 0.45] },
          };
        } else {
          gripFrame = openFrame;
        }
      } else if (this.task === "reach-kettle") {
        gripFrame = {
          L: { wrist_flex_rad: spec.L.wristFlexRad, elbow_swivel_rad: spec.L.elbowSwivelRad, finger_flex: spec.L.fingerFlex },
          R: { wrist_flex_rad: spec.R.wristFlexRad, elbow_swivel_rad: spec.R.elbowSwivelRad, finger_flex: spec.R.fingerFlex },
        };
      } else if (this.carriesPot()) {
        gripFrame = {
          L: { wrist_flex_rad: spec.L.wristFlexRad, elbow_swivel_rad: spec.L.elbowSwivelRad, finger_flex: spec.L.fingerFlex },
          R: { wrist_flex_rad: spec.R.wristFlexRad, elbow_swivel_rad: spec.R.elbowSwivelRad, finger_flex: spec.R.fingerFlex },
          held: this.kettle.heldFrame,
        };
      }
    }
    const rightElbowSwivelRad = pouring
      ? Math.min(2.55, 0.95 + 1.60 * (this.roll / this.maxRoll))
      : undefined;
    return {
      key: "soup-kettle/" + this.task + "/" + this.roll.toFixed(3),
      target,
      leftTarget,
      leftPinch,
      gripFrame,
      stancePoint,
      gesture: "touch" as const,
      held: this.carriesTray() || this.carriesPot(),
      preserveGripDuringWalk: this.carriesTray() || this.carriesPot(),
      rightElbowSwivelRad,
      exactStance: pouring,
      toolId: this.trayStage() ? "produce" : this.kettle.id,
    };
  }
  physical(worker: string, proposals: readonly StaffMotionProposal[]): PhysicalProp[] {
    const rig = proposals.find((r) => r.staff_id === worker), rows: PhysicalProp[] = [];
    if (this.trayInitial) {
      const holding = this.carriesTray(), to = holding && rig
        ? pose(
          vector(rig.sockets_to.pinch_grip_R)
            .sub(this.trayOriginalGrip!.clone().applyQuaternion(rotation(this.trayInitial))),
          rotation(this.trayInitial),
        )
        : undefined;
      rows.push({id: "produce", mesh: this.kettle.bindings!.produce, holder: holding ? worker : null,
        motion: to ? {from:this.trayAccepted!, to} : undefined});
    }
    if (this.kettle.assembly) {
      const potHeld = this.carriesPot();
      const canMove = potHeld && rig && this.bilateralHeld;
      rows.push({
        id: this.kettle.id,
        mesh: this.kettle.pot,
        variant: "with clamped ingredient rests",
        holder: potHeld ? worker : null,
        motion: potHeld && rig
          ? { from: this.kettle.pose(), to: canMove ? this.kettle.fit(rig, true) : this.kettle.pose() }
          : undefined,
      });
    }
    return rows;
  }
  accept(id: string, p: RigidPose) {
    if (id === "produce" && this.trayInitial) {
      this.trayAccepted = p;
      apply(this.kettle.bindings!.produce, p);
      return true;
    }
    if (id === this.kettle.id && this.kettle.assembly) {
      this.kettle.accept(p);
      return true;
    }
    return false;
  }
  load(kg: number) {
    if (this.carriesPot()) return this.kettle.load(kg);
    if (!this.carriesTray()) return null;
    return this.kettle.bindings!.produceLoad();
  }
  update(f: StaffFrame, kg: number, dt: number, airborne: number, rangeSupported?: boolean, bilateralGrip = false) {
    if (rangeSupported !== undefined) this.kettle.setRangeSupport(rangeSupported);
    const plan = this.plan(f.preset);
    const right = vector(f.sockets.pinch_grip_R);
    const left = vector(plan.leftPinch ? f.sockets.pinch_grip_L : f.sockets.grip_L);
    const result = { kg: 0, edge: new Vector3(), velocity: new Vector3() };
    if (this.carriesPot()) {
      this.bilateralHeld = bilateralGrip;
      if (bilateralGrip) this.bilateralGripSamples++;
      else this.lostGripSteps++;
      const flow = this.kettle.flow(kg, dt);
      this.gripSamples++;
      this.peakGripError = Math.max(this.peakGripError, this.kettle.gripError(f, undefined, plan.leftPinch));
      this.peakTilt = Math.max(this.peakTilt, flow.fluid.roll);
      result.kg = flow.kg;
      result.edge = flow.fluid.edge;
      const radial = flow.fluid.edge.clone().sub(this.kettle.pot.getWorldPosition(new Vector3()));
      radial.y = 0;
      result.velocity = radial.normalize().multiplyScalar(
        .45 * Math.sqrt(2 * gravity * Math.max(0, flow.fluid.head)),
      );
      if (!bilateralGrip) return result;
    }
    const tol = ["outside-handles", "lower-outside-handles", "open-handles", "reach-kettle"].includes(this.task) ? .004 : .018;
    if (
      f.phase !== "working" || right.distanceTo(plan.target) > tol ||
      plan.leftTarget && left.distanceTo(plan.leftTarget) > tol
    ) return result;
    if (this.carriesPot() && this.kettle.gripError(f, undefined, plan.leftPinch) > .022) return result;
    if (["outside-handles", "lower-outside-handles", "open-handles"].includes(this.task) && plan.gripFrame) {
      const q = f.audit.joint_angles_deg;
      const wL = plan.gripFrame.L?.wrist_flex_rad ?? 0, wR = plan.gripFrame.R?.wrist_flex_rad ?? 0;
      if (Math.abs(q.wrist_flex_l * Math.PI / 180 - wL) > .035 ||
          Math.abs(q.wrist_flex_r * Math.PI / 180 - wR) > .035) return result;
    }
    switch (this.task) {
      case "seat-tray":
        if (vector(this.trayAccepted!.p).distanceTo(vector(this.trayPark!.p)) >= .006) return result;
        break;
      case "reach-kettle":
        // Require verified opposed thumb+index contacts on BOTH open crossbars to settle before mounting and lifting.
        if (!bilateralGrip || this.kettle.gripError(f, undefined, true) >= .005) {
          this.reachSettle = 0;
          return result;
        }
        if (++this.reachSettle < 6) return result;
        this.reachSettle = 0;
        this.kettle.admitGrip(f);
        this.bilateralHeld = true;
        this.kettle.mount();
        break;
      case "align-hotel":
        this.roll = .065;
        break;
      case "tilt-kettle":
        if (this.roll < this.maxRoll) {
          this.roll = Math.min(this.maxRoll, this.roll + .065);
          return result;
        }
        break;
      case "drain-kettle": {
        const fluid = this.kettle.fluid(kg);
        if (fluid.roll <= this.maxRoll - .03 || fluid.head >= .00030 || kg >= .060 || airborne > 0) {
          return result;
        }
        this.residualBottom = fluid.bottomToLipM;
        this.residualLip = -fluid.head;
        break;
      }
      case "right-kettle":
        if (this.roll > 0) {
          this.roll = Math.max(0, this.roll - .065);
          return result;
        }
        break;
      case "reseat-kettle":
        if (!this.kettle.onRing || vector(this.kettle.pose().p).distanceTo(vector(this.kettle.initial.p)) >= .006) return result;
        this.releaseHeldFrame = this.kettle.heldFrame;
        this.kettle.release();
        this.bilateralHeld = false;
        break;
      case "open-release":
        // Wait until fingers have fully uncurled off both crossbars before sliding outboard.
        if (bilateralGrip) {
          this.releaseSettle = 0;
          return result;
        }
        if (++this.releaseSettle < 10) return result;
        this.releaseSettle = 0;
        break;
      case "out-release":
        this.releaseHeldFrame = undefined;
        break;
      case "lift-release":
      case "release-kettle":
        break;
    }
    this.task = kettleTasks[kettleTasks.indexOf(this.task) + 1] ?? "done";
    return result;
  }
  get complete() {
    return this.task === "done";
  }
  get motion() {
    return {
      kettleGripSamples: this.gripSamples,
      kettleBilateralGripSamples: this.bilateralGripSamples,
      kettleLostGripSteps: this.lostGripSteps,
      peakKettleGripErrorM: this.peakGripError,
      peakKettleTiltRad: this.peakTilt,
    };
  }
  get heel() {
    return { bottom: this.residualBottom, lip: this.residualLip };
  }
}
