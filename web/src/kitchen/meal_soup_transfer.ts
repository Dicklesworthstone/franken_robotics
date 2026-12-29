import {
  CylinderGeometry,
  Group,
  Mesh,
  MeshStandardMaterial,
  Object3D,
  Quaternion,
  SphereGeometry,
  Vector3,
} from "three";
import type { StaffFrame, StaffHandGripFrame, StaffHeldHandFrame, StaffMotionProposal } from "./kitchen_staff";
import { type InletPassage, StockpotInlet, stockpotOpening } from "./meal_pot_filler";
import type { MealAssignment, MealDock } from "./meal_service";
import type { PhysicalProp } from "./meal_props";
import type { Stockpot } from "./meal_thermal";
import { ladleLiquidSurface, type MealUtensil } from "./meal_utensils";
import type { RigidPose } from "./spatial_contacts";
import { StockpotLadle } from "./stockpot_ladle";
import { KettleFinishAction, type RimHardware, StockpotFinish } from "./stockpot_finish";

type Batch = { soupKettle: Stockpot };
type ParkingStep = "take-stirrer" | "lift-stirrer" | "shift-stirrer" | "seat-stirrer" | "leave-stirrer";
type Step =
  | ParkingStep
  | "fold-after"
  | "back"
  | "rack-aisle"
  | "rack-arrive"
  | "rack-high"
  | "grasp"
  | "lift"
  | "unseat"
  | "leave-rack"
  | "aisle"
  | "apron"
  | "at-range"
  | "raise"
  | "beside"
  | "turn"
  | "alongside"
  | "over-kettle"
  | "dip"
  | "withdraw"
  | "level-kettle"
  | "out"
  | "turn-out"
  | "level"
  | "fold-pan"
  | "cross"
  | "pan-apron"
  | "over-pan"
  | "pour"
  | "right"
  | "fold-from-pan"
  | "back-pan"
  | "back-range"
  | "unlevel"
  | "return"
  | "reseat"
  | "clear"
  | "finish"
  | "done";
const id = "deep-stockpot-ladle", up = new Vector3(0, 1, 0), xAxis = new Vector3(1, 0, 0);
const hotC = (165 - 32) * 5 / 9, density = 1000, gravity = 9.80665;
const kettleYaw = 1.42, receivingYaw = 0.35;
const vec = (p: readonly number[]) => new Vector3(p[0], p[2], -p[1]!);
const rotation = (p: RigidPose) => new Quaternion(p.q[0], p.q[2], -p.q[1], p.q[3]);
const poseAt = (p: Vector3, q: Quaternion): RigidPose => ({ p: [p.x, -p.z, p.y], q: [q.x, -q.z, q.y, q.w] });
const gripLocal = new Vector3(0, 0, -0.068);
const grip = (p: RigidPose) => gripLocal.clone().applyQuaternion(rotation(p)).add(vec(p.p));
const parkStages: readonly ParkingStep[] = [
  "take-stirrer",
  "lift-stirrer",
  "shift-stirrer",
  "seat-stirrer",
  "leave-stirrer",
];
const parking = (s: Step): s is ParkingStep => parkStages.includes(s as ParkingStep);
const beforePickup = (s: Step) =>
  ["fold-after", "back", "rack-aisle", "rack-arrive", "rack-high"].includes(s);
const held = (s: Step) =>
  !beforePickup(s) && !["grasp", "clear", "finish", "done", "take-stirrer", "leave-stirrer"].includes(s);
const kettleSteps: readonly Step[] = [
  "turn",
  "alongside",
  "over-kettle",
  "dip",
  "withdraw",
  "level-kettle",
  "out",
  "turn-out",
];
const reachesAcrossRim = (step: Step) => kettleSteps.includes(step) || step === "level" || step === "unlevel";
const atPan = (step: Step) =>
  ["cross", "pan-apron", "over-pan", "pour", "right", "fold-from-pan", "back-pan"].includes(step);
const steel = new MeshStandardMaterial({ color: 0xb3b5ae, metalness: 0.70, roughness: 0.34 });
const soupMat = new MeshStandardMaterial({ color: 0x994624, roughness: 0.27 });

export interface SoupTransferReading {
  kettleOnRing: boolean;
  kettleGripSamples: number;
  kettleBilateralGripSamples: number;
  kettleLostGripSteps: number;
  peakKettleGripErrorM: number;
  peakKettleTiltRad: number;
  tippedKg: number;
  tippedDepositedKg: number;
  tippedSpilledKg: number;
  tippedAirborneKg: number;
  phase: Step | "idle";
  scoopedKg: number;
  depositedKg: number;
  returnedKg: number;
  spilledKg: number;
  carriedKg: number;
  airborneKg: number;
  remainingKg: number;
  probeC: number | null;
  tipImmersionM: number;
  heelBottomClearanceM: number | null;
  heelLipAboveLiquidM: number | null;
  strokes: number;
  complete: boolean;
}

/** Clip the actual twelve-sided bowl against a horizontal liquid plane.
 * Equal-volume layers follow its measured pressed profile; each slice uses
 * the exact polygon area on the wet side of the tilted section. */
class LadleVolume {
  readonly layers: { radius: number; y: number }[] = [];
  readonly lip: Vector3[] = [];
  readonly kg: number;
  constructor() {
    let lo = 0, hi = 0.0003;
    for (let i = 0; i < 35; i++) {
      const mid = (lo + hi) / 2;
      if (ladleLiquidSurface(mid).y < 0) lo = mid;
      else hi = mid;
    }
    this.kg = density * hi;
    for (let i = 0; i < 12; i++) {
      const a = Math.PI * i / 6;
      this.lip.push(new Vector3(Math.sin(a), 0, Math.cos(a)).multiplyScalar(0.0498));
    }
    for (let j = 0; j < 64; j++) this.layers.push(ladleLiquidSurface(hi * (j + 0.5) / 64));
  }
  measure(rim: Vector3, q: Quaternion, surface = Infinity) {
    const vertical = up.clone().applyQuaternion(q.clone().invert());
    let edgeY = Infinity, edge = this.lip[0]!;
    for (const v of this.lip) {
      const y = v.dot(vertical);
      if (y < edgeY) {
        edgeY = y;
        edge = v;
      }
    }
    const limit = Math.min(edgeY, surface - rim.y);
    const extent = Math.hypot(vertical.x, vertical.z);
    let parts = 0;
    for (const layer of this.layers) {
      const height = limit - layer.y * vertical.y;
      if (height < -extent * layer.radius) continue;
      if (height >= extent * layer.radius) {
        parts++;
        continue;
      }
      const slice = height * 0.0498 / layer.radius;
      let twiceArea = 0, firstX = 0, firstZ = 0, prevX = 0, prevZ = 0, points = 0;
      const append = (x: number, z: number) => {
        if (!points++) {
          firstX = x;
          firstZ = z;
        } else twiceArea += prevX * z - prevZ * x;
        prevX = x;
        prevZ = z;
      };
      for (let i = 0; i < 12; i++) {
        const a = this.lip[i]!, b = this.lip[(i + 1) % 12]!;
        const da = a.dot(vertical) - slice, db = b.dot(vertical) - slice;
        if (da <= 0) append(a.x, a.z);
        if ((da < 0 && db > 0) || (db < 0 && da > 0)) {
          const t = da / (da - db);
          append(a.x + t * (b.x - a.x), a.z + t * (b.z - a.z));
        }
      }
      if (points > 2) parts += Math.abs(twiceArea + prevX * firstZ - prevZ * firstX) / (6 * 0.0498 ** 2);
    }
    return { kg: parts * this.kg / this.layers.length, edge: edge.clone().applyQuaternion(q).add(rim) };
  }
}
/** Both eight-ounce catalog utensils use the same measured pressed steel cup. */
export const catalogLadleVolume = new LadleVolume();
const volume = catalogLadleVolume;

export function receivingPan(pan: Object3D) {
  let shell: Mesh | undefined;
  pan.traverse((n) => {
    if (!shell && n instanceof Mesh && n.material.name === "brushed_ss304") shell = n;
  });
  if (!shell) throw new Error("Soup hotel pan has no catalog steel shell");
  shell.geometry.computeBoundingBox();
  const bb = shell.geometry.boundingBox!, c = bb.getCenter(new Vector3());
  const local = (v: Vector3) => pan.worldToLocal(shell!.localToWorld(v));
  const a = local(bb.min.clone()), b = local(bb.max.clone());
  const lip = local(new Vector3(c.x, bb.max.y, c.z));
  // The source pan has a 14 mm inset, 4 mm side gauge, 3 mm base and 4 mm lip.
  const hx = Math.abs(b.x - a.x) / 2 - 0.018, hz = Math.abs(b.z - a.z) / 2 - 0.018;
  const capacityKg = 4 * hx * hz * (Math.abs(b.y - a.y) - 0.007) * density;
  return { lip, hx, hz, capacityKg };
}

type Parcel = {
  at: Vector3;
  velocity: Vector3;
  kg: number;
  releasedKg: number;
  radius: number;
  mesh: Mesh;
  tipped: boolean;
  passage: InletPassage;
  pastKettle: boolean;
};
const probeRadius = 0.0012, overRimClearance = 0.057;
const acrossX = new Vector3(1, 0, 0), acrossZ = new Vector3(0, 0, 1);

/** One cook exchanges the burner stirring ladle for a deep, instrumented eight-ounce ladle.
 * Fluid crossings, probe readings and tool custody use the accepted solid poses. */
export class SoupPanTransfer {
  readonly root = new Group();
  readonly toolId = id;
  private readonly ladle: { tool: StockpotLadle; park: RigidPose };
  private readonly finish: KettleFinishAction;
  private needsFinish = false;
  private tipped = 0;
  private tippedReceived = 0;
  private tippedLost = 0;
  private readonly secondSaddle: Object3D;
  private readonly parkingPose: RigidPose;
  private stirrerPose: RigidPose;
  private readonly opening: ReturnType<typeof stockpotOpening>;
  private readonly inlet: StockpotInlet;
  private readonly rangeDeckY: number;
  private readonly aperture: ReturnType<typeof receivingPan>;
  private readonly probe = new Mesh(new SphereGeometry(probeRadius, 8, 6), steel);
  private readonly liquid = new Mesh(new CylinderGeometry(1, 1, 0.0015, 12), soupMat);
  private readonly stream = new SphereGeometry(1, 8, 6);
  private readonly forward: Vector3;
  private readonly along: Vector3;
  private accepted: RigidPose;
  private active?: { worker: string; step: Step; preset?: StaffFrame["preset"]; last: number };
  private readonly parcels: Parcel[] = [];
  private readonly idleDrops: Mesh[] = [];
  private lastCup?: { rim: Vector3; orientation: Quaternion };
  private referenceKg = 0;
  private chargedKg = 0;
  private dischargedKg = 0;
  private backKg = 0;
  private lostKg = 0;
  private carried = 0;
  private submergedKg = 0;
  private strokes = 0;
  private tilt = 0;
  private swivel = 0;
  private scoopPitch = 0;
  private sensorC = 22;
  private measuredC: number | null = null;
  private immersion = 0;
  private emptyAtFloor = false;
  private heelBottom: number | null = null;
  private heelLip: number | null = null;

  constructor(
    pot: Object3D,
    private readonly pan: Object3D,
    private readonly donor: { tool: MealUtensil; park: RigidPose },
    private readonly dock: MealDock,
  ) {
    this.opening = stockpotOpening(pot, "20qt");
    this.inlet = new StockpotInlet(pot, this.opening);
    this.rangeDeckY = this.opening.fixtureFloor;
    this.aperture = receivingPan(pan);
    this.forward = new Vector3(Math.cos(dock.yaw), 0, -Math.sin(dock.yaw));
    this.along = new Vector3(Math.sin(dock.yaw), 0, Math.cos(dock.yaw));
    const plate = new Vector3(dock.work[0], pan.getWorldPosition(new Vector3()).y, -dock.work[1]);
    const trayRest = plate.clone().addScaledVector(this.forward, 0.104).addScaledVector(this.along, 1.623);
    const grate = new Vector3(dock.work[0], dock.work[2], -dock.work[1]);
    this.finish = new KettleFinishAction(new StockpotFinish(pot, grate), pan, trayRest);
    const shelf = donor.tool.mesh.parent!.getObjectByName("stove-ladle-soup-rest")!;
    const originalSaddle = shelf.children.find((n) => n.getObjectByName("counter shoe"));
    if (!originalSaddle) throw new Error("Soup burner lacks its measured two-saddle utensil shelf");
    // The existing 550 mm shelf has a second 121 mm shoe behind the first.
    // The operator transfers the stirring utensil to it after hot preparation.
    this.secondSaddle = originalSaddle.clone(true);
    this.secondSaddle.name = "stockpot service spare saddle";
    this.secondSaddle.position.addScaledVector(this.forward, 0.124);
    this.root.add(this.secondSaddle);
    this.stirrerPose = donor.park;
    this.parkingPose = poseAt(vec(donor.park.p).addScaledVector(this.forward, 0.124), rotation(donor.park));
    // The two steel feet and the hotel pan use separate patches of the original griddle plate.
    const support = plate.addScaledVector(this.forward, 0.004).addScaledVector(this.along, 1.303);
    const tool = new StockpotLadle(donor.tool, support, dock.yaw + 1.42);
    this.ladle = { tool, park: tool.park };
    this.accepted = tool.park;
    this.root.add(tool.rest, tool.mesh);
    const bowl = tool.cup;
    // A flush welded bead protrudes only 1.2 mm on the food side of the steel wall.
    this.probe.name = "soup immersed thermocouple junction";
    this.probe.position.set(0, -0.012, 0.041);
    bowl.add(this.probe, this.liquid);
    this.liquid.name = "soup in deep stockpot ladle";
    this.liquid.userData.liquid = true;
    this.liquid.visible = false;
    this.root.name = "stockpot to hotel pan transfer";
  }
  reset() {
    this.finish.reset();
    this.inlet.update();
    this.needsFinish = false;
    this.tipped = this.tippedReceived = this.tippedLost = 0;
    this.active = undefined;
    this.accepted = this.ladle.park;
    this.ladle.tool.applyPose(this.accepted);
    this.stirrerPose = this.donor.park;
    this.donor.tool.applyPose(this.stirrerPose);
    for (const p of this.parcels) {
      p.mesh.visible = false;
      this.idleDrops.push(p.mesh);
    }
    this.parcels.length = 0;
    this.lastCup = undefined;
    this.referenceKg =
      this.chargedKg =
      this.dischargedKg =
      this.backKg =
      this.lostKg =
      this.carried =
        0;
    this.submergedKg =
      this.strokes =
      this.immersion =
      this.tilt =
      this.scoopPitch =
      this.swivel =
        0;
    this.measuredC = null;
    this.sensorC = 22;
    this.emptyAtFloor = false;
    this.heelBottom = this.heelLip = null;
    this.liquid.visible = false;
  }
  private ownership(b: Batch, a: MealAssignment) {
    if (a.id !== "probe" || a.phase !== "collect") return false;
    if (!this.active) {
      this.referenceKg = b.soupKettle.contentsKg;
      this.active = { worker: a.worker, step: "take-stirrer", last: -Infinity };
      this.chooseScoop(b.soupKettle.contentsKg);
    }
    return this.active.worker === a.worker;
  }
  get controlsOriginal() {
    return Boolean(this.active);
  }
  get controlsKettle() {
    return this.finish.kettle.assembly;
  }
  ownsPhysical(name: string) {
    return this.finish.owns(name);
  }
  bindRimHardware(hardware: RimHardware) {
    this.finish.kettle.bind(hardware);
  }
  private chooseScoop(remaining: number) {
    const depth = this.surface(remaining) - this.floor();
    // Use the most nearly level cup that can immerse its low lip without taking
    // the steel bottom through the kettle. A shallow heel needs a progressively
    // smaller, tipped scoop.
    for (let i = 0; i <= 12; i++) {
      this.scoopPitch = i * 0.10;
      const q = this.orientation("dip"), cup = q.clone().multiply(this.ladle.tool.cup.quaternion);
      const low = this.ladle.tool.lowestPointFromRim(poseAt(new Vector3(), q), new Vector3()).y;
      const edge = volume.measure(new Vector3(), cup).edge.y;
      if (edge - low + 0.009 < depth) break;
    }
  }
  private floor() {
    return this.opening.fixtureFloor + 0.012;
  }
  private surface(kg: number) {
    return Math.min(
      this.opening.mouth.y,
      this.floor() + kg / (density * Math.PI * (this.opening.radius * 0.955) ** 2),
    );
  }
  private orientation(step: Step) {
    if (
      [
        "grasp",
        "lift",
        "unseat",
        "leave-rack",
        "aisle",
        "apron",
        "at-range",
        "raise",
        "beside",
        "return",
        "reseat",
        "clear",
        "done",
      ].includes(step)
    ) return rotation(this.ladle.park);
    const source = kettleSteps.includes(step);
    const sockets = { pinch_grip_R: [0, 0, 0], grip_R: [0, 0, 0] } as Pick<
      StaffFrame["sockets"],
      "pinch_grip_R" | "grip_R"
    >;
    // Pivot clear of the ingredient rests before walking to the hotel pan.
    const yaw = this.dock.yaw +
      (step === "level" || step === "unlevel" ? kettleYaw - this.swivel : source ? kettleYaw : receivingYaw);
    const result = rotation(this.ladle.tool.heldPose({ root: { yaw }, sockets }, "stir"))
      .multiply(new Quaternion().setFromAxisAngle(xAxis, this.ladle.tool.bendRad - 1.08));
    if (step === "dip" || step === "withdraw") {
      const towardCook = this.along.clone().add(this.forward).normalize();
      result.premultiply(new Quaternion().setFromAxisAngle(towardCook, this.scoopPitch));
    }
    // Tip toward the aisle. The grip swings back over the cook's side as
    // the low edge of the steel remains over the front half of the hotel.
    if (step === "pour") result.premultiply(new Quaternion().setFromAxisAngle(this.along, this.tilt));
    return result;
  }
  private target(step: Step, remaining: number) {
    const park = grip(this.ladle.park), mouth = this.opening.mouth;
    // The short cook turns the empty cup lower. The bowl's measured low
    // point still sets the minimum clearance as it crosses the rim.
    const high = Math.max(park.y + 0.130, mouth.y + 0.512) - (this.active?.preset === "p05" ? 0.070 : 0);
    if (parking(step)) {
      const p = grip(step === "take-stirrer" || step === "lift-stirrer" ? this.donor.park : this.parkingPose);
      if (step === "lift-stirrer" || step === "shift-stirrer" || step === "leave-stirrer") p.y += 0.13;
      return p;
    }
    if (step === "fold-after" || step === "rack-arrive") {
      const hand = this.stance(step).addScaledVector(this.forward, -0.26);
      hand.y = step === "fold-after" ? grip(this.donor.park).y + 0.13 : mouth.y + 0.12;
      return hand;
    }
    if (step === "rack-high") return park.addScaledVector(up, 0.14);
    if (step === "unseat") return park.addScaledVector(up, 0.28).addScaledVector(this.forward, -0.19);
    if ([
      "back", "rack-aisle", "leave-rack", "aisle", "apron", "at-range", "raise",
      "fold-pan", "cross", "pan-apron", "fold-from-pan", "back-pan", "back-range",
    ].includes(step)) {
      // Keep the grip ahead of the chest. The steel cup hangs 30 cm below it
      // and must clear the ingredient carriers before the cook crosses the line.
      const hand = this.stance(step).addScaledVector(this.forward, -0.04).addScaledVector(this.along, -0.08);
      if (["back", "rack-aisle", "leave-rack", "aisle"].includes(step)) hand.y = mouth.y + 0.16;
      else if (step === "apron" || step === "at-range") hand.y = mouth.y + 0.42;
      else if (step === "raise") hand.y = high - 0.04;
      else hand.y = mouth.y + 0.34;
      return hand;
    }
    if (["grasp", "lift", "return", "reseat", "clear", "done"].includes(step)) {
      if (step === "lift" || step === "return") park.y += 0.28;
      if (step === "clear" || step === "done") {
        park.y += 0.15;
        park.addScaledVector(this.forward, -0.18);
      }
      return park;
    }
    const q = this.orientation(step), p = poseAt(new Vector3(), q);
    const bowl = mouth.clone().addScaledVector(this.forward, 0.008).addScaledVector(this.along, 0.045);
    if ((step === "dip" || step === "withdraw") && this.scoopPitch > 0) {
      // A canted shaft needs the full bore. Move the submerged cup away
      // from the near wall while keeping the hand above its working side.
      bowl.addScaledVector(this.along, -0.060).addScaledVector(this.forward, 0.025);
    }
    if (["beside", "turn", "alongside", "out", "level", "unlevel", "turn-out"].includes(step)) {
      bowl.addScaledVector(this.along, 0.19);
    }
    if (["beside", "turn", "level", "unlevel", "turn-out"].includes(step)) {
      bowl.addScaledVector(this.forward, -0.19);
    }
    if (["level", "unlevel", "turn-out"].includes(step)) bowl.addScaledVector(this.along, 0.05);
    if (atPan(step)) {
      bowl.copy(this.pan.localToWorld(this.aperture.lip.clone())).addScaledVector(this.along, 0.073);
    }
    const low = this.ladle.tool.lowestPointFromRim(p, new Vector3());
    if (step === "dip") {
      const cup = q.clone().multiply(this.ladle.tool.cup.quaternion);
      const probeY = this.probe.position.clone().applyQuaternion(cup).y;
      const lipY = volume.measure(new Vector3(), cup).edge.y;
      const water = this.surface(remaining);
      bowl.y = Math.max(
        this.floor() + 0.0025 - low.y,
        Math.min(water - 0.019 - probeY, water - 0.004 - lipY),
      );
    } else if (["turn-out", "level", "unlevel"].includes(step)) bowl.y = mouth.y + 0.195 - low.y;
    else if (atPan(step)) bowl.y += 0.095 - low.y;
    else bowl.y = mouth.y + overRimClearance - low.y;
    const hand = this.ladle.tool.pinchForWorkPoint(bowl, p, new Vector3()).add(
      gripLocal.clone().applyQuaternion(q),
    );
    if (["beside", "turn", "alongside", "out"].includes(step)) hand.y = high;
    if (["over-kettle", "withdraw", "level-kettle"].includes(step)) hand.y = Math.max(hand.y, high - 0.075);
    return hand;
  }
  private stance(step: Step) {
    const at = this.opening.mouth.clone().addScaledVector(this.forward, -0.10)
      .addScaledVector(this.along, this.active?.preset === "p50" ? 0.32 : 0.42);
    // Wait until the cup clears the tipping rest before stepping in.
    if (this.active?.preset === "p05" && reachesAcrossRim(step)) {
      at.addScaledVector(this.along, -0.10).addScaledVector(this.forward, 0.070);
    }
    if (atPan(step)) {
      const pan = this.pan.getWorldPosition(new Vector3());
      at.addScaledVector(this.along, pan.sub(at).dot(this.along) + 0.23);
    }
    if (["fold-pan", "cross", "back-pan", "back-range"].includes(step)) {
      at.addScaledVector(this.forward, -0.28);
    }
    if (
      [
        "rack-aisle",
        "rack-arrive",
        "rack-high",
        "grasp",
        "lift",
        "unseat",
        "leave-rack",
        "aisle",
        "return",
        "reseat",
        "clear",
        "done",
      ].includes(step)
    ) {
      const rack = this.ladle.tool.rest.getWorldPosition(new Vector3());
      at.addScaledVector(this.along, rack.sub(at).dot(this.along) * (step === "aisle" ? 0.5 : 1));
    }
    if (
      ["rack-arrive", "rack-high", "grasp", "lift", "unseat", "return", "reseat", "clear", "done"].includes(
        step,
      )
    ) at.addScaledVector(this.forward, -0.13);
    if (["back", "rack-aisle", "leave-rack", "aisle", "apron"].includes(step)) {
      at.addScaledVector(this.forward, -0.53);
    }
    return at;
  }
  plan(b: Batch, a: MealAssignment, preset?: StaffFrame["preset"]): {
    key: string;
    target: Vector3;
    leftTarget?: Vector3;
    leftPinch?: boolean;
    gripFrame?: { L?: StaffHandGripFrame; R?: StaffHandGripFrame; held?: StaffHeldHandFrame };
    stancePoint: Vector3;
    gesture: "touch";
    held: boolean;
    toolId: string;
    preserveGripDuringWalk?: boolean;
    torsoYawRad?: number;
    rightElbowSwivelRad?: number;
    /** The cook's feet follow every step, however small. */
    exactStance?: boolean;
  } | null {
    if (!this.ownership(b, a)) return null;
    const h = this.active!;
    if (preset) h.preset = preset;
    if (h.step === "finish") return this.finish.plan(h.preset);
    const angular = h.step === "pour"
      ? this.tilt
      : h.step === "level" || h.step === "unlevel"
      ? this.swivel
      : null;
    return {
      key: id + "/transfer/" + h.step + "/" + this.strokes +
        (angular === null ? "" : "/" + angular.toFixed(2)),
      target: this.target(h.step, b.soupKettle.contentsKg),
      stancePoint: this.stance(h.step),
      gesture: "touch" as const,
      held: held(h.step),
      torsoYawRad: h.preset === "p05" && reachesAcrossRim(h.step) ? -35 * Math.PI / 180 : undefined,
      preserveGripDuringWalk: held(h.step) && !parking(h.step),
      toolId: parking(h.step) ? "stove-ladle-soup" : id,
    };
  }
  physical(proposals: readonly StaffMotionProposal[] = []): PhysicalProp[] {
    const rest = { id: id + "-rest", mesh: this.ladle.tool.rest, holder: null };
    const rows: PhysicalProp[] = [rest, {
      id: "stirrer-spare-saddle",
      mesh: this.secondSaddle,
      holder: null,
    }];
    const h = this.active;
    if (h) rows.push(...this.finish.physical(h.worker, proposals));
    if (h) {
      const holder = parking(h.step) && held(h.step) ? h.worker : null;
      const p = proposals.find((s) => s.staff_id === holder);
      const q = rotation(this.donor.park);
      const to = p
        ? poseAt(vec(p.sockets_to.pinch_grip_R).sub(gripLocal.clone().applyQuaternion(q)), q)
        : undefined;
      rows.push({
        id: "stove-ladle-soup",
        mesh: this.donor.tool.mesh,
        holder,
        motion: to ? { from: this.stirrerPose, to } : undefined,
      });
    }
    const holder = h && !parking(h.step) && held(h.step) ? h.worker : null;
    const p = proposals.find((s) => s.staff_id === holder);
    if (!p || !h) return [...rows, { id, mesh: this.ladle.tool.mesh, holder }];
    // The grip turns with the cook. Apply the body's heading change before
    // the wrist's own rotation, keeping gravity vertical through a corner.
    const turn = new Quaternion().setFromAxisAngle(up, p.to.yaw - p.from.yaw);
    const heading = new Quaternion().setFromAxisAngle(up, p.to.yaw - this.dock.yaw);
    const q = rotation(this.accepted).premultiply(turn)
      .rotateTowards(this.orientation(h.step).premultiply(heading), 2.7 * p.dt_s);
    const pinch = vec(p.sockets_to.pinch_grip_R).sub(gripLocal.clone().applyQuaternion(q));
    return [...rows, {
      id,
      mesh: this.ladle.tool.mesh,
      holder,
      motion: { from: this.accepted, to: poseAt(pinch, q) },
    }];
  }
  accept(name: string, pose: RigidPose) {
    if (this.finish.accept(name, pose)) return true;
    if (name === "stove-ladle-soup" && this.controlsOriginal) {
      this.stirrerPose = pose;
      this.donor.tool.applyPose(pose);
      return true;
    }
    if (name !== id || !this.active || this.active.step === "done") return false;
    this.accepted = pose;
    this.ladle.tool.applyPose(pose);
    return true;
  }
  loadFor(owner: string): { kg: number; centre: Vector3; size_m?: [number, number, number] } | null {
    if (this.active?.worker === owner && this.active.step === "finish") {
      return this.finish.load(this.referenceKg - this.chargedKg + this.backKg);
    }
    if (owner !== this.active?.worker || !held(this.active.step)) return null;
    if (parking(this.active.step)) {
      return { kg: 0.18, centre: this.donor.tool.mesh.localToWorld(new Vector3(0, 0, 0.1)) };
    }
    const rim = this.ladle.tool.socketWorld("pour_target", new Vector3());
    // Uniform-gauge steel centre from the actual triangles, with the 180 g
    // tare used by the heat balance and the current soup load in the cup.
    const centre = this.ladle.tool.mesh.localToWorld(this.ladle.tool.steelCentre.clone()).lerp(
      rim,
      this.carried / (0.18 + this.carried),
    );
    return { kg: 0.18 + this.carried, centre };
  }
  private overKettle(p: Vector3, radius: number) {
    if (this.inlet.throatClearance(p) < radius) return false;
    const entry = p.clone().setY(Math.max(p.y, this.opening.mouth.y + overRimClearance));
    return !this.inlet.lidBlocksStroke(entry, p, radius);
  }
  private handClear(f: StaffFrame, surface: number) {
    const hand = f.volumes.find((s) => s.capsule_id === "hand_R");
    if (!hand) return false;
    const a = vec(hand.p0), b = vec(hand.p1), p = new Vector3();
    const radius = hand.radius_m + a.distanceTo(b) / 32;
    for (let i = 0; i <= 16; i++) {
      p.lerpVectors(a, b, i / 16);
      const radial = Math.hypot(p.x - this.opening.mouth.x, p.z - this.opening.mouth.z);
      if (
        Math.hypot(Math.max(0, radial - this.opening.radius), Math.max(0, p.y - surface)) < radius + 0.005
      ) return false;
    }
    return true;
  }
  private release(kg: number, edge: Vector3, velocity: Vector3, tipped = false) {
    const mesh = this.idleDrops.pop() ?? new Mesh(this.stream, soupMat);
    mesh.name = tipped ? "soup crossing from tipped stockpot" : "soup crossing from ladle";
    mesh.userData.liquid = true;
    if (!mesh.parent) this.root.add(mesh);
    mesh.visible = true;
    mesh.position.copy(edge);
    const radius = Math.cbrt(3 * kg / (4 * Math.PI * density));
    mesh.scale.set(radius, radius, radius);
    this.parcels.push({
      at: edge.clone(), velocity, kg, releasedKg: kg, radius, mesh, tipped, passage: {}, pastKettle: tipped,
    });
    if (!tipped) this.carried = Math.max(0, this.carried - kg);
  }
  private fall(dt: number) {
    const panLip = this.pan.localToWorld(this.aperture.lip.clone());
    const supportY = Math.min(this.rangeDeckY, this.pan.getWorldPosition(new Vector3()).y);
    for (let i = this.parcels.length - 1; i >= 0; i--) {
      const p = this.parcels[i]!, old = p.at.clone();
      const vy = p.velocity.y;
      p.at.addScaledVector(p.velocity, dt);
      p.at.y -= gravity * dt * dt / 2;
      p.velocity.y -= gravity * dt;
      p.mesh.position.copy(p.at);
      // Stop the sweep at an actual receiving pan so a lower lid cannot catch soup through its floor.
      let end = p.at, elapsed = dt, overPan = false;
      const height = old.y - panLip.y, a = this.aperture;
      if (
        height >= 0 && p.at.y <= panLip.y && this.pan.visible &&
        up.clone().applyQuaternion(this.pan.getWorldQuaternion(new Quaternion())).y > 0.98
      ) {
        const root = Math.sqrt(vy * vy + 2 * gravity * height);
        const time = vy >= 0 ? (vy + root) / gravity : 2 * height / (root - vy);
        const crossing = new Vector3(old.x + p.velocity.x * time, panLip.y, old.z + p.velocity.z * time);
        const at = this.pan.worldToLocal(crossing.clone());
        if (Math.abs(at.x - a.lip.x) < a.hx && Math.abs(at.z - a.lip.z) < a.hz) {
          end = crossing;
          elapsed = time;
          overPan = true;
        }
      }
      // A ladle can pour back through the kettle, hit a parked lid, or miss both
      // and continue on to the hotel. Keep the unreceived fraction in flight.
      if (!p.pastKettle || this.opening.lid.visible) {
        const before = this.inlet.remaining(p.passage);
        const event = this.inlet.trace(
          p.passage, old, end, acrossX, acrossZ, p.radius, true, elapsed, p.pastKettle ? "lid-only" : "track-miss",
        );
        const remaining = this.inlet.remaining(p.passage);
        const received = event.received > 0 && before === event.received
          ? p.kg
          : Math.min(p.kg, p.releasedKg * event.received);
        const available = p.kg - received;
        const onLid = remaining === 0 ? available : Math.min(available, p.releasedKg * event.lost);
        this.backKg += received;
        this.lostKg += onLid;
        if (p.tipped) this.tippedLost += onLid;
        p.kg = available - onLid;
        p.pastKettle ||= event.finished;
        if (received + onLid > 0) p.mesh.scale.setScalar(Math.cbrt(3 * p.kg / (4 * Math.PI * density)));
      }
      if (overPan) {
        const inside = Math.min(p.kg, Math.max(0, a.capacityKg - this.dischargedKg));
        this.dischargedKg += inside;
        this.lostKg += p.kg - inside;
        if (p.tipped) {
          this.tippedReceived += inside;
          this.tippedLost += p.kg - inside;
        }
      } else if (p.at.y < supportY) {
        this.lostKg += p.kg;
        if (p.tipped) this.tippedLost += p.kg;
      } else if (p.kg > 0) continue;
      p.mesh.visible = false;
      this.idleDrops.push(p.mesh);
      this.parcels.splice(i, 1);
    }
  }
  private paintLoad() {
    const s = ladleLiquidSurface(this.carried / density);
    this.liquid.visible = this.carried > 1e-6;
    this.liquid.position.y = s.y;
    this.liquid.scale.set(s.radius, 1, s.radius);
    // Keep the observed surface horizontal while the steel cup rolls around it.
    this.liquid.quaternion.copy(this.ladle.tool.cup.getWorldQuaternion(new Quaternion()).invert());
  }
  setKettleSupport(supported: boolean | null) {
    this.finish.kettle.setRangeSupport(supported);
  }
  observe(
    b: Batch,
    a: MealAssignment,
    f: StaffFrame,
    dt: number,
    kettleSupported?: boolean,
    bilateralKettleGrip = false,
  ): SoupTransferReading | null {
    if (kettleSupported !== undefined) this.finish.kettle.setRangeSupport(kettleSupported);
    if (!this.ownership(b, a) || f.staff_id !== a.worker) return null;
    const h = this.active!;
    if (!Number.isFinite(dt) || dt <= 0 || dt > 0.25 || !Number.isFinite(f.time_s) || f.time_s <= h.last) {
      return this.snapshot();
    }
    const stepS = Math.min(dt, f.time_s - h.last);
    h.last = f.time_s;
    this.inlet.update();
    this.referenceKg = b.soupKettle.contentsKg + this.chargedKg - this.backKg;
    this.fall(stepS);
    if (h.step === "done") return this.snapshot();
    if (h.step === "finish") {
      const flow = this.finish.update(f, b.soupKettle.contentsKg, stepS, this.parcels.length, undefined, bilateralKettleGrip);
      if (flow.kg > 0) {
        this.chargedKg += flow.kg;
        this.tipped += flow.kg;
        this.release(flow.kg, flow.edge, flow.velocity, true);
      }
      if (this.finish.complete) {
        this.heelBottom = this.finish.heel.bottom;
        this.heelLip = this.finish.heel.lip;
        if (this.lostKg === 0) h.step = "done";
      }
      return this.snapshot();
    }
    const hand = vec(f.sockets.pinch_grip_R), attached = hand.distanceTo(grip(this.accepted)) < 0.022;
    if (parking(h.step) || beforePickup(h.step)) {
      const near = hand.distanceTo(this.target(h.step, b.soupKettle.contentsKg)) < 0.018;
      if (near && f.phase === "working") {
        if (h.step === "fold-after") h.step = "back";
        else if (h.step === "back") h.step = "rack-aisle";
        else if (h.step === "rack-aisle") h.step = "rack-arrive";
        else if (h.step === "rack-arrive") h.step = "rack-high";
        else if (h.step === "rack-high") h.step = "grasp";
        else if (h.step === "leave-stirrer") {
          if (hand.distanceTo(grip(this.stirrerPose)) > 0.075) h.step = "fold-after";
        } else if (
          parking(h.step) && hand.distanceTo(grip(this.stirrerPose)) < 0.020 &&
          (h.step !== "seat-stirrer" || grip(this.stirrerPose).distanceTo(grip(this.parkingPose)) < 0.006)
        ) {
          h.step = parkStages[parkStages.indexOf(h.step) + 1]!;
        }
      }
      return this.snapshot();
    }
    const working = f.phase === "working" && (attached || h.step === "clear");
    const rim = this.ladle.tool.socketWorld("pour_target", new Vector3()), q = rotation(this.accepted);
    const cup = this.ladle.tool.cup.getWorldQuaternion(new Quaternion());
    const capacity = volume.measure(rim, cup);
    // Follow this particular material point back into the preceding rigid pose.
    // Selecting a new lowest polygon corner does not move the steel sideways.
    const last = this.lastCup;
    const previousEdge = last
      ? capacity.edge.clone().sub(rim).applyQuaternion(cup.clone().invert())
        .applyQuaternion(last.orientation).add(last.rim)
      : capacity.edge;
    const velocity = capacity.edge.clone().sub(previousEdge).divideScalar(stepS);
    this.lastCup = { rim: rim.clone(), orientation: cup.clone() };
    const source = b.soupKettle, level = this.surface(source.contentsKg);
    const tip = this.probe.getWorldPosition(new Vector3());
    this.immersion = this.overKettle(tip, probeRadius) && tip.y > this.floor() ? Math.max(0, level - tip.y) : 0;
    const submerged = this.immersion >= 0.012 && source.contentsKg > 0;
    // First-order water/air response of a modeled sheathed food probe. Repeated frames use no elapsed time.
    this.sensorC += ((submerged ? source.temperatureC : 22) - this.sensorC) *
      -Math.expm1(-stepS / (submerged ? 2 : 18));
    if (
      working && submerged && this.handClear(f, level) &&
      (this.measuredC === null || this.sensorC > this.measuredC)
    ) this.measuredC = this.sensorC;
    if (this.carried > capacity.kg + 1e-9) {
      // Liquid escapes the actual low edge whenever roll leaves insufficient cup volume.
      // A 32 mm effective weir limits discharge. The finite stream falls under gravity.
      const excess = this.carried - capacity.kg;
      const head = Math.cbrt(excess / density);
      const flow = 0.67 * (2 / 3) * 0.032 * Math.sqrt(2 * gravity) * head ** 1.5 * density;
      this.release(Math.min(excess, flow * stepS), capacity.edge, velocity);
    }
    this.paintLoad();
    if (!working) return this.snapshot();
    const goal = this.target(h.step, source.contentsKg);
    const distance = hand.distanceTo(goal), atTarget = distance <= 0.019;
    const aligned = q.angleTo(this.orientation(h.step)) < 0.035;
    const low = this.ladle.tool.lowestPointFromRim(this.accepted, new Vector3()).add(rim);
    if (h.step === "dip") {
      if (!this.overKettle(rim, 0.052) || !this.handClear(f, level) || low.y < this.floor() - 0.001) {
        return this.snapshot();
      }
      const immersion = level - capacity.edge.y;
      const available = immersion > 0.0005
        ? Math.min(source.contentsKg, volume.measure(rim, cup, level).kg)
        : 0;
      if (available > this.submergedKg) {
        // Inflow through the immersed mouth has a finite head and effective
        // opening. Ladling cannot empty a deep kettle in one contact frame.
        const area = 3 * 0.0498 ** 2;
        const opening = Math.min(1, immersion / 0.012);
        const flow = 0.55 * area * opening * Math.sqrt(2 * gravity * immersion) * density;
        this.submergedKg = Math.min(available, this.submergedKg + flow * stepS);
      }
      if (!atTarget || !aligned || this.measuredC === null || this.measuredC < hotC) return this.snapshot();
      if (this.submergedKg > 1e-5 && this.submergedKg + 1e-5 >= available) h.step = "withdraw";
      // A measured empty sweep at the catalog bottom leaves genuine unrecoverable liquid.
      else if (
        this.scoopPitch >= 1.2 - 1e-8 && low.y >= this.floor() - 0.0005 &&
        low.y <= this.floor() + 0.0045 && capacity.edge.y >= level - 0.0005
      ) {
        this.emptyAtFloor = true;
        this.heelBottom = low.y - this.floor();
        this.heelLip = capacity.edge.y - level;
        h.step = "withdraw";
      }
      return this.snapshot();
    }
    if (
      h.step === "withdraw" && this.submergedKg > 0 && capacity.edge.y > level && this.overKettle(rim, 0.052)
    ) {
      const kg = Math.min(source.contentsKg, this.submergedKg, capacity.kg);
      this.chargedKg += kg;
      this.carried += kg;
      this.submergedKg = 0;
      if (kg > 0) this.strokes++;
      this.paintLoad();
    }
    if (!atTarget || !aligned) return this.snapshot();
    switch (h.step) {
      case "grasp":
        h.step = "lift";
        break;
      case "lift":
        h.step = "unseat";
        break;
      case "unseat":
        h.step = "leave-rack";
        break;
      case "leave-rack":
        h.step = "aisle";
        break;
      case "aisle":
        h.step = "apron";
        break;
      case "apron":
        h.step = "at-range";
        break;
      case "at-range":
        h.step = "raise";
        break;
      case "raise":
        h.step = "beside";
        break;
      case "beside":
        h.step = "turn";
        break;
      case "turn":
        h.step = "alongside";
        break;
      case "alongside":
        h.step = "over-kettle";
        break;
      case "over-kettle":
        h.step = "dip";
        break;
      case "withdraw":
        if (low.y > this.opening.mouth.y + 0.022 && (this.carried > 0 || this.emptyAtFloor)) {
          h.step = "level-kettle";
        }
        break;
      case "level-kettle":
        h.step = "out";
        break;
      case "out":
        h.step = "turn-out";
        break;
      case "turn-out":
        this.swivel = 0.13;
        h.step = "level";
        break;
      case "level":
        if (this.swivel >= kettleYaw - receivingYaw) h.step = this.emptyAtFloor ? "return" : "fold-pan";
        else this.swivel = Math.min(kettleYaw - receivingYaw, this.swivel + 0.13);
        break;
      case "fold-pan":
        h.step = "cross";
        break;
      case "cross":
        h.step = "pan-apron";
        break;
      case "pan-apron":
        h.step = "over-pan";
        break;
      case "over-pan":
        this.tilt = 0.12;
        h.step = "pour";
        break;
      case "pour":
        if (this.carried < 1e-8 && !this.parcels.length) h.step = "right";
        else this.tilt = Math.min(1.95, this.tilt + 0.12);
        break;
      case "right":
        this.chooseScoop(source.contentsKg);
        this.needsFinish = this.scoopPitch > 0 && Boolean(this.finish.kettle.bindings);
        h.step = "fold-from-pan";
        break;
      case "fold-from-pan":
        h.step = "back-pan";
        break;
      case "back-pan":
        h.step = this.needsFinish ? "return" : "back-range";
        break;
      case "back-range":
        h.step = "unlevel";
        break;
      case "unlevel":
        if (this.swivel <= 0) {
          this.chooseScoop(source.contentsKg);
          h.step = "beside";
        } else this.swivel = Math.max(0, this.swivel - 0.13);
        break;
      case "return":
        h.step = "reseat";
        break;
      case "reseat":
        if (grip(this.accepted).distanceTo(grip(this.ladle.park)) < 0.006) h.step = "clear";
        break;
      case "clear":
        if (hand.distanceTo(grip(this.accepted)) > 0.075 && this.dischargedKg > 0) {
          h.step = this.needsFinish ? "finish" : "done";
        }
        break;
    }
    return this.snapshot();
  }
  snapshot(): SoupTransferReading {
    return {
      ...this.finish.motion,
      kettleOnRing: this.finish.kettle.onRing,
      tippedKg: this.tipped,
      tippedDepositedKg: this.tippedReceived,
      tippedSpilledKg: this.tippedLost,
      tippedAirborneKg: this.parcels.reduce((s, p) => s + (p.tipped ? p.kg : 0), 0),
      phase: this.active?.step ?? "idle",
      strokes: this.strokes,
      scoopedKg: this.chargedKg,
      depositedKg: this.dischargedKg,
      returnedKg: this.backKg,
      spilledKg: this.lostKg,
      carriedKg: this.carried,
      airborneKg: this.parcels.reduce((s, p) => s + p.kg, 0),
      remainingKg: this.referenceKg - this.chargedKg + this.backKg,
      probeC: this.measuredC,
      tipImmersionM: this.immersion,
      heelBottomClearanceM: this.heelBottom,
      heelLipAboveLiquidM: this.heelLip,
      complete: this.active?.step === "done",
    };
  }
}
