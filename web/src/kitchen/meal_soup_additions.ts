import {
  BoxGeometry,
  type BufferGeometry,
  Color,
  CylinderGeometry,
  Euler,
  Group,
  InstancedMesh,
  Matrix4,
  Mesh,
  MeshStandardMaterial,
  Object3D,
  Quaternion,
  SphereGeometry,
  Vector3,
} from "three";
import { solid } from "../figures/three-kit";
import type { KitchenCadFleet } from "./body_mesh";
import type { StaffFrame, StaffMotionProposal } from "./kitchen_staff";
import { visibleSolids } from "./meal_contacts";
import { stockpotOpening } from "./meal_pour";
import { type InletPassage, StockpotInlet } from "./meal_pot_filler";
import {
  type KitchenMealService,
  type MealAssignment,
  type MealDock,
  minestroneIngredients as recipe,
  type SoupIngredientMass,
} from "./meal_service";
import {
  bodyLinkShapeIndices,
  kitchenLocalPoseFromThreeMatrix,
  type LinkMotion,
  meshSolids,
  type PairSelector,
  type RigidPose,
  type SolidShape,
  type SpatialContactWorld,
} from "./spatial_contacts";

type Cargo = "base" | "beans";
type Ingredient = keyof SoupIngredientMass;
type Food = Exclude<Ingredient, "waterKg">;
export interface SoupAdditionReceipt {
  received: SoupIngredientMass;
  spilled: SoupIngredientMass;
  remainingDose: SoupIngredientMass;
  airborne: SoupIngredientMass;
  valveTravelM: number;
  peakValveTravelM: number;
  flowKgS: number;
  peakFlowKgS: number;
  jetDynamicPressurePa: number;
  peakJetDynamicPressurePa: number;
  peakGrossWeightN: number;
  peakGravityMomentNm: number;
  bearingContacts: number;
  peakLinerCompressionM: number;
  peakStaticBearingVerticalN: number;
  peakStaticGripTangentialN: number;
  complete: boolean;
  phase: string;
}
const emptyMass = (): SoupIngredientMass => ({ waterKg: 0, pasteKg: 0, seasoningKg: 0, beansKg: 0 });
const up = new Vector3(0, 1, 0), unit = new Vector3(1, 1, 1), g = 9.80665;
const acrossX = new Vector3(1, 0, 0), acrossZ = new Vector3(0, 0, 1);
const metal = new MeshStandardMaterial({ color: 0xbbc2bf, metalness: 0.72, roughness: 0.34 });
const black = new MeshStandardMaterial({ color: 0x394348, roughness: 0.63 });
const localPoint = (p: readonly number[]) => new Vector3(p[0], p[2], -p[1]!);
const rot = (p: RigidPose) => new Quaternion(p.q[0], p.q[2], -p.q[1], p.q[3]);
const pose = (p: Vector3, q: Quaternion) =>
  kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(p, q, unit));
function current(n: Object3D) {
  n.updateWorldMatrix(true, false);
  return kitchenLocalPoseFromThreeMatrix(n.matrixWorld);
}
function apply(n: Object3D, p: RigidPose) {
  const m = new Matrix4().compose(localPoint(p.p), rot(p), unit);
  if (n.parent) {
    n.parent.updateWorldMatrix(true, false);
    m.premultiply(n.parent.matrixWorld.clone().invert());
  }
  m.decompose(n.position, n.quaternion, n.scale);
  n.updateWorldMatrix(false, true);
}
function rod(owner: Object3D, name: string, a: Vector3, b: Vector3, r: number, material = metal) {
  const d = b.clone().sub(a), m = new Mesh(new CylinderGeometry(r, r, d.length(), 12), material);
  m.name = name;
  m.position.copy(a).lerp(b, 0.5);
  m.quaternion.setFromUnitVectors(up, d.normalize());
  owner.add(m);
  return m;
}
function openTin(owner: Object3D, at: Vector3, r: number, h: number, label: string, color: number) {
  const tin = new Group();
  tin.name = label;
  tin.position.copy(at);
  owner.add(tin);
  const bottom = new Mesh(new CylinderGeometry(r, r, 0.0014, 24), metal);
  bottom.position.y = 0.0007;
  tin.add(bottom);
  const paper = new MeshStandardMaterial({ color: new Color(color), metalness: 0.18, roughness: 0.61 });
  // Independent wall plates keep the actual opening hollow in the swept-solid world.
  for (let i = 0; i < 24; i++) {
    const a = 2 * Math.PI * i / 24;
    const wall = new Mesh(new BoxGeometry(2 * r * Math.tan(Math.PI / 24), h, 0.001), i < 7 ? paper : metal);
    wall.position.set(r * Math.sin(a), h / 2, r * Math.cos(a));
    wall.rotation.y = a;
    tin.add(wall);
  }
  return tin;
}
/** Remaining stable volume of a tilted open cylindrical tin. Integrate the horizontal
 * free surface through the circular section in the frame of the tin. */
function retainedVolume(radius: number, height: number, angle: number) {
  if (angle <= 0) return Math.PI * radius ** 2 * height;
  if (angle >= Math.PI / 2) return 0;
  const tan = Math.tan(angle), width = 2 * radius / 40;
  let volume = 0;
  for (let i = 0; i < 40; i++) {
    const x = -radius + (i + 0.5) * width, depth = Math.max(0, height - (radius - x) * tan);
    volume += width * 2 * Math.sqrt(Math.max(0, radius ** 2 - x * x)) * depth;
  }
  return volume;
}
type Parcel = InletPassage & { p: Vector3; v: Vector3; kg: number; crossedRim?: boolean };
type Cup = {
  id: Food;
  rho: number;
  radius: number;
  height: number;
  mass: number;
  yieldAngle: number;
  origin: Vector3;
  food: InstancedMesh;
  travel: InstancedMesh;
  individualKg: number;
  count: number;
  moments: Float64Array;
  released: number;
  credit: number;
  flying: Parcel[];
};
function loadCup(owner: Group, world: Group, id: Food, r: number, h: number, z: number): Cup {
  const beans = id === "beansKg",
    paste = id === "pasteKg",
    mass = beans ? recipe.beansDrainedKg : paste ? recipe.tomatoPasteKg : recipe.beefBaseAndSeasoningKg;
  // Recipe 25: 1 qt + 1.5 cups of drained canned Great Northern beans. Tomato paste
  // and the premeasured base/herbs retain independent mass and displacement.
  const rho = beans ? mass / (5.5 * 0.0002365882365) : paste ? 1080 : 680;
  const count = beans ? 1536 : paste ? 40 : 64, origin = new Vector3(0, 0, z);
  const tin = openTin(
    owner,
    origin,
    r,
    h,
    beans
      ? "Open No. 10 drained Great Northern beans"
      : paste
      ? "Open tomato paste measure"
      : "Beef base and herb measure",
    beans ? 0x5c7854 : paste ? 0xba604e : 0xb09864,
  );
  const fields = new MeshStandardMaterial({
    color: beans ? 0xd2bd95 : paste ? 0xa23c26 : 0x82704c,
    roughness: 0.84,
  });
  const geometry = new SphereGeometry(1, beans ? 7 : 8, 5);
  const food = new InstancedMesh(geometry, fields, count),
    travel = new InstancedMesh(geometry, fields, count);
  food.name = id + " in measure";
  travel.name = id + " released";
  tin.add(food);
  world.add(travel);
  food.userData.liquid = travel.userData.liquid = true;
  food.frustumCulled = travel.frustumCulled = false;
  travel.count = 0;
  const kg = mass / count, bead = Math.cbrt(3 * kg / (4 * Math.PI * (beans ? 1060 : rho)));
  const fill = mass / (rho * Math.PI * r * r), m = new Matrix4(), a = new Quaternion(), p = new Vector3();
  const scale = new Vector3(bead * 1.42, bead * 0.73, bead / 1.0366);
  const moments = new Float64Array(3 * (count + 1));
  for (let i = 0; i < count; i++) {
    const layer = i / count,
      theta = i * 2.39996323,
      radial = (r - scale.x) * Math.sqrt(((i * 137) % count + 0.5) / count);
    a.setFromAxisAngle(up, i * 1.84);
    p.set(
      radial * Math.cos(theta),
      0.002 + bead * 0.65 + Math.max(0, fill - 2 * bead) * layer,
      radial * Math.sin(theta),
    );
    food.setMatrixAt(i, m.compose(p, a, scale));
    const k = 3 * i;
    moments[k + 3] = moments[k]! + kg * (p.x + origin.x);
    moments[k + 4] = moments[k + 1]! + kg * (p.y + origin.y);
    moments[k + 5] = moments[k + 2]! + kg * (p.z + origin.z);
  }
  food.instanceMatrix.needsUpdate = true;
  // Approximate drained-bean repose, tomato-paste yield, and damp base seasoning.
  // They deliberately require different tilt to empty. These are material assumptions.
  return {
    id,
    rho,
    radius: r,
    height: h,
    mass,
    yieldAngle: beans ? 0.28 : paste ? 0.49 : 0.36,
    origin,
    food,
    travel,
    individualKg: kg,
    count,
    moments,
    released: 0,
    credit: 0,
    flying: [],
  };
}
type Phase =
  | "valve"
  | "press"
  | "unpress"
  | "pickup"
  | "lift"
  | "unshelve"
  | "raise"
  | "alongside"
  | "over"
  | "seat"
  | "tip"
  | "empty"
  | "level"
  | "unseat"
  | "back-alongside"
  | "back-raise"
  | "return"
  | "reshelve"
  | "park"
  | "clear"
  | "done";
type Operator = {
  worker: string;
  phase: Phase;
  last: number;
  worldTime: number;
};
type Work = Operator & {
  preset?: StaffFrame["preset"];
  peakWeightN: number;
  peakMomentNm: number;
  bearingContacts: number;
  peakCompressionM: number;
  peakBearingN: number;
  peakGripN: number;
  park: RigidPose;
  parkGrip: Vector3;
  offset: Vector3;
  holdGrip?: Vector3;
  hinge?: { pin: Vector3; arm: Vector3; axis: Vector3; radial: Vector3; level: Quaternion };
};
function gripRotation(hinge: NonNullable<Work["hinge"]>, palm: Vector3) {
  const d = palm.clone().sub(hinge.pin), x = d.dot(hinge.radial), startX = hinge.arm.dot(hinge.radial);
  // Relative planar angle remains continuous when the raised grip crosses the
  // negative horizontal axis on its way to emptying a viscous tomato measure.
  return Math.atan2(startX * d.y - hinge.arm.y * x, startX * x + hinge.arm.y * d.y);
}
type Vessel = {
  id: string;
  tray: Object3D;
  seat: Vector3;
  can: Group;
  grip: Vector3;
  shellBearing: Vector3;
  // Set down 1.75 mm over its tray. The contact margin stops the vessel at 1.5 mm: aimed lower, its last steps are cut
  // ever shorter and can be refused for good. Above 2 mm it no longer counts as standing there. It is picked up from
  // 0.95 mm (beans) and 0.67 mm (broth).
  parkLift: number;
  axleShape: number;
  padShapes: number[];
  cups: Cup[];
  level: Quaternion;
  pin: Vector3;
  emptyTilt: number;
  received: SoupIngredientMass;
  spilled: SoupIngredientMass;
  w?: Work;
};
type Inventory = Pick<Vessel, "received" | "spilled">;
type WaterCharge = {
  limit: number;
  drawn: number;
  parcels: Parcel[];
  travelM: number;
  peakTravelM: number;
  flowKgS: number;
  peakFlowKgS: number;
};
const waterCharge = (limit: number): WaterCharge => ({
  limit,
  drawn: 0,
  parcels: [],
  travelM: 0,
  peakTravelM: 0,
  flowKgS: 0,
  peakFlowKgS: 0,
});
const operator = (worker: string, phase: Phase): Operator => ({
  worker,
  phase,
  last: -Infinity,
  worldTime: -Infinity,
});
const jobOf = (a: MealAssignment): Cargo | null =>
  a.id === "broth" ? "base" : a.id === "beans-in" ? "beans" : null;
const waterStep = (p: Phase) => p === "valve" || p === "press" || p === "unpress";
const held = (p: Phase) => !waterStep(p) && p !== "pickup" && p !== "clear" && p !== "done";
// T&S B-0592-LF20 commercial pot filler, flow-controlled to 2.2 US gal/min.
// https://www.tsbrass.com/products/manual-faucets/pot-kettle-fillers/B-0592-LF20
const tapKgPerSecond = 2.2 * 3.785411784 / 60;
const nozzleRadiusM = 0.0045;
const waterDensity = 1000;
const nozzleArea = Math.PI * nozzleRadiusM ** 2;
const jetSpeed = (kgPerSecond: number) => kgPerSecond / (waterDensity * nozzleArea);
// Dynamic head at the aerator, derived from the delivered mass flow. The
// supply gauge pressure and the lever spring's force curve are independent.
const jetPressure = (kgPerSecond: number) => 0.5 * waterDensity * jetSpeed(kgPerSecond) ** 2;
const valveStrokeM = 0.015;
const meteringTravelM = 0.0015, meteringPositionToleranceM = 0.0001;
const tapId = "soup-addition-water-valve";
const leverRadius = 0.014, leverLength = 0.040;
const faces = Array.from({ length: 12 }, (_, i) => {
  const angle = (i + 0.5) * Math.PI / 6;
  return { x: Math.sin(angle), z: Math.cos(angle) };
});
const faceApothem = leverRadius * Math.cos(Math.PI / 12);
type ValvePad = { selector: PairSelector; node: Object3D; geometry: BufferGeometry; mounting: Matrix4 };
/** Greatest axial position of real rubber over the end of the twelve-sided
 * lever. Clip each original CAD triangle to the actual plunger perimeter.
 * A triangle can cover the entire face even when all three vertices miss it. */
function rubberTravel(geometry: BufferGeometry, padToLever: Matrix4) {
  const positions = geometry.getAttribute("position"), indices = geometry.index;
  const count = indices?.count ?? positions.count, tri = [new Vector3(), new Vector3(), new Vector3()];
  let maxY = -leverLength / 2;
  for (let i = 0; i < count; i += 3) {
    let corner = i;
    for (const vertex of tri) {
      vertex.fromBufferAttribute(positions, indices ? indices.getX(corner) : corner).applyMatrix4(padToLever);
      corner++;
    }
    if (
      tri.every((p) => p.y <= maxY) || tri.every((p) => p.x < -leverRadius) ||
      tri.every((p) => p.x > leverRadius) || tri.every((p) => p.z < -leverRadius) ||
      tri.every((p) => p.z > leverRadius)
    ) continue;
    let polygon = tri;
    for (const face of faces) {
      const clipped: Vector3[] = [];
      let before = polygon[polygon.length - 1]!, gap = faceApothem - before.x * face.x - before.z * face.z;
      for (const after of polygon) {
        const next = faceApothem - after.x * face.x - after.z * face.z;
        if ((gap < 0) !== (next < 0)) clipped.push(before.clone().lerp(after, gap / (gap - next)));
        if (next >= 0) clipped.push(after);
        before = after;
        gap = next;
      }
      polygon = clipped;
      if (!polygon.length) break;
    }
    for (const p of polygon) maxY = Math.max(maxY, p.y);
  }
  return maxY + leverLength / 2;
}

export class SoupStockAdditions {
  readonly root = new Group();
  private readonly pot: ReturnType<typeof stockpotOpening>;
  private readonly inlet: StockpotInlet;
  private readonly tap = new Group();
  private readonly stands = new Group();
  private readonly outlet: Vector3;
  private readonly button: Vector3;
  private readonly forward: Vector3;
  private readonly lever: Mesh;
  private readonly leverRest: Vector3;
  private readonly leverShape: number;
  private robotValve?: {
    worker: string;
    rig: Object3D;
    pads: ValvePad[];
    active?: ValvePad;
    stop?: () => void;
  };
  private robotApproach = 0;
  private valveStepsRemaining = 0;
  private valveStance?: { shoulder: Vector3; stillS: number };
  private readonly robotOffset = new Vector3();
  private readonly dryPalm = new Vector3();
  private dryContactS = 0;
  private alignmentTries = 0;
  private alignment?: { retreat: Vector3; shift: Vector3; correction: Vector3; clear: boolean };
  private readonly stream: Mesh;
  private readonly first: Inventory & { w?: Operator } = { received: emptyMass(), spilled: emptyMass() };
  private readonly firstCharge = waterCharge(recipe.firstWaterKg);
  private readonly brothCharge = waterCharge(recipe.brothWaterKg);
  private readonly vessels: Record<Cargo, Vessel>;
  private bearingWorld?: SpatialContactWorld;
  private bearingRules: (() => void)[] = [];
  private explicitEmpty = false;
  constructor(baseTray: Object3D, beanTray: Object3D, soupPot: Object3D, private readonly dock: MealDock) {
    this.pot = stockpotOpening(soupPot, "20qt");
    this.inlet = new StockpotInlet(soupPot, this.pot);
    const fwd = new Vector3(Math.cos(dock.yaw), 0, -Math.sin(dock.yaw)),
      along = new Vector3(Math.sin(dock.yaw), 0, Math.cos(dock.yaw)),
      mouth = this.pot.mouth;
    this.forward = fwd;
    const mounted = mouth.clone().addScaledVector(fwd, 0.46).addScaledVector(along, -0.065);
    mounted.y = this.pot.fixtureFloor + 0.97;
    this.outlet = mouth.clone().addScaledVector(fwd, 0.020).addScaledVector(along, -0.065);
    this.outlet.y = mounted.y - 0.052;
    const bend = this.outlet.clone();
    bend.y = mounted.y;
    rod(this.tap, "pot filler from backsplash", mounted, bend, 0.012);
    rod(this.tap, "pot filler aerator", bend, this.outlet, 0.010);
    this.button = mouth.clone().addScaledVector(fwd, -0.19).addScaledVector(along, 0.70);
    this.button.y = this.pot.fixtureFloor + 0.50;
    const mount = this.button.clone().addScaledVector(fwd, leverLength);
    this.leverShape = visibleSolids(this.tap).length;
    this.lever = rod(this.tap, "hold-to-fill water lever", this.button, mount, leverRadius, black);
    this.leverRest = this.lever.position.clone();
    const bracket = this.button.clone().addScaledVector(fwd, 0.10);
    bracket.y -= 0.16;
    rod(this.tap, "water valve bracket", mount, bracket, 0.009);
    const foot = bracket.clone();
    foot.y = this.pot.fixtureFloor - 0.006;
    rod(this.tap, "range-mounted water valve support", bracket, foot, 0.009);
    // Retain the undeformed spring envelope for CCD. Only the pressing pad
    // can shorten this plunger along its guide, up to the mechanical stop.
    this.tap.userData.contactShapes = visibleSolids(this.tap);
    this.tap.name = tapId;
    this.root.add(this.tap);
    this.stands.name = "stockpot can tipping rests";
    this.root.add(this.stands);
    this.stream = new Mesh(
      new CylinderGeometry(nozzleRadiusM, 0.004, 1, 9),
      new MeshStandardMaterial({ color: 0x9bc8d6, transparent: true, opacity: 0.60, depthWrite: false }),
    );
    this.stream.name = "metered potable water";
    this.stream.userData.liquid = true;
    this.stream.visible = false;
    this.root.add(this.stream);
    const make = (id: Cargo, tray: Object3D) => {
      const beans = id === "beans", can = new Group(), shell = new Group(), toolId = "soup-addition-" + id;
      const shellBearing = new Vector3(beans ? 0.094 : 0.068, 0.013, 0);
      const seat = new Vector3(0, 0.013, 0);
      can.name = toolId;
      can.rotation.y = beans ? -Math.PI / 2 : 1.05;
      // Sweep the complete vessel about its physical shaft. Moving the shell's
      // bottom through a straight chord would drive the shaft into its saddle.
      shell.position.copy(shellBearing).negate();
      can.add(shell);
      can.position.copy(seat).add(shellBearing.clone().applyQuaternion(can.quaternion));
      tray.add(can);
      // A half No. 10 can supplies the recipe's beans. Both smaller pre-portioned
      // measures share a removable carrying bail, so their contents are tipped together.
      const cups = beans ? [loadCup(shell, this.root, "beansKg", 0.0784, 0.1778, 0)] : [
        loadCup(shell, this.root, "pasteKg", 0.041, 0.095, -0.045),
        loadCup(shell, this.root, "seasoningKg", 0.036, 0.088, 0.042),
      ];
      const grip = beans ? new Vector3(-0.040, 0.201, 0.115) : new Vector3(-0.025, 0.225, -0.156);
      for (const sign of [-1, 1]) {
        rod(
          shell,
          "stainless tipping sling",
          new Vector3(-0.033, 0.002, sign * 0.021),
          grip.clone().add(new Vector3(0, 0, sign * 0.025)),
          0.004,
        );
        rod(
          shell,
          "sling shoe",
          new Vector3(beans ? 0.072 : 0.035, 0.014, sign * (beans ? 0.008 : 0.021)),
          new Vector3(shellBearing.x, shellBearing.y, sign * (beans ? 0.008 : 0.021)),
          0.0035,
        );
      }
      rod(
        shell,
        "heat insulated can grip",
        grip.clone().add(new Vector3(0, 0, -0.028)),
        grip.clone().add(new Vector3(0, 0, 0.028)),
        0.008,
        black,
      );
      // A circular pin can turn on the same contact patch. The analytic cylinder
      // also keeps its collision radius independent of the visual mesh facets.
      // The stock shaft reaches both liners and clears the original carrier's
      // 142 mm inside half-width with both measures flat on its steel floor.
      const axleStart = beans ? -0.0315 : -0.025, axleEnd = beans ? 0.0315 : 0.118;
      const canSolids = visibleSolids(can), axleShape = canSolids.length;
      can.userData.contactShapes = [...canSolids, {
        kind: "cylinder",
        c: [0, -(axleStart + axleEnd) / 2, 0],
        q: [Math.SQRT1_2, 0, 0, Math.SQRT1_2],
        halfHeight: (axleEnd - axleStart) / 2,
        rTop: 0.0035,
        rBottom: 0.0035,
      }];
      rod(
        shell,
        "rim bearing",
        shellBearing.clone().add(new Vector3(0, 0, axleStart)),
        shellBearing.clone().add(new Vector3(0, 0, axleEnd)),
        0.0035,
      );
      // Each steel saddle holds the tipping shoe above the returned vegetable
      // carrier and its sloping chute. The stockpot stays open.
      const level = new Quaternion().setFromAxisAngle(up, dock.yaw + (beans ? -1.72 : 1.98));
      const lift = beans ? 0.180 : 0.265, radius = this.pot.radius;
      const rest = new Group();
      rest.position.copy(mouth);
      rest.quaternion.copy(level);
      this.stands.add(rest);
      for (const side of [-1, 1]) {
        // The longer stock-base trunnion bears on the back side of the kettle.
        // The opposite sector stays open for the full-size ladle and cook's hand.
        const z = beans ? side * 0.024 : 0.102 + side * 0.006;
        const rimX = -Math.sqrt(radius ** 2 - z * z), postX = -radius - (beans ? 0.004 : 0.014);
        rod(
          rest,
          "clamped can-tip support",
          new Vector3(postX, -0.015, z),
          new Vector3(postX, lift - 0.014, z),
          0.004,
        );
        const width = beans ? 0.020 : 0.026, padX = -radius - (beans ? 0 : 0.006);
        const backing = new Mesh(new BoxGeometry(width, 0.005, 0.009), metal);
        backing.name = "steel bearing backing";
        backing.position.set(padX, lift - 0.010, z);
        const pad = new Mesh(new BoxGeometry(width, 0.003, 0.009), black);
        pad.name = "3 mm silicone tipping pad";
        pad.userData.soupPad = id;
        pad.position.set(padX, lift - 0.0060, z);
        rest.add(backing, pad);
        rod(
          rest,
          "rim clamp",
          new Vector3(postX, -0.015, z),
          new Vector3(rimX + 0.006, -0.015, z),
          0.004,
        );
      }
      const pin = new Vector3(-radius, lift, 0).applyQuaternion(level).add(mouth);
      return {
        id: toolId,
        tray,
        seat,
        can,
        grip: grip.sub(shellBearing),
        shellBearing,
        parkLift: beans ? 0.0008 : 0.0011,
        axleShape,
        padShapes: [] as number[],
        cups,
        level,
        pin,
        emptyTilt: Math.PI / 2 + Math.max(...cups.map((c) => c.yieldAngle)) + 0.007,
        received: emptyMass(),
        spilled: emptyMass(),
      };
    };
    this.vessels = { base: make("base", baseTray), beans: make("beans", beanTray) };
    const shapes: SolidShape[] = [];
    this.stands.updateWorldMatrix(true, true);
    const inverse = this.stands.matrixWorld.clone().invert();
    this.stands.traverse((node) => {
      if (!(node instanceof Mesh)) return;
      const parts = meshSolids(node, new Matrix4().multiplyMatrices(inverse, node.matrixWorld));
      const id = node.userData.soupPad as Cargo | undefined;
      if (id) parts.forEach((_, i) => this.vessels[id].padShapes.push(shapes.length + i));
      shapes.push(...parts);
    });
    this.stands.userData.contactShapes = shapes;
  }
  connectBearings(world: SpatialContactWorld | null) {
    if (world === this.bearingWorld) return;
    this.clearRobotValve();
    for (const release of this.bearingRules) release();
    this.bearingRules = [];
    this.bearingWorld = world ?? undefined;
    if (world) {
      for (const v of Object.values(this.vessels)) {
        // The 3 mm liner admits 0.45 mm of compression under the round axle.
        // Its steel backing and every neighboring surface remain hard contacts.
        this.bearingRules.push(
          world.allowCompliantContact({ agent: v.id, link: "body", shape: [v.axleShape] }, {
            fixture: "vessel:soup-addition-tipping-rest",
            node: "body",
            shape: v.padShapes,
          }, 0.00045),
        );
      }
    }
  }
  private clearRobotValve() {
    this.robotValve?.stop?.();
    this.robotValve = undefined;
  }
  private resetRobotApproach() {
    this.clearRobotValve();
    this.robotApproach = this.alignmentTries = this.dryContactS = 0;
    this.valveStepsRemaining = 0;
    this.valveStance = undefined;
    this.robotOffset.set(0, 0, 0);
    this.alignment = undefined;
  }
  releaseWorker(worker: string) {
    if (this.first.w && this.first.w.worker === worker && this.first.w.phase !== "done") {
      this.first.w = undefined;
      this.resetRobotApproach();
      this.poseLever(0);
      this.firstCharge.travelM = 0;
      this.firstCharge.flowKgS = 0;
    }
  }
  prepareRobotValve(a: MealAssignment | undefined, cad: KitchenCadFleet) {
    const vis = a && cad.visuals.get(a.worker);
    const world = this.bearingWorld;
    if (
      !a || a.id !== "soup-water" || !vis || vis.archetypeId !== "g1" ||
      vis.workGrip?.kind !== "palm-support" ||
      !world || this.explicitEmpty ||
      this.first.w?.phase === "done"
    ) {
      this.clearRobotValve();
      return;
    }
    if (this.robotValve?.worker !== a.worker || this.robotValve.rig !== vis.modelRoot) {
      this.clearRobotValve();
      const pads = vis.posed.flatMap(({ link, node }) => {
        if (link.name !== "left.hand" && link.name !== "right.hand") return [];
        const shape = bodyLinkShapeIndices(link, (part) => part.m === "rubber");
        const part = link.parts.find((p) => p.m === "rubber");
        if (!part || !shape.length) return [];
        const q = part.r ? new Quaternion().setFromEuler(new Euler(...part.r)) : new Quaternion();
        return [{
          selector: { agent: a.worker, link: link.name, shape },
          node,
          geometry: solid(part.s, part.d),
          mounting: new Matrix4().compose(new Vector3(...part.p), q, unit),
        }];
      });
      this.robotValve = { worker: a.worker, rig: vis.modelRoot, pads };
    }
    // The guide allows compressive travel from the exposed face only. First
    // stop the active hand at the ordinary CCD skin; a flank or rear approach
    // keeps its hard contact, as do the wrist, the inactive hand and the bracket.
    const hand = cad.saveWorkGrip(a.worker)?.hand === 1 ? "left.hand" : "right.hand";
    const valve = this.robotValve, pad = valve.pads.find((p) => p.selector.link === hand);
    const near = pad && world.gapsBetween(pad.selector, this.leverSelector(), 0.003).some((c) => {
      const frontNormal = -(c.normal[0] * this.forward.x - c.normal[1] * this.forward.z);
      const axial = localPoint(c.point).sub(this.button).dot(this.forward);
      return frontNormal > 0.25 && axial < (pad === valve.active ? valveStrokeM + 0.003 : 0.003);
    });
    const active = near ? pad : undefined;
    if (active !== valve.active) {
      valve.stop?.();
      valve.active = active;
      valve.stop = active
        ? world.allowCompliantContact(active.selector, this.leverSelector(), valveStrokeM)
        : undefined;
    }
  }
  private leverSelector(): PairSelector {
    return { fixture: "vessel:" + tapId, node: "body", shape: [this.leverShape] };
  }
  robotValvePlan(b: KitchenMealService, a: MealAssignment, cad: KitchenCadFleet) {
    if (a.id !== "soup-water" || cad.workToolKind(a.worker) !== "palm-support") return null;
    const plan = this.plan(b, a, "g1"), vis = cad.visuals.get(a.worker), active = this.first.w;
    const shoulder = vis?.posed.find((posed) => posed.link.name === "right.shoulder.pitch");
    if (!plan || !vis || !shoulder || !active) return null;
    const final = plan.stancePoint.clone().addScaledVector(this.forward, -0.375);
    const stage = this.robotApproach, stand = final.clone();
    if (stage < 2) stand.addScaledVector(this.forward, -0.30);
    else if (this.valveStepsRemaining) stand.addScaledVector(this.forward, -0.10 * this.valveStepsRemaining);
    const target = plan.target;
    if (stage === 0) {
      // Raise the rubber hand on the aisle side of the griddle before aiming
      // it over the fascia. The right shoulder comes from the live OEM rig.
      shoulder.node.getWorldPosition(target).addScaledVector(this.forward, 0.11).y += 0.03;
    } else if (stage === 1) {
      // Finish lifting the palm on the aisle side. Starting the lateral
      // step with an 80 mm lift shifts the shoulder during foot placement.
      target.addScaledVector(this.forward, -0.52);
    } else if (stage < 4) {
      // As the feet close the final 300 mm, keep a level working hand ahead
      // of the torso. Its command follows actual chassis travel on each tick.
      const fromChassis = final.clone().sub(vis.container.getWorldPosition(new Vector3()));
      const remaining = Math.min(0.30, Math.max(0, fromChassis.dot(this.forward)));
      target.addScaledVector(this.forward, -(stage === 2 ? 0.14 : 0.065) - remaining);
    } else if (active.phase !== "unpress") {
      // The leading fingertips of the fixed rubber palm project forward of
      // its control vertex. The independent face sensor measures their contact.
      // On withdrawal the goal already denotes the clear palm position.
      // A further 25 mm would overshoot the 20 mm arrival window.
      target.addScaledVector(this.forward, -0.025);
    }
    if (stage >= 3 && active.phase !== "unpress") target.add(this.robotOffset);
    if (this.alignment) target.copy(this.alignment.clear ? this.alignment.shift : this.alignment.retreat);
    const goal = target.clone(), palm = new Vector3(), wrist = new Quaternion();
    const approachingFace = stage >= 3 && active.phase === "valve" && !!this.robotValve?.active && !this.alignment;
    const unloading = active.phase === "unpress" && !!this.robotValve?.active;
    if (stage >= 3 && cad.readToolFrame(a.worker, palm, wrist)) {
      // The service only needs a partial valve opening. Hold a measured
      // depression while metering, and approach the hard stop slowly enough
      // for joint-space interpolation to follow the accepted Cartesian sweep.
      const remaining = meteringTravelM - this.firstCharge.travelM;
      if (unloading) {
        // Leave the loaded face axially, retaining this accepted wrist pose
        // until the palm is off the guide. Turning early can press another fingertip into it.
        target.copy(palm).addScaledVector(this.forward, -0.0012);
      } else if (vis.inWorld && active.phase === "press" && this.firstCharge.travelM > 0) {
        // Once seated, correct only the measured axial error. A minimum
        // 0.2 mm forward step can overshoot a nearly settled button on
        // alternate world reads. Let the arm solver hold inside tolerance.
        // The position solver can stop just short of the first full
        // stroke. Leave one tolerance of travel until the face sensor
        // measures it, then hold the setpoint without a minimum step.
        const advance = this.firstCharge.peakTravelM < meteringTravelM && remaining <= meteringPositionToleranceM
          ? remaining + meteringPositionToleranceM : remaining;
        target.copy(palm).addScaledVector(this.forward, Math.max(-.0012, Math.min(.0012, advance)));
      } else if (active.phase === "press" && remaining < -2 * meteringPositionToleranceM) {
        // An oblique first contact can open the guide too far. Unload along
        // its own axis until the measured opening returns to the metering band.
        target.copy(palm).addScaledVector(this.forward, -Math.min(0.0012, -remaining));
      } else if (active.phase === "press" && remaining <= 0) target.copy(palm);
      else {
        // The feedback is fingertip travel on the face, not distance to the wrist goal.
        const step = active.phase === "press"
          ? Math.min(0.0012, Math.max(2 * meteringPositionToleranceM, remaining))
          : approachingFace ? 0.0006 : 0.003;
        target.sub(palm).clampLength(0, step).add(palm);
      }
    }
    return {
      key: plan.key + "/g1/" + stage + (this.valveStepsRemaining ? "/step/" + this.valveStepsRemaining : "") +
        (this.alignment ? this.alignment.clear ? "/align" : "/retract" : ""),
      // The aisle approach can also finish short. Allow a correction
      // before each unloaded side-step, never during the valve stroke.
      retryEmptyStance: stage === 1 || this.valveStepsRemaining > 0,
      target,
      goal,
      stand: [stand.x, -stand.z] as [number, number],
      yaw: this.dock.yaw + Math.PI / 2,
      contactMotion: (active.phase === "press" && stage >= 3) || approachingFace || unloading
        ? {positionToleranceM: meteringPositionToleranceM, attitude: unloading ? wrist : undefined} : undefined,
      engageDistanceM: stage < 2 ? 0.05 : 0.36,
      toolId: tapId,
    };
  }
  detached(id: Cargo) {
    return this.vessels[id].can.parent !== this.vessels[id].tray;
  }
  private valveTarget(p: Phase) {
    const point = this.button.clone(), extension = p === "press" ? 0.018 : p === "unpress" ? -0.22 : 0;
    point.addScaledVector(new Vector3(Math.cos(this.dock.yaw), 0, -Math.sin(this.dock.yaw)), extension);
    return { point, key: tapId + "/" + p };
  }
  private target(v: Vessel) {
    const w = v.w!, p = w.phase, hinge = w.hinge;
    if (waterStep(p)) return this.valveTarget(p);
    const at = v.grip.clone().applyQuaternion(v.level).add(v.pin);
    const base = v === this.vessels.base;
    // The short cook clears the stock saddle by 20 mm and the bean saddle
    // by 40 mm. Retrace the same lift with the empty vessel.
    const clearance = w.preset === "p05" ? (base ? 0.020 : 0.040) : 0.11;
    const high = Math.max(w.parkGrip.y + 0.14, at.y + clearance), point = w.parkGrip.clone();
    const side = new Vector3(Math.sin(this.dock.yaw), 0, Math.cos(this.dock.yaw));
    if (p === "lift" || p === "return") point.y = base ? w.parkGrip.y + 0.122 : high;
    if (p === "unshelve" || p === "raise" || p === "back-raise" || p === "reshelve") {
      const fwd = new Vector3(Math.cos(this.dock.yaw), 0, -Math.sin(this.dock.yaw));
      point.addScaledVector(side, 0.195);
      if (p === "raise" || p === "back-raise") point.addScaledVector(fwd, -0.12);
      point.y = p === "raise" || p === "back-raise" ? high : w.parkGrip.y + 0.122;
    }
    if (p === "alongside" || p === "back-alongside" || p === "over" || p === "unseat") {
      point.copy(at);
      point.y = high;
      if (p === "alongside" || p === "back-alongside") {
        const lateral = w.parkGrip.clone().sub(at),
          fwd = new Vector3(Math.cos(this.dock.yaw), 0, -Math.sin(this.dock.yaw));
        lateral.addScaledVector(fwd, -lateral.dot(fwd));
        lateral.y = 0;
        point.addScaledVector(lateral, 0.75);
      }
    }
    if (p === "seat") {
      point.copy(v.can.localToWorld(v.grip.clone())).add(
        v.pin.clone().sub(v.can.getWorldPosition(new Vector3())),
      ).y -= 0.001;
    }
    if (p === "park") point.y += v.parkLift;
    if (p === "clear" || p === "done") {
      // A straight lift catches the short cook's fingers on the parked tin.
      if (!base && w.preset === "p05") {
        point.addScaledVector(this.forward, -0.115);
        point.y += 0.040;
      } else point.y += 0.115;
    }
    let key = v.id + "/" + p;
    if (hinge && ["tip", "empty", "level"].includes(p)) {
      const angle = this.angle(v), inc = 0.095;
      const next = p === "tip"
        ? Math.min(v.emptyTilt, Math.ceil((angle + 0.018) / inc) * inc)
        : p === "level"
        ? Math.max(0, Math.floor((angle - 0.018) / inc) * inc)
        : angle;
      if (p === "empty" && w.holdGrip) point.copy(w.holdGrip);
      else {
        point.copy(hinge.arm).applyAxisAngle(hinge.axis, next).add(hinge.pin);
        key += "/" + next.toFixed(3);
      }
    }
    if (held(p)) point.add(w.offset);
    return { point, key };
  }
  private angle(v: Vessel) {
    return gripRotation(v.w!.hinge!, v.can.localToWorld(v.grip.clone()));
  }
  private stance(id: Cargo, preset?: StaffFrame["preset"]) {
    const fwd = new Vector3(Math.cos(this.dock.yaw), 0, -Math.sin(this.dock.yaw));
    const side = new Vector3(Math.sin(this.dock.yaw), 0, Math.cos(this.dock.yaw));
    const stand = this.pot.mouth.clone();
    if (id === "beans") {
      // Stand closer to the opposite saddle so the short cook can reach
      // both the staged tin and the high point of its arc without stepping.
      if (preset === "p05") return stand.addScaledVector(fwd, -0.20).addScaledVector(side, -0.55);
      if (preset === "p50") return stand.addScaledVector(fwd, -0.271).addScaledVector(side, -0.687);
      return stand.addScaledVector(fwd, -0.23).addScaledVector(side, -0.675);
    }
    // Line up the right shoulder with the stock grip before opening the tap.
    // Changing stance between the tap and pickup catches the carrier bail.
    if (preset === "p05") return stand.addScaledVector(fwd, -0.19).addScaledVector(side, 0.23);
    // The P50 cook tips the stock measure from the stirring ladle's working
    // line. This keeps the elbow past its parked handle during the high pour
    // and lets the hand reach the ladle after the empty measure is set down.
    return stand.addScaledVector(fwd, -0.23).addScaledVector(side, preset === "p50" ? 0.32 : 0.39);
  }
  plan(b: KitchenMealService, a: MealAssignment, preset?: StaffFrame["preset"] | "g1") {
    if (this.explicitEmpty) return null;
    if (a.id === "soup-water") {
      if (this.first.w && this.first.w.phase !== "done" && this.first.w.worker !== a.worker) {
        this.resetRobotApproach();
        this.poseLever(0);
        this.firstCharge.travelM = 0;
        this.firstCharge.flowKgS = 0;
        this.first.w = operator(a.worker, "valve");
      }
      const w = this.first.w ??= operator(a.worker, "valve");
      if (w.phase === "done") return null;
      const { point, key } = this.valveTarget(w.phase);
      return {
        key: key + "/first",
        target: point,
        stancePoint: preset === "g1"
          ? this.button.clone().addScaledVector(
            new Vector3(Math.sin(this.dock.yaw), 0, Math.cos(this.dock.yaw)),
            -0.09,
          )
          : this.stance("base"),
        gesture: "touch" as const,
        held: false,
        toolId: tapId,
      };
    }
    if (preset === "g1") return null;
    const id = jobOf(a);
    if (!id || b.lots[id].holder || b.lots[id].at !== "soup") return null;
    const v = this.vessels[id];
    if (!v.w) {
      v.w = {
        ...operator(a.worker, id === "base" ? "valve" : "pickup"),
        preset,
        peakWeightN: 0,
        peakMomentNm: 0,
        bearingContacts: 0,
        peakCompressionM: 0,
        peakBearingN: 0,
        peakGripN: 0,
        park: current(v.can),
        parkGrip: v.can.localToWorld(v.grip.clone()),
        offset: new Vector3(),
      };
    }
    const w = v.w;
    if (w.worker !== a.worker || w.phase === "done") return null;
    if (w.phase === "pickup" && v.can.parent === v.tray) this.root.attach(v.can);
    if (preset) w.preset = preset;
    const { point, key } = this.target(v), valve = waterStep(w.phase);
    // Advance the right shoulder only over the saddle. The stock measure
    // also needs a raised elbow to clear the parked ladle on the return.
    const reach = w.preset === "p05" &&
      ["alongside", "over", "seat", "tip", "empty", "level", "unseat", "back-alongside"].includes(w.phase);
    return {
      key,
      target: point,
      stancePoint: this.stance(id, w.preset),
      torsoYawRad: reach ? (id === "base" ? -35 : -25) * Math.PI / 180 : undefined,
      rightElbowSwivelRad: reach && id === "base" ? 1 : undefined,
      gesture: "touch" as const,
      held: held(w.phase),
      toolId: valve ? tapId : v.id,
    };
  }
  physical(proposals: readonly StaffMotionProposal[] = []) {
    const props: { id: string; mesh: Object3D; holder: string | null; motion?: LinkMotion }[] = [{
      id: tapId,
      mesh: this.tap,
      holder: null,
    }];
    props.push({ id: "soup-addition-tipping-rest", mesh: this.stands, holder: null });
    for (const v of Object.values(this.vessels)) {
      const w = v.w;
      if (!w || !this.detached(v === this.vessels.base ? "base" : "beans")) continue;
      const holder = held(w.phase) ? w.worker : null,
        p = holder ? proposals.find((f) => f.staff_id === holder) : undefined;
      let motion: LinkMotion | undefined;
      if (p) {
        const from = current(v.can), to = localPoint(p.sockets_to.pinch_grip_R).sub(w.offset), h = w.hinge;
        if (h) {
          const a = Math.max(0, Math.min(v.emptyTilt, gripRotation(h, to)));
          const rotation = new Quaternion().setFromAxisAngle(h.axis, a).multiply(h.level);
          motion = {
            from,
            to: pose(h.pin, rotation),
          };
        } else {
          const target =
            ["lift", "unshelve", "raise", "back-raise", "reshelve", "return", "park"].includes(w.phase)
              ? rot(w.park)
              : v.level;
          const rotation = rot(from).rotateTowards(target, 1.45 * p.dt_s);
          motion = { from, to: pose(to.sub(v.grip.clone().applyQuaternion(rotation)), rotation) };
        }
      }
      props.push({ id: v.id, mesh: v.can, holder, motion });
    }
    return props;
  }
  accept(id: string, p: RigidPose) {
    const v = Object.values(this.vessels).find((v) => v.id === id);
    if (!v) return false;
    apply(v.can, p);
    return true;
  }
  loadFor(worker: string) {
    const v = Object.values(this.vessels).find((v) => v.w?.worker === worker && held(v.w.phase));
    if (!v) return null;
    return this.payload(v);
  }
  private payload(v: Vessel) {
    // Empty shell and sling tare are estimated. Retained food contributes its
    // measured mass at the same individual particle positions visible in the tin.
    let kg = v === this.vessels.beans ? 0.16 : 0.12;
    const moment = new Vector3(0, kg * 0.064, 0);
    for (const c of v.cups) {
      const n = c.count - c.released, k = 3 * n;
      kg += n * c.individualKg;
      moment.x += c.moments[k]!;
      moment.y += c.moments[k + 1]!;
      moment.z += c.moments[k + 2]!;
    }
    return { kg, centre: v.can.localToWorld(moment.divideScalar(kg).sub(v.shellBearing)) };
  }
  private record(cargo: Inventory, id: Ingredient, kg: number, enters: boolean) {
    const tally = enters ? cargo.received : cargo.spilled;
    tally[id] += kg;
  }
  private flight(
    v: Inventory,
    id: Ingredient,
    parcels: Parcel[],
    dt: number,
    clearance: number,
    bulkSurfaceY: number,
  ) {
    if (parcels.length) this.inlet.update();
    let keep = 0;
    for (const a of parcels) {
      const from = a.p.clone();
      a.p.addScaledVector(a.v, dt);
      a.p.y -= 0.5 * g * dt * dt;
      a.v.y -= g * dt;
      if (!a.crossedRim) {
        const part = this.inlet.trace(a, from, a.p, acrossX, acrossZ, clearance, id === "waterKg", dt);
        if (part.lost) this.record(v, id, a.kg * part.lost, false);
        if (part.finished) {
          if (!part.received) continue;
          this.record(v, id, a.kg * part.received, true);
          a.crossedRim = true;
        }
      }
      // Crossing the rim changes inventory. A parcel continues falling visibly
      // until it enters the opaque bulk food whose heat balance now owns it.
      if (!a.crossedRim || a.p.y > bulkSurfaceY) parcels[keep++] = a;
    }
    parcels.length = keep;
  }
  private fill(v: Inventory, meter: WaterCharge, pressed: number, dt: number, bulkSurfaceY: number) {
    const kg = Math.min(Math.max(0, meter.limit - meter.drawn), tapKgPerSecond * pressed * dt);
    meter.travelM = pressed * valveStrokeM;
    meter.peakTravelM = Math.max(meter.peakTravelM, meter.travelM);
    this.poseLever(meter.travelM);
    meter.flowKgS = kg / dt;
    meter.peakFlowKgS = Math.max(meter.peakFlowKgS, meter.flowKgS);
    if (kg > 0) {
      meter.drawn += kg;
      // Mass continuity fixes nozzle exit speed. Gravity then accelerates the
      // stream over the physical drop from the 9 mm aerator to the stockpot.
      meter.parcels.push({
        p: this.outlet.clone(),
        v: new Vector3(0, -jetSpeed(tapKgPerSecond * pressed), 0),
        kg,
      });
    }
    this.flight(v, "waterKg", meter.parcels, dt, nozzleRadiusM, bulkSurfaceY);
    this.stream.visible = meter.parcels.length > 0;
    if (this.stream.visible) {
      const tip = meter.parcels[meter.parcels.length - 1]!.p, last = meter.parcels[0]!.p;
      this.stream.position.copy(tip).lerp(last, 0.5);
      this.stream.scale.y = Math.max(0.002, tip.y - last.y);
    }
  }
  private poseLever(travelM: number) {
    this.lever.position.copy(this.leverRest).addScaledVector(this.forward, travelM / 2);
    this.lever.scale.y = 1 - travelM / leverLength;
  }
  private padTravel(pad: ValvePad) {
    this.tap.updateWorldMatrix(true, false);
    pad.node.updateWorldMatrix(true, false);
    const transform = new Matrix4().compose(this.leverRest, this.lever.quaternion, unit)
      .premultiply(this.tap.matrixWorld).invert().multiply(pad.node.matrixWorld).multiply(pad.mounting);
    return rubberTravel(pad.geometry, transform);
  }
  /** Only continuous, stationary contact with a dry rim warrants a retry. */
  private dryContactReady(palm: Vector3 | undefined, skin: number, dt: number) {
    if (!palm) {
      this.dryContactS = 0;
      return false;
    }
    if (this.dryContactS === 0 || this.dryPalm.distanceToSquared(palm) > skin ** 2) {
      this.dryPalm.copy(palm);
      this.dryContactS = 0;
    }
    this.dryContactS += dt;
    if (this.dryContactS < 0.30) return false;
    this.dryContactS = 0;
    return true;
  }
  private alignRubber(pad: ValvePad, palm: Vector3, normal: Vector3) {
    // A box corner can reach the stem while every real fingertip misses the
    // face. Use the actual OEM vertices to centre reachable rubber, clearing
    // the lever axially before shifting the wrist across its face.
    const positions = pad.geometry.getAttribute("position"),
      tangent = new Vector3(),
      correction = new Vector3();
    const world = new Matrix4().multiplyMatrices(pad.node.matrixWorld, pad.mounting);
    let best = Infinity;
    for (let i = 0; i < positions.count; i++) {
      tangent.fromBufferAttribute(positions, i).applyMatrix4(world).sub(this.button);
      const depth = tangent.dot(this.forward);
      if (depth <= 0) continue;
      tangent.addScaledVector(this.forward, -depth);
      const radius = tangent.length(), score = radius + 2 * Math.max(0, 0.004 - depth);
      if (radius > 0.050 || score >= best) continue;
      best = score;
      correction.copy(tangent).negate();
    }
    if (!Number.isFinite(best) || correction.lengthSq() < 0.003 ** 2) return;
    correction.clampLength(0, 0.030);
    const clearance = 0.050;
    const retreat = palm.clone().addScaledVector(normal, clearance);
    // The retreat follows the contact normal, which can point across the
    // rim. Centre from the measured palm with full axial clearance.
    // Otherwise the normal's sideways component cancels the correction
    // and the fingers enter the guide sideways on the return stroke.
    const shift = palm.clone().add(correction).addScaledVector(this.forward, -clearance);
    this.alignment = { retreat, shift, correction, clear: false };
    this.alignmentTries++;
  }
  private bulkSurface(b: KitchenMealService) {
    const area = 20 * this.pot.apothem ** 2 * Math.tan(Math.PI / 20);
    return Math.min(this.pot.mouth.y, this.pot.fixtureFloor + 0.012 + b.soup.contentsKg / (1000 * area));
  }
  private meterValve(
    v: Vessel | undefined,
    active: Operator,
    pressed: number,
    arrived: boolean,
    working: boolean,
    dt: number,
    bulkSurfaceY: number,
  ) {
    const meter = v ? this.brothCharge : this.firstCharge, inventory = v ?? this.first;
    this.fill(inventory, meter, working && active.phase !== "valve" ? pressed : 0, dt, bulkSurfaceY);
    if (working) {
      if (active.phase === "valve" && arrived) active.phase = "press";
      else if (active.phase === "press" && inventory.received.waterKg >= meter.limit - 1e-8) {
        active.phase = "unpress";
      } else if (active.phase === "unpress" && arrived && meter.parcels.length === 0) {
        active.phase = v ? "pickup" : "done";
      }
    }
    return this.receipt(v);
  }
  /** Read the resolved G1 rubber pad and the accepted CAD tool frame. Calling this
   * twice at the same kitchen time cannot draw or credit a second dose. */
  observeRobotWater(b: KitchenMealService, a: MealAssignment, cad: KitchenCadFleet, dt: number, worldSettled?: boolean) {
    const active = this.first.w, contact = this.robotValve, world = this.bearingWorld;
    if (
      a.id !== "soup-water" || !active || a.worker !== active.worker || !Number.isFinite(dt) ||
      dt < 0 || dt > 0.25
    ) return null;
    if (this.explicitEmpty || dt === 0 || b.elapsedS <= active.worldTime || active.phase === "done") {
      return this.receipt();
    }
    active.worldTime = b.elapsedS;
    const palm = new Vector3(),
      working = contact?.worker === a.worker && !!world &&
        cad.workToolKind(a.worker) === "palm-support" && cad.readToolFrame(a.worker, palm, new Quaternion());
    const plan = working && this.robotValvePlan(b, a, cad);
    const container = cad.visuals.get(a.worker)?.container;
    if (plan && this.alignment && palm.distanceTo(plan.goal) <= 0.010) {
      if (!this.alignment.clear) this.alignment.clear = true;
      else {
        this.robotOffset.add(this.alignment.correction);
        this.alignment = undefined;
      }
    }
    if (plan && container && this.robotApproach < 4) {
      const base = container.getWorldPosition(new Vector3());
      const distance = Math.hypot(base.x - plan.stand[0], -base.z - plan.stand[1]);
      // The palm can reach its aisle target while a foot is still in
      // flight. Finish the forward step before commanding lateral motion.
      const firstStep = this.robotApproach === 1 && worldSettled !== undefined;
      const atStand = distance <= (firstStep || this.robotApproach >= 2 ? 0.009 : 0.05);
      const reached = palm.distanceTo(plan.goal) < (this.robotApproach === 0 ? 0.040 : 0.021);
      // The side-on G1 cannot keep its planted stance across a 300 mm
      // lateral command. Step within the biped's 150 mm docking reach.
      // Each new goal needs its own route key and two supporting feet.
      if (this.valveStepsRemaining) {
        if (atStand && worldSettled) this.valveStepsRemaining--;
      } else if (this.robotApproach === 2 && worldSettled !== undefined) {
        // Both feet can be planted before the knees straighten. Keep
        // the palm clear until the shoulder is still to within the
        // metering tolerance for longer than the pre-rise pause.
        const shoulder = cad.visuals.get(a.worker)?.posed.find(p => p.link.name === "right.shoulder.pitch")?.node;
        if (atStand && worldSettled && shoulder) {
          const at = shoulder.getWorldPosition(new Vector3());
          if (!this.valveStance || at.distanceTo(this.valveStance.shoulder) > meteringPositionToleranceM) {
            this.valveStance = {shoulder: at, stillS: 0};
          } else this.valveStance.stillS += dt;
          if (reached && this.valveStance.stillS >= .45) this.robotApproach++;
        } else this.valveStance = undefined;
      } else if (reached && atStand && (!firstStep || worldSettled)) {
        if (firstStep) this.valveStepsRemaining = 2;
        this.robotApproach++;
      }
    }
    let depth = 0, onFace = false, frontGap = Infinity, dryPad: ValvePad | undefined;
    const away = new Vector3();
    if (working) {
      const pad = contact.active;
      if (pad) {
        for (const c of world.gapsBetween(pad.selector, this.leverSelector(), 0.0015)) {
          const normal = -(c.normal[0] * this.forward.x - c.normal[1] * this.forward.z);
          // Oblique fingers contact the circular edge of the broad-phase
          // hand envelope. The actual triangle/face intersection below
          // determines the axial displacement of the guided plunger.
          if (normal <= 0 || c.gap_m < -valveStrokeM - 0.0005) continue;
          onFace = true;
          if (c.gap_m < frontGap) {
            frontGap = c.gap_m;
            away.set(c.normal[0], c.normal[2], -c.normal[1]);
          }
          depth = Math.max(depth, -c.gap_m / normal);
        }
        if (onFace) {
          const travel = this.padTravel(pad);
          onFace = travel > 0;
          depth = travel <= valveStrokeM + 0.0005 ? Math.min(depth, travel) : 0;
        }
        if (this.robotApproach >= 3 && !this.alignment && this.alignmentTries < 3 &&
          this.firstCharge.drawn === 0 && frontGap <= world.skin && !onFace && depth === 0) dryPad = pad;
      }
    }
    if (this.dryContactReady(dryPad ? palm : undefined, world?.skin ?? 0, dt) && dryPad) {
      this.alignRubber(dryPad, palm, away);
    }
    const arrived = working && (active.phase === "valve" && onFace ||
      this.valveTarget(active.phase).point.distanceTo(palm) < 0.020);
    return this.meterValve(
      undefined,
      active,
      Math.min(1, depth / valveStrokeM),
      Boolean(arrived),
      Boolean(working),
      dt,
      this.bulkSurface(b),
    );
  }
  private pour(v: Vessel, dt: number, accepted: boolean, bulkSurfaceY: number) {
    const q = v.can.getWorldQuaternion(new Quaternion());
    const down = new Vector3(0, -1, 0).applyQuaternion(q.clone().invert());
    const tilt = Math.acos(Math.max(-1, Math.min(1, -down.y)));
    const outward = new Vector3(down.x, 0, down.z);
    if (outward.lengthSq() > 1e-8) outward.normalize();
    else outward.set(1, 0, 0);
    for (const c of v.cups) {
      const freeAngle = Math.max(0, tilt - c.yieldAngle), remaining = (c.count - c.released) * c.individualKg;
      const capacity = c.rho * retainedVolume(c.radius, c.height, freeAngle),
        excess = Math.max(0, remaining - capacity);
      if (accepted && excess >= c.individualKg - 1e-9) {
        // Sharp-edged free-surface outflow with a material-dependent angle of repose.
        // At inversion the final discrete piece still has a finite gravitational head.
        const area = Math.PI * c.radius ** 2,
          head = Math.max(c.id === "pasteKg" ? 0.006 : 0.009, excess / (c.rho * area));
        const discharge = (c.id === "pasteKg" ? 0.16 : 0.49) * (2 / 3) * 2 * c.radius * Math.sqrt(2 * g) *
          head ** 1.5 * c.rho;
        c.credit = Math.min(excess, c.credit + dt * discharge);
        while (c.released < c.count && c.credit >= c.individualKg - 1e-10) {
          const side = new Vector3(-outward.z, 0, outward.x), spread = Math.sin(c.released * 2.39996) * 0.22;
          const point = c.origin.clone().addScaledVector(outward, c.radius * Math.sqrt(1 - spread * spread))
            .addScaledVector(side, c.radius * spread);
          point.y = c.height + 0.002;
          const velocity = outward.clone().applyQuaternion(q).multiplyScalar(
            Math.min(0.28, Math.sqrt(2 * g * head) * 0.30),
          );
          c.flying.push({
            p: v.can.localToWorld(point.sub(v.shellBearing)),
            v: velocity,
            kg: c.individualKg,
          });
          c.released++;
          c.credit = Math.max(0, c.credit - c.individualKg);
        }
      } else c.credit = 0;
      this.flight(v, c.id, c.flying, dt, c.id === "beansKg" ? 0.007 : 0.009, bulkSurfaceY);
    }
  }
  private render(v: Vessel) {
    const m = new Matrix4(), position = new Vector3(), q = new Quaternion(), one = new Vector3();
    this.root.updateWorldMatrix(true, false);
    const inverse = this.root.matrixWorld.clone().invert();
    for (const c of v.cups) {
      c.food.count = c.count - c.released;
      c.food.getMatrixAt(0, m);
      m.decompose(position, q, one);
      let i = 0;
      const add = (p: Vector3) => {
        position.copy(p).applyMatrix4(inverse);
        q.setFromAxisAngle(up, i * 1.84);
        c.travel.setMatrixAt(i++, m.compose(position, q, one));
      };
      for (const p of c.flying) add(p.p);
      c.travel.count = i;
      c.travel.instanceMatrix.needsUpdate = true;
    }
  }
  observe(
    b: KitchenMealService,
    a: MealAssignment,
    f: StaffFrame,
    dt: number,
    supports?: (tool: string, holder: string, fixture: string) => boolean,
  ): SoupAdditionReceipt | null {
    const id = jobOf(a);
    const first = a.id === "soup-water";
    if (
      (!first && !id) || id && (b.lots[id].at !== "soup" || b.lots[id].holder) || !Number.isFinite(dt) ||
      dt < 0 || dt > 0.25
    ) {
      return null;
    }
    const v = id ? this.vessels[id] : undefined, active = first ? this.first.w : v?.w;
    if (!active || a.worker !== active.worker || active.worker !== f.staff_id) return null;
    if (
      this.explicitEmpty || dt === 0 || !Number.isFinite(f.time_s) || f.time_s < active.last ||
      b.elapsedS <= active.worldTime || active.phase === "done"
    ) {
      return this.receipt(v);
    }
    active.last = f.time_s;
    active.worldTime = b.elapsedS;
    const bulkSurfaceY = this.bulkSurface(b);
    const palm = localPoint(f.sockets.pinch_grip_R);
    if (waterStep(active.phase)) {
      const arrived = this.valveTarget(active.phase).point.distanceTo(palm) < 0.020;
      const forward = new Vector3(Math.cos(this.dock.yaw), 0, -Math.sin(this.dock.yaw));
      const delta = palm.clone().sub(this.button),
        depth = delta.dot(forward),
        side = delta.addScaledVector(forward, -depth).length();
      const pressure = f.phase === "working" && active.phase !== "valve" && side < 0.014 && depth <= 0.024
        ? Math.max(0, Math.min(1, depth / valveStrokeM))
        : 0;
      return this.meterValve(v, active, pressure, arrived, f.phase === "working", dt, bulkSurfaceY);
    }
    if (!v?.w) return this.receipt(v);
    const w = v.w, grip = v.can.localToWorld(v.grip.clone()), at = this.target(v).point;
    const arrived = at.distanceTo(palm) < 0.020, taken = palm.distanceTo(grip.clone().add(w.offset)) < 0.025;
    const pin = v.can.getWorldPosition(new Vector3()), rotation = v.can.getWorldQuaternion(new Quaternion());
    const pinGap = pin.distanceTo(v.pin);
    const contacts = w.hinge || w.phase === "seat"
      ? this.bearingWorld?.gapsBetween({ agent: v.id, link: "body", shape: [v.axleShape] }, {
        fixture: "vessel:soup-addition-tipping-rest",
        node: "body",
        shape: v.padShapes,
      }, 0.0015).filter((c) => c.normal[2] > 0.90 && c.gap_m >= -0.000451) ?? []
      : [];
    for (const contact of contacts) {
      w.bearingContacts++;
      w.peakCompressionM = Math.max(w.peakCompressionM, -contact.gap_m);
    }
    if (w.hinge && contacts.length === 0) {
      w.hinge = undefined;
      w.holdGrip = undefined;
      w.phase = "seat";
    }
    if (held(w.phase) && taken) {
      const { kg, centre } = this.payload(v);
      w.peakWeightN = Math.max(w.peakWeightN, kg * g);
      if (w.hinge) {
        const torque = centre.sub(w.hinge.pin).cross(new Vector3(0, -kg * g, 0)).dot(w.hinge.axis);
        w.peakMomentNm = Math.max(w.peakMomentNm, Math.abs(torque));
        // Quasistatic force balance for a frictionless journal and the minimum
        // tangential hand force. These estimates do not measure impact impulse.
        const tangent = w.hinge.axis.clone().cross(grip.clone().sub(w.hinge.pin));
        const lever = tangent.length();
        if (lever > 0.001) {
          const force = -torque / lever;
          w.peakGripN = Math.max(w.peakGripN, Math.abs(force));
          w.peakBearingN = Math.max(w.peakBearingN, kg * g - force * tangent.y / lever);
        }
      }
    }
    if (taken && f.phase === "working") {
      switch (w.phase) {
        case "pickup":
          if (arrived && palm.distanceTo(grip) < 0.014) {
            w.offset.copy(palm).sub(grip);
            w.phase = "lift";
          }
          break;
        case "lift":
          if (arrived) w.phase = id === "base" ? "unshelve" : "alongside";
          break;
        case "unshelve":
          if (arrived) w.phase = "raise";
          break;
        case "raise":
          if (arrived) w.phase = "alongside";
          break;
        case "alongside":
          if (arrived) w.phase = "over";
          break;
        case "over":
          if (
            arrived && rotation.angleTo(v.level) < 0.018 &&
            Math.hypot(pin.x - v.pin.x, pin.z - v.pin.z) < 0.005
          ) w.phase = "seat";
          break;
        case "seat":
          if (
            contacts.length > 0 && pinGap < 0.005 && rotation.angleTo(v.level) < 0.035 &&
            supports?.(v.id, w.worker, "vessel:soup-addition-tipping-rest")
          ) {
            const radial = new Vector3(-1, 0, 0).applyQuaternion(v.level);
            const journal = pin.clone();
            // The liner top lies 4.5 mm below the nominal seat and the shaft
            // radius is 3.5 mm. Its loaded rolling contact takes a 0.05 mm set.
            journal.y = v.pin.y - 0.00105;
            w.hinge = {
              pin: journal,
              level: v.level.clone(),
              arm: v.grip.clone().applyQuaternion(v.level),
              radial,
              axis: radial.clone().cross(up).normalize(),
            };
            w.phase = "tip";
          }
          break;
        case "tip":
          if (this.angle(v) >= v.emptyTilt - 0.004) {
            w.holdGrip = grip.clone();
            w.phase = "empty";
          }
          break;
        case "empty":
          if (v.cups.every((c) => v.received[c.id] >= c.mass - 1e-8)) w.phase = "level";
          break;
        case "level":
          if (this.angle(v) < 0.019) {
            w.hinge = undefined;
            w.phase = "unseat";
          }
          break;
        case "unseat":
          if (arrived) w.phase = id === "base" ? "back-alongside" : "return";
          break;
        case "back-alongside":
          if (arrived) w.phase = "back-raise";
          break;
        case "back-raise":
          if (arrived && rotation.angleTo(rot(w.park)) < 0.020) w.phase = "reshelve";
          break;
        case "reshelve":
          if (arrived && rotation.angleTo(rot(w.park)) < 0.02) w.phase = "return";
          break;
        case "return":
          if (arrived && rotation.angleTo(rot(w.park)) < 0.020) w.phase = "park";
          break;
        case "park":
          if (
            arrived && grip.distanceTo(w.parkGrip) < 0.006 &&
            v.tray.worldToLocal(v.can.localToWorld(v.shellBearing.clone().negate())).distanceTo(v.seat) <
              0.006 &&
            supports?.(v.id, w.worker, "vessel:" + id)
          ) w.phase = "clear";
          break;
      }
    }
    if (w.phase === "clear" && f.phase === "working" && arrived && palm.distanceTo(grip) > 0.075) {
      w.phase = "done";
    }
    if (w.hinge || v.cups.some((c) => c.flying.length > 0)) {
      const steps = Math.ceil(dt * 120);
      for (let i = 0; i < steps; i++) {
        this.pour(v, dt / steps, Boolean(w.hinge && taken && pinGap < 0.009), bulkSurfaceY);
      }
      this.render(v);
    }
    return this.receipt(v);
  }
  private receipt(v?: Vessel): SoupAdditionReceipt {
    const remainingDose = emptyMass(), airborne = emptyMass();
    const meter = !v ? this.firstCharge : v === this.vessels.base ? this.brothCharge : undefined;
    const inventory = v ?? this.first, w = v?.w, phase = (v ? v.w : this.first.w)?.phase;
    if (!this.explicitEmpty) {
      if (meter) {
        remainingDose.waterKg = Math.max(0, meter.limit - meter.drawn);
        airborne.waterKg = meter.parcels.reduce(
          (kg, p) => kg + (p.crossedRim ? 0 : p.kg * this.inlet.remaining(p)),
          0,
        );
      }
      for (const c of v?.cups ?? []) {
        remainingDose[c.id] = (c.count - c.released) * c.individualKg;
        airborne[c.id] = c.flying.reduce((kg, p) => kg + (p.crossedRim ? 0 : p.kg), 0);
      }
    }
    return {
      received: { ...inventory.received },
      spilled: { ...inventory.spilled },
      remainingDose,
      airborne,
      valveTravelM: meter?.travelM ?? 0,
      peakValveTravelM: meter?.peakTravelM ?? 0,
      flowKgS: meter?.flowKgS ?? 0,
      peakFlowKgS: meter?.peakFlowKgS ?? 0,
      jetDynamicPressurePa: jetPressure(meter?.flowKgS ?? 0),
      peakJetDynamicPressurePa: jetPressure(meter?.peakFlowKgS ?? 0),
      peakGrossWeightN: w?.peakWeightN ?? 0,
      peakGravityMomentNm: w?.peakMomentNm ?? 0,
      bearingContacts: w?.bearingContacts ?? 0,
      peakLinerCompressionM: w?.peakCompressionM ?? 0,
      peakStaticBearingVerticalN: w?.peakBearingN ?? 0,
      peakStaticGripTangentialN: w?.peakGripN ?? 0,
      complete: this.explicitEmpty || phase === "done",
      phase: this.explicitEmpty ? "stocked" : phase ?? "waiting",
    };
  }
  snapshot() {
    return {
      firstWater: this.receipt(),
      broth: this.receipt(this.vessels.base),
      beans: this.receipt(this.vessels.beans),
    };
  }
  stockEmpty() {
    if (this.explicitEmpty) return;
    this.explicitEmpty = true;
    this.resetRobotApproach();
    this.poseLever(0);
    this.stream.visible = false;
    for (const meter of [this.firstCharge, this.brothCharge]) {
      meter.travelM = 0;
      meter.flowKgS = 0;
    }
    for (const v of Object.values(this.vessels)) for (const c of v.cups) c.food.count = c.travel.count = 0;
  }
  reset() {
    this.resetRobotApproach();
    this.poseLever(0);
    this.first.w = undefined;
    this.first.received = emptyMass();
    this.first.spilled = emptyMass();
    for (const meter of [this.firstCharge, this.brothCharge]) {
      meter.drawn = 0;
      meter.travelM = 0;
      meter.peakTravelM = 0;
      meter.flowKgS = 0;
      meter.peakFlowKgS = 0;
      meter.parcels.length = 0;
    }
    this.explicitEmpty = false;
    this.stream.visible = false;
    for (const v of Object.values(this.vessels)) {
      v.w = undefined;
      v.received = emptyMass();
      v.spilled = emptyMass();
      v.tray.add(v.can);
      v.can.rotation.set(0, v === this.vessels.beans ? -Math.PI / 2 : 1.05, 0);
      v.can.position.copy(v.seat).add(v.shellBearing.clone().applyQuaternion(v.can.quaternion));
      for (const c of v.cups) {
        c.flying.length = 0;
        c.credit = c.released = 0;
        c.food.count = c.count;
        c.travel.count = 0;
      }
      v.can.updateWorldMatrix(true, true);
    }
  }
}
