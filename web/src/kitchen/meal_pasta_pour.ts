import {
  BoxGeometry,
  CylinderGeometry,
  Group,
  InstancedMesh,
  Matrix4,
  Mesh,
  MeshStandardMaterial,
  Object3D,
  Quaternion,
  TorusGeometry,
  Vector3,
} from "three";
import type { StaffFrame, StaffMotionProposal } from "./kitchen_staff";
import { type KitchenMealService, type MealAssignment, minestroneIngredients } from "./meal_service";
import { StockpotInlet, stockpotOpening } from "./meal_pot_filler";
import { kitchenLocalPoseFromThreeMatrix, type LinkMotion, type RigidPose } from "./spatial_contacts";

const up = new Vector3(0, 1, 0), scale = new Vector3(1, 1, 1);
const bearing = new Vector3(0.070, 0.063, 0), handle = new Vector3(-0.102, 0.226, -0.037);
const cartonSeat = new Vector3(-0.014, 0.0135, -0.014);
const oilSeat = new Vector3(-0.054, 0.0135, 0.082);
const back = -0.082, end = 0.126, slope = 0.36, floor = (x: number) => 0.006 + (x - back) * slope;
const shell = new MeshStandardMaterial({ color: 0xd9ad61, roughness: 0.86 });
const green = new MeshStandardMaterial({ color: 0x46694b, roughness: 0.81 });
const steel = new MeshStandardMaterial({ color: 0xa9afb0, roughness: 0.39, metalness: 0.72 });
const starch = new MeshStandardMaterial({ color: 0xc49650, roughness: 0.82 });
const maxPitch = 1.12, elbows = 768, gravity = 9.80665, oneKg = minestroneIngredients.macaroniDryKg / elbows;
const throatWidth = 0.042, throatHeight = 0.029, grainWidth = 0.008;
const elbowBendRadius = 0.0052, elbowTubeRadius = 0.0021;
const elbowRadius = elbowBendRadius + elbowTubeRadius;
// The USDA gives both bulk volume (5 US cups) and mass for this batch. The empirical Beverloo
// orifice law uses effective gravity along our sloped chute and hydraulic diameter for its slot.
// C=0.58 and k=1.4 are nominal dry-grain parameters, uncalibrated for whole-grain elbow pasta.
// https://doi.org/10.1016/0009-2509(61)85030-6
const diameter = 2 * throatWidth * throatHeight / (throatWidth + throatHeight);
const discharge = 0.58 * (minestroneIngredients.macaroniDryKg / 0.0011829411825) *
  (diameter - 1.4 * grainWidth) ** 2.5;
const vec = (p: readonly number[]) => new Vector3(p[0], p[2], -p[1]!);
const current = (n: Object3D) => {
  n.updateWorldMatrix(true, false);
  return kitchenLocalPoseFromThreeMatrix(n.matrixWorld);
};
function oriented(p: Vector3, q: Quaternion) {
  return kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(p, q, scale));
}
function apply(n: Object3D, p: RigidPose) {
  const m = new Matrix4().compose(vec(p.p), new Quaternion(p.q[0], p.q[2], -p.q[1], p.q[3]), scale);
  if (n.parent) {
    n.parent.updateWorldMatrix(true, false);
    m.premultiply(n.parent.matrixWorld.clone().invert());
  }
  m.decompose(n.position, n.quaternion, n.scale);
  n.updateWorldMatrix(false, true);
}
function box(n: Object3D, name: string, s: [number, number, number], p: Vector3, mat = steel) {
  const m = new Mesh(new BoxGeometry(...s), mat);
  m.name = name;
  m.position.copy(p);
  n.add(m);
  return m;
}
function rod(n: Object3D, name: string, a: Vector3, b: Vector3, r: number, mat = steel) {
  const d = b.clone().sub(a), m = new Mesh(new CylinderGeometry(r, r, d.length(), 12), mat);
  m.name = name;
  m.position.copy(a).lerp(b, 0.5);
  m.quaternion.setFromUnitVectors(up, d.normalize());
  n.add(m);
  return m;
}

type Grain = {
  p: Vector3;
  start: Vector3;
  v: Vector3;
  shake: Matrix4;
  spin: Matrix4;
  state: "carton" | "air" | "missed" | "pot" | "spill";
  speed: number;
  layer: number;
  bottomOffset: number;
  insideInsert?: boolean;
};
type Phase =
  | "pickup"
  | "lift"
  | "above"
  | "seat"
  | "tilt"
  | "drain"
  | "lower"
  | "unseat"
  | "return"
  | "reseat"
  | "clear"
  | "done";
type Work = {
  worker: string;
  phase: Phase;
  lastT: number;
  park: RigidPose;
  parkGrip: Vector3;
  offset: Vector3;
  hinge?: { center: Vector3; arm: Vector3; radial: Vector3; axis: Vector3; level: Quaternion };
};
export interface PastaTransfer {
  receivedKg: number;
  spilledTotalKg: number;
  onCartonKg: number;
  airborneKg: number;
  enteredKg: number;
  complete: boolean;
}
const gripId = "macaroni-carton";

/** The original grocery tray carries the dry package and a separate sealed post-drain oil bottle.
 * The package's sloped insert, fold-out spout and reusable steel bail are modeled food-service hardware. */
export class PastaStockPour {
  readonly mesh = new Group();
  readonly root = new Group();
  readonly rest = new Group();
  /** Tare estimates for the paperboard carton with its steel sling and the empty oil bottle. */
  readonly cartonTareKg = 0.105;
  readonly bottleTareKg = 0.012;
  readonly oilBottle = new Group();
  readonly oilGrip = new Vector3(-0.052, 0.238, 0.050);
  readonly oilNozzle = new Vector3(0.014, 0.096, 0);
  private readonly pot: ReturnType<typeof stockpotOpening>;
  private readonly inlet: StockpotInlet;
  private readonly burnerY: number;
  private readonly previous = new Vector3();
  private readonly vertex = new Vector3();
  private readonly level: Quaternion;
  private readonly pivot: Vector3;
  private readonly bits: Grain[] = [];
  private readonly stored: InstancedMesh;
  private readonly outside: InstancedMesh;
  private readonly oilContents: Mesh;
  private active?: Work;
  private received = 0;
  private spilled = 0;
  private inFlight = 0;
  private dischargeCredit = 0;
  private readonly laneFront = new Float64Array(64);
  private explicitEmpty = false;
  private drained = false;
  private captured = false;
  private insert?: { rimY: number; innerRadius: number };
  constructor(private readonly tray: Object3D, pot: Object3D, yaw: number) {
    this.pot = stockpotOpening(pot, "8qt");
    this.inlet = new StockpotInlet(pot, this.pot);
    this.burnerY = this.pot.fixtureFloor;
    // The fixed pot filler crosses the opposite side of the opening. Approach the front outside quadrant.
    this.level = new Quaternion().setFromAxisAngle(up, yaw - 0.59);
    this.mesh.name = gripId;
    this.mesh.position.copy(cartonSeat);
    tray.add(this.mesh);
    box(this.mesh, "carton bottom", [0.172, 0.003, 0.108], new Vector3(0, 0.0015, 0), shell);
    box(this.mesh, "carton back", [0.003, 0.139, 0.108], new Vector3(-0.084, 0.070, 0), shell);
    for (const side of [-1, 1]) {
      box(this.mesh, "kraft carton side", [0.17, 0.139, 0.003], new Vector3(0, 0.07, side * 0.054), shell);
      box(
        this.mesh,
        "whole-grain carton stripe",
        [0.147, 0.019, 0.001],
        new Vector3(0, 0.10, side * 0.056),
        green,
      );
      box(
        this.mesh,
        "spout front shoulder",
        [0.003, 0.079, 0.032],
        new Vector3(0.084, 0.092, side * 0.039),
        shell,
      );
      const start = new Vector3(0.063, floor(0.063) + 0.005, side * 0.050),
        tip = new Vector3(end, floor(end) + 0.006, side * 0.021);
      rod(this.mesh, "folded carton spout guide", start, tip, 0.0035, shell);
      rod(
        this.mesh,
        "cradle trunnion",
        new Vector3(bearing.x, bearing.y, side * 0.055),
        new Vector3(bearing.x, bearing.y, side * 0.074),
        0.0045,
      );
      rod(
        this.mesh,
        "folded carry bail",
        new Vector3(-0.080, 0.071, side * 0.025),
        new Vector3(handle.x, handle.y, handle.z + side * 0.025),
        0.0045,
      );
    }
    rod(
      this.mesh,
      "carry grip",
      new Vector3(handle.x, handle.y, handle.z - 0.027),
      new Vector3(handle.x, handle.y, handle.z + 0.027),
      0.007,
    );
    const span = 0.084 - back,
      inner = box(
        this.mesh,
        "sloping package floor",
        [span * Math.hypot(1, slope), 0.003, 0.105],
        new Vector3((0.084 + back) / 2, (floor(0.084) + floor(back)) / 2 - 0.0015, 0),
        shell,
      );
    inner.rotation.z = Math.atan(slope);
    const spout = box(
      this.mesh,
      "open pouring lip",
      [(end - 0.084) * Math.hypot(1, slope), 0.003, 0.045],
      new Vector3((end + 0.084) / 2, (floor(end) + floor(0.084)) / 2 - 0.0015, 0),
      shell,
    );
    spout.rotation.z = Math.atan(slope);
    const hood = box(
      this.mesh,
      "folded metering hood",
      [0.024, 0.002, throatWidth + 0.004],
      new Vector3(end - 0.011, floor(end - 0.011) + throatHeight + 0.001, 0),
      shell,
    );
    hood.rotation.z = Math.atan(slope);
    for (const side of [-1, 1]) {
      box(
        this.mesh,
        "metering hood side",
        [0.018, throatHeight, 0.002],
        new Vector3(end - 0.009, floor(end - 0.009) + throatHeight / 2, side * (throatWidth / 2 + 0.001)),
        shell,
      );
    }
    // The separate closed 54 g bottle stays on the level tray throughout pouring.
    this.oilBottle.name = "sealed post-drain oil";
    this.oilBottle.position.copy(oilSeat);
    tray.add(this.oilBottle);
    rod(
      this.oilBottle,
      "retained canola oil bottle",
      new Vector3(0, 0, 0),
      new Vector3(0, 0.073, 0),
      0.018,
      new MeshStandardMaterial({
        color: 0xd4decd,
        roughness: 0.43,
        transparent: true,
        opacity: 0.31,
        depthWrite: false,
      }),
    );
    // Model the recipe's quarter cup using 0.92 kg/L for the quantity display.
    const bottleRadius = 0.0163, depth = minestroneIngredients.oilKg / (920 * Math.PI * bottleRadius ** 2);
    this.oilContents = rod(
      this.oilBottle,
      "reserved canola oil",
      new Vector3(0, 0.001, 0),
      new Vector3(0, 0.001 + depth, 0),
      bottleRadius,
      new MeshStandardMaterial({ color: 0xac963d, roughness: 0.42 }),
    );
    this.oilContents.userData.liquid = true;
    rod(
      this.oilBottle,
      "dispensing closure",
      new Vector3(0, 0.073, 0),
      new Vector3(0, 0.083, 0),
      0.011,
      green,
    );
    rod(this.oilBottle, "self-closing pour valve", new Vector3(0, 0.080, 0), this.oilNozzle, 0.0035, green);
    for (const side of [-1, 1]) {
      const shoulder = new Vector3(-0.014, 0.082, side * 0.009);
      rod(
        this.oilBottle,
        "bottle handling sleeve",
        new Vector3(-0.014, 0.022, side * 0.009),
        shoulder,
        0.0032,
      );
      rod(
        this.oilBottle,
        "bent pouring handle",
        shoulder,
        this.oilGrip.clone().add(new Vector3(0, 0, side * 0.018)),
        0.0032,
      );
    }
    rod(
      this.oilBottle,
      "bottle sleeve grip",
      this.oilGrip.clone().add(new Vector3(0, 0, -0.020)),
      this.oilGrip.clone().add(new Vector3(0, 0, 0.020)),
      0.005,
      green,
    );
    this.rest.name = "pasta-carton-rest";
    this.rest.position.copy(this.pot.mouth);
    this.rest.quaternion.copy(this.level);
    const x = -this.pot.radius - 0.018, h = 0.095;
    this.pivot = new Vector3(x, h, 0).applyQuaternion(this.level).add(this.pot.mouth);
    for (const z of [-0.069, 0.069]) {
      const rim = -Math.sqrt(this.pot.radius ** 2 - z * z);
      rod(this.rest, "stockpot edge clamp", new Vector3(rim, -0.029, z), new Vector3(rim, 0.039, z), 0.0045);
      rod(this.rest, "bearing bracket", new Vector3(rim, 0.039, z), new Vector3(x, h - 0.008, z), 0.0045);
      box(this.rest, "trunnion saddle", [0.019, 0.004, 0.008], new Vector3(x, h - 0.0065, z));
    }
    const geometry = new TorusGeometry(elbowBendRadius, elbowTubeRadius, 6, 9, Math.PI * 1.17);
    this.stored = new InstancedMesh(geometry, starch, elbows);
    this.outside = new InstancedMesh(geometry, starch, elbows);
    this.stored.name = "dry whole-grain elbows";
    this.outside.name = "released whole-grain elbows";
    for (const m of [this.stored, this.outside]) {
      m.frustumCulled = false;
      m.userData.liquid = true;
    }
    this.mesh.add(this.stored);
    this.root.add(this.rest, this.outside);
    // 768 equal-mass numerical pieces visualize the 1 lb 9 oz batch in a 1 qt 1 cup retail pack.
    for (let i = 0; i < elbows; i++) {
      const layer = Math.floor(i / 96) * 0.009,
        x = -0.074 + (i % 12) * 0.0129,
        z = (Math.floor(i / 12) % 8 - 3.5) * 0.0126;
      const p = new Vector3(x, floor(x) + 0.006 + layer, z);
      const shake = new Matrix4().makeRotationY(i * 2.14).multiply(new Matrix4().makeRotationX(i * 1.17));
      this.bits.push({
        p,
        start: p.clone(),
        v: new Vector3(),
        shake,
        spin: new Matrix4(),
        state: "carton",
        speed: 0,
        layer,
        bottomOffset: 0,
      });
    }
    this.render();
  }
  get detached() {
    return this.mesh.parent !== this.tray;
  }
  get oilDetached() {
    return this.oilBottle.parent !== this.tray;
  }
  fitStrainingInsert(rimY: number, innerRadius: number) {
    this.insert = { rimY, innerRadius };
  }
  setOilKg(kg: number) {
    const fraction = Math.max(0, Math.min(1, kg / minestroneIngredients.oilKg));
    this.oilContents.visible = fraction > 1e-8;
    this.oilContents.scale.y = fraction;
    const depth = minestroneIngredients.oilKg / (920 * Math.PI * 0.0163 ** 2);
    this.oilContents.position.y = 0.001 + fraction * depth / 2;
  }
  /** The draining insert takes custody of the same settled elbow positions after boiling. */
  takeCookedElbows() {
    if (
      this.explicitEmpty || this.captured || !this.complete || this.received !== elbows ||
      !this.bits.every((b) => b.state === "pot" && b.insideInsert)
    ) return null;
    this.captured = true;
    this.outside.count = 0;
    return this.bits.map((b) => ({
      point: b.p.clone(),
      spin: new Quaternion().setFromRotationMatrix(b.spin),
      dryKg: oneKg,
    }));
  }
  get complete() {
    return this.active?.phase === "done" || this.explicitEmpty;
  }
  get phase() {
    return this.active?.phase ?? "pickup";
  }
  snapshot(): PastaTransfer {
    return {
      receivedKg: this.received * oneKg,
      spilledTotalKg: this.spilled * oneKg,
      airborneKg: this.inFlight * oneKg,
      onCartonKg: this.explicitEmpty ? 0 : (elbows - this.received - this.spilled - this.inFlight) * oneKg,
      enteredKg: 0,
      complete: this.complete,
    };
  }
  loadFor(worker: string) {
    return this.held() && this.active?.worker === worker
      ? {
        kg: this.cartonTareKg + this.snapshot().onCartonKg,
        centre: this.mesh.localToWorld(new Vector3(0, 0.061, 0)),
      }
      : null;
  }
  reset() {
    this.active = undefined;
    this.explicitEmpty = false;
    this.drained = false;
    this.captured = false;
    this.tray.add(this.oilBottle);
    this.oilBottle.position.copy(oilSeat);
    this.oilBottle.quaternion.identity();
    this.setOilKg(minestroneIngredients.oilKg);
    this.oilContents.visible = true;
    this.received =
      this.spilled =
      this.inFlight =
      this.dischargeCredit =
        0;
    this.tray.add(this.mesh);
    this.mesh.position.copy(cartonSeat);
    this.mesh.quaternion.identity();
    this.mesh.updateWorldMatrix(true, true);
    for (const g of this.bits) {
      g.p.copy(g.start);
      g.state = "carton";
      g.insideInsert = false;
      g.speed = 0;
      g.v.set(0, 0, 0);
    }
    this.render();
  }
  stockEmpty() {
    if (!this.explicitEmpty) {
      this.explicitEmpty = true;
      this.stored.count = this.outside.count = 0;
    }
  }
  drain() {
    if (!this.drained) {
      this.drained = true;
      this.oilContents.visible = false;
      if (!this.explicitEmpty) this.render();
    }
  }
  private grip() {
    return this.mesh.localToWorld(handle.clone());
  }
  private held() {
    return Boolean(this.active && !["pickup", "clear", "done"].includes(this.active.phase));
  }
  private angle() {
    const s = this.active!.hinge!, d = this.grip().sub(s.center);
    return Math.atan2(d.y, d.dot(s.radial)) - Math.atan2(s.arm.y, s.arm.dot(s.radial));
  }
  private target() {
    const w = this.active!, s = w.hinge, step = w.phase;
    const seatGrip = handle.clone().sub(bearing).applyQuaternion(this.level).add(this.pivot);
    const high = Math.max(w.parkGrip.y + 0.195, seatGrip.y + 0.085);
    let point = w.parkGrip.clone(), suffix = "";
    if (step === "lift" || step === "return") point.y = high;
    if (step === "above" || step === "unseat") {
      point.copy(seatGrip);
      point.y = high;
    }
    if (step === "seat") {
      point.copy(this.grip()).add(this.pivot.clone().sub(this.mesh.localToWorld(bearing.clone())));
      point.y -= 0.001;
    }
    if (step === "clear") point.y += 0.105;
    if (s && ["tilt", "drain", "lower"].includes(step)) {
      const a = this.angle(), increment = 0.095;
      const next = step === "tilt"
        ? Math.min(maxPitch, Math.ceil((a + 0.020) / increment) * increment)
        : step === "lower"
        ? Math.max(0, Math.floor((a - 0.020) / increment) * increment)
        : a;
      point = s.arm.clone().applyAxisAngle(s.axis, next).add(s.center);
      suffix = "/" + next.toFixed(3);
    }
    if (step !== "pickup" && step !== "clear") point.add(w.offset);
    return { point, key: gripId + "/" + step + suffix };
  }
  plan(b: KitchenMealService, a: MealAssignment) {
    if (
      a.id !== "pasta-in" || this.complete || b.lots["dry-pasta"].holder || b.lots["dry-pasta"].at !== "pasta"
    ) return null;
    if (!this.active) {
      this.root.attach(this.mesh);
      this.active = {
        worker: a.worker,
        phase: "pickup",
        lastT: -Infinity,
        park: current(this.mesh),
        parkGrip: this.grip(),
        offset: new Vector3(),
      };
    }
    const w = this.active;
    if (w.worker !== a.worker) return null;
    const { key, point } = this.target();
    // Both grips fit in the cook's reach from this single stance. Walking back into a carry posture
    // between them would lower the package onto the front lip while traversing the burner.
    const stove = handle.clone().sub(bearing).applyQuaternion(this.level).add(this.pivot);
    const stancePoint = w.parkGrip.clone().lerp(stove, 0.50).add(
      new Vector3(0, 0, -0.070).applyQuaternion(this.level),
    );
    return { key, target: point, stancePoint, gesture: "touch" as const, held: this.held(), toolId: gripId };
  }
  physical(staff: readonly StaffMotionProposal[] = []) {
    if (!this.detached) return [];
    const w = this.active,
      holder = this.held() ? w!.worker : null,
      p = staff.find((x) => x.staff_id === holder);
    let motion: LinkMotion | undefined;
    if (p && w) {
      const from = current(this.mesh),
        q = this.mesh.getWorldQuaternion(new Quaternion()),
        to = vec(p.sockets_to.pinch_grip_R).sub(w.offset);
      const prior = vec(p.sockets_from.pinch_grip_R).sub(w.offset), s = w.hinge;
      if (prior.distanceTo(this.grip()) > 0.035) motion = { from, to: from };
      else if (s && ["tilt", "drain", "lower"].includes(w.phase)) {
        const arm = to.clone().sub(s.center), now = this.angle();
        const wanted = Math.atan2(arm.y, arm.dot(s.radial)) - Math.atan2(s.arm.y, s.arm.dot(s.radial));
        const a = Math.max(
          0,
          Math.min(maxPitch, now + Math.max(-1.5 * p.dt_s, Math.min(1.5 * p.dt_s, wanted - now))),
        );
        const rot = new Quaternion().setFromAxisAngle(s.axis, a).multiply(s.level);
        motion = { from, to: oriented(bearing.clone().applyQuaternion(rot).negate().add(s.center), rot) };
      } else {
        const targetQ = ["lift", "return", "reseat"].includes(w.phase)
          ? new Quaternion(w.park.q[0], w.park.q[2], -w.park.q[1], w.park.q[3])
          : this.level;
        q.rotateTowards(targetQ, 1.2 * p.dt_s);
        motion = { from, to: oriented(to.sub(handle.clone().applyQuaternion(q)), q) };
      }
    }
    return [{ id: gripId, mesh: this.mesh, holder, motion }];
  }
  accept(id: string, p: RigidPose) {
    if (id !== gripId) return false;
    apply(this.mesh, p);
    return true;
  }
  observe(b: KitchenMealService, a: MealAssignment, f: StaffFrame, dt: number): PastaTransfer | null {
    if (a.id !== "pasta-in" || a.worker !== f.staff_id || !this.active) return null;
    if (!Number.isFinite(dt) || dt < 0 || dt > 0.25) throw new RangeError("Invalid dry macaroni step");
    const w = this.active;
    if (this.complete || w.worker !== f.staff_id || !Number.isFinite(f.time_s) || f.time_s <= w.lastT || dt === 0) return this.snapshot();
    w.lastT = f.time_s;
    const hand = vec(f.sockets.pinch_grip_R), grip = this.grip(), at = this.target().point;
    const taken = hand.distanceTo(grip.clone().add(w.offset)) < 0.027,
      arrived = hand.distanceTo(at) < 0.020,
      was = this.received;
    const pin = this.mesh.localToWorld(bearing.clone());
    if (f.phase === "working" && taken) {
      switch (w.phase) {
        case "pickup":
          if (arrived && hand.distanceTo(grip) < 0.014) {
            w.offset.copy(hand).sub(grip);
            w.phase = "lift";
          }
          break;
        case "lift":
          if (arrived) w.phase = "above";
          break;
        case "above": {
          const aligned = Math.hypot(pin.x - this.pivot.x, pin.z - this.pivot.z) < 0.005;
          if (
            arrived && aligned && this.mesh.getWorldQuaternion(new Quaternion()).angleTo(this.level) < 0.018
          ) w.phase = "seat";
          break;
        }
        case "seat": {
          const q = this.mesh.getWorldQuaternion(new Quaternion());
          if (
            Math.hypot(pin.x - this.pivot.x, pin.z - this.pivot.z) < 0.006 &&
            Math.abs(pin.y - this.pivot.y) < 0.003 && q.angleTo(this.level) < 0.04
          ) {
            const radial = new Vector3(-1, 0, 0).applyQuaternion(q);
            radial.y = 0;
            radial.normalize();
            w.hinge = {
              arm: grip.clone().sub(pin),
              axis: radial.clone().cross(up).normalize(),
              radial,
              center: pin.clone(),
              level: q,
            };
            w.phase = "tilt";
          }
          break;
        }
        case "tilt":
          if (this.angle() > maxPitch - 0.017) w.phase = "drain";
          break;
        case "drain":
          if (this.received === elbows) w.phase = "lower";
          break;
        case "lower":
          if (this.angle() < 0.015) {
            w.phase = "unseat";
            w.hinge = undefined;
          }
          break;
        case "unseat":
          if (arrived) w.phase = "return";
          break;
        case "return": {
          const origin = this.mesh.getWorldPosition(new Vector3()), park = vec(w.park.p);
          const aligned = this.mesh.getWorldQuaternion(new Quaternion()).angleTo(
            new Quaternion(w.park.q[0], w.park.q[2], -w.park.q[1], w.park.q[3]),
          ) < 0.018;
          if (arrived && aligned && Math.hypot(origin.x - park.x, origin.z - park.z) < 0.005) {
            w.phase = "reseat";
          }
          break;
        }
        case "reseat": {
          const origin = this.mesh.getWorldPosition(new Vector3()), park = vec(w.park.p);
          const local = this.tray.worldToLocal(origin.clone());
          if (
            grip.distanceTo(w.parkGrip) < 0.007 && Math.abs(origin.y - park.y) < 0.0025 &&
            local.distanceTo(cartonSeat) < 0.010
          ) w.phase = "clear";
          break;
        }
      }
    }
    if (w.phase === "clear" && f.phase === "working" && arrived && hand.distanceTo(grip) > 0.075) {
      w.phase = "done";
    }
    if ((w.hinge || this.inFlight) && dt > 0) {
      this.inlet.update();
      const n = Math.ceil(dt * 120);
      for (let i = 0; i < n; i++) {
        this.advance(
          dt / n,
          Boolean(w.hinge && taken && pin.distanceTo(this.pivot) < 0.009),
          b.pasta.waterKg,
        );
      }
      this.render();
    }
    return { ...this.snapshot(), enteredKg: (this.received - was) * oneKg };
  }
  private advance(dt: number, taken: boolean, waterKg: number) {
    const q = this.mesh.getWorldQuaternion(new Quaternion()),
      g = new Vector3(0, -gravity, 0).applyQuaternion(q.clone().invert());
    const norm = Math.hypot(1, slope),
      normal = Math.max(0, (g.x * slope - g.y) / norm),
      pull = (g.x + g.y * slope) / norm;
    const origin = this.pot.mouth, limit = this.pot.apothem - elbowRadius;
    const outflow = taken ? discharge * Math.sqrt(Math.max(0, pull - 0.25 * normal)) : 0;
    this.dischargeCredit = Math.min(1 + outflow * dt / oneKg, this.dischargeCredit + outflow * dt / oneKg);
    this.laneFront.fill(end);
    for (let i = this.bits.length - 1; i >= 0; i--) {
      const b = this.bits[i]!;
      if (b.state === "carton") {
        // Dry elbow-on-board static/sliding friction are explicit model assumptions. The throat progressively
        // narrows and each layer joins the actual inclined floor as it nears the lip.
        if (!taken || b.speed === 0 && pull <= 0.34 * normal) continue;
        b.speed = Math.max(0, b.speed + (pull - 0.25 * normal) * dt);
        const lane = Math.floor(i / 12);
        const freeX = b.p.x + b.speed * dt / norm;
        b.p.x = Math.min(this.laneFront[lane]!, freeX);
        if (freeX > b.p.x && b.p.x < end) b.speed = 0;
        const funnel = Math.min(1, Math.max(0, (b.p.x - 0.060) / (end - 0.060)));
        b.p.y = floor(b.p.x) + 0.0055 + b.layer * (1 - funnel);
        const width = 0.046 - 0.031 * funnel;
        b.p.z = Math.max(-width, Math.min(width, b.p.z));
        if (b.p.x < end || this.dischargeCredit < 1) {
          this.laneFront[lane] = b.p.x - 0.009;
          if (b.p.x === end) b.speed = 0;
          continue;
        }
        this.dischargeCredit--;
        this.mesh.localToWorld(b.p);
        b.v.set(1, slope, 0).normalize().applyQuaternion(q).multiplyScalar(b.speed);
        b.spin.makeRotationFromQuaternion(q).multiply(b.shake);
        // At rest on steel the lowest vertex in this elbow's release orientation bears its weight.
        const vertices = this.outside.geometry.getAttribute("position");
        b.bottomOffset = 0;
        for (let v = 0; v < vertices.count; v++) {
          this.vertex.fromBufferAttribute(vertices, v).applyMatrix4(b.spin);
          b.bottomOffset = Math.max(b.bottomOffset, -this.vertex.y);
        }
        b.state = "air";
        this.inFlight++;
        continue;
      }
      if (b.state === "spill" || b.state === "pot" && b.v.lengthSq() === 0) continue;
      const from = this.previous.copy(b.p), ox = from.x, oy = from.y, oz = from.z;
      b.p.addScaledVector(b.v, dt);
      b.p.y -= 0.5 * gravity * dt * dt;
      b.v.y -= gravity * dt;
      if (b.state === "air") {
        const hit = this.inlet.traceFood(from, b.p, elbowRadius, dt);
        if (!hit.finished) continue;
        if (hit.received === 1) {
          b.state = "pot";
          this.inFlight--;
          this.received++;
        } else {
          b.state = "missed";
        }
      }
      if (b.state === "missed") {
        const support = this.spillHeight(b, oy);
        if (b.p.y <= support) {
          b.p.y = support;
          b.v.set(0, 0, 0);
          b.state = "spill";
          this.inFlight--;
          this.spilled++;
        }
        continue;
      }
      const radius = Math.hypot(b.p.x - origin.x, b.p.z - origin.z);
      const surface = this.pot.fixtureFloor + 0.015 + Math.min(
        origin.y - this.pot.fixtureFloor - 0.031,
        waterKg / (1000 * Math.PI * this.pot.apothem ** 2),
      );
      const insert = this.insert;
      if (insert && oy >= insert.rimY && b.p.y < insert.rimY) {
        const t = (oy - insert.rimY) / (oy - b.p.y);
        b.insideInsert = Math.hypot(ox + t * (b.p.x - ox) - origin.x, oz + t * (b.p.z - oz) - origin.z) <=
          insert.innerRadius;
      }
      const wall = b.insideInsert ? insert!.innerRadius : limit;
      if (radius > wall) {
        b.p.x = origin.x + (b.p.x - origin.x) * wall / radius;
        b.p.z = origin.z + (b.p.z - origin.z) * wall / radius;
        b.v.x = b.v.z = 0;
      }
      if (b.p.y < surface) {
        b.p.y = surface;
        b.v.set(0, 0, 0);
      }
    }
  }
  private spillHeight(b: Grain, fromY: number) {
    let height = this.burnerY + b.bottomOffset;
    if (!this.pot.lid.visible) return height;
    // A tilted elbow can catch the rolled edge even when its center is outside the steel.
    const vertices = this.outside.geometry.getAttribute("position");
    for (let i = 0; i < vertices.count; i++) {
      const v = this.vertex.fromBufferAttribute(vertices, i).applyMatrix4(b.spin);
      const y = this.inlet.lidSupportHeight(b.p.x + v.x, b.p.z + v.z, fromY + elbowRadius);
      if (y !== undefined) height = Math.max(height, y - v.y);
    }
    return height;
  }
  private render() {
    this.stored.count = this.outside.count = 0;
    this.root.updateWorldMatrix(true, false);
    const inv = this.root.matrixWorld.clone().invert(), m = new Matrix4();
    for (const b of this.bits) {
      if ((this.drained || this.captured) && b.state === "pot") continue;
      const source = b.state === "carton", mesh = source ? this.stored : this.outside;
      m.copy(source ? b.shake : b.spin).setPosition(b.p);
      if (!source) m.premultiply(inv);
      mesh.setMatrixAt(mesh.count++, m);
    }
    for (const m of [this.stored, this.outside]) m.instanceMatrix.needsUpdate = true;
  }
}
