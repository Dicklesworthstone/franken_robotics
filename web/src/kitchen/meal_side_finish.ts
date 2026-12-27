import {
  CylinderGeometry,
  Group,
  InstancedMesh,
  Matrix4,
  Mesh,
  MeshStandardMaterial,
  Object3D,
  Quaternion,
  Raycaster,
  SphereGeometry,
  Vector3,
} from "three";
import type { StaffFrame, StaffMotionProposal } from "./kitchen_staff";
import { combiTroughSeat } from "./meal_combi";
import type { KitchenMealService, MealAssignment, MealDock } from "./meal_service";
import { type BroccoliFinishMass, lemonBroccoliRecipe as recipe } from "./meal_side";
import {
  kitchenLocalPoseFromThreeMatrix,
  type LinkMotion,
  type RigidPose,
  type SolidShape,
  type Vec3,
} from "./spatial_contacts";

const grav = 9.80665, up = new Vector3(0, 1, 0), one = new Vector3(1, 1, 1), rollAxis = new Vector3(0, 0, 1);
const caddyTwist = new Vector3(1, 0, 0);
const water = new MeshStandardMaterial({ color: 0x9bccc4, transparent: true, opacity: 0.64 });
const finishes = [
  new MeshStandardMaterial({ color: 0xdca947 }),
  new MeshStandardMaterial({ color: 0xe3c366 }),
];
const steel = new MeshStandardMaterial({ color: 0xa3b5b4, metalness: 0.78, roughness: 0.36 });
type Part = 0 | 1;
const masses = [recipe.juiceKg, recipe.margarineKg],
  density = [1030, 950],
  fills = ["lemon-juice", "liquid-margarine"];
const kg = (k: Part) => masses[k]!;
// A 91° tilt brings the lowest lip below the entire tapered cup without driving its rim into the food.
const pitchSteps = 16, fullPitch = Math.PI / 2 + 0.018;
const v = (p: readonly number[]) => new Vector3(p[0], p[2], -p[1]!);
const xyz = (p: Vector3): Vec3 => [p.x, -p.z, p.y];
const quat = (p: RigidPose) => new Quaternion(p.q[0], p.q[2], -p.q[1], p.q[3]);
const pose = (p: Vector3, q: Quaternion) => kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(p, q, one));
function poseOf(o: Object3D) {
  o.updateWorldMatrix(true, false);
  return kitchenLocalPoseFromThreeMatrix(o.matrixWorld);
}
function apply(o: Object3D, p: RigidPose) {
  const mat = new Matrix4().compose(v(p.p), quat(p), one);
  if (o.parent) {
    o.parent.updateWorldMatrix(true, false);
    mat.premultiply(o.parent.matrixWorld.clone().invert());
  }
  mat.decompose(o.position, o.quaternion, o.scale);
  o.updateWorldMatrix(false, true);
}
export const raisedBailDiameterM = .018;

/** Fit a raised lifting bail while retaining the low 24 mm opposing grip. */
export function fitSideCookBail(root: Object3D, kind: "pan" | "caddy") {
  const full = kind === "pan";
  const near = root.getObjectByName("meal_grip")!,
    x = near.position.x + (full ? 0.007 : -0.038),
    y = full ? 0.148 : 0.158;
  const side = full ? 0 : 0.066;
  const end = (s: number) => new Vector3(x, y, side + s * 0.046);
  const rod = (a: Vector3, b: Vector3, r: number) => {
    const d = b.clone().sub(a), m = new Mesh(new CylinderGeometry(r, r, d.length(), 12), steel);
    m.position.copy(a).lerp(b, 0.5);
    m.quaternion.setFromUnitVectors(up, d.normalize());
    m.name = "raised cook bail";
    root.add(m);
    (root.userData.contactShapes as SolidShape[]).push({ kind: "capsule", a: xyz(a), b: xyz(b), r });
  };
  for (const s of [-1, 1]) {
    rod(new Vector3(near.position.x + 0.026, full ? 0.039 : 0.023, s * 0.046), end(s), 0.005);
  }
  rod(end(-1), end(1), raisedBailDiameterM / 2);
  const marker = new Object3D();
  marker.name = "meal_grip_cook";
  // The wrist closes 24 mm toward the cavity on the caddy's continuous 92 mm bar.
  marker.position.set(x, y, full ? side : side - 0.024);
  root.add(marker);
  return marker;
}
type Phase =
  | "pan-grip"
  | "lift"
  | "drain"
  | "lower"
  | "clear-pan"
  | "caddy-approach"
  | "caddy-grip"
  | "caddy-lift"
  | "caddy-aisle"
  | "pan-aisle"
  | "over"
  | "pour"
  | "upright"
  | "withdraw"
  | "caddy-back"
  | "caddy-align"
  | "caddy-seat"
  | "clear-caddy"
  | "mix-approach"
  | "mix-grip"
  | "mix-lift"
  | "rock"
  | "mix-lower"
  | "clear"
  | "done";
const caddyPhases = new Set<Phase>([
  "caddy-approach",
  "caddy-grip",
  "caddy-lift",
  "caddy-aisle",
  "pan-aisle",
  "over",
  "pour",
  "upright",
  "withdraw",
  "caddy-back",
  "caddy-align",
  "caddy-seat",
  "clear-caddy",
]);
const free = new Set<Phase>([
  "pan-grip",
  "clear-pan",
  "caddy-approach",
  "caddy-grip",
  "clear-caddy",
  "mix-approach",
  "mix-grip",
  "clear",
  "done",
]);
type Drop = { p: Vector3; v: Vector3; k: Part; kg: number };
interface Session {
  worker: string;
  phase: Phase;
  pan: RigidPose;
  caddy: RigidPose;
  offset: Vector3;
  last: number;
  originalDrain: number;
  drained: number;
  left: [number, number];
  received: [number, number];
  spilled: [number, number];
  rocks: number;
  pitchStep: number;
}
/** Calculate liquid retained below the lowest lip at this orientation in the authored tapered ramekin.
 * The horizontal free surface cuts each circular horizontal slice into a circular segment. */
function retained(cos: number, part: Part) {
  if (cos >= 0.999999) return kg(part);
  if (cos <= 0) return 0;
  const sin = Math.sqrt(1 - cos * cos), height = 0.037, r0 = 0.030, r1 = 0.034, lip = height * cos - r1 * sin;
  let capacity = 0;
  for (let i = 0; i < 18; i++) {
    const t = (i + 0.5) / 18,
      r = r0 + (r1 - r0) * t,
      k = Math.max(-1, Math.min(1, (lip - height * t * cos) / (r * sin)));
    const area = r * r * (Math.PI / 2 + Math.asin(k) + k * Math.sqrt(1 - k * k));
    capacity += area * height / 18;
  }
  return Math.min(kg(part), capacity * density[part]!);
}
export class BroccoliFinish {
  readonly root = new Group();
  private readonly panBar: Object3D;
  private readonly caddyBar: Object3D;
  private readonly basin = new Object3D();
  private readonly level: Quaternion;
  private readonly holes: Vector3[];
  private readonly drainJets: InstancedMesh;
  private readonly streams: InstancedMesh[] = [];
  private readonly drops: Drop[] = [];
  private readonly landingHeights = new Map<string, number>();
  private session?: Session;
  constructor(
    private readonly pan: Object3D,
    private readonly caddy: Object3D,
    private readonly dock: MealDock,
    servingPan: Object3D,
  ) {
    this.root.name = "combi steam pan runoff and two dressing streams";
    this.panBar = fitSideCookBail(pan, "pan");
    this.caddyBar = fitSideCookBail(caddy, "caddy");
    // The plated-food view keeps the original steam insert and its high cook's bail as portions leave.
    const servingShapes = servingPan.userData.contactShapes as SolidShape[], previous = servingShapes.length;
    fitSideCookBail(servingPan, "pan");
    (servingPan.userData.panShell as SolidShape[]).push(...servingShapes.slice(previous));
    combiTroughSeat(this.basin, dock);
    this.level = this.basin.quaternion.clone();
    const metal = pan.getObjectByName("hotel-pan");
    if (!(metal instanceof Mesh) || !metal.geometry.userData.perforations?.length) {
      throw new Error("Missing perforated steam insert");
    }
    this.holes = metal.geometry.userData.perforations;
    this.drainJets = new InstancedMesh(new CylinderGeometry(0.0012, 0.001, 1, 5), water, this.holes.length);
    this.drainJets.name = "runoff through the steamer pan bottom";
    this.drainJets.frustumCulled = false;
    this.drainJets.count = 0;
    this.root.add(this.drainJets);
    for (const k of [0, 1] as const) {
      const bits = new InstancedMesh(new SphereGeometry(1, 6, 4), finishes[k]!, 128);
      bits.name = k === 0 ? "lemon juice drops" : "liquid margarine drops";
      bits.frustumCulled = false;
      bits.count = 0;
      this.streams.push(bits);
      this.root.add(bits);
    }
  }
  get phase(): Phase {
    return this.session?.phase ?? "pan-grip";
  }
  get ownsCargo() {
    return this.session !== undefined && this.phase !== "done";
  }
  get complete() {
    return this.phase === "done";
  }
  private isCaddy() {
    return caddyPhases.has(this.phase);
  }
  private held() {
    return !free.has(this.phase);
  }
  private id() {
    return this.isCaddy() ? "side-dressing" : "broccoli-stock";
  }
  private item() {
    return this.isCaddy() ? this.caddy : this.pan;
  }
  private marker() {
    return this.isCaddy() ? this.caddyBar : this.panBar;
  }
  private point(p: RigidPose, local: Vector3) {
    return local.clone().applyQuaternion(quat(p)).add(v(p.p));
  }
  private localDelta(x: number, y: number, z: number) {
    return new Vector3(x, y, z).applyQuaternion(this.level);
  }
  reset() {
    this.session = undefined;
    this.drops.length = 0;
    this.drainJets.count = 0;
    this.landingHeights.clear();
    for (const k of [0, 1] as const) {
      this.streams[k]!.count = 0;
      const fill = this.caddy.getObjectByName(fills[k]!)!;
      if (fill.userData.fullY !== undefined) {
        fill.scale.y = 1;
        fill.position.y = fill.userData.fullY;
        fill.visible = true;
      }
    }
  }
  snapshot(): BroccoliFinishMass & {
    phase: Phase;
    rocks: number;
    juiceInCupKg: number;
    margarineInCupKg: number;
  } {
    const s = this.session, air: [number, number] = [0, 0];
    for (const p of this.drops) air[p.k] += p.kg;
    return {
      phase: this.phase,
      rocks: s?.rocks ?? 0,
      drainedKg: s?.drained ?? 0,
      juiceIntoPanKg: s?.received[0] ?? 0,
      margarineIntoPanKg: s?.received[1] ?? 0,
      juiceSpilledKg: s?.spilled[0] ?? 0,
      margarineSpilledKg: s?.spilled[1] ?? 0,
      juiceInCupKg: s?.left[0] ?? kg(0),
      margarineInCupKg: s?.left[1] ?? kg(1),
      juiceAirborneKg: air[0],
      margarineAirborneKg: air[1],
      complete: this.complete,
    };
  }
  loadFor(worker: string) {
    const s = this.session;
    if (s?.worker !== worker || !this.held()) return null;
    return {
      kg: this.isCaddy()
        ? 0.28 + s.left[0] + s.left[1]
        : 0.82 + recipe.cookedBroccoliKg + s.originalDrain - s.drained + s.received[0] + s.received[1],
      centre: this.item().localToWorld(new Vector3(0, 0.035, 0)),
    };
  }
  private aim() {
    const s = this.session!,
      step = s.phase,
      pg = this.point(s.pan, this.panBar.position),
      cg = this.point(s.caddy, this.caddyBar.position),
      apron = this.localDelta(-0.32, 0.11, 0);
    // Withdraw the full 190-mm caddy past the control bank at its lifted height before any cross-aisle rise.
    const aislePan = pg.clone().add(apron), aisleCaddy = cg.clone().add(this.localDelta(-0.335, 0.045, 0));
    const cover = v(s.pan.p).add(this.localDelta(-0.05, 0.234, 0.070));
    let hand = pg.clone(), turn = quat(s.pan);
    switch (step) {
      case "lift":
      case "drain":
      case "mix-lift":
        hand.y += 0.082;
        break;
      case "clear-pan":
      case "clear":
      case "done":
        hand.add(this.localDelta(-0.12, 0.095, 0));
        break;
      case "mix-approach":
        hand.add(this.localDelta(-0.19, 0.08, 0));
        break;
      case "caddy-approach":
        hand = cg.clone().add(this.localDelta(-0.19, 0.065, 0));
        break;
      case "caddy-aisle":
      case "caddy-back":
        hand = aisleCaddy;
        break;
      case "caddy-grip":
      case "caddy-seat":
        hand = cg;
        break;
      case "caddy-lift":
      case "caddy-align":
        hand = cg;
        hand.y += 0.045;
        break;
      case "clear-caddy":
        hand = cg.clone().add(this.localDelta(-0.15, 0.07, 0));
        break;
      case "pan-aisle":
      case "withdraw":
        hand = aislePan;
        // The caddy bottom must clear the tall pan bail before its front rim crosses the steel.
        hand.y = Math.max(hand.y, cover.y + this.caddyBar.position.y + 0.03);
        break;
      case "over":
      case "pour":
      case "upright": {
        turn = this.level.clone();
        if (step !== "over") {
          // Roll the cups across the pan's long axis with the wrist in front of the oven.
          turn.multiply(new Quaternion().setFromAxisAngle(caddyTwist, -fullPitch * s.pitchStep / pitchSteps));
        }
        hand = cover.add(this.caddyBar.position.clone().applyQuaternion(turn));
        break;
      }
      case "rock": {
        const polarity = s.rocks % 2 ? 1 : -1;
        turn = quat(s.pan).multiply(new Quaternion().setFromAxisAngle(rollAxis, polarity * 0.12));
        hand = v(s.pan.p).add(this.localDelta(polarity * .033, 0.082, 0)).add(
          this.panBar.position.clone().applyQuaternion(turn),
        );
        break;
      }
    }
    if (this.isCaddy() && !["over", "pour", "upright"].includes(step)) turn = quat(s.caddy);
    const stance = pg.clone().add(this.localDelta(-0.058, 0, 0.132));
    // Step back with an empty hand before picking up the caddy. Its 190 mm tray
    // and raised bail have to pass between the oven control bank and the cook's chest.
    if (this.isCaddy()) stance.add(this.localDelta(-.23, 0, 0));
    return { hand, stance, turn };
  }
  plan(b: KitchenMealService, a: MealAssignment, _preset?: StaffFrame["preset"]) {
    if (a.id !== "broccoli-finish" || b.startAt === "pass" || !b.side.ready("broccoli-finish")) return null;
    if (!this.session) {
      if (
        !this.pan.visible || !this.caddy.visible || b.lots["side-dressing"].at !== "combi" ||
        b.lots["side-dressing"].holder
      ) return null;
      this.session = {
        worker: a.worker,
        phase: "pan-grip",
        pan: poseOf(this.pan),
        caddy: poseOf(this.caddy),
        offset: new Vector3(),
        last: -Infinity,
        originalDrain: b.side.drainableKg,
        drained: 0,
        left: [kg(0), kg(1)],
        received: [0, 0],
        spilled: [0, 0],
        rocks: 0,
        pitchStep: 0,
      };
    }
    if (this.session.worker !== a.worker) return null;
    const aim = this.aim();
    return {
      key: "broccoli/" + this.phase + "/" + this.session.rocks + "/" + this.session.pitchStep,
      target: aim.hand.add(this.session.offset),
      stancePoint: aim.stance,
      gesture: "touch" as const,
      held: this.held(),
      toolId: this.id(),
    };
  }
  physical(staff: readonly StaffMotionProposal[] = []) {
    const s = this.session;
    if (!s || this.complete) return [];
    const holder = this.held() ? s.worker : null, proposal = staff.find((n) => n.staff_id === holder);
    let motion: LinkMotion | undefined;
    if (proposal) {
      const item = this.item(),
        local = this.marker().position,
        from = poseOf(item),
        prior = v(proposal.sockets_from.pinch_grip_R).sub(s.offset);
      const hand = v(proposal.sockets_to.pinch_grip_R).sub(s.offset),
        grip = this.marker().getWorldPosition(new Vector3());
      if (grip.distanceTo(prior) > 0.045) motion = { from, to: from };
      else {
        const q = quat(from).rotateTowards(this.aim().turn, 1.65 * proposal.dt_s);
        motion = { from, to: pose(hand.sub(local.clone().applyQuaternion(q)), q) };
      }
    }
    return [{
      id: "broccoli-stock",
      mesh: this.pan,
      holder: this.isCaddy() ? null : holder,
      motion: this.isCaddy() ? undefined : motion,
    }, {
      id: "side-dressing",
      mesh: this.caddy,
      holder: this.isCaddy() ? holder : null,
      motion: this.isCaddy() ? motion : undefined,
    }].filter((p) => p.mesh.visible);
  }
  accept(id: string, p: RigidPose) {
    if (!this.ownsCargo || (id !== "broccoli-stock" && id !== "side-dressing")) return false;
    apply(id === "broccoli-stock" ? this.pan : this.caddy, p);
    return true;
  }
  /** The actual bed of branched florets and perforated stainless floor capture fluid. Cache a small
   * local cell after its first ray against this pan's unchanged vertex and instance transforms. */
  private landingHeight(x: number, z: number) {
    const ix = Math.round(x / .002),
      iz = Math.round(z / .002),
      key = ix + "/" + iz,
      known = this.landingHeights.get(key);
    if (known !== undefined) return known;
    const origin = this.pan.localToWorld(new Vector3(ix * .002, .15, iz * .002));
    const direction = new Vector3(0, -1, 0).applyQuaternion(this.pan.getWorldQuaternion(new Quaternion()));
    const hit = new Raycaster(origin, direction, 0, .151).intersectObject(this.pan, true)[0];
    const height = hit ? this.pan.worldToLocal(hit.point).y : -Infinity;
    this.landingHeights.set(key, height);
    return height;
  }
  private flow(dt: number, open: boolean) {
    const s = this.session!, q = this.caddy.getWorldQuaternion(new Quaternion());
    const gravityLocal = new Vector3(0, -1, 0).applyQuaternion(q.clone().invert());
    const cos = -gravityLocal.y, downRim = gravityLocal.setY(0).normalize();
    for (const k of [0, 1] as const) {
      const extra = s.left[k] - retained(cos, k);
      if (!open || extra <= 0) continue;
      const area = Math.PI * 0.034 ** 2, head = extra / (area * density[k]!);
      // Effective flowing lip width of 14 mm; the more viscous liquid margarine has a lower coefficient.
      const out = Math.min(
        extra,
        dt * (k === 0 ? 0.62 : 0.40) * density[k]! * 0.014 * 0.020 * Math.sqrt(2 * grav * head),
      );
      if (out <= 0) continue;
      s.left[k] -= out;
      const lip = new Vector3(0.004, 0.047, (k ? 1 : -1) * 0.052).addScaledVector(downRim, 0.034);
      this.drops.push({ p: this.caddy.localToWorld(lip), v: new Vector3(0, -0.03, 0), k, kg: out });
    }
    for (let i = this.drops.length - 1; i >= 0; i--) {
      const drop = this.drops[i]!, before = this.pan.worldToLocal(drop.p.clone());
      drop.p.addScaledVector(drop.v, dt);
      drop.p.y -= 0.5 * grav * dt * dt;
      drop.v.y -= grav * dt;
      const after = this.pan.worldToLocal(drop.p.clone());
      const inside = this.pan.visible && Math.abs(after.x) < recipe.panSizeM[0] / 2 - 0.023 &&
        Math.abs(after.z) < recipe.panSizeM[1] / 2 - 0.023;
      const level = inside && after.y < .115 ? this.landingHeight(after.x, after.z) : -Infinity;
      if (inside && before.y >= level && after.y <= level) {
        s.received[drop.k] += drop.kg;
        this.drops.splice(i, 1);
      } else if (after.y < -.055 || drop.p.y < 0) {
        s.spilled[drop.k] += drop.kg;
        this.drops.splice(i, 1);
      }
    }
  }
  private renderFlow() {
    const s = this.session!, m = new Matrix4(), scale = new Vector3(), q = new Quaternion();
    for (const k of [0, 1] as const) {
      const stream = this.streams[k]!, fill = this.caddy.getObjectByName(fills[k]!)!;
      fill.userData.fullY ??= fill.position.y;
      const fraction = s.left[k] / kg(k);
      fill.visible = fraction > 1e-7;
      fill.scale.y = Math.max(1e-5, fraction);
      fill.position.y = 0.007 + (fill.userData.fullY - 0.007) * fraction;
      let i = 0;
      for (const d of this.drops) {
        if (d.k === k && i < stream.instanceMatrix.count) {
          const r = Math.cbrt(3 * d.kg / (4 * Math.PI * density[k]!));
          stream.setMatrixAt(i++, m.compose(d.p, q, scale.set(r * 0.72, r * 1.65, r * 0.72)));
        }
      }
      stream.count = i;
      stream.instanceMatrix.needsUpdate = true;
    }
  }
  observe(
    b: KitchenMealService,
    a: MealAssignment,
    f: StaffFrame,
    dt: number,
    supported?: (id: string, worker: string, fixture: string) => boolean,
  ) {
    const s = this.session;
    if (!s || a.id !== "broccoli-finish" || s.worker !== a.worker || f.staff_id !== a.worker) return null;
    if (!Number.isFinite(dt) || dt < 0 || dt > 0.25) throw new RangeError("Invalid steam pan finish step");
    if (this.complete || !Number.isFinite(f.time_s) || f.time_s <= s.last || !dt) return this.snapshot();
    if (s.last === -Infinity) s.originalDrain = b.side.drainableKg;
    s.last = f.time_s;
    const step = s.phase,
      hand = v(f.sockets.pinch_grip_R),
      actual = this.marker().getWorldPosition(new Vector3()),
      aim = this.aim();
    const controlled = hand.distanceTo(actual.clone().add(s.offset)) < 0.032,
      handError = hand.distanceTo(aim.hand.clone().add(s.offset)),
      at = handError < 0.021;
    const item = this.item(),
      q = item.getWorldQuaternion(new Quaternion()),
      rotationOK = q.angleTo(aim.turn) < 0.035;
    const seated = () => {
      const home = this.isCaddy() ? s.caddy : s.pan;
      return item.getWorldPosition(new Vector3()).distanceTo(v(home.p)) < 0.007 &&
        q.angleTo(quat(home)) < 0.026 && (!supported || supported(this.id(), s.worker, this.dock.fixture));
    };
    const working = f.phase === "working";
    const here = this.basin.worldToLocal(this.pan.getWorldPosition(new Vector3()));
    this.drainJets.count = 0;
    if (
      working && step === "drain" && controlled && this.pan.visible && Math.abs(here.x) < 0.052 &&
      Math.abs(here.z) < 0.065 && here.y > 0.040 && q.angleTo(this.level) < 0.13
    ) {
      const remaining = Math.max(0, s.originalDrain - s.drained),
        area = (recipe.panSizeM[0] - .056) * (recipe.panSizeM[1] - .056);
      const head = remaining / (1000 * area),
        holes = this.holes.length * Math.PI * (recipe.perforationM / 2) ** 2;
      // Packed florets cover part of the holes. The porosity and discharge coefficient are simulation assumptions.
      const out = Math.min(remaining, 0.62 * 0.39 * holes * 1000 * Math.sqrt(2 * grav * head) * dt);
      s.drained += out;
      if (out > 1e-9) {
        const m = new Matrix4(), q = new Quaternion(), scale = new Vector3();
        for (const p of this.holes) {
          const start = this.pan.localToWorld(p.clone()), end = this.basin.position.y - .044;
          const len = start.y - end;
          start.y -= len / 2;
          this.drainJets.setMatrixAt(this.drainJets.count++, m.compose(start, q, scale.set(1, len, 1)));
        }
        this.drainJets.instanceMatrix.needsUpdate = true;
      }
    }
    const n = Math.ceil(dt * 90);
    for (let i = 0; i < n; i++) {
      this.flow(dt / n, this.isCaddy() && this.held() && controlled && this.caddy.visible);
    }
    this.renderFlow();
    const grab = (go: Phase) => {
      if (at && actual.distanceTo(hand) < 0.023) {
        s.offset.copy(hand).sub(actual);
        s.phase = go;
      }
    };
    const next = (go: Phase) => {
      if (at && controlled && rotationOK) s.phase = go;
    };
    if (!working) return this.snapshot();
    switch (step) {
      case "pan-grip":
        grab("lift");
        break;
      case "lift":
        next("drain");
        break;
      case "drain":
        if (s.drained >= s.originalDrain - 1e-10) s.phase = "lower";
        break;
      case "lower":
        if (controlled && seated()) s.phase = "clear-pan";
        break;
      case "clear-pan":
        if (at) {
          s.offset.set(0, 0, 0);
          s.phase = "caddy-approach";
        }
        break;
      case "caddy-approach":
        if (at) s.phase = "caddy-grip";
        break;
      case "caddy-grip":
        grab("caddy-lift");
        break;
      case "caddy-lift":
        next("caddy-aisle");
        break;
      case "caddy-aisle":
        next("pan-aisle");
        break;
      case "pan-aisle":
        next("over");
        break;
      case "over":
        if (at && controlled && rotationOK) {
          s.pitchStep = 1;
          s.phase = "pour";
        }
        break;
      case "pour":
        if (controlled && handError < .009 && q.angleTo(aim.turn) < .015) {
          if (s.pitchStep < pitchSteps) s.pitchStep++;
          else if (s.left.every((x) => x < 1e-10) && !this.drops.length) {
            s.pitchStep--;
            s.phase = "upright";
          }
        }
        break;
      case "upright":
        if (controlled && handError < .009 && q.angleTo(aim.turn) < .015) {
          if (s.pitchStep > 0) s.pitchStep--;
          else s.phase = "withdraw";
        }
        break;
      case "withdraw":
        next("caddy-back");
        break;
      case "caddy-back":
        next("caddy-align");
        break;
      case "caddy-align":
        next("caddy-seat");
        break;
      case "caddy-seat":
        if (controlled && seated()) s.phase = "clear-caddy";
        break;
      case "clear-caddy":
        if (at) {
          s.offset.set(0, 0, 0);
          s.phase = "mix-approach";
        }
        break;
      case "mix-approach":
        if (at) s.phase = "mix-grip";
        break;
      case "mix-grip":
        if (s.spilled.every((x) => x < 1e-9) && s.received.every((x, i) => x >= masses[i]! - 1e-9)) {
          grab("mix-lift");
        }
        break;
      case "mix-lift":
        next("rock");
        break;
      case "rock":
        if (
          at && controlled && rotationOK && item.getWorldPosition(new Vector3()).y > v(s.pan.p).y + 0.057 &&
          ++s.rocks === 4
        ) s.phase = "mix-lower";
        break;
      case "mix-lower":
        if (controlled && seated()) s.phase = "clear";
        break;
      case "clear":
        if (at) s.phase = "done";
        break;
    }
    return this.snapshot();
  }
}
