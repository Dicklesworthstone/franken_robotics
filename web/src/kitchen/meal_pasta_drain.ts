import {
  Box3,
  BoxGeometry,
  BufferGeometry,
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
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { visibleSolids } from "./meal_contacts";
import type { StaffFrame, StaffMotionProposal } from "./kitchen_staff";
import {
  type KitchenMealService,
  type MealAssignment,
  minestroneIngredients,
  type PastaDrainMass,
} from "./meal_service";
import { StockpotInlet, stockpotOpening } from "./meal_pot_filler";
import type { PastaStockPour } from "./meal_pasta_pour";
import {
  kitchenLocalPoseFromThreeMatrix,
  solidGap,
  type LinkMotion,
  type RigidPose,
  type SolidShape,
  type Vec3,
} from "./spatial_contacts";

const up = new Vector3(0, 1, 0), one = new Vector3(1, 1, 1), g = 9.80665;
const drainOutlets = Array.from({ length: 7 }, (_, i) => {
  const a = 2 * Math.PI * i / 7;
  return new Vector3(0.069 * Math.cos(a), 0, 0.069 * Math.sin(a));
});
const radius = 0.099,
  height = 0.150,
  rimWire = 0.0022,
  liftAbovePot = 0.110,
  pin = new Vector3(0.075, 0.177, 0),
  basketGrip = new Vector3(-0.175, 0.225, 0.173);
const cleanSteel = new MeshStandardMaterial({ color: 0xb2bebc, roughness: 0.37, metalness: 0.81 });
const handleCover = new MeshStandardMaterial({ color: 0x444d45, roughness: 0.75 });
const pasta = new MeshStandardMaterial({ color: 0xe5c378, roughness: 0.62 }),
  liquid = new MeshStandardMaterial({ color: 0xabc9ce, transparent: true, opacity: 0.69 });
const cookedGeo = new TorusGeometry(0.007, 0.003, 6, 9, Math.PI * 1.17);
const basketId = "pasta-drain-basket", oilId = "pasta-oil-bottle", maxTilt = 1.99;
const oilTilt = new Quaternion().setFromAxisAngle(new Vector3(0, 0, 1), 2.34);
const vec = (p: readonly number[]) => new Vector3(p[0], p[2], -p[1]!);
const coord = (p: Vector3): Vec3 => [p.x, -p.z, p.y];
const pose = (p: Vector3, q: Quaternion) => kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(p, q, one));
const quaternion = (p: RigidPose) => new Quaternion(p.q[0], p.q[2], -p.q[1], p.q[3]);
const world = (node: Object3D) => {
  node.updateWorldMatrix(true, false);
  return kitchenLocalPoseFromThreeMatrix(node.matrixWorld);
};
function impose(node: Object3D, p: RigidPose) {
  const m = new Matrix4().compose(vec(p.p), quaternion(p), one);
  if (node.parent) {
    node.parent.updateWorldMatrix(true, false);
    m.premultiply(node.parent.matrixWorld.clone().invert());
  }
  m.decompose(node.position, node.quaternion, node.scale);
  node.updateWorldMatrix(false, true);
}
function stemGeom(a: Vector3, b: Vector3, r: number, faces = 8) {
  const d = b.clone().sub(a), q = new Quaternion().setFromUnitVectors(up, d.clone().normalize());
  return new CylinderGeometry(r, r, d.length(), faces).applyMatrix4(
    new Matrix4().compose(a.clone().lerp(b, 0.5), q, one),
  );
}
function rod(root: Object3D, name: string, a: Vector3, b: Vector3, r: number, mat = cleanSteel) {
  const d = b.clone().sub(a), m = new Mesh(new CylinderGeometry(r, r, d.length(), 12), mat);
  m.name = name;
  m.quaternion.setFromUnitVectors(up, d.normalize());
  m.position.copy(a).lerp(b, 0.5);
  root.add(m);
  return m;
}
function rail(root: Object3D, name: string, p: Vector3, dimensions: [number, number, number]) {
  const m = new Mesh(new BoxGeometry(...dimensions), cleanSteel);
  m.name = name;
  m.position.copy(p);
  root.add(m);
  return m;
}
function buildBasket() {
  const root = new Group(),
    handles = new Group(),
    metal: BufferGeometry[] = [],
    bottomWires: SolidShape[] = [];
  // Food-service stainless inserts sit inside the stockpot. Size this woven insert to the live
  // FrankenSim opening; the helper trunnions fit the range's receiver rather than a catalog SKU.
  // https://www.wincous.com/products/ssdb-8s
  const ring = (y: number, r: number) =>
    new TorusGeometry(radius, r, 5, 96).rotateX(Math.PI / 2).translate(0, y, 0);
  for (let y = 0.001; y < height; y += 0.0049) metal.push(ring(y, 0.00065));
  metal.push(ring(height, rimWire));
  for (let i = 0; i < 96; i++) {
    const a = i * Math.PI / 48, x = radius * Math.cos(a), z = radius * Math.sin(a);
    metal.push(stemGeom(new Vector3(x, 0, z), new Vector3(x, height, z), 0.0007, 5));
  }
  for (let i = -15; i <= 15; i++) {
    const d = i * 0.0066;
    if (Math.abs(d) >= radius - 0.001) continue;
    const w = Math.sqrt(radius ** 2 - d * d);
    for (
      const [a, b] of [[new Vector3(d, 0, -w), new Vector3(d, 0, w)], [
        new Vector3(-w, 0.0015, d),
        new Vector3(w, 0.0015, d),
      ]] as const
    ) {
      metal.push(stemGeom(a, b, 0.00075, 5));
      bottomWires.push({ kind: "capsule", a: coord(a), b: coord(b), r: 0.00075 });
    }
  }
  const weave = new Mesh(mergeGeometries(metal), cleanSteel);
  weave.name = "open stainless draining weave";
  root.add(weave, handles);
  for (const side of [-1, 1]) {
    const rim = new Vector3(-0.047, 0.145, 0.072 + side * 0.014),
      top = new Vector3(-0.061, 0.185, 0.100 + side * 0.013);
    rod(handles, "lifting shank", rim, top, 0.004);
    rod(
      handles,
      "off-centre basket handle",
      top,
      basketGrip.clone().add(new Vector3(0, 0, side * 0.024)),
      0.0045,
    );
    const axle = new Vector3(pin.x, pin.y, side * 0.094);
    const shoulder = new Vector3(0.105, pin.y, side * 0.025),
      corner = new Vector3(0.105, pin.y, side * 0.089);
    rod(handles, "vertical trunnion support", new Vector3(0.096, 0.145, side * 0.022), shoulder, 0.004);
    rod(handles, "external axle yoke", shoulder, corner, 0.004);
    rod(handles, "rim trunnion", corner, axle, 0.004);
    rod(handles, "trunnion pin", axle, new Vector3(pin.x, pin.y, side * 0.120), 0.0045);
  }
  rod(
    handles,
    "insulated basket grip",
    basketGrip.clone().add(new Vector3(0, 0, -0.028)),
    basketGrip.clone().add(new Vector3(0, 0, 0.028)),
    0.010,
    handleCover,
  );
  // The weave openings pass water but are smaller than a cooked elbow or the metal ladle.
  // Twenty-eight convex sectors leave the top and interior open to the same accepted stirring path.
  const walls: SolidShape[] = [];
  for (let i = 0; i < 28; i++) {
    const vertices: Vec3[] = [];
    for (const a of [i * Math.PI / 14, (i + 1) * Math.PI / 14]) {
      for (const r of [radius - 0.0022, radius + 0.0022]) {
        for (const y of [0, height + 0.002]) {
          vertices.push([r * Math.cos(a), -r * Math.sin(a), y]);
        }
      }
    }
    walls.push({ kind: "hull", points: vertices });
  }
  root.userData.contactShapes = [...bottomWires, ...walls, ...visibleSolids(handles)];
  root.name = basketId;
  return root;
}
function panInterior(pan: Object3D) {
  let body: Mesh | undefined;
  pan.traverse((n) => {
    if (!body && n instanceof Mesh && n.material.name === "brushed_ss304") body = n;
  });
  if (!body) throw new Error("The receiving hotel pan has no stainless shell");
  body.geometry.computeBoundingBox();
  const bb = body.geometry.boundingBox!, c = bb.getCenter(new Vector3());
  const lo = pan.worldToLocal(body.localToWorld(new Vector3(bb.min.x, bb.min.y, bb.min.z)));
  const hi = pan.worldToLocal(body.localToWorld(new Vector3(bb.max.x, bb.max.y, bb.max.z)));
  const lip = pan.worldToLocal(body.localToWorld(new Vector3(c.x, bb.max.y, c.z)));
  return {
    lip,
    halfX: Math.abs(hi.x - lo.x) / 2 - 0.020,
    halfZ: Math.abs(hi.z - lo.z) / 2 - 0.020,
    floor: Math.min(lo.y, hi.y) + 0.005,
  };
}
type Phase =
  | "grip"
  | "lift"
  | "runoff"
  | "over-pan"
  | "seat"
  | "tip"
  | "empty"
  | "level"
  | "unseat"
  | "above-pot"
  | "nest"
  | "clear-basket"
  | "oil-aisle"
  | "oil-align"
  | "oil-approach"
  | "oil-grip"
  | "oil-lift"
  | "oil-out"
  | "oil-cross"
  | "oil-over"
  | "oil-pour"
  | "oil-upright"
  | "oil-back"
  | "oil-across"
  | "oil-return"
  | "oil-seat"
  | "clear-oil"
  | "done";
type Elbow = {
  p: Vector3;
  v: Vector3;
  q: Quaternion;
  bed: number;
  state: "basket" | "air" | "pan" | "spill";
};
type Drop = { p: Vector3; v: Vector3; kg: number };
type DrainDrop = { at: Vector3; speed: number; kg: number; inside: boolean; outlet: number };
interface Transfer {
  dryKg: number;
  retainedKg: number;
  initialWater: number;
  free: number;
  runoff: number;
  waterSpilled: number;
  initialOutside: number;
  separated: number;
  deposited: number;
  lost: number;
  oil: number;
  oilLost: number;
  oilLeft: number;
  phase: Phase;
  worker: string;
  offset: Vector3;
  last: number;
  hinge?: { c: Vector3; v: Vector3; q: Quaternion; axis: Vector3; radial: Vector3 };
  oilPark?: RigidPose;
}
export interface DrainReceipt extends PastaDrainMass {
  phase: Phase;
  waterSpilledKg: number;
  airborneWaterKg: number;
}
export class PastaDrain {
  readonly root = new Group();
  readonly basket = buildBasket();
  readonly rest = new Group();
  private readonly opening: ReturnType<typeof stockpotOpening>;
  private readonly inlet: StockpotInlet;
  private readonly lidBounds = new Box3();
  private readonly deckY: number;
  private readonly fallingWater: DrainDrop[] = [];
  private readonly crossing = new Vector3();
  private lidSolids?: SolidShape[];
  private readonly vessel: ReturnType<typeof panInterior>;
  private readonly level: Quaternion;
  private readonly source: RigidPose;
  private readonly sourceGrip: Vector3;
  private readonly pivot: Vector3;
  private readonly inBasket = new InstancedMesh(cookedGeo, pasta, 768);
  private readonly outside = new InstancedMesh(cookedGeo, pasta, 768);
  private readonly panElbows = new InstancedMesh(cookedGeo, pasta, 768);
  private readonly oilStream = new InstancedMesh(
    new CylinderGeometry(0.0022, 0.0022, 0.015, 7),
    new MeshStandardMaterial({ color: 0xcfb158 }),
    128,
  );
  private readonly runoff = new Group();
  private readonly bits: Elbow[] = [];
  private readonly drops: Drop[] = [];
  private live?: Transfer;
  private openingStock = false;
  constructor(private pack: PastaStockPour, pot: Object3D, private pan: Object3D, yaw: number) {
    this.opening = stockpotOpening(pot, "8qt");
    this.inlet = new StockpotInlet(pot, this.opening);
    this.deckY = this.opening.fixtureFloor;
    this.vessel = panInterior(pan);
    this.level = new Quaternion().setFromAxisAngle(up, yaw);
    const bottom = this.opening.mouth.clone();
    bottom.y = this.opening.fixtureFloor + 0.014;
    pack.fitStrainingInsert(bottom.y + height, radius - 0.006);
    this.source = pose(bottom, this.level);
    this.sourceGrip = basketGrip.clone().applyQuaternion(this.level).add(bottom);
    this.root.add(this.basket, this.rest, this.runoff, this.outside, this.oilStream);
    this.basket.add(this.inBasket);
    pan.add(this.panElbows);
    for (const mesh of [this.inBasket, this.outside, this.panElbows, this.oilStream]) {
      mesh.count = 0;
      mesh.frustumCulled = false;
      mesh.userData.liquid = true;
    }
    this.inBasket.name = "cooked macaroni in boiling basket";
    this.outside.name = "falling cooked macaroni";
    this.panElbows.name = "strained macaroni in hotel pan";
    this.oilStream.name = "airborne canola oil";
    impose(this.basket, this.source);
    const center = pan.localToWorld(this.vessel.lip.clone());
    this.rest.position.copy(center);
    this.rest.quaternion.copy(this.level);
    this.rest.name = "pasta-basket-rest";
    const front = -0.034, h = 0.187;
    this.pivot = new Vector3(front, h, 0).applyQuaternion(this.level).add(center);
    for (const side of [-1, 1]) {
      const z = side * 0.114;
      // Cantilever from the rear of the range; the receiving pan can slide out toward the aisle.
      rail(this.rest, "range foot", new Vector3(0.21, -this.vessel.lip.y + 0.002, z), [0.045, 0.004, 0.025]);
      rod(
        this.rest,
        "support from range",
        new Vector3(0.21, -this.vessel.lip.y + 0.003, z),
        new Vector3(0.21, h - 0.012, z),
        0.006,
      );
      rod(
        this.rest,
        "side suspension",
        new Vector3(0.21, h - 0.012, z),
        new Vector3(front, h - 0.009, z),
        0.005,
      );
      rail(this.rest, "basket axle saddle", new Vector3(front, h - 0.0065, z), [0.018, 0.004, 0.009]);
    }
    for (const point of drainOutlets) {
      rod(this.runoff, "water passing through mesh", point, point.clone().add(up), 0.0022, liquid);
    }
    this.runoff.visible = false;
  }
  get complete() {
    return this.openingStock || this.live?.phase === "done";
  }
  get phase() {
    return this.openingStock ? "done" : this.live?.phase ?? "grip";
  }
  get separatedWaterKg() {
    return this.live?.separated ?? 0;
  }
  get cookedPastaVisible() {
    return this.panElbows.count > 0;
  }
  /** Serving draws the same cooked elbow mesh and material as the strained hotel stock. */
  get cookedElbows() {
    return this.panElbows;
  }
  snapshot(): DrainReceipt {
    const w = this.live;
    return {
      drainedWaterKg: w?.separated ?? 0,
      runoffKg: w?.runoff ?? 0,
      pastaInPanKg: w?.deposited ?? 0,
      oilInPanKg: w?.oil ?? 0,
      spilledKg: (w?.lost ?? 0) + (w?.oilLost ?? 0) + (w?.waterSpilled ?? 0),
      waterSpilledKg: w?.waterSpilled ?? 0,
      airborneWaterKg: this.fallingWater.reduce((sum, drop) => sum + drop.kg, 0),
      pastaSpilledKg: w?.lost ?? 0,
      oilSpilledKg: w?.oilLost ?? 0,
      sourceWaterKg: w?.initialWater ?? 0,
      freeWaterInBasketKg: w?.free ?? 0,
      retainedWaterKg: w?.retainedKg ?? 0,
      phase: this.phase,
      basketFoodKg: w ? (w.dryKg + w.retainedKg) * this.inBasket.count / this.bits.length : 0,
      complete: this.complete,
    };
  }
  stockEmpty() {
    if (this.openingStock) return;
    this.openingStock = true;
    // The public pass opening starts after draining. Place its funded cooked
    // inventory in the original GN, layer by layer, using the same elbow CAD.
    const {lip, halfX, halfZ, floor} = this.vessel;
    cookedGeo.computeBoundingSphere();
    const diameter = 2 * cookedGeo.boundingSphere!.radius;
    const columns = Math.max(1, Math.floor(2 * halfX / diameter));
    const rows = Math.max(1, Math.floor(2 * halfZ / diameter));
    const flat = new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), Math.PI / 2);
    const matrix = new Matrix4(), p = new Vector3(), q = new Quaternion();
    this.panElbows.count = this.panElbows.instanceMatrix.count;
    for (let i = 0; i < this.panElbows.count; i++) {
      const layer = Math.floor(i / (rows * columns));
      p.set(lip.x + (2 * (i % columns + 0.5) / columns - 1) * halfX,
        floor + (1 + 2 * layer) * cookedGeo.parameters.tube,
        lip.z + (2 * (Math.floor(i / columns) % rows + 0.5) / rows - 1) * halfZ);
      q.setFromAxisAngle(up, i * Math.PI * (3 - Math.sqrt(5))).multiply(flat);
      this.panElbows.setMatrixAt(i, matrix.compose(p, q, one));
    }
    this.panElbows.instanceMatrix.needsUpdate = true;
  }
  portion(remaining: number) {
    if (this.live?.phase === "done" || this.openingStock) {
      const initial = this.openingStock ? this.panElbows.instanceMatrix.count : Math.round(this.live!.deposited / this.food());
      this.panElbows.count = Math.round(initial * Math.max(0, Math.min(1, remaining)));
    }
  }
  reset() {
    this.live = undefined;
    this.openingStock = false;
    this.bits.length = this.drops.length = this.fallingWater.length = 0;
    this.inBasket.count =
      this.outside.count =
      this.panElbows.count =
      this.oilStream.count =
        0;
    this.runoff.visible = false;
    impose(this.basket, this.source);
  }
  private oilPhase() {
    return this.phase.startsWith("oil-") || this.phase === "clear-oil" || this.phase === "done";
  }
  private held() {
    return Boolean(
      this.live &&
        !["grip", "clear-basket", "oil-aisle", "oil-align", "oil-approach", "oil-grip", "clear-oil", "done"]
          .includes(this.phase),
    );
  }
  private node() {
    return this.oilPhase() ? this.pack.oilBottle : this.basket;
  }
  private grip() {
    return this.node().localToWorld((this.oilPhase() ? this.pack.oilGrip : basketGrip).clone());
  }
  private food() {
    return (this.live!.dryKg + this.live!.retainedKg) / this.bits.length;
  }
  loadFor(worker: string) {
    if (!this.held() || this.live?.worker !== worker) return null;
    const kg = this.oilPhase()
      ? this.pack.bottleTareKg + this.live.oilLeft
      : 0.34 + this.snapshot().basketFoodKg + this.live.free;
    return { kg, centre: this.node().localToWorld(new Vector3(0, 0.065, 0)) };
  }
  private angle() {
    const h = this.live!.hinge!, d = this.grip().sub(h.c);
    return Math.atan2(d.y, d.dot(h.radial)) - Math.atan2(h.v.y, h.v.dot(h.radial));
  }
  private panTop() {
    return this.pan.localToWorld(this.vessel.lip.clone());
  }
  private stance() {
    const seat = basketGrip.clone().sub(pin).applyQuaternion(this.level).add(this.pivot);
    const basket = this.sourceGrip.clone().lerp(seat, 0.48).add(
      new Vector3(0, 0, -0.052).applyQuaternion(this.level),
    );
    if (!this.oilPhase()) return basket;
    const w = this.live!,
      source = this.pack.oilGrip.clone().applyQuaternion(quaternion(w.oilPark!)).add(vec(w.oilPark!.p));
    const oil = source.lerp(this.panTop(), 0.5).add(
      new Vector3(-0.235, 0, -0.285).applyQuaternion(this.level),
    );
    if (w.phase === "oil-aisle" || w.phase === "oil-align") {
      return (w.phase === "oil-aisle" ? basket : oil).add(
        new Vector3(-0.26, 0, 0).applyQuaternion(this.level),
      );
    }
    return oil;
  }
  private inPan(p: Vector3) {
    const local = this.pan.worldToLocal(p.clone());
    return Math.abs(local.x - this.vessel.lip.x) < this.vessel.halfX - 0.010 &&
      Math.abs(local.z - this.vessel.lip.z) < this.vessel.halfZ - 0.010;
  }
  private fitsKettle(bottom: Vector3) {
    const rim = this.basket.localToWorld(new Vector3(0, height, 0));
    return Math.min(this.inlet.throatClearance(bottom), this.inlet.throatClearance(rim)) >= radius + rimWire;
  }
  /** Gravity carries the seven visible runoff streams to the first surface below each outlet. */
  private fallWater(w: Transfer, dt: number, surface: number) {
    for (let i = this.fallingWater.length - 1; i >= 0; i--) {
      const drop = this.fallingWater[i]!, { x, y, z } = drop.at;
      const rim = this.inlet.throatHeight(x, z);
      const overPot = Number.isFinite(rim) && this.inlet.throatClearance(this.crossing.set(x, rim, z)) >= 0;
      if (!overPot) drop.inside = false;
      let receiver = -Infinity;
      if (overPot && drop.inside) receiver = Math.min(rim, surface, y);
      else if (overPot && rim <= y + 1e-9) receiver = rim;
      const lid = this.inlet.lidSupportHeight(x, z, y + 1e-9) ?? -Infinity;
      drop.at.y -= drop.speed * dt + 0.5 * g * dt * dt;
      drop.speed += g * dt;
      const landing = Math.max(lid, receiver, this.deckY);
      if (drop.at.y > landing) continue;
      if (receiver === landing && receiver > lid) w.runoff += drop.kg;
      else w.waterSpilled += drop.kg;
      this.fallingWater.splice(i, 1);
    }
  }
  /** Test the finite vertical passage against the same catalog solids the contact world registers. */
  private lidBlocksColumn(center: Vector3, lower: number, upper: number, r: number) {
    const lid = this.opening.lid;
    if (!lid.visible) return false;
    const { min, max } = this.lidBounds.setFromObject(lid);
    if (
      max.y < lower || min.y > upper || center.x + r < min.x || center.x - r > max.x ||
      center.z + r < min.z || center.z - r > max.z
    ) return false;
    const column: SolidShape = {
      kind: "cylinder", c: [center.x, -center.z, (lower + upper) / 2],
      halfHeight: (upper - lower) / 2, rTop: r, rBottom: r,
    };
    const placement = world(lid);
    this.lidSolids ??= visibleSolids(lid);
    return this.lidSolids.some(solid => solidGap(column, null, solid, placement).gap <= 1e-8);
  }
  private start(b: KitchenMealService, a: MealAssignment) {
    if (
      this.live || this.openingStock || a.id !== "drain" || !b.completed.has("pasta-in") ||
      b.pastaDwellS < 480 || b.pastaHotSeconds < 15 || b.macaroniInPotKg <= 0
    ) return;
    const bottom = this.basket.getWorldPosition(new Vector3());
    this.inlet.update();
    const waterTop = Math.min(this.opening.mouth.y, this.opening.fixtureFloor + 0.012 +
      b.pasta.waterKg / (1000 * Math.PI * this.opening.apothem ** 2));
    if (!this.fitsKettle(bottom) || bottom.y < this.opening.fixtureFloor || bottom.y >= waterTop) return;
    const stock = this.pack.takeCookedElbows();
    if (!stock || !stock.length) return;
    const dry = stock.reduce((k, x) => k + x.dryKg, 0),
      water = b.pasta.waterKg,
      retained = Math.min(water, 1.45 * dry),
      drainable = water - retained;
    const share = Math.min(1, (radius / this.opening.apothem) ** 2);
    this.live = {
      dryKg: dry,
      retainedKg: retained,
      initialWater: water,
      free: drainable * share,
      initialOutside: drainable * (1 - share),
      runoff: 0,
      waterSpilled: 0,
      separated: 0,
      deposited: 0,
      lost: 0,
      oil: 0,
      oilLost: 0,
      oilLeft: minestroneIngredients.oilKg,
      worker: a.worker,
      phase: "grip",
      last: -Infinity,
      offset: new Vector3(),
    };
    const bulkVolume = (dry + retained) / 780, bedHeight = bulkVolume / (Math.PI * (radius - 0.010) ** 2);
    stock.forEach((bit, i) => {
      const p = this.basket.worldToLocal(bit.point.clone());
      this.bits.push({
        p,
        v: new Vector3(),
        q: bit.spin,
        bed: 0.006 + bedHeight * ((i * 173) % stock.length) / stock.length,
        state: "basket",
      });
    });
    this.render();
  }
  private target() {
    const w = this.live!,
      step = w.phase,
      top = this.panTop(),
      seat = basketGrip.clone().sub(pin).applyQuaternion(this.level).add(this.pivot);
    let target = this.sourceGrip.clone(), suffix = "";
    // Clear both the rim and the adjacent dry-carton bearings before moving laterally.
    const lifted = this.opening.mouth.y + liftAbovePot + basketGrip.y;
    const above = Math.max(lifted, seat.y + 0.078);
    if (step === "lift" || step === "runoff" || step === "above-pot") target.y = lifted;
    if (step === "over-pan" || step === "unseat") {
      target = seat.clone();
      target.y = above;
    }
    if (step === "seat") {
      target = this.grip().add(this.pivot.clone().sub(this.basket.localToWorld(pin.clone())));
      target.y -= 0.002;
    }
    if (w.hinge && ["tip", "empty", "level"].includes(step)) {
      const h = w.hinge, a = this.angle(), increment = 0.09;
      const next = step === "tip"
        ? Math.min(maxTilt, Math.ceil((a + 0.022) / increment) * increment)
        : step === "level"
        ? Math.max(0, Math.floor((a - 0.022) / increment) * increment)
        : a;
      target = h.v.clone().applyAxisAngle(h.axis, next).add(h.c);
      suffix = "/" + next.toFixed(3);
    }
    if (step === "clear-basket") target.add(new Vector3(-0.18, 0.125, 0).applyQuaternion(this.level));
    if (this.oilPhase()) {
      const at = vec(w.oilPark!.p), q = quaternion(w.oilPark!);
      target = this.pack.oilGrip.clone().applyQuaternion(q).add(at);
      const high = top.y + 0.32;
      if (step === "oil-aisle" || step === "oil-align" || step === "oil-approach") {
        target = this.stance().add(new Vector3(-0.16, 0, 0.12).applyQuaternion(this.level));
        target.y = high;
      }
      if (step === "oil-lift" || step === "oil-return") target.y = high;
      if (step === "oil-out" || step === "oil-across") {
        target.add(new Vector3(-0.245, 0, 0).applyQuaternion(this.level));
        target.y = high;
      }
      if (step === "oil-cross" || step === "oil-back") {
        target = top.clone().add(new Vector3(-0.335, 0, 0).applyQuaternion(this.level));
        target.y = high;
      }
      if (step === "oil-over" || step === "oil-pour" || step === "oil-upright") {
        const rot = q.clone().multiply(oilTilt),
          nozzle = this.pack.oilNozzle.clone().sub(this.pack.oilGrip).applyQuaternion(rot);
        target = top.clone().add(new Vector3(0.055, 0.425, -0.012).applyQuaternion(this.level)).sub(nozzle);
      }
      if (step === "clear-oil" || step === "done") target.y += 0.11;
    }
    if (this.held()) target.add(w.offset);
    return { target, key: (this.oilPhase() ? oilId : basketId) + "/" + step + suffix };
  }
  plan(b: KitchenMealService, a: MealAssignment) {
    if (a.id !== "drain" || this.openingStock || b.completed.has("drain")) return null;
    this.start(b, a);
    const w = this.live;
    if (!w || w.worker !== a.worker) return null;
    const { target, key } = this.target(), stancePoint = this.stance();
    return {
      key,
      target,
      stancePoint,
      held: this.held(),
      toolId: this.oilPhase() ? oilId : basketId,
      gesture: "touch" as const,
    };
  }
  physical(staff: readonly StaffMotionProposal[] = []) {
    const w = this.live,
      holder = this.held() ? w!.worker : null,
      tool = this.node(),
      p = staff.find((n) => n.staff_id === holder);
    let motion: LinkMotion | undefined;
    if (p && w) {
      const from = world(tool),
        hand = vec(p.sockets_to.pinch_grip_R).sub(w.offset),
        prior = vec(p.sockets_from.pinch_grip_R).sub(w.offset);
      const h = w.hinge, local = this.oilPhase() ? this.pack.oilGrip : basketGrip;
      if (prior.distanceTo(this.grip()) > 0.037) motion = { from, to: from };
      else if (h && ["tip", "empty", "level"].includes(w.phase)) {
        const d = hand.clone().sub(h.c), angle = this.angle();
        const want = Math.atan2(d.y, d.dot(h.radial)) - Math.atan2(h.v.y, h.v.dot(h.radial));
        const next = Math.max(
          0,
          Math.min(maxTilt, angle + Math.max(-1.45 * p.dt_s, Math.min(1.45 * p.dt_s, want - angle))),
        );
        const q = new Quaternion().setFromAxisAngle(h.axis, next).multiply(h.q);
        motion = { from, to: pose(pin.clone().applyQuaternion(q).negate().add(h.c), q) };
      } else {
        const q = tool.getWorldQuaternion(new Quaternion()),
          desired = this.oilPhase() ? quaternion(w.oilPark!) : this.level.clone();
        if (w.phase === "oil-pour") desired.multiply(oilTilt);
        q.rotateTowards(desired, 1.5 * p.dt_s);
        motion = { from, to: pose(hand.sub(local.clone().applyQuaternion(q)), q) };
      }
    }
    const props = [{
      id: basketId,
      mesh: this.basket,
      holder: this.oilPhase() ? null : holder,
      motion: this.oilPhase() ? undefined : motion,
    }, { id: "pasta-basket-rest", mesh: this.rest, holder: null, motion: undefined }];
    if (this.pack.oilDetached) {
      props.push({
        id: oilId,
        mesh: this.pack.oilBottle,
        holder: this.oilPhase() ? holder : null,
        motion: this.oilPhase() ? motion : undefined,
      });
    }
    return props;
  }
  accept(id: string, p: RigidPose) {
    if (id !== basketId && id !== oilId) return false;
    impose(id === basketId ? this.basket : this.pack.oilBottle, p);
    return true;
  }
  observe(b: KitchenMealService, a: MealAssignment, f: StaffFrame, dt: number): DrainReceipt | null {
    if (a.id !== "drain" || a.worker !== f.staff_id || !this.live) return null;
    if (!Number.isFinite(dt) || dt < 0 || dt > 0.25) throw new RangeError("Invalid pasta drain step");
    const w = this.live;
    if (w.worker !== a.worker || !Number.isFinite(f.time_s) || f.time_s <= w.last || dt === 0 || this.complete) return this.snapshot();
    w.last = f.time_s;
    this.inlet.update();
    const observed = w.phase,
      hand = vec(f.sockets.pinch_grip_R),
      grip = this.grip(),
      wanted = this.target().target;
    const controlled = hand.distanceTo(grip.clone().add(w.offset)) < 0.029,
      at = hand.distanceTo(wanted) < 0.019;
    const p = this.basket.getWorldPosition(new Vector3()),
      peg = this.basket.localToWorld(pin.clone()),
      q = this.basket.getWorldQuaternion(new Quaternion());
    const overSource = this.fitsKettle(p);
    const raised = overSource && p.y > this.opening.mouth.y + 0.022 && q.angleTo(this.level) < 0.035;
    const steps = Math.ceil(dt * 120);
    this.runoff.visible = false;
    const waterArea = Math.PI * this.opening.apothem ** 2;
    const outlets = w.free > 0 && this.held() && !this.oilPhase()
      ? drainOutlets.map(point => this.basket.localToWorld(point.clone())) : [];
    for (let i = 0; i < steps; i++) {
      const d = dt / steps;
      const external = this.opening.fixtureFloor + 0.012 + (w.initialOutside + w.runoff) / (1000 * waterArea);
      if (outlets.length && w.free > 0) {
        // Torricelli drainage through a submerged woven bottom. The mass of noodles
        // partially occludes the open mesh; 0.62 is the nominal discharge coefficient.
        const area = Math.PI * radius ** 2;
        const head = Math.max(0, w.free / (1000 * area) - (overSource ? Math.max(0, external - p.y) : 0));
        const speed = Math.sqrt(2 * g * head);
        const discharged = Math.min(w.free, 0.62 * 0.19 * area * 1000 * speed * d);
        w.free -= discharged;
        if (discharged > 0) {
          for (const [outlet, at] of outlets.entries()) {
            const rim = this.inlet.throatHeight(at.x, at.z);
            this.fallingWater.push({
              at: at.clone(), kg: discharged / outlets.length, speed, outlet,
              inside: at.y <= rim && this.inlet.throatClearance(this.crossing.set(at.x, rim, at.z)) >= 0,
            });
          }
        }
      }
      this.fallWater(w, d, external);
      if (raised || w.separated > 0) w.separated = w.initialOutside + w.runoff;
      this.advanceElbows(d, controlled);
      this.advanceOil(d, controlled);
    }
    if (this.fallingWater.length) {
      this.runoff.visible = true;
      const first: Vector3[] = [], last: Vector3[] = [];
      for (const drop of this.fallingWater) {
        first[drop.outlet] ??= drop.at;
        last[drop.outlet] = drop.at;
      }
      for (let i = 0; i < drainOutlets.length; i++) {
        const stream = this.runoff.children[i]!;
        const bottom = first[i], top = (w.free > 0 && outlets[i]) || last[i];
        stream.visible = false;
        if (!bottom || !top) continue;
        const axis = this.crossing.subVectors(top, bottom);
        const length = axis.length();
        if (length <= 1e-8) continue;
        stream.visible = true;
        stream.position.copy(bottom).lerp(top, 0.5);
        stream.scale.y = length;
        stream.quaternion.setFromUnitVectors(up, axis.multiplyScalar(1 / length));
      }
    }
    if (f.phase === "working" && controlled) {
      switch (w.phase) {
        case "grip":
          if (
            at && hand.distanceTo(grip) < 0.017 && overSource &&
            !this.lidBlocksColumn(p, p.y - 0.00075, this.opening.mouth.y + liftAbovePot + height + rimWire, radius + rimWire)
          ) {
            w.offset.copy(hand).sub(grip);
            w.phase = "lift";
          }
          break;
        case "lift":
          if (raised && at) w.phase = "runoff";
          break;
        case "runoff":
          if (raised && w.free < 1e-7 && w.separated > 0 && !this.fallingWater.length && w.waterSpilled === 0) {
            w.phase = "over-pan";
          }
          break;
        case "over-pan":
          if (at && Math.hypot(peg.x - this.pivot.x, peg.z - this.pivot.z) < 0.005) w.phase = "seat";
          break;
        case "seat": {
          if (
            Math.hypot(peg.x - this.pivot.x, peg.z - this.pivot.z) < 0.005 &&
            Math.abs(peg.y - this.pivot.y) < 0.0025
          ) {
            const radial = new Vector3(-1, 0, 0).applyQuaternion(q);
            radial.y = 0;
            radial.normalize();
            w.hinge = {
              c: peg.clone(),
              v: grip.clone().sub(peg),
              axis: radial.clone().cross(up).normalize(),
              q,
              radial,
            };
            w.phase = "tip";
          }
          break;
        }
        case "tip":
          if (this.angle() > maxTilt - 0.018) w.phase = "empty";
          break;
        case "empty":
          if (w.lost === 0 && w.deposited >= w.dryKg + w.retainedKg - 1e-8) w.phase = "level";
          break;
        case "level":
          if (this.angle() < 0.018) {
            w.hinge = undefined;
            w.phase = "unseat";
          }
          break;
        case "unseat":
          if (at && p.y >= this.pivot.y + 0.001 && q.angleTo(this.level) < 0.025) w.phase = "above-pot";
          break;
        case "above-pot":
          if (at && overSource) w.phase = "nest";
          break;
        case "nest":
          if (p.distanceTo(vec(this.source.p)) < 0.005 && q.angleTo(this.level) < 0.035) {
            w.phase = "clear-basket";
          }
          break;
        case "oil-grip":
          if (at && hand.distanceTo(grip) < 0.018) {
            w.offset.copy(hand).sub(grip);
            w.phase = "oil-lift";
          }
          break;
        case "oil-lift":
          if (at) w.phase = "oil-out";
          break;
        case "oil-out":
          if (at) w.phase = "oil-cross";
          break;
        case "oil-cross":
          if (at) w.phase = "oil-over";
          break;
        case "oil-over":
          if (at) w.phase = "oil-pour";
          break;
        case "oil-pour":
          if (w.oil >= minestroneIngredients.oilKg - 1e-8 && w.oilLost === 0 && this.drops.length === 0) {
            w.phase = "oil-upright";
          }
          break;
        case "oil-upright":
          if (
            this.pack.oilBottle.getWorldQuaternion(new Quaternion()).angleTo(quaternion(w.oilPark!)) < 0.03
          ) w.phase = "oil-back";
          break;
        case "oil-back":
          if (at) w.phase = "oil-across";
          break;
        case "oil-across":
          if (at) w.phase = "oil-return";
          break;
        case "oil-return":
          if (at) w.phase = "oil-seat";
          break;
        case "oil-seat": {
          const q = this.pack.oilBottle.getWorldQuaternion(new Quaternion()),
            p = this.pack.oilBottle.getWorldPosition(new Vector3());
          if (p.distanceTo(vec(w.oilPark!.p)) < 0.005 && q.angleTo(quaternion(w.oilPark!)) < 0.025) {
            w.phase = "clear-oil";
          }
          break;
        }
      }
    }
    if (
      (w.phase === "clear-basket" || w.phase === "clear-oil") && f.phase === "working" && at &&
      hand.distanceTo(grip) > 0.075
    ) {
      if (w.phase === "clear-basket") {
        if (b.lots["dry-pasta"].kg < minestroneIngredients.oilKg - 1e-9 || b.lots["dry-pasta"].holder) {
          return this.snapshot();
        }
        this.root.attach(this.pack.oilBottle);
        w.oilPark = world(this.pack.oilBottle);
        w.offset.set(0, 0, 0);
        w.phase = "oil-aisle";
      } else w.phase = "done";
    }
    if (w.phase === observed && f.phase === "working" && at) {
      if (w.phase === "oil-aisle") w.phase = "oil-align";
      else if (w.phase === "oil-align") w.phase = "oil-approach";
      else if (w.phase === "oil-approach") w.phase = "oil-grip";
    }
    this.render();
    return this.snapshot();
  }
  private advanceElbows(dt: number, controlled: boolean) {
    const w = this.live!,
      q = this.basket.getWorldQuaternion(new Quaternion()),
      accel = new Vector3(0, -g, 0).applyQuaternion(q.clone().invert());
    const top = this.panTop(),
      panFloorY = this.pan.localToWorld(new Vector3(0, this.vessel.floor, 0)).y,
      before = new Vector3();
    for (const b of this.bits) {
      if (b.state === "spill" || b.state === "pan") continue;
      if (b.state === "basket") {
        if (!controlled || !this.held() || this.oilPhase()) continue;
        b.v.addScaledVector(accel, dt);
        b.p.addScaledVector(b.v, dt);
        if (b.p.y < b.bed) {
          b.p.y = b.bed;
          b.v.y = Math.max(0, b.v.y);
          const speed = Math.hypot(b.v.x, b.v.z),
            next = Math.max(0, speed - 0.32 * Math.max(0, -accel.y) * dt);
          if (speed) {
            b.v.x *= next / speed;
            b.v.z *= next / speed;
          }
        }
        const rr = Math.hypot(b.p.x, b.p.z), limit = radius - 0.009;
        if (rr > limit && b.p.y < height + 0.008) {
          const nx = b.p.x / rr, nz = b.p.z / rr;
          b.p.x = nx * limit;
          b.p.z = nz * limit;
          const vn = b.v.x * nx + b.v.z * nz;
          if (vn > 0) {
            b.v.x -= vn * nx;
            b.v.z -= vn * nz;
          }
          if (b.v.y > 0) b.v.y = Math.max(0, b.v.y - 0.18 * Math.max(0, accel.x * nx + accel.z * nz) * dt);
        }
        if (b.p.y < height + 0.008 || !w.hinge) continue;
        this.basket.localToWorld(b.p);
        b.v.applyQuaternion(q);
        b.q.premultiply(q);
        b.state = "air";
        continue;
      }
      before.copy(b.p);
      b.p.addScaledVector(b.v, dt);
      b.p.y -= g * dt * dt / 2;
      b.v.y -= g * dt;
      if (b.p.y < top.y) {
        const crossedLip = before.y >= top.y;
        const at = crossedLip
          ? before.clone().lerp(b.p, (before.y - top.y) / (before.y - b.p.y))
          : b.p;
        if (this.pan.visible && (crossedLip || before.y >= panFloorY) && this.inPan(at)) {
          b.state = "pan";
          w.deposited += this.food();
          this.pan.worldToLocal(b.p);
          b.p.y = this.vessel.floor + b.bed * 0.57;
        } else {
          b.state = "spill";
          w.lost += this.food();
          b.p.y = this.opening.fixtureFloor + 0.006;
        }
        b.v.set(0, 0, 0);
      }
    }
  }
  private advanceOil(dt: number, controlled: boolean) {
    const w = this.live!,
      top = this.panTop(),
      panFloorY = this.pan.localToWorld(new Vector3(0, this.vessel.floor, 0)).y,
      bottle = this.pack.oilBottle,
      mouth = bottle.localToWorld(this.pack.oilNozzle.clone());
    const down = -new Vector3(0, 1, 0).transformDirection(bottle.matrixWorld).y;
    if (controlled && w.phase === "oil-pour" && down > 0.25 && mouth.y > top.y + 0.020 && w.oilLeft > 0) {
      const head = (0.012 + 0.061 * w.oilLeft / minestroneIngredients.oilKg) * down;
      const departing = Math.min(
        w.oilLeft,
        0.60 * Math.PI * 0.0025 ** 2 * 920 * Math.sqrt(2 * g * head) * dt,
      );
      w.oilLeft -= departing;
      const v = new Vector3(0, 1, 0).transformDirection(bottle.matrixWorld).multiplyScalar(
        Math.sqrt(2 * g * head),
      );
      this.drops.push({ p: mouth, v, kg: departing });
      this.pack.setOilKg(w.oilLeft);
    }
    for (let i = this.drops.length - 1; i >= 0; i--) {
      const d = this.drops[i]!, prev = d.p.clone();
      d.p.addScaledVector(d.v, dt);
      d.p.y -= g * dt * dt / 2;
      d.v.y -= g * dt;
      if (d.p.y > top.y) continue;
      const crossedLip = prev.y >= top.y;
      const cross = crossedLip && prev.y > d.p.y
        ? prev.lerp(d.p, (prev.y - top.y) / (prev.y - d.p.y))
        : d.p;
      if (this.pan.visible && (crossedLip || prev.y >= panFloorY) && this.inPan(cross) && w.deposited > 0) w.oil += d.kg;
      else w.oilLost += d.kg;
      this.drops.splice(i, 1);
    }
  }
  private render() {
    this.inBasket.count =
      this.outside.count =
      this.panElbows.count =
      this.oilStream.count =
        0;
    const m = new Matrix4(), q = new Quaternion(), p = new Vector3();
    for (const b of this.bits) {
      const mesh = b.state === "basket" ? this.inBasket : b.state === "pan" ? this.panElbows : this.outside;
      p.copy(b.p);
      m.compose(p, b.q, one);
      mesh.setMatrixAt(mesh.count++, m);
    }
    for (const d of this.drops) {
      q.setFromUnitVectors(up, d.v.clone().normalize());
      m.compose(d.p, q, one);
      this.oilStream.setMatrixAt(this.oilStream.count++, m);
    }
    for (const m of [this.inBasket, this.outside, this.panElbows, this.oilStream]) {
      m.instanceMatrix.needsUpdate = true;
    }
  }
}
