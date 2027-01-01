import { Box3, Matrix4, Object3D, Quaternion, Vector3 } from "three";
import {
  CARRY_CHEST_CLEARANCE_M,
  CHEST_CARRY_RIGHT_M,
  HEAVY_DUAL_HAND_THRESHOLD_KG,
  KitchenStaffCrew,
  cookLocalToWorld,
  worldToCookLocal,
  parseStaffManifest,
  STAFF_FACING_WALK_MAX_M,
  type StaffFrame,
  type StaffGesture,
  type StaffMotionProposal,
  type StaffRigManifest,
} from "./kitchen_staff";
import type { KitchenStaffView } from "./staff_rig";
import { KitchenCadFleet } from "./body_mesh";
import { SPOT_ARM_SHOULDER } from "../figures/quad-arm";
import { BIPED_PLACEMENT_RESOLUTION_M, CommissaryFleetController, type FleetPacket, type KitchenAabb, type Vec3 } from "./lie_fleet";
import { ARCHETYPE_CATALOG } from "./frankensim_physics";
import { KitchenAppliances } from "./appliances";
import { initKitchenWasm } from "./badas_edge";
import {
  type FixtureRow,
  type FloorPoint,
  KitchenMealService,
  hasPrepHandoff,
  mealCrews,
  minestroneIngredients,
  type MealAssignment,
  type MealCrew,
  type MealDock,
  type MealMenu,
  type MealStart,
  type MealStations,
  mealStations,
  type MealWorker,
} from "./meal_service";
import { type KitchenMeasurements, loadKitchenMeasurements } from "./meal_thermal";
import { backOutWithLoad, clearDockTurn, clearLadleExit, COOK_SWING_CLEARANCE_M, dockedChassisFootprint, KitchenWalkMap, loadedAisleEntry, loadedRangeExit, observationStationRoute, rangeTurnApron, robotDockApron, servingPassAisles, trafficChassisFootprint } from "./meal_navigation";
import { fittedRangeDeparture, type FittedCookware } from "./range_withdrawal";
import { clearCabinetDoor, loadedCabinetBackstep } from "./meal_warmer";
import {
  convexHull,
  hullDistance,
  MealTraffic,
  SEPARATION_DOCK_M,
  solidsFootprint,
  staffTrafficAgent,
  type TrafficActivity,
  type TrafficAgent,
  trafficBlockers,
  trafficDispatch,
} from "./meal_traffic";
import { fittedStaffRetreatClear, refreshSyncedFleet, ServiceContacts } from "./meal_contacts";
import { handModel } from "./staff_hand_contacts";
import { fixedControlFor, GRASP_SURFACE_TOLERANCE_M, isCookPinchTray } from "./meal_grasp_contacts";
import { kitchenFromThree, kitchenLocalPoseFromThreeMatrix, type AgentResolution, type ContactPoint, type SpatialContactWorld } from "./spatial_contacts";
import { coldPickupStance } from "./cold_room_walls";
import { vegetablePourStance, type PourWrenchContext, type VegetableTransfer } from "./meal_pour";
import type { GraspCapacityLimits } from "./pour_wrench";
import type { ProduceFreeCarryStepInput } from "./produce_carry";
import { MealProps } from "./meal_props";
import { raisedBailDiameterM } from "./meal_side_finish";
import {
  combiBroadsideApron,
  combiCaddyApron,
  combiCookExit,
  combiDeliveryRoute,
  combiDepartureRoute,
  combiPanApron,
  combiPanEntry,
  squareCaddyInsertionM,
  combiRackPassage,
  combiServiceExit,
  combiTransitPinchM,
  type WarmerApproach,
  warmerShelfApproach,
  warmerTransitClearanceM,
} from "./meal_combi";
import { ServicePanel } from "./meal_panel";
import { HANDLE_TOLERANCE_M, type WorkGripOptions, type WorkGripSnapshot, workToolForArchetype } from "./work_grip";

interface WorkcellOptions {
  scene: Object3D;
  contacts: ServiceContacts;
  manifest: { fixtures: FixtureRow[] };
  controller: CommissaryFleetController;
  cadFleet: KitchenCadFleet;
  clockHeld?: () => boolean;
  /** Cooks keep their path past robots (`MealTrafficOptions.cooksKeepPath`). */
  cooksKeepPath?: boolean;
  /** Body size for the prep cook. The line cook keeps the P95 rig. */
  prepPreset?: StaffFrame["preset"];
  /** True to load detailed textured MakeHuman staff skins; false uses the lightweight manifest chef GLBs. */
  detailedStaff?: boolean;
  onRosterChange?: (crew: MealCrew) => void;
  onShowPass?: (dock: MealStations["pass"]) => void;
  onShowStation?: (dock: MealStations["pass"]) => void;
}
interface Withdrawal {
  job: string;
  source: keyof MealStations;
  stance: FloorPoint;
  yaw: number;
  liftAttitude?: Quaternion;
  loadUpInWrist?: Vector3;
  liftGrip?: WorkGripSnapshot;
  liftHeight?: number;
  steps: Vector3[];
  index: number;
  exit?: FloorPoint;
  tuckTarget?: Vector3;
  tuckLeft?: Vector3;
  opening?: boolean;
  upright?: "straightening" | "done";
  straightenedS?: number;
  sinkCorner?: FloorPoint;
  sinkTurnedMid?: boolean;
  sinkLowered?: boolean;
  sinkExitStance?: SinkStance;
  blockedSince?: number;
  retryAfter?: number;
  deliveryYaw?: number;
  warmerApproach?: WarmerApproach;
  placingOnPass?: boolean;
  dryWaistUp?: boolean;
  dryLifted?: boolean;
  dryAligned?: boolean;
  boardDocked?: boolean;
  drainboardStance?: SinkStance;
  cleared: boolean;
}
// The biped begins rising 0.4 s after the last step. A pause at walking
// height is shorter than this window even at the coarser service clock.
const drainboardSettleS = .45;
/** How fast Optimus straightens its waist under a held load [rad/s], and the longest it takes over it [s]. */
const straightenRadS = .35;
const straightenMaxS = 4;

/** `grip` with the waist turned `turn` [rad] towards upright and the loaded arm's shoulder (its joint 0) or elbow (its
 * joint 3) turned back by as much, which leaves the load's tilt as it was. */
function straightened(grip: WorkGripSnapshot, turn: number, joint: 0 | 3): WorkGripSnapshot {
  const angles = grip.angles.map((arm, hand) => hand === grip.hand ? arm.map((v, i) => i === joint ? v - turn : v) : arm);
  return {...grip, angles, waistPitch: (grip.waistPitch ?? 0) + turn};
}
/** One target of the loaded walk clear of the drainboard [m]. A biped is asked for 0.9 1/s times the distance left, and the
 * tray held its centre of mass 6 to 9 cm ahead of its feet: with 0.16 m between targets it set off at 0.18 m/s from rest,
 * tipped onto its toes, caught itself with strides of 12, 21 and 30 cm and fell on the wet floor. Even from the trailing edge
 * of the 55 mm arrival band it stays within BIPED_STANCE_KEEP_M (0.105 + 0.055 = 0.16 m < 0.25 m). At 0.12 m it lost its
 * even step, ran on 20 cm and took longer. The way is divided evenly: its last 4 cm cost a stop of their own. */
const DRAINBOARD_STANCE_STEP_M = .105;
export function nextDrainboardStepM(advancedM: number, sweepRadiusM: number): number {
  return Math.min(sweepRadiusM, advancedM + sweepRadiusM / Math.ceil(sweepRadiusM / DRAINBOARD_STANCE_STEP_M));
}
// control.rs dock_off holds planted feet within 20 mm while an arm works.
const sinkStanceToleranceM = .020;
const rinseApproachM = .22;
const rinseHoverM = .13;
const precisionDockM = .008;
/** Where the arm-dog works from. With its arm at work the world's controller steps its feet again only from 10 mm off
 * (`control.rs`), so a tighter dock leaves a gap in which nobody moves: held to 8 mm at the cooler, it stood 9.2 mm off
 * for the rest of a live shift, the crew waiting for the vegetables. */
const armDogDockM = .012;
/** How far a refused last stride can carry a biped's pelvis past its accepted pose [m]. */
const refusedStrideM = .05;
const walkInLeaves = {
  cooler: "fx_walkin_cooler_14x16_cam_door",
  freezer: "fx_walkin_freezer_10x14_cam_door",
} as const;
const walkIns = ["cooler", "freezer"] as const;
const armLinkPattern = /shoulder|upper[._]arm|elbow|forearm|wrist|hand|finger|index|middle|ring|pinky|thumb|gripper|jaw/i;
const isArmLink = (link?: string) => Boolean(link && armLinkPattern.test(link));
const legLinkPattern = /(?:^|[._])(?:hip|thigh|knee|shin|shank|ankle|foot|toe)(?:[._]|$)/i;
const isArmLegPair = (a?: string, b?: string) =>
  (isArmLink(a) && Boolean(b && legLinkPattern.test(b))) ||
  (isArmLink(b) && Boolean(a && legLinkPattern.test(a)));
/** Optimus's chest turn over the drainboard, toward the hand holding the produce tray [rad]. */
const SINK_CHEST_TURN = .20;
interface SinkStance { height: number; stableS: number; recenter?: boolean }
function observeSinkStance(previous: SinkStance | undefined, height: number, dt: number): SinkStance {
  const stableS = previous && Math.abs(height - previous.height) <= .005 * dt ? previous.stableS + dt : 0;
  return { height, stableS };
}
const gestures: Record<string, StaffGesture> = {
  knife: "chop",
  wash: "touch",
  "pasta-in": "stir",
  broth: "stir",
  "beans-in": "stir",
  "broccoli-finish": "stir",
  serve: "ladle",
  "broccoli-serve": "ladle",
  "lemon-wash": "wash",
};
// In the bean tray's local frame, this line clears the outboard weld through the opening in the glove.
const beanHandleOut = new Vector3(.40,.21,.89);
function chefRoster(prepPreset: StaffFrame["preset"] = "p50") {
  return [
    { id: "chef-prep", preset: prepPreset, x: 3.88, y: 13.05, yaw: 0 },
    { id: "chef-line", preset: "p95", x: 13.82, y: 9.78, yaw: 0 },
  ] as const;
}
/** The upper 18 mm bar leaves the knuckles clear of the drainboard during placement and retrieval. */
function takesRaisedCaddyBail(archetype: string | undefined, a: MealAssignment | undefined) {
  return archetype === "optimus" && (a?.id === "lemon-wash" || a?.id === "lemon-dressing");
}

function staffFootprint(cook: StaffFrame): KitchenAabb {
  const box: KitchenAabb = { id: cook.staff_id, min_m: [Infinity, Infinity, 0], max_m: [-Infinity, -Infinity, 2] };
  for (const volume of cook.volumes) {
    for (const i of [0, 1] as const) {
      box.min_m[i] = Math.min(box.min_m[i], volume.p0[i] - volume.radius_m, volume.p1[i] - volume.radius_m);
      box.max_m[i] = Math.max(box.max_m[i], volume.p0[i] + volume.radius_m, volume.p1[i] + volume.radius_m);
    }
  }
  return box;
}
function atSoupPot(a: MealAssignment | undefined) {
  return a?.id === "load-veg" && a.phase === "deliver";
}
function isBilateralProduce(a: MealAssignment | undefined) {
  return a?.id === "load-veg" || a?.id === "return-veg-tray";
}
/** How high the arm-dog raises a load it walks with in FrankenSim's world [m]. There its body rides at 0.36-0.37 m,
 * 8 cm lower than it stands at the shelf, and at 0.36 m out its arm ends 0.95 m above it. Raised to 1.35 m, the vegetable
 * tray was out of the arm's reach from the first steps on: the arm froze there and never lowered it into the sink. */
const DOG_CARRY_MAX_M = 1.25;
/** How far from the middle of the vegetable tray the arm-dog stands in FrankenSim's world to lift and to set it down [m].
 * At 0.81 m, where its other loads are taken, the tray's 2.2 kg held its shoulder at its 30 N·m limit from the first
 * moment of the lift, the arm sank and the tray stayed against its shelf; at 0.66 m its hand strikes the tray as it
 * reaches in. */
const DOG_TRAY_REACH_M = .70;
/** A robot that has lain on the floor this long without a break counts as down, and the crew takes over its job [s]. */
const DOWN_AFTER_S = 5;
/** How far the crew keeps off the drawn body of a robot that lies on the floor [m]. The drawn arm trails the physical
 * one, whose hand has lain 7 cm outside the drawing's outline. */
const LYING_MARGIN_M = .1;
const PRODUCE_CARRY_WALK_ACCEL_M_S2 = 0.50;
// Physically bounded stop-step deceleration for a 3.3 kg tray suspended ~99 mm below two
// 17.5 mm pinch knobs: stays well below the static+dynamic friction-couple ceiling.
const PRODUCE_CARRY_HOLD_BRAKE_M_S2 = 0.70;
const PRODUCE_CARRY_YAW_RATE_RAD_S = 0.50;
const PRODUCE_CARRY_YAW_ACCEL_RAD_S2 = 0.75;
const PRODUCE_CARRY_HAND_ACCEL_M_S2 = 0.75;
/** Physiological 20 deg wrist flexion during bilateral produce carry keeps both thumbs 2-3 mm clear of the welded knob stems across P05/P50/P95. */
const PRODUCE_CARRY_WRIST_FLEX_RAD = 0.35;
function bilateralProduceGripFrame(wristFlexRad: number, leftSwivel?: number): Parameters<KitchenStaffCrew["dispatch"]>[0]["grip_frame"] {
  if (wristFlexRad === 0 && leftSwivel === undefined) return undefined;
  return {
    ...(wristFlexRad !== 0 || leftSwivel !== undefined
      ? { L: { ...(wristFlexRad !== 0 ? { wrist_flex_rad: wristFlexRad } : {}), ...(leftSwivel !== undefined ? { elbow_swivel_rad: leftSwivel } : {}) } }
      : {}),
    ...(wristFlexRad !== 0 ? { R: { wrist_flex_rad: wristFlexRad } } : {}),
  };
}
function bilateralProduceWristFlex(preset: StaffFrame["preset"] | undefined, assignment: MealAssignment | undefined, atHighSoup = false) {
  if (preset === "p95" && assignment?.id === "load-veg") return PRODUCE_CARRY_WRIST_FLEX_RAD;
  if (preset === "p05" && atHighSoup) return PRODUCE_CARRY_WRIST_FLEX_RAD;
  return 0;
}
const bilateralCarryOutR = new Vector3(-0.22, 0.28, 0.94);
const bilateralCarryOutL = new Vector3(-0.22, 0.28, -0.94);

/** Distinguish a shoe caught by the side or underside of steel from a sole resting on its support. */
export function shoeBlockedByFixture(step: Pick<AgentResolution, "id" | "fraction" | "contacts"> | undefined) {
  return Boolean(step && step.fraction < .98 && step.contacts.some(contact => {
    const shoe = contact.b.fixture ? contact.a : contact.a.fixture ? contact.b : undefined;
    const up = contact.b.fixture ? contact.normal[2] : -contact.normal[2];
    return !contact.compliant && shoe?.agent === step.id && (shoe.link === "foot_L" || shoe.link === "foot_R") && up < .7;
  }));
}

function chestReach(root: StaffFrame["root"], volumes: StaffFrame["volumes"], grip: Vec3, footprint: FloorPoint[]) {
  const c = Math.cos(root.yaw), s = Math.sin(root.yaw);
  const forward = (x: number, y: number) => (x - root.x) * c + (y - root.y) * s;
  const pinch = forward(grip[0], grip[1]);
  const rear = Math.min(...footprint.map(([x, y]) => forward(x, y)));
  const front = Math.max(...volumes.filter(v => v.part === "torso").map(v =>
    Math.max(forward(v.p0[0], v.p0[1]), forward(v.p1[0], v.p1[1])) + v.radius_m));
  return {forward, pinch, rear, front};
}

/** Forward reach of a side-held vessel, using its accepted footprint and the posed torso capsules. */
export function sideGripCarry(person: StaffFrame, footprint: FloorPoint[], center: Vec3) {
  const {forward, pinch, rear, front} = chestReach(person.root, person.volumes, person.sockets.pinch_grip_R, footprint);
  return {pinch_ahead_m: front + pinch - rear + CARRY_CHEST_CLEARANCE_M,
    center_from_pinch_m: forward(center[0], center[1]) - pinch};
}

/** Prove that the withdrawing robot and anything it carries are across a separating floor axis
 * from both the surveyed fixture and the space a worker needs to stand and reach its pickup. */
export function clearOfPickupStation(world: SpatialContactWorld, accepted: AgentResolution,
  station: MealDock, fixture: KitchenAabb | undefined, dock: FloorPoint | undefined,
  operator: {halfX: number; halfY: number}, withdrawalM: number): boolean {
  if (!fixture || !dock) return false;
  const occupied: FloorPoint[] = [];
  for (const id of [accepted.id, ...Object.keys(accepted.carried)]) {
    const pose = world.committedPose(id);
    if (!pose) return false;
    const solids = world.agentSolids(id);
    if (!solids.length || solids.some(s => !pose.links[s.link])) return false;
    const footprint = solidsFootprint(solids.map(s => ({shape: s.solid, pose: pose.links[s.link]!})));
    occupied.push(...footprint);
  }
  if (!occupied.length) return false;
  for (const axis of [0, 1] as const) {
    const radius = axis === 0 ? operator.halfX : operator.halfY;
    const front = Math.min(station.approach[axis], dock[axis]) - radius;
    const back = Math.max(station.approach[axis], dock[axis]) + radius;
    const min = Math.min(fixture.min_m[axis], station.work[axis], front) - withdrawalM;
    const max = Math.max(fixture.max_m[axis], station.work[axis], back) + withdrawalM;
    if (occupied.every(p => p[axis] < min) || occupied.every(p => p[axis] > max)) return true;
  }
  return false;
}

async function loadMealStaff(options: WorkcellOptions) {
  const [rigs, { KitchenStaffView }] = await Promise.all([
    fetch("/kitchen/staff/staff_rig_manifest.json").then(async (r) => {
      if (!r.ok) throw new Error("Kitchen staff rig manifest unavailable");
      return parseStaffManifest(await r.json());
    }),
    import("./staff_rig"),
  ]);
  const presets = chefRoster(options.prepPreset).map((c) => c.preset);
  const view = options.detailedStaff === false
    ? await KitchenStaffView.loadLight(rigs, presets)
    : await KitchenStaffView.load(rigs, presets);
  return {rigs, view};
}

export async function createMealWorkcell(options: WorkcellOptions) {
  const stations = mealStations(options.manifest.fixtures);
  const [{rigs, view}, measurements, props, physics] = await Promise.all([
    loadMealStaff(options),
    loadKitchenMeasurements(),
    MealProps.load(stations),
    initKitchenWasm(),
  ]);
  try {
    if (!physics?.kitchen_door_exchange) throw new Error("FrankenSim appliance doorway solver is unavailable");
    return new MealWorkcell(options, stations, rigs, measurements, props, view, true);
  } catch (error) {
    measurements.disposeRange?.();
    throw error;
  }
}

export class MealWorkcell {
  private batch: KitchenMealService | null = null;
  private crew: KitchenStaffCrew;
  private people: StaffFrame[] = [];
  get acceptedStaff(): readonly StaffFrame[] { return this.people; }
  private pending: StaffMotionProposal[] = [];
  private blockedProduceLinks = new Map<string, string>();
  private routes = new Map<string, string>();
  private manualDispatches = new Set<string>();
  private docks = new Map<string, FloorPoint>();
  private acceptedTool = new Map<string, Vector3>();
  private waiting = new Map<string, FloorPoint>();
  private boardParkingTurns = new Map<string, {corner: FloorPoint; bay: FloorPoint}>();
  private yieldBays = new Map<string, FloorPoint>();
  private ready = new Map<string, boolean>();
  private blockedPickups = new Map<string, {
    job: string; fixture: string; seconds: number; padSeconds?: number; hand: Vector3; base: FloorPoint; selfStop?: string; unopposedPad?: boolean;
    missedDock?: boolean; kinematic?: boolean; minResidualM?: number;
  }>();
  private claimedTarget = new Map<string, Vector3>();
  private handStages = new Map<
    string,
    { key: string; step: number; implement?: string; closing?: boolean; leftApproach?: Vector3; leftPinch?: boolean; shellRolls?: number;
      ladleStance?: FloorPoint; rinseStance?: SinkStance; rinseAnchor?: Vector3; sinkRetry?: boolean; settleAtCap?: boolean }
  >();
  private staffAprons = new Map<string, {
    task: string; at: FloorPoint; facing: number; aligned: boolean; emptyHandExit?: {x: number; y: number; yaw: number};
  }>();
  private intermediate = new Map<string, Vector3>();
  private commandSeq = 0;
  private heatOnlyS = 0;
  private prepExit?: FloorPoint;
  private contactTicks = 0;
  private lastPanel: MealWorker[] = [];
  private walkMap: KitchenWalkMap;
  private passAisles?: ReturnType<typeof servingPassAisles>;
  private transitMaps = new Map<MealWorker["role"], KitchenWalkMap>();
  private tallCookAisles?: KitchenWalkMap;
  private traffic?: MealTraffic;
  private trafficSeconds = 0;
  private givingWay = new Set<string>();
  private contacts: ServiceContacts;
  private readonly releaseBoardContact: () => void;
  private panel?: ServicePanel;
  private at = new Vector3();
  private readonly toolAttitude = new Quaternion();
  private producePinch?: {worker: string; hand: number; inTray: Quaternion};
  /** How long each robot has lain on the floor without a break [s]. */
  private readonly fallenS = new Map<string, number>();
  /** Robots on the floor that somebody found no way round: the crew passes them without the usual margin. */
  private readonly passedClose = new Set<string>();
  private readonly outlines = new Map<string, {atS: number; points: FloorPoint[]}>();
  private produceExit?: {worker: string; attitude: Quaternion; pitch?: number; cap?: Vector3; retreat?: Vector3};
  private blade = { belly: new Vector3(), heel: new Vector3(), tip: new Vector3() };
  private cuttingWorker?: string;
  private vegetableTransfer?: VegetableTransfer & { phase: string };
  private produceCarryRefusedThisTick = false;
  private produceCarryCapacity?: Partial<GraspCapacityLimits>;
  private latestStaffProposals: readonly StaffMotionProposal[] = [];
  private carryLocal = new Map<string, Vector3>();
  private loadedAisles = new Map<string, {
    radius: number; maps: KitchenWalkMap[]; cookware: KitchenAabb[];
    bend?: {corner: FloorPoint; next: FloorPoint; points: FloorPoint[]};
  }>();
  private withdrawals = new Map<string, Withdrawal>();
  private releasing = new Map<
    string,
    {
      job: MealAssignment["id"];
      station: MealAssignment["station"];
      object: string;
      unheld?: boolean;
      stance: FloorPoint;
      yaw: number;
      target?: Vector3;
      exit?: FloorPoint;
      retreatLocal?: Vector3;
      fellOnExit?: boolean;
      cookwareCheckAt?: number;
      parking?: {corner: FloorPoint; bay: FloorPoint; turnRadius: number};
      rackPassage?: [FloorPoint, FloorPoint];
      clearOfStation?: boolean;
      blockedByOwnArm?: boolean;
      blockedOnVessel?: boolean;
      /** Height in the room [m] the empty hand keeps while the robot steps back from the vessel. */
      exitHandHeightM?: number;
      armBodyClear?:{ origin: Vector3; normal: Vector3; deadlineS: number };
      unopposedPad?: boolean;
      clearFinger?: Vector3;
      leftTarget?: Vector3;
      leftPinch?: boolean;
      openElapsedS?: number;
      retractTarget?: Vector3;
      retractLeftTarget?: Vector3;
      wristAtRelease?: Quaternion;
      liftingOffCuff?: boolean;
      liftingOffTray?: boolean;
      liftingPastEnd?: boolean;
      cuffHeight?: number;
      waistPitch?: number;
    }
  >();
  private stepSeconds = 1 / 30;
  constructor(
    private options: WorkcellOptions,
    private stations: MealStations,
    private rigs: StaffRigManifest,
    private lab: KitchenMeasurements,
    private props: MealProps,
    private staff?: KitchenStaffView,
    private readonly ownsLab = false,
  ) {
    this.crew = new KitchenStaffCrew(rigs);
    this.contacts = options.contacts;
    this.releaseBoardContact = this.contacts.world.allowSurfaceContact(
      {agent: "produce", shape: props.produceBaseShape},
      {fixture: "fx_" + stations.board.fixture.replaceAll("-", "_")},
    );
    this.props.soupAdditions.connectBearings(this.contacts.world);
    const m = options.controller.map;
    this.walkMap = new KitchenWalkMap(m.room_width_m, m.room_depth_m, m.static_aabbs, 0.30, 1.85);
    if (typeof document !== "undefined") {
      this.panel = new ServicePanel(
        (mode, menu, startAt) => this.start(mode, menu, startAt),
        () => this.advanceCooking(),
        () => this.options.onShowPass?.(this.stations.pass),
        (id) => this.options.onShowStation?.(this.stations[id]),
        () => this.props.soupAdditions.snapshot().firstWater,
        () => this.contacts.applianceHeat(),
        id => this.trayGripFor(id),
        () => this.vegetableTransfer?.wrench,
      );
    }
    options.scene.add(props.root);
    const sink = options.scene.getObjectByName("fx_" + stations.sink.fixture.replaceAll("-", "_"));
    if (sink) props.rinse.fitSink(sink);
    if (staff) options.scene.add(staff.group);
    props.root.visible = false;
    if (staff) staff.group.visible = false;
    this.panel?.update(null, [], false, 0, true);
  }
  start(mode: MealCrew, menu: MealMenu = "minestrone", opening: KitchenMealService | MealStart = "storage") {
    const initialBatch = typeof opening === "string" ? undefined : opening;
    if (initialBatch && (initialBatch.mode !== mode || initialBatch.menu !== menu)) {
      throw new Error("Prepared inventory must match the selected crew and menu");
    }
    const receiving = this.options.controller.map.waypoints.find(w => w.node === "receiving_dock_entry");
    if (hasPrepHandoff(mode) && (initialBatch?.startAt ?? opening) === "storage" && !receiving) {
      throw new Error("The prep handoff needs a receiving-door waypoint");
    }
    this.options.controller.setMotionAcceptance(null);
    for (const id of this.options.cadFleet.visuals.keys()) {
      this.options.cadFleet.setWorkTarget(id, null);
      this.options.cadFleet.observeWorkContacts(id, []);
    }
    this.acceptedTool.clear();
    const crew = mealCrews[mode];
    this.options.controller.startServiceShift(crew.fleet === "none" ? "human" : "hybrid");
    if (crew.fleet === "mobile") {
      const {approach: [x, y], yaw} = this.stations.pasta;
      const position: Vec3 = [x - .90 * Math.cos(yaw) - .06 * Math.sin(yaw), y - .90 * Math.sin(yaw) + .06 * Math.cos(yaw), 0];
      this.options.controller.removeRobot("g1-01");
      const id = this.options.controller.addRobot("mobile-manipulator", "mobile-manip-01", {position, yaw});
      for (const r of [...this.options.controller.robots]) if (r.id !== id) this.options.controller.removeRobot(r.id);
    }
    if (crew.fleet === "pair" || crew.fleet === "dog") this.options.controller.removeRobot("g1-01");
    if (crew.fleet === "dog") this.options.controller.removeRobot("optimus-01");
    if (crew.fleet === "valves") {
      this.options.controller.removeRobot("optimus-01");
      this.options.controller.removeRobot("quad-arm-01");
    }
    if (this.batch && this.batch !== initialBatch) {
      this.batch.cutting.dispose();
      this.batch.appliances?.dispose();
      this.batch.appliances = undefined;
    }
    this.cuttingWorker = undefined;
    this.vegetableTransfer = undefined;
    this.produceCarryRefusedThisTick = false;
    this.producePinch = undefined;
    this.produceExit = undefined;
    this.contacts.reset();
    this.props.reset();
    this.blockedProduceLinks.clear();
    this.options.onRosterChange?.(mode);
    this.carryLocal.clear();
    this.loadedAisles.clear();
    this.givingWay.clear();
    this.withdrawals.clear();
    this.releasing.clear();
    this.fallenS.clear();
    this.passedClose.clear();
    this.outlines.clear();
    this.blockedPickups.clear();
    this.crew = new KitchenStaffCrew(this.rigs);
    this.batch = typeof opening === "string" ? new KitchenMealService(this.stations, this.lab, mode, menu, opening) : opening;
    if (Object.values(this.contacts.applianceDoors()).every((angle) => angle !== null)) {
      this.batch.appliances ??= new KitchenAppliances(this.lab, () => this.contacts.applianceDoors());
    }
    this.pending = [];
    this.lastPanel = [];
    this.routes.clear();
    this.manualDispatches.clear();
    this.docks.clear();
    this.ready.clear();
    this.claimedTarget.clear();
    this.handStages.clear();
    this.staffAprons.clear();
    this.intermediate.clear();
    this.heatOnlyS = 0;
    this.prepExit = receiving && [receiving.pos_m[0], receiving.pos_m[1]];
    this.contactTicks = 0;
    this.waiting.clear();
    this.boardParkingTurns.clear();
    this.yieldBays.clear();
    for (const r of this.options.controller.robots) {
      // Park beside speed rack 7, clear of the tray carrier's turn onto the hot line.
      const ovenBay = r.archetype_id === "mobile-manipulator" &&
        this.options.controller.map.waypoints.find(w => w.node === "combi_staging_north_entry");
      const bay: FloorPoint = ovenBay ? [ovenBay.pos_m[0], ovenBay.pos_m[1]] : [11.60, 8.48];
      this.waiting.set(
        r.id,
        (r.archetype_id === "g1" || r.archetype_id === "mobile-manipulator") && this.walkMap.clear(bay, bay) ? bay : [r.pose.t[0], r.pose.t[1]],
      );
    }
    const lineOnly = hasPrepHandoff(mode) && this.batch.startAt === "pass";
    const chefs = chefRoster(this.options.prepPreset);
    for (const c of lineOnly ? chefs.slice(1) : chefs.slice(0, crew.cooks)) {
      this.waiting.set(c.id, [c.x, c.y]);
      this.crew.dispatch({
        staff_id: c.id,
        preset: c.preset,
        seq: ++this.commandSeq,
        at: c,
        goal: c,
        activity: "walk",
      });
    }
    this.people = this.crew.frames();
    this.props.root.visible = true;
    if (this.staff) this.staff.group.visible = true;
    this.options.controller.setMotionAcceptance((a, b) => this.accept(a, b), { coldRoomDoors: true, articulatedRobots: true });
    const map = this.options.controller.map;
    this.walkMap = new KitchenWalkMap(map.room_width_m, map.room_depth_m, map.static_aabbs, 0.30, 1.85);
    this.traffic = new MealTraffic(this.walkMap, map.room_width_m, map.room_depth_m, {
      cooksKeepPath: this.options.cooksKeepPath,
      yieldObstacles: () => {
        // Fixed range tipping rest, stationed upright produce tray, and open walk-in doors
        // overhang the aisle; publish their accepted solids so yielding crew steer clear.
        const out: {id: string; footprint: FloorPoint[]}[] = [];
        for (const id of this.props.vegetablePour.stationed
          ? ["vessel:soup-tipping-rest", "vessel:produce"]
          : ["vessel:soup-tipping-rest"]) {
          const solids = this.contacts.world.fixtureSolids(id);
          if (solids.length) out.push({id, footprint: solidsFootprint(solids.map(s => ({shape: s.solid, pose: null})))});
        }
        const doors = this.contacts.applianceDoors();
        for (const key of walkIns) {
          const id = walkInLeaves[key];
          if ((doors[key] ?? 0) <= 0.1) continue;
          const pose = this.contacts.world.committedPose(id);
          const solids = pose ? this.contacts.world.agentSolids(id) : [];
          if (solids.length && pose) {
            out.push({
              id,
              footprint: solidsFootprint(solids.map(s => ({shape: s.solid, pose: pose.links[s.link] ?? pose.root}))),
            });
          }
        }
        return out;
      },
      admitStaffRetreat: (cookId, _peerId, goal, facing, braceArm) =>
        fittedStaffRetreatClear(this.contacts.world, this.crew, cookId, goal, facing, this.stepSeconds, undefined, braceArm),
    });
    this.passAisles = servingPassAisles(map.static_aabbs, this.stations.pass.fixture, this.stations.board.fixture);
    this.trafficSeconds = 0.16;
    this.transitMaps.clear();
    this.tallCookAisles = new KitchenWalkMap(
      map.room_width_m,
      map.room_depth_m,
      map.static_aabbs,
      0.66,
      1.85,
      true,
    );
    for (const [role, radius] of [["cook", 0.43], ["humanoid", 0.55], ["arm-dog", 0.62], ["mobile-arm", .46]] as const) {
      this.transitMaps.set(
        role,
        new KitchenWalkMap(map.room_width_m, map.room_depth_m, map.static_aabbs, radius, 1.85),
      );
    }
    this.syncVisuals();
    if (this.batch.startAt === "pass") this.options.onShowPass?.(this.stations.pass);
  }
  stop() {
    this.options.controller.setMotionAcceptance((a, b) => this.contacts.patrol(this.options.cadFleet, a, b));
    this.batch?.cutting.dispose();
    this.batch?.appliances?.dispose();
    if (this.batch) this.batch.appliances = undefined;
    this.cuttingWorker = undefined;
    for (const r of this.options.controller.robots) {
      this.options.controller.setPayload(r.id, 0);
      if (r.archetype_id === "quad-arm" || r.archetype_id === "mobile-manipulator") this.options.controller.setWorkArmCommand(r.id, undefined);
      if (r.archetype_id === "quad-arm" || r.archetype_id === "optimus") this.options.controller.setLegContactRelief(r.id, undefined);
      this.options.controller.setWorldCoastUnwind(r.id, undefined);
      this.options.cadFleet.setWorkTarget(r.id, null);
      this.options.cadFleet.observeWorkContacts(r.id, []);
    }
    this.batch = null;
    this.people = [];
    this.lastPanel = [];
    this.traffic = undefined;
    this.contacts.reset();
    this.props.reset();
    this.acceptedTool.clear();
    this.blockedProduceLinks.clear();
    this.manualDispatches.clear();
    this.pending = [];
    this.ready.clear();
    this.claimedTarget.clear();
    this.props.root.visible = false;
    if (this.staff) this.staff.group.visible = false;
    this.panel?.update(null, [], false, 0, true);
  }
  private workers(packet: FleetPacket, includeDispatched = false): MealWorker[] {
    const reached = (id: string, p: FloorPoint) => {
      const dock = this.docks.get(id);
      if (!dock || this.givingWay.has(id)) return false;
      const separation = Math.hypot(p[0] - dock[0], p[1] - dock[1]);
      return separation < 0.11 || (separation < 0.26 && this.ready.get(id) === true);
    };
    const canAct = (id: string, a: MealAssignment) => {
      if (!this.ready.get(id)) return false;
      const cargo = this.batch?.cargo(a.id);
      if (a.phase === "collect" && isCookPinchTray(cargo) && this.people.some(p=>p.staff_id===id)) {
        if (!this.contacts.grasp.opposedPinch(id,cargo,this.options.cadFleet)) return false;
        if (cargo === "produce" && isBilateralProduce(a)) {
          if (!this.contacts.grasp.leftPinchWitnesses(id, "produce", GRASP_SURFACE_TOLERANCE_M, "carry")) return false;
          const input = this.produceFreeCarryInput(id, a);
          const tray = this.props.cargo.get("produce");
          if (!input || !tray) return false;
          const pose = kitchenLocalPoseFromThreeMatrix(tray.matrixWorld);
          if (!this.props.produceCarry.evaluateStep(pose, pose, this.stepSeconds, input).feasibility.feasible) return false;
        }
      }
      if (a.phase === "collect" && (cargo === "produce" || cargo === "beans" || cargo === "pasta-pan" || cargo === "broccoli-stock" || cargo === "side-lemons" || cargo === "side-dressing" || cargo === "dry-pasta") && this.options.cadFleet.visuals.get(id)?.archetypeId === "optimus" &&
          !this.contacts.grasp.opposedPinch(id, cargo, this.options.cadFleet)) return false;
      return a.phase !== "collect" || !cargo ||
        this.contacts.canCollect(a.station, this.props.cargo.get(cargo));
    };
    const clearingCarrier = (id: string) => {
      const plan = this.traffic?.current(id);
      if (!plan?.waitFor || !this.batch ||
          (plan.state !== "hold" && plan.state !== "yield" && plan.state !== "make-way")) return false;
      const peer = this.batch.assignments.get(plan.waitFor), cargo = peer && this.batch.cargo(peer.id);
      return Boolean(cargo && this.batch.lots[cargo].holder === plan.waitFor);
    };
    const workers: MealWorker[] = this.people.map((f) => ({
      id: f.staff_id,
      role: "cook",
      available: !this.releasing.has(f.staff_id) && !(f.staff_id === "chef-prep" && this.batch?.prepHandoffDue),
      clearingLoadedCarrier: clearingCarrier(f.staff_id),
      position: [f.root.x, f.root.y],
      atDock: () => reached(f.staff_id, [f.root.x, f.root.y]),
      handReady: (a) => canAct(f.staff_id, a),
    }));
    for (const robot of packet.robots) {
      if (!includeDispatched && this.manualDispatches.has(robot.id)) continue;
      const role = robot.archetype_id === "quad-arm"
        ? "arm-dog"
        : robot.archetype_id === "mobile-manipulator"
        ? "mobile-arm"
        : ["optimus", "g1", "humanoid"].includes(robot.archetype_id)
        ? "humanoid"
        : null;
      if (role) {
        const release = this.releasing.get(robot.id);
        workers.push({
          id: robot.id,
          role,
          archetype: robot.archetype_id,
          available: !this.releasing.has(robot.id) && !this.batch?.down.has(robot.id),
          tool: role === "mobile-arm" ? "button-pad" : workToolForArchetype(robot.archetype_id),
          supportedDelivery: release && this.ready.get(robot.id) && release.object === this.batch?.cargo(release.job)
            ? release.job : undefined,
          position: [robot.pose_blender_m.x, robot.pose_blender_m.y],
          atDock: () => reached(robot.id, [robot.pose_blender_m.x, robot.pose_blender_m.y]),
          handReady: (a) => canAct(robot.id, a),
        });
      }
    }
    return workers;
  }
  private target(a: MealAssignment) {
    const cook = this.people.some((f) => f.staff_id === a.worker);
    const robot = this.options.controller.robots.find(r => r.id === a.worker);
    return this.props.targetFor(this.batch!, a, new Vector3(), cook ? "cook" : undefined,
      takesRaisedCaddyBail(robot?.archetype_id, a));
  }
  private observeTraffic(dt: number, packet: FleetPacket) {
    const b = this.batch!;
    this.trafficSeconds += dt;
    if (!this.traffic || this.trafficSeconds < 0.16) return;
    const activity = (id: string, point: FloorPoint): TrafficActivity => {
      if (this.fallenS.has(id)) return "down";
      if (this.manualDispatches.has(id)) return "manual";
      const withdrawal = this.withdrawals.get(id);
      if (this.releasing.get(id)?.target || withdrawal && !withdrawal.cleared) return "withdrawing";
      if (id === "chef-prep" && b.prepHandoffDue && !b.assignments.has(id)) return "crossing";
      if (!b.assignments.has(id)) return "idle";
      // A queued cook can stand inside the assigned dock without working there.
      if (this.givingWay.has(id)) return "crossing";
      const dock = this.docks.get(id);
      return dock && Math.hypot(point[0] - dock[0], point[1] - dock[1]) < 0.11 ? "working" : "crossing";
    };
    const addWork = (agent: TrafficAgent) => {
      const aim = this.claimedTarget.get(agent.id);
      if (aim && (agent.activity === "working" || agent.activity === "withdrawing")) {
        agent.reach = [[aim.x, -aim.z]];
      }
      const assignment = b.assignments.get(agent.id), item = assignment && b.cargo(assignment.id);
      if (!item || b.lots[item].holder !== agent.id) return agent;
      agent.carrying_kg = this.carriedMass(agent.id, b.lots[item].kg);
      if (agent.kind === "robot" && item === "pasta-pan" ||
          agent.kind === "person" && item === "produce") {
        agent.loadedTurnM = this.loadedAisles.get(agent.id)?.radius;
      }
      const mesh = this.props.cargo.get(item);
      if (mesh) {
        const rect = new Box3().setFromObject(mesh);
        agent.footprint = convexHull([
          ...agent.footprint,
          ...[rect.min.x, rect.max.x].flatMap((x) =>
            [rect.min.z, rect.max.z].map((z) => [x, -z] as FloorPoint)
          ),
        ]);
      }
      const takeoff = this.withdrawals.get(agent.id);
      if (agent.kind === "person" && takeoff?.exit && !takeoff.cleared) {
        // A loaded cook walks this segment with the accepted grip and heading.
        // The next worker waiting for the range must leave the trailing elbow
        // as well as the pan room for that backwards step.
        const dx = takeoff.exit[0] - agent.position[0], dy = takeoff.exit[1] - agent.position[1];
        agent.reach = [...(agent.reach ?? []), ...agent.footprint.map(([x,y]): FloorPoint => [x + dx, y + dy])];
      }
      return agent;
    };
    const agents: TrafficAgent[] = this.people.map((person) =>
      addWork(staffTrafficAgent(person, activity(person.staff_id, [person.root.x, person.root.y])))
    );
    for (const robot of packet.robots) {
      const spec = ARCHETYPE_CATALOG[robot.archetype_id];
      if (!spec) continue;
      const { x, y, yaw } = robot.pose_blender_m, cs = Math.cos(yaw), sn = Math.sin(yaw);
      const lying = this.fallenS.has(robot.id) ? this.outline(robot.id, () => this.lyingFootprint(robot.id)) : [];
      if (lying.length) {
        agents.push(addWork({id: robot.id, kind: "robot", position: [x, y], yaw, footprint: lying, activity: "down"}));
        continue;
      }
      const footprint: FloorPoint[] = [];
      for (const f of [-spec.hull_half_len_m, spec.hull_half_len_m]) {
        for (const l of [-spec.hull_half_wid_m, spec.hull_half_wid_m]) {
          footprint.push([x + f * cs - l * sn, y + f * sn + l * cs]);
        }
      }
      if (this.palm(robot.id, this.at)) footprint.push([this.at.x, -this.at.z]);
      agents.push(
        addWork({
          id: robot.id,
          kind: "robot",
          position: [x, y],
          yaw,
          footprint: convexHull(footprint),
          shieldPeer: robot.wm_fusion.shield_peer,
          drivenRoute: robot.payload && robot.archetype_id === "quad-arm"
            ? robot.planned_path_m.map(([x, y]) => [x, y])
            : undefined,
          activity: activity(robot.id, [x, y]),
        }),
      );
    }
    // The tray a robot fell with lies in the way as well, unless it came to rest on a counter.
    const footprint = this.outline("produce-spoiled", () => {
      const solids = this.contacts.world.fixtureSolids("vessel:produce-spoiled");
      return Math.min(...solids.map(s => s.aabb[2]!)) < .3 ? solidsFootprint(solids.map(s => ({shape: s.solid, pose: null}))) : [];
    });
    if (footprint.length) {
      const [x, y] = footprint.reduce(([sx, sy], [px, py]) => [sx + px / footprint.length, sy + py / footprint.length], [0, 0]);
      agents.push({id: "produce-spoiled", kind: "robot", position: [x!, y!], yaw: 0, footprint, activity: "down"});
    }
    this.traffic.observe(this.trafficSeconds, agents, trafficBlockers(this.contacts.last, this.contacts.doorIds));
    b.blockedBy.clear();
    const [lying] = this.fallenS.keys();
    for (const {id, waitFor, reason} of lying === undefined ? [] : this.traffic.snapshot().agents) {
      const by = waitFor ?? (reason === "no route" ? lying : undefined);
      if (by !== undefined && b.assignments.has(id) && (this.fallenS.has(by) || by === "produce-spoiled")) {
        b.blockedBy.set(id, by);
        this.passedClose.add(by);
      }
    }
    this.trafficSeconds = 0;
  }
  /** What lies on the floor hardly moves: its outline is measured once a second. */
  private outline(id: string, measure: () => FloorPoint[]) {
    const now = this.batch!.elapsedS, last = this.outlines.get(id);
    if (last && now >= last.atS && now - last.atS < 1) return last.points;
    const points = convexHull(measure());
    this.outlines.set(id, {atS: now, points});
    return points;
  }
  /** The floor under a robot that lies there: every solid of its posed body, not the outline it has when it stands. */
  private lyingFootprint(id: string): FloorPoint[] {
    const world = this.contacts.world, pose = world.committedPose(id);
    if (!pose) return [];
    const margin = this.passedClose.has(id) ? 0 : LYING_MARGIN_M;
    return solidsFootprint(world.agentSolids(id).map(({solid, link}) => ({shape: solid, pose: pose.links[link] ?? pose.root})))
      .flatMap(([x, y]) => [-margin, margin].flatMap(dx => [-margin, margin].map((dy): FloorPoint => [x + dx, y + dy])));
  }
  /** The top of the highest fixture under a point, or the floor. */
  private supportBelow(x: number, y: number, z: number) {
    const world = this.contacts.world;
    let top = 0;
    for (const id of world.fixtureIds()) {
      if (id.startsWith("vessel:produce")) continue;
      for (const {aabb} of world.fixtureSolids(id)) {
        if (x >= aabb[0]! && x <= aabb[3]! && y >= aabb[1]! && y <= aabb[4]! && aabb[5]! <= z) top = Math.max(top, aabb[5]!);
      }
    }
    return top;
  }
  /** Hand the job of a robot that is down to the rest of the crew. Nobody lifts it: it stays an obstacle where it lies,
   * and it may work again once it stands. */
  private relieveFallen(b: KitchenMealService, dt: number, packet: FleetPacket) {
    const world = this.options.controller.worldPhysics;
    if (!world) return;
    for (const {id} of packet.robots) {
      if (!world.read(id)?.fallen) {
        this.fallenS.delete(id);
        this.passedClose.delete(id);
        b.down.delete(id);
        continue;
      }
      const lying = (this.fallenS.get(id) ?? 0) + dt;
      this.fallenS.set(id, lying);
      if (lying < DOWN_AFTER_S) continue;
      // A hand that was letting go of something is on the floor now. The next worker may use that station.
      const release = this.releasing.get(id);
      if (release) release.clearOfStation = true;
      const taken = b.takeOver(id);
      if (!taken) continue;
      if (taken.lost === "produce") this.props.spoilProduce((x, y, z) => this.supportBelow(x, y, z));
      this.bodyChanged(id);
    }
  }
  private sinkPickup(a: MealAssignment | undefined) {
    return a?.station === "sink" && a.phase === "collect" && Boolean(this.batch?.cargo(a.id));
  }
  private coldPickup(a: MealAssignment | undefined) {
    return a?.phase === "collect" && (a.station === "cooler" || a.station === "freezer");
  }
  /**
   * In the world, the next step of the chest turn that carries the shoulder of the hand holding the produce tray
   * forward over the drainboard, and whether the chest is still turning. Optimus stands as tall as its figure at the
   * sink: square to the pelvis at its 0.22 rad lean, its straight arm held the tray 15 mm short of the seat, and once the
   * tray was seated from a straight arm the open hand could not draw back off the bar. Turned 0.2 rad, the elbow keeps
   * 0.45 rad of bend. It turns at the lean's rate. Turning the loaded chest can still unsettle the planted robot, which
   * then steps to dock again; at the grip's own 0.4 rad/s, the tray then landed 8 mm off its seat and was never let go.
   */
  private sinkChestTurn(id: string, inWorld: boolean) {
    const grip = inWorld ? this.options.cadFleet.saveWorkGrip(id) : undefined;
    if (grip?.waistYaw === undefined) return undefined;
    // Hands are right, then left. Turning the chest to the right carries the left shoulder forward.
    const turn = grip.hand === 1 ? -SINK_CHEST_TURN : SINK_CHEST_TURN, now = grip.waistYaw;
    return {
      next: now + Math.max(-.15 * this.stepSeconds, Math.min(.15 * this.stepSeconds, turn - now)),
      turning: Math.abs(now - turn) > .01,
    };
  }
  private path(from: FloorPoint, to: FloorPoint, worker: MealWorker): FloorPoint[] {
    // Braking for a colleague can end inside a fixture's margin, from where no leg is clear.
    if (from[0] === worker.position[0] && from[1] === worker.position[1] && this.traffic?.mayLeaveMargin(worker.id) &&
        !this.walkMap.clear(from, from)) {
      return this.walkMap.routeOffMargin(from, start => this.path(start, to, worker));
    }
    const tall = this.people.some((p) => p.staff_id === worker.id && p.preset === "p95");
    const loaded = this.loadedAisles.get(worker.id);
    if (loaded) {
      for (const map of loaded.maps) {
        const path = this.aislePath(from, to, this.walkMap, map, true, false);
        if (path.length) return path;
      }
    }
    const wide = tall ? this.tallCookAisles : this.transitMaps.get(worker.role);
    return this.aislePath(from, to, this.walkMap, wide, tall);
  }
  /** Start rotating the pan before the chassis reaches the rack at the
   * mouth of the aisle. Keep the straight approach to the pass intact. */
  private passEntry(from: FloorPoint, turn: FloorPoint, worker: MealWorker) {
    const path = this.path(from, turn, worker);
    const load = this.loadedAisles.get(worker.id);
    const floor = this.transitMaps.get(worker.role);
    const [corner, next] = path;
    if (!load || !floor || !corner || !next || path.length < 3) return path;
    const {radius, bend} = load;
    if (this.walkMap.clear(corner, corner, {halfX: radius, halfY: radius})) return path;
    const dx = from[0] - corner[0], dy = from[1] - corner[1], distance = Math.hypot(dx, dy);
    // After a traffic hold inside the bend, shortening the curve to the
    // remaining distance swings the rim into the rack. Rejoin the first
    // unpassed chord only if we are taking the same aisle and it is clear.
    if (distance <= radius) {
      if (bend && bend.corner[0] === corner[0] && bend.corner[1] === corner[1] &&
          bend.next[0] === next[0] && bend.next[1] === next[1]) {
        const i = bend.points.findIndex(([x, y], j, points) => {
          const prev = points[j - 1];
          return prev && (x - from[0]) * (x - prev[0]) + (y - from[1]) * (y - prev[1]) > 0 &&
            floor.clear(from, [x, y]);
        });
        if (i >= 0) return [...bend.points.slice(i), ...path.slice(1)];
      }
      return path;
    }
    // The opposite cabinet can cut into the outside of the bend. Try
    // shorter leads only while every chord still fits the chassis.
    for (const lead of [radius, .75 * radius, .5 * radius]) {
      const start: FloorPoint = [corner[0] + dx * lead / distance, corner[1] + dy * lead / distance];
      if (!floor.clear(from, start)) continue;
      const straight = [start, ...path];
      const rounded = loadedAisleEntry(straight, radius, floor);
      if (rounded !== straight) {
        load.bend = {corner, next, points: rounded.slice(0, 1 - path.length)};
        return rounded;
      }
    }
    return path;
  }
  private aislePath(
    from: FloorPoint,
    to: FloorPoint,
    narrow: KitchenWalkMap,
    wide?: KitchenWalkMap,
    tightGoal = false,
    narrowFallback = true,
  ) {
    if (Math.hypot(from[0] - to[0], from[1] - to[1]) < 0.90 && narrow.clear(from, to)) return [to];
    if (!wide) return narrow.route(from, to);
    const route = wide.route(from, to);
    if (route.length) return route;
    // A handover stance can be closer to its own fixture than the safe transit width.
    // Connect that short apron segment to the first open aisle before rounding any corners.
    const apron = (p: FloorPoint): FloorPoint[] => {
      if (wide.clear(p, p)) return [p];
      const open: FloorPoint[] = [];
      for (const d of [0.30, 0.50, 0.75, 1.0]) {
        for (let i = 0; i < 12; i++) {
          const angle = i * Math.PI / 6,
            q: FloorPoint = [p[0] + d * Math.cos(angle), p[1] + d * Math.sin(angle)];
          if (wide.clear(q, q) && narrow.clear(p, q)) open.push(q);
        }
        if (open.length) break;
      }
      return open;
    };
    if (tightGoal || wide.clear(to, to)) {
      const departures = apron(from), arrivals = apron(to);
      for (const first of departures) {
        for (const last of arrivals) {
          const path = wide.route(first, last);
          if (path.length) return [...(first === from ? [] : [first]), ...path, ...(last === to ? [] : [to])];
        }
      }
    }
    return narrowFallback ? narrow.route(from, to) : [];
  }
  /** Override free-carry capacity limits (for frictionless / over-capacity production enforcement checks). */
  setProduceCarryCapacity(capacity?: Partial<GraspCapacityLimits>) {
    this.produceCarryCapacity = capacity;
  }
  private produceFreeCarryInput(holder: string, a: MealAssignment | undefined): ProduceFreeCarryStepInput | undefined {
    const b = this.batch;
    const cook = this.people.find(p => p.staff_id === holder);
    if (!b || !cook) return undefined;
    const diced = b.completed.has("knife");
    const empty = a?.id === "return-veg-tray" || b.lots.produce.kg <= 1e-9;
    const dynamics = this.props.produceDynamicsLocal(empty ? 0 : b.lots.produce.kg, diced);
    const padContacts = this.contacts.grasp.staffPadContacts(holder, "produce", 0.004, "carry");
    return {
      leg: empty ? "empty" : diced ? "loaded" : "raw",
      dynamics,
      padContacts,
      wrists: {
        R: cook.bones.hand_R?.head,
        L: cook.bones.hand_L?.head,
      },
      opposedRight: this.contacts.grasp.opposedPinch(holder, "produce", this.options.cadFleet),
      opposedLeft: this.contacts.grasp.leftPinchWitnesses(holder, "produce", GRASP_SURFACE_TOLERANCE_M, "carry") !== null,
      ...(this.produceCarryCapacity ? { capacity: this.produceCarryCapacity } : {}),
    };
  }
  private produceWrenchContext(holder: string, warmStart: boolean): PourWrenchContext | undefined {
    const b = this.batch;
    const cook = this.people.find(p => p.staff_id === holder);
    if (!b || !cook) return undefined;
    const dynamics = this.props.produceDynamicsLocal(b.vegetableLoadKg, true);
    const padContacts = this.contacts.grasp.staffPadContacts(holder, "produce", 0.004, "pour");
    const lp = cook.sockets.pinch_grip_L;
    return {
      dynamics,
      padContacts,
      wrists: {
        R: cook.bones.hand_R?.head,
        L: cook.bones.hand_L?.head,
      },
      warmStart,
      leftPinchWorld: lp ? new Vector3(lp[0], lp[2], -lp[1]) : undefined,
      carryLeftHeld: this.contacts.grasp.leftPinchWitnesses(holder, "produce", 0.008, "carry") !== null,
    };
  }
  private palm(id: string, out: Vector3) {
    const staff = this.people.find((person) => person.staff_id === id);
    if (staff) {
      const [x, y, z] = staff.sockets.pinch_grip_R;
      out.set(x, z, -y);
      return true;
    }
    return this.options.cadFleet.readToolFrame(id, out, new Quaternion());
  }
  private carriedMass(worker: string, contentsKg: number) {
    // The held steel, handles and any remaining packaging weigh on the carrier too.
    return this.props.loadFor(this.batch!, worker)?.kg ?? contentsKg + 0.25;
  }
  private measuredStaffLoad(worker: string, object: string) {
    const load = this.props.loadFor(this.batch!, worker);
    if (!load?.size_m) return undefined;
    const center: Vec3 = [load.centre.x, -load.centre.z, load.centre.y];
    const person = isCookPinchTray(object) && !isBilateralProduce(this.batch?.assignments.get(worker)) &&
      this.people.find(p => p.staff_id === worker);
    const pose = person && this.contacts.world.committedPose(object);
    let sideGrip;
    if (person && pose) {
      const footprint = solidsFootprint(this.contacts.world.agentSolids(object).map(s => ({
        shape: s.solid, pose: pose.links[s.link] ?? pose.root,
      })));
      sideGrip = sideGripCarry(person, footprint, center);
    }
    return {
      id: object,
      mass_kg: load.kg,
      size_m: load.size_m,
      center_m: center,
      side_grip: sideGrip,
    };
  }
  /** Only the hinge side needs a square turn outside the swinging leaf.
   * The pivot stays fixed even while the door is still closed at dispatch. */
  private walkInCorner(key: keyof typeof walkInLeaves, from: FloorPoint, entry: FloorPoint, yaw: number): FloorPoint | undefined {
    const c = Math.cos(yaw), s = Math.sin(yaw);
    const dx = from[0] - entry[0], dy = from[1] - entry[1];
    const across = dx * s - dy * c;
    if (dx * c + dy * s <= .15 || Math.abs(across) < .25) return;
    const hinge = this.options.scene.getObjectByName(walkInLeaves[key])?.getWorldPosition(new Vector3());
    // The floor's second coordinate is minus renderer Z. Compare the
    // signed offsets from the same approach line, even after a crew detour.
    if (hinge && across * ((hinge.x - entry[0]) * s + (hinge.z + entry[1]) * c) < 0) return;
    const corner: FloorPoint = [entry[0] + across * s, entry[1] - across * c];
    if (this.walkMap.clear(from, corner) && this.walkMap.clear(corner, entry)) return corner;
  }
  private walkInLeafBoxes = new Map<string, Box3>();
  private walkInLeafLocalBox(id: string, leaf: Object3D): Box3 | undefined {
    const cached = this.walkInLeafBoxes.get(id);
    if (cached) return cached;
    leaf.updateWorldMatrix(true, true);
    const inv = leaf.matrixWorld.clone().invert();
    const local = new Box3();
    const rel = new Matrix4();
    leaf.traverse((node: Object3D & { isMesh?: boolean; geometry?: { boundingBox: Box3 | null; computeBoundingBox(): void } }) => {
      if (!node.isMesh || !node.geometry) return;
      if (!node.geometry.boundingBox) node.geometry.computeBoundingBox();
      if (!node.geometry.boundingBox) return;
      rel.multiplyMatrices(inv, node.matrixWorld);
      local.union(node.geometry.boundingBox.clone().applyMatrix4(rel));
    });
    if (local.isEmpty()) return;
    this.walkInLeafBoxes.set(id, local);
    return local;
  }
  private openWalkInDoors(): KitchenAabb[] {
    const out: KitchenAabb[] = [];
    const doors = this.contacts.applianceDoors();
    const corner = new Vector3();
    for (const key of walkIns) {
      const id = walkInLeaves[key];
      if ((doors[key] ?? 0) <= 0.1) continue;
      const leaf = this.options.scene.getObjectByName(id);
      if (!leaf) continue;
      const local = this.walkInLeafLocalBox(id, leaf);
      if (!local) {
        const box = new Box3().setFromObject(leaf, true);
        if (!box.isEmpty()) {
          out.push({ id, min_m: [box.min.x, -box.max.z, box.min.y], max_m: [box.max.x, -box.min.z, box.max.y] });
        }
        continue;
      }
      // Slice the angled 110-deg slab along its length so its world AABB stays tight to the
      // physical panel without projecting phantom air into the adjacent doorway.
      leaf.updateWorldMatrix(true, false);
      const sx = local.max.x - local.min.x, sz = local.max.z - local.min.z;
      const sliceX = sx >= sz;
      const slices = 6;
      for (let i = 0; i < slices; i++) {
        const t0 = i / slices, t1 = (i + 1) / slices;
        const x0 = sliceX ? local.min.x + sx * t0 : local.min.x;
        const x1 = sliceX ? local.min.x + sx * t1 : local.max.x;
        const z0 = sliceX ? local.min.z : local.min.z + sz * t0;
        const z1 = sliceX ? local.max.z : local.min.z + sz * t1;
        let minX = Infinity, minY = Infinity, minZ = Infinity;
        let maxX = -Infinity, maxY = -Infinity, maxZ = -Infinity;
        for (const lx of [x0, x1]) for (const ly of [local.min.y, local.max.y]) for (const lz of [z0, z1]) {
          corner.set(lx, ly, lz).applyMatrix4(leaf.matrixWorld);
          if (corner.x < minX) minX = corner.x;
          if (corner.x > maxX) maxX = corner.x;
          if (corner.y < minY) minY = corner.y;
          if (corner.y > maxY) maxY = corner.y;
          if (corner.z < minZ) minZ = corner.z;
          if (corner.z > maxZ) maxZ = corner.z;
        }
        out.push({ id, min_m: [minX, -maxZ, minY], max_m: [maxX, -minZ, maxY] });
      }
    }
    return out;
  }
  private routeClearOfDoors(from: FloorPoint, route: FloorPoint[], doorCheck: KitchenWalkMap) {
    let cursor = from;
    return route.every(next => {
      const clear = doorCheck.clear(cursor, next);
      cursor = next;
      return clear;
    });
  }
  /** Recheck the robot's current leg against the actual leaves before each
   * step. The controller can advance one waypoint on that step, so include
   * the following leg within one body radius of the turn. */
  private walkInBlocksStep(worker: MealWorker) {
    const robot = this.options.controller.robots.find(r => r.id === worker.id);
    if (!robot?.task) return false;
    const i = robot.active_path_idx, next = robot.active_path[i];
    if (!next) return false;
    const doors = this.openWalkInDoors();
    if (!doors.length) return false;
    const {room_width_m, room_depth_m} = this.options.controller.map;
    const radius = .32;
    const check = new KitchenWalkMap(room_width_m, room_depth_m, doors, radius, 1.85);
    const point: FloorPoint = [next[0], next[1]];
    if (!check.clear(worker.position, point)) return true;
    const after = robot.active_path[i+1];
    if (!after || Math.hypot(point[0]-worker.position[0], point[1]-worker.position[1]) > radius) return false;
    return !check.clear(worker.position, [after[0], after[1]]);
  }
  private holdBlockedRoute(worker: MealWorker) {
    if (this.routes.get(worker.id) === "hold/walkin-door") return;
    this.routes.set(worker.id, "hold/walkin-door");
    this.ready.delete(worker.id);
    if (worker.role === "cook") {
      const cook = this.people.find(p => p.staff_id === worker.id);
      if (cook) {
        const bilateralProduce = cook.carried?.id === "produce" && isBilateralProduce(this.batch?.assignments.get(worker.id));
        const holdWf = bilateralProduce
          ? bilateralProduceWristFlex(cook.preset, this.batch?.assignments.get(worker.id), cook.sockets.pinch_grip_L[2] > 1.24)
          : 0;
        this.crew.dispatch({
          staff_id: worker.id,
          seq: ++this.commandSeq,
          goal: { x: cook.root.x, y: cook.root.y, yaw: cook.root.yaw },
          walk_facing_rad: cook.root.yaw,
          activity: cook.carried ? "carry" : "walk",
          carry_hand: cook.carried
            ? (bilateralProduce || cook.carried.mass_kg >= HEAVY_DUAL_HAND_THRESHOLD_KG || cook.carried.id === "soup-pan" ? "both" : "right")
            : undefined,
          keep_grip: Boolean(cook.carried),
          grip_frame: bilateralProduce
            ? bilateralProduceGripFrame(holdWf,
                cook.sockets.pinch_grip_L[2] > 1.24 || (cook.preset === "p05" && this.batch?.assignments.get(worker.id)?.id === "return-veg-tray") ? 0.75 : undefined)
            : undefined,
          max_walk_accel_m_s2: bilateralProduce ? PRODUCE_CARRY_HOLD_BRAKE_M_S2 : undefined,
          brake_to_stop: bilateralProduce ? true : undefined,
          max_yaw_rate_rad_s: bilateralProduce ? PRODUCE_CARRY_YAW_RATE_RAD_S : undefined,
          max_yaw_accel_rad_s2: bilateralProduce ? PRODUCE_CARRY_YAW_ACCEL_RAD_S2 : undefined,
          max_hand_accel_m_s2: bilateralProduce ? PRODUCE_CARRY_HAND_ACCEL_M_S2 : undefined,
        });
      }
      return;
    }
    const robot = this.options.controller.robots.find(r => r.id === worker.id);
    this.options.controller.setTaskPath(worker.id, [[worker.position[0], worker.position[1], 0]],
      "Hold for open walk-in door", { yaw: robot?.yaw_rad ?? 0, toleranceM: 0.035, faceDockOnApproach: true });
  }
  private pathClearOfWalkInDoors(from: FloorPoint, to: FloorPoint, worker: MealWorker): FloorPoint[] {
    const route = this.path(from, to, worker);
    const openDoors = this.openWalkInDoors();
    if (!route.length || !openDoors.length) return route;
    const { room_width_m: width, room_depth_m: depth, static_aabbs } = this.options.controller.map;
    const doorRadius = worker.role === "cook" ? 0.22 : 0.32;
    const doorCheck = new KitchenWalkMap(width, depth, openDoors, doorRadius, 1.85);
    if (this.routeClearOfDoors(from, route, doorCheck)) return route;
    const obstacles = [...static_aabbs, ...(this.loadedAisles.get(worker.id)?.cookware ?? []), ...openDoors];
    const narrow = new KitchenWalkMap(width, depth, obstacles, worker.role === "cook" ? 0.22 : 0.30, 1.85);
    const wide = new KitchenWalkMap(width, depth, obstacles, worker.role === "arm-dog" ? 0.62 : 0.50, 1.85);
    // Return empty when boxed in so the caller holds/replans rather than repeating an obstructed waypoint.
    return this.aislePath(from, to, narrow, wide, true, true);
  }
  /** Dispatch knows the shared crew poses and parking spaces. Leave other bodies room to finish their steps. */
  private routeAroundCrew(worker: MealWorker, route: FloorPoint[], detourToGoal = false) {
    const blocks: KitchenAabb[] = [];
    const add = (id: string, x: number, y: number, dx: number, dy: number) => {
      if (id !== worker.id) blocks.push({ id, min_m: [x - dx, y - dy, 0], max_m: [x + dx, y + dy, 2] });
    };
    const keepsPath = worker.role === "cook" && this.options.cooksKeepPath;
    for (const actor of this.options.controller.robots) {
      const spec = ARCHETYPE_CATALOG[actor.archetype_id];
      if (!spec || actor.id === worker.id || keepsPath) continue;
      if (this.fallenS.has(actor.id)) {
        const lying = this.outline(actor.id, () => this.lyingFootprint(actor.id));
        if (lying.length) {
          let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
          for (const [lx, ly] of lying) {
            x0 = Math.min(x0, lx); y0 = Math.min(y0, ly); x1 = Math.max(x1, lx); y1 = Math.max(y1, ly);
          }
          add(actor.id, (x0 + x1) / 2, (y0 + y1) / 2, (x1 - x0) / 2, (y1 - y0) / 2);
          continue;
        }
      }
      const {halfX, halfY} = trafficChassisFootprint(actor.yaw_rad, spec);
      add(actor.id, actor.pose.t[0], actor.pose.t[1], halfX, halfY);
      const park = this.waiting.get(actor.id);
      if (park && !this.fallenS.has(actor.id) && !this.batch?.assignments.has(actor.id)) {
        const resting = trafficChassisFootprint(0, spec);
        add(actor.id, park[0], park[1], resting.halfX, resting.halfY);
      }
    }
    for (const cook of this.people) {
      if (cook.staff_id === worker.id) continue;
      const { min_m: [x0, y0], max_m: [x1, y1] } = staffFootprint(cook);
      add(cook.staff_id, (x0 + x1) / 2, (y0 + y1) / 2, (x1 - x0) / 2 + 0.1, (y1 - y0) / 2 + 0.1);
    }
    const openDoors = this.openWalkInDoors();
    if ((!blocks.length && !openDoors.length) || !route.length) return route;
    // The narrow fixture apron still uses the measured contact shapes. Reserve extra swing
    // space around peers so a boot or trailing shank clears before the bases pass.
    const margin = worker.role === "arm-dog" ? 0.50 : COOK_SWING_CLEARANCE_M;
    for (const b of blocks) {
      for (const i of [0, 1] as const) {
        b.min_m[i] -= margin;
        b.max_m[i] += margin;
      }
    }
    const { room_width_m: width, room_depth_m: depth, static_aabbs } = this.options.controller.map;
    const peers = blocks.length ? new KitchenWalkMap(width, depth, blocks, 0.30, 1.85) : undefined;
    const doorRadius = worker.role === "cook" ? 0.22 : 0.32;
    const doorCheck = openDoors.length ? new KitchenWalkMap(width, depth, openDoors, doorRadius, 1.85) : undefined;
    let start = worker.position;
    if (
      route.every((next) => {
        const clear = (!peers || peers.clear(start, next)) && (!doorCheck || doorCheck.clear(start, next));
        start = next;
        return clear;
      })
    ) return route;
    const obstacles = [...static_aabbs, ...(this.loadedAisles.get(worker.id)?.cookware ?? []), ...openDoors, ...blocks];
    const stride = worker.role === "arm-dog"
      ? 0.62
      : worker.role === "humanoid"
      ? 0.55
      : this.people.find((p) => p.staff_id === worker.id)?.preset === "p95"
      ? 0.66
      : 0.50;
    // The fallback fits narrow fixture aprons. A cook still takes full strides
    // around the room perimeter while detouring past a colleague.
    const aisles = new KitchenWalkMap(width, depth, obstacles, worker.role === "cook" && openDoors.length ? .22 : .30, 1.85, false,
      worker.role === "cook" ? stride : 0);
    const loadedRadius = this.loadedAisles.get(worker.id)?.radius;
    const wide = new KitchenWalkMap(
      width,
      depth,
      obstacles,
      Math.max(stride, loadedRadius ?? 0),
      1.85,
      stride === .66,
    );
    // An occupied aisle can force the tall cook around the end of a row.
    // Try the regular cook's turning clearance before using the close
    // docking apron for the whole detour. The donor fingertips extend
    // beyond the 30 cm apron during an ordinary walking turn.
    const tallWalker = stride === .66;
    const doorWalker = openDoors.length > 0 && worker.role !== "cook" && !tallWalker && !loadedRadius;
    let cookDetour: KitchenWalkMap | undefined;
    let doorDetour: KitchenWalkMap | undefined;
    let loadedMaps: KitchenWalkMap[] | undefined;
    start = worker.position;
    const result: FloorPoint[] = [];
    // A waypoint from the static map may lie inside a colleague's new footprint.
    // Route past that waypoint to the next free one instead of steering right back into it.
    // The combi's gate is a physical constraint. The grid cells leading to it are
    // not stops. After a peer forces a detour, returning to a superseded cell can
    // turn the full pan back into the packing shelf in a straight, narrow aisle.
    const stops = detourToGoal ? [route[route.length - 1]!] :
      route.filter((next, i) => i === route.length - 1 || !peers || peers.clear(next, next));
    for (const next of stops) {
      if (wide.clear(start, next)) result.push(next);
      else {
        let detour = this.aislePath(start, next, aisles, wide, true, !tallWalker && !loadedRadius && !doorWalker);
        if (!detour.length && doorWalker) {
          doorDetour ??= new KitchenWalkMap(width, depth, obstacles, .42, 1.85, true);
          detour = this.aislePath(start, next, aisles, doorDetour, true);
        }
        if (!detour.length && loadedRadius) {
          for (let i = 0, r = Math.max(stride, loadedRadius) - 0.06; r > 0.52; i++, r -= 0.06) {
            const map = (loadedMaps ??= [])[i] ??= new KitchenWalkMap(width, depth, obstacles, r, 1.85);
            detour = this.aislePath(start, next, aisles, map, true, false);
            if (detour.length) break;
          }
          if (!detour.length && !tallWalker) detour = this.aislePath(start, next, aisles, undefined, true);
        }
        if (!detour.length && tallWalker) {
          cookDetour ??= new KitchenWalkMap(width, depth, obstacles, .50, 1.85, true);
          detour = this.aislePath(start, next, aisles, cookDetour, true);
          if (detourToGoal && loadedRadius) detour = loadedAisleEntry(detour, loadedRadius, aisles);
        }
        if (!detour.length) {
          if (doorCheck && !this.routeClearOfDoors(worker.position, route, doorCheck)) {
            if (peers && !peers.clear(next, next)) {
              return this.pathClearOfWalkInDoors(worker.position, route[route.length - 1]!, worker);
            }
            return [];
          }
          return route;
        }
        result.push(...detour);
      }
      start = next;
    }
    return result;
  }
  private parkedCookware(carried: string, bottom: number, top: number,
    fixtures = Array.from(this.props.cargo.keys(), key => "vessel:" + key)) {
    const cookware: FittedCookware[] = [];
    for (const id of fixtures) {
      if (id === "vessel:" + carried || !id.startsWith("vessel:")) continue;
      for (const {aabb, solid} of this.contacts.world.fixtureSolids(id)) {
        const [x0, y0, z0, x1, y1, z1] = aabb;
        if (z1! < bottom || z0! > top) continue;
        cookware.push({id, solid, min_m: [x0!, y0!, z0!], max_m: [x1!, y1!, z1!]});
      }
    }
    return cookware;
  }
  private withdrawing(worker: MealWorker, assignment?: MealAssignment) {
    const cargo = assignment && this.batch!.cargo(assignment.id), lot = cargo && this.batch!.lots[cargo];
    const id = worker.id;
    if (!assignment || assignment.phase !== "deliver" || !lot || lot.holder !== id) {
      this.withdrawals.delete(id);
      this.carryLocal.delete(id);
      this.loadedAisles.delete(id);
      return false;
    }
    let motion = this.withdrawals.get(id);
    if (!motion || motion.job !== assignment.id) {
      if (lot.at === "in-pot" || lot.at === "served" || !this.palm(id, this.at)) return true;
      const yaw = this.stations[lot.at].yaw;
      const lift = this.at.clone();
      // Backing off the wet sink lowers the pelvis from 0.967 m to
      // 0.879 m. Allow for that drop and the 25 mm arrival window
      // without lifting the thumb into the rinse supply.
      const sinkLift = worker.archetype === "optimus" && cargo === "produce" && lot.at === "sink" &&
        this.options.controller.worldPhysics?.has(id);
      lift.y += sinkLift ? .115 : .072;
      if (worker.archetype === "optimus" && cargo === "produce" && lot.at === "cooler" &&
        this.options.controller.worldPhysics?.has(id)) {
        // The loaded left forearm passes beside the waist. Lift one handle width
        // to the outside of the torso before backing out of the cooler.
        lift.addScaledVector(new Vector3(-Math.sin(yaw), 0, -Math.cos(yaw)), 0.024);
      }
      if (worker.role === "arm-dog" && lot.at === "freezer") {
        // Raise the frozen hotel along its shelf opening while bending the loaded elbow.
        lift.addScaledVector(new Vector3(-Math.cos(yaw), 0, Math.sin(yaw)), .07);
      }
      if (worker.role === "cook" && lot.at === "pantry") {
        // The wrist is level with the shelf lip. Bring the pan forward while lifting
        // so the heel of the hand stays on the aisle side of the steel.
        lift.addScaledVector(new Vector3(-Math.cos(yaw), 0, Math.sin(yaw)), 0.075);
      }
      // The pan must clear the sprayer before the cook draws it sideways into a carrying grip.
      const reach = worker.role === "arm-dog" || (worker.role === "cook" && lot.at === "sink")
        ? 0.34
        // The cook keeps this grip through the aisle turn. Leave the loaded
        // macaroni carton forward of the lower torso as the pelvis rolls.
        : worker.role === "cook" && lot.at === "pantry" && cargo === "dry-pasta"
        ? 0.12
        : worker.role === "cook"
        ? 0.16
        : 0.20;
      const clear = lift.clone().addScaledVector(new Vector3(-Math.cos(yaw), 0, Math.sin(yaw)), reach);
      const carry = clear.clone();
      // Back out on the same rail before raising the pan under the next shelf.
      if (cargo !== "side-pan" || lot.at !== "combi" && lot.at !== "warmer") {
        carry.y += worker.role === "arm-dog" ? 0.17 : 0.065;
        if (worker.role === "arm-dog" && this.options.controller.worldPhysics) carry.y = Math.min(carry.y, DOG_CARRY_MAX_M);
      }
      // The P05 cook's tucked left hand sits below the cooler tray's final lift.
      // Back out with the shelf grip, as at the sink, before bringing the tray in.
      const shortCoolerPickup = lot.at === "cooler" && cargo === "produce" &&
        this.people.some(p => p.staff_id === id && p.preset === "p05");
      const bilateralProduce = worker.role === "cook" && cargo === "produce" && isBilateralProduce(assignment);
      const backWithLoad = worker.role === "cook" && (bilateralProduce || (cargo === "produce" || cargo === "side-dressing") && lot.at === "sink" ||
          cargo === "pasta-pan" && lot.at === "pasta" || shortCoolerPickup) ||
        worker.archetype === "optimus" && ((cargo === "produce" && (lot.at === "cooler" || lot.at === "sink")) ||
          (cargo === "side-lemons" && lot.at === "cooler") ||
          (cargo === "side-dressing" && lot.at === "sink") ||
          (cargo === "dry-pasta" && lot.at === "pantry") ||
          (cargo === "pasta-pan" && lot.at === "pasta"));
      motion = {
        job: assignment.id,
        source: lot.at,
        stance: [...worker.position],
        yaw,
        // Lift off the shelf, drainboard or grate first, then back out with the
        // opposed grip. Pulling the loaded wrist in folds the elbow into the shoulder cover.
        steps: backWithLoad ? [lift] : [lift, clear, carry],
        index: 0,
        cleared: false,
      };
      this.withdrawals.set(id, motion);
      // Straightening the waist as soon as the fingers take the weight
      // swings the loaded hand against the rinse supply.
      if (sinkLift) motion.liftGrip = this.options.cadFleet.saveWorkGrip(id);
      if (worker.archetype === "optimus" && (cargo === "pasta-pan" || (cargo === "produce" || cargo === "side-lemons") && lot.at === "cooler" ||
          cargo === "side-dressing" && lot.at === "sink" || cargo === "dry-pasta" && lot.at === "pantry")) {
        // Lift a seated tray with the wrist attitude that secured its handle.
        // Rotating here sweeps the produce tray into the shelf or the pasta hotel into the bean carrier.
        const attitude = new Quaternion();
        if (this.options.cadFleet.readToolFrame(id, this.at, attitude)) {
          motion.liftAttitude = attitude;
          if (cargo === "pasta-pan" && this.options.controller.worldPhysics?.has(id)) {
            // The walking stance lowers the loaded hand over the grate.
            // Leave clearance for the knee bend before taking the first step.
            motion.liftHeight = lift.y = this.at.y + .115;
            attitude.premultiply(new Quaternion().setFromAxisAngle(new Vector3(Math.sin(yaw), 0, Math.cos(yaw)), .080));
            motion.loadUpInWrist = new Vector3(0, 1, 0)
              .applyQuaternion(this.props.cargo.get(cargo)!.getWorldQuaternion(new Quaternion()))
              .applyQuaternion(attitude.clone().invert());
          }
        }
      }
    }
    const goal = motion.steps[motion.index];
    const bilateralLift = worker.role === "cook" && cargo === "produce" && isBilateralProduce(assignment);
    // Taking the washed tray's weight, Optimus may set its feet once more. Its body then sways by several centimetres and the
    // hand with it. To leave, the tray has to be high enough. Waiting for the exact point let the robot stand up again where it
    // was, the thumb below the rinse supply.
    const outOfSink = goal && worker.archetype === "optimus" && cargo === "produce" && motion.source === "sink" &&
      this.options.controller.worldPhysics?.has(id) && this.palm(id, this.at) && Math.abs(this.at.y - goal.y) < .025 &&
      Math.hypot(this.at.x - goal.x, this.at.z - goal.z) < .035;
    if (goal && this.palm(id, this.at) && (outOfSink || this.at.distanceTo(goal) < (bilateralLift ? 0.010 : 0.025)) &&
        (!bilateralLift || this.props.produceCarry.lastSpeedMps() < 0.04)) {
      motion.index++;
      if (motion.index === motion.steps.length) {
        const vis = this.options.cadFleet.visuals.get(id);
        if (vis) this.carryLocal.set(id, vis.container.worldToLocal(this.at.clone()));
        if (vis && (cargo === "produce" && (lot.at === "cooler" || lot.at === "sink") ||
            cargo === "dry-pasta" && lot.at === "pantry") && worker.archetype === "optimus") {
          const wrist = new Quaternion();
          const tray = this.props.cargo.get(cargo)!;
          if (this.options.cadFleet.readToolFrame(id, this.at, wrist)) {
            motion.loadUpInWrist = new Vector3(0, 1, 0).applyQuaternion(tray.getWorldQuaternion(new Quaternion()))
              .applyQuaternion(wrist.invert());
            if (this.options.controller.worldPhysics?.has(id)) {
              motion.liftGrip = this.options.cadFleet.saveWorkGrip(id);
              motion.liftHeight = this.at.y;
            }
          }
        }
        // Plan for the far corner of extended pans, trays and the quadruped arm through turns.
        const extended = worker.role === "arm-dog" || ((worker.role === "cook" || worker.archetype === "optimus") && cargo === "dry-pasta") || cargo === "produce" ||
          cargo === "broccoli-stock" || cargo === "side-lemons" || cargo === "side-dressing" || cargo === "side-pan" ||
          cargo === "pasta-pan" || cargo === "soup-pan";
        const load = extended && cargo ? this.props.cargo.get(cargo) : undefined;
        if (load) {
          if (worker.role === "cook" && (assignment.id === "load-veg" || cargo === "side-pan")) {
            const gripYaw = this.people.find((p) => p.staff_id === id)!.root.yaw;
            const front = new Vector3(1, 0, 0).applyQuaternion(load.getWorldQuaternion(new Quaternion()));
            // Preserve the actual grasp left by whoever delivered the carrier to
            // the board. Turn the cook so the tray comes square to the range roller.
            // The side GN is presented handle-out for the serving ladle. The cook can reach
            // that rim from the opposite side of the 96-inch pass table.
            const shelfYaw = this.stations[assignment.station].yaw + (assignment.id === "broccoli-pass" ? Math.PI : 0);
            const facing = shelfYaw + gripYaw - Math.atan2(-front.z, front.x);
            motion.deliveryYaw = Math.atan2(Math.sin(facing), Math.cos(facing));
          }
          const b = new Box3().setFromObject(load);
          const [x, y] = worker.position;
          const atLift = Math.hypot(
            Math.max(Math.abs(b.min.x - x), Math.abs(b.max.x - x)),
            Math.max(Math.abs(-b.min.z - y), Math.abs(-b.max.z - y)),
          );
          const fromHand = Math.hypot(
            Math.max(Math.abs(b.min.x - this.at.x), Math.abs(b.max.x - this.at.x)),
            Math.max(Math.abs(b.min.z - this.at.z), Math.abs(b.max.z - this.at.z)),
          );
          const radius = 0.05 + Math.max(atLift, worker.role === "cook" ? 0.36 + fromHand : 0);
          const map = this.options.controller.map;
          // A parked pan or provision bin can project past the surveyed range front.
          // Reserve the solids that intersect the moving pan's height through a turn.
          const cookware = worker.role === "cook" && (motion.source === "pasta" || motion.source === "soup")
            ? this.parkedCookware(cargo!, b.min.y, b.max.y) : [];
          const obstacles = [...map.static_aabbs, ...cookware];
          // Try the full turning circle first. In a narrow aisle reserve the largest
          // connected corridor, letting the swept articulated body check each turn.
          const radii = [radius];
          for (let r = radius - 0.06; r > 0.52; r -= 0.06) radii.push(r);
          this.loadedAisles.set(id, {
            radius, cookware,
            maps: radii.map((r) =>
              new KitchenWalkMap(map.room_width_m, map.room_depth_m, obstacles, r, 1.85)
            ),
          });
        }
      }
    }
    if (motion.index === motion.steps.length) {
      if (motion.cleared) return false;
      const backingFromRange = !!motion.liftAttitude && motion.source === "pasta" && cargo === "pasta-pan";
      const backingFromSink = worker.archetype === "optimus" && motion.source === "sink" && cargo === "produce" &&
        this.options.controller.worldPhysics?.has(id);
      // Keep the settled wrist facing the range until the feet have completed
      // the narrow passage between the bean carrier and the stockpot.
      const toleranceM = backingFromRange ? .025 : .035;
      const now = this.batch!.elapsedS;
      if (worker.archetype === "optimus" && cargo === "side-lemons" && motion.source === "cooler" &&
          motion.exit && !motion.opening) {
        const accepted = this.contacts.last?.agents.get(id);
        const leaf = accepted && accepted.fraction < .02 && accepted.contacts.find(c => c.a.agent === cargo &&
          c.b.agent === "fx_walkin_cooler_14x16_cam_door" && !c.compliant &&
          Math.abs(-Math.sin(motion.yaw) * c.normal[0] + Math.cos(motion.yaw) * c.normal[1]) > .75);
        if (!leaf) motion.blockedSince = undefined;
        else if (now - (motion.blockedSince ??= now) >= .25) {
          // The lifted caddy has reached the side of the open leaf. Keep the same
          // grip and heading. Take a short step off the measured face before backing
          // the rest of the way out on the parallel line through that new stance.
          const dx = 2 * toleranceM * leaf.normal[0], dy = 2 * toleranceM * leaf.normal[1];
          const step: FloorPoint = [worker.position[0] + dx, worker.position[1] + dy];
          if (this.walkMap.clear(worker.position, step)) {
            motion.exit = step;
            motion.opening = true;
            motion.stance = [motion.stance[0] + dx, motion.stance[1] + dy];
            this.docks.set(id, step);
            this.options.controller.setTaskPath(id, [[...step, 0]], "Step the loaded caddy off the cooler door",
              {yaw: motion.yaw, toleranceM: .005, faceDockOnApproach: true});
          }
        }
      }
      if (backingFromRange && motion.exit) {
        const accepted = this.contacts.last?.agents.get(id);
        const hit = accepted && accepted.fraction < .02 && accepted.contacts.some(c =>
          !c.compliant && c.a.agent === cargo && c.b.fixture?.startsWith("vessel:") && Math.abs(c.normal[2]) < .75);
        if (!hit) motion.blockedSince = undefined;
        else if (now - (motion.blockedSince ??= now) >= .25) {
          // After a loaded rim is stopped, its planned approach no longer describes the measured
          // hardware. Preserve the accepted wrist while the feet step off the stopped surface.
          const cad = this.options.cadFleet, vis = cad.visuals.get(id);
          if (vis && motion.liftAttitude && cad.readToolFrame(id, this.at, motion.liftAttitude)) {
            this.carryLocal.set(id, vis.container.worldToLocal(this.at.clone()));
          }
          const robot = this.options.controller.robots.find(r => r.id === id);
          if (robot) motion.yaw = robot.yaw_rad;
          motion.exit = undefined;
          motion.opening = true;
          motion.blockedSince = undefined;
          this.options.controller.setTaskPath(id, [[...worker.position, 0]], "Hold the stopped pan",
            {yaw: motion.yaw, toleranceM: .005, faceDockOnApproach: true});
        }
      }
      const bilateralSoupExit = worker.role === "cook" && cargo === "produce" && assignment.id === "return-veg-tray" && motion.source === "soup";
      if (!motion.exit) {
        // A bilateral produce lift holds both hands extended over the prep board; a diagonal
        // peer-avoiding retreat slides the right index finger across the parked prep knife
        // before clearing the counter depth, so back straight off the board first.
        if (worker.role === "cook" && motion.source === "board" && !bilateralLift) {
          motion.exit = this.retreatFromStation(worker, motion.stance, motion.yaw);
        }
        const sweep = this.loadedAisles.get(id);
        const dogBackOffset = this.armDogShoulderDelta(worker);
        // The usual 56 cm clears the bar but leaves the tray over
        // the sink. Back out by the measured reach of its far corner; for bilateral empty
        // return from soup, stay centered in the range/speedrack aisle (0.56 m).
        const backsteps = (backingFromSink && sweep ? [Math.max(.56, sweep.radius)] : sweep?.cookware.length && !bilateralSoupExit
          ? [Math.min(STAFF_FACING_WALK_MAX_M - 0.08, sweep.radius), 0.56, 0.46, 0.36, 0.25]
          : [0.56, 0.46, 0.36, 0.25]).map((d) => Math.max(0.25, d - dogBackOffset));
        if (worker.role === "cook" && sweep) {
          let cabinet: KitchenAabb | undefined;
          if (motion.source === "warmer" && cargo === "side-pan") {
            cabinet = this.options.controller.map.static_aabbs.find(fixture => fixture.id === this.stations.warmer.fixture);
          } else if (motion.source === "cooler" && cargo === "side-lemons") {
            // The open walk-in leaf projects into the aisle. Back the loaded caddy past its tip before turning.
            const leaf = this.options.scene.getObjectByName("fx_walkin_cooler_14x16_cam_door");
            if (leaf) {
              const box = new Box3().setFromObject(leaf, true);
              cabinet = {id: leaf.name, min_m: [box.min.x, -box.max.z, box.min.y],
                max_m: [box.max.x, -box.min.z, box.max.y]};
            }
          }
          if (cabinet) {
            const distance = loadedCabinetBackstep(motion.stance, motion.yaw, cabinet, sweep.radius);
            if (distance > backsteps[0]!) backsteps.unshift(Math.min(distance, STAFF_FACING_WALK_MAX_M - .02));
          }
        }
        if (backingFromRange) {
          if ((motion.retryAfter ?? 0) > now) return true;
          const pan = this.props.cargo.get(cargo)!;
          const box = new Box3().setFromObject(pan, true);
          const load: KitchenAabb = {id: cargo, min_m: [box.min.x, -box.max.z, box.min.y],
            max_m: [box.max.x, -box.min.z, box.max.y]};
          const parked = this.parkedCookware(cargo, box.min.y - toleranceM, box.max.y + toleranceM,
            this.contacts.world.fixtureIds());
          const stance = worker.position;
          motion.exit = loadedRangeExit(stance, motion.yaw, backsteps, load, parked, toleranceM, this.walkMap,
            motion.opening ? this.contacts.world.skin : undefined);
          if (motion.exit) {
            motion.opening = false;
          } else {
            motion.exit = fittedRangeDeparture({stance, yaw: motion.yaw, load, pose: kitchenLocalPoseFromThreeMatrix(pan.matrixWorld),
              parts: this.contacts.world.agentSolids(cargo).map(s => s.solid), parked, tolerance: toleranceM,
              floor: this.walkMap, skinM: this.contacts.world.skin});
            if (!motion.exit) {
              motion.retryAfter = now + .25;
              return true;
            }
            motion.opening = true;
          }
          motion.retryAfter = undefined;
        }
        for (const distance of backsteps) {
          if (motion.exit) break;
          const exit: FloorPoint = [
            motion.stance[0] - distance * Math.cos(motion.yaw),
            motion.stance[1] - distance * Math.sin(motion.yaw),
          ];
          if (backingFromSink && sweep && !sweep.maps.some(map => map.clear(exit, exit))) continue;
          if (this.walkMap.clear(motion.stance, exit)) {
            motion.exit = exit;
            break;
          }
        }
        if (!motion.exit) return true;
        const [x, y] = motion.exit;
        this.docks.set(id, motion.exit);
        this.claimedTarget.delete(id);
        this.ready.delete(id);
        if (worker.role === "cook") {
          // Keep the accepted handle until the pan clears the freezer jamb or
          // neighbouring range vessels. Regrasping here can sweep the loaded tray sideways.
          const physical = this.props.loadFor(this.batch!, id);
          const mass = physical?.kg ?? lot.kg + 0.28;
          const bilateralProduce = cargo === "produce" && isBilateralProduce(assignment);
          const cookPreset = this.people.find(p => p.staff_id === id)?.preset;
          const keepPinch = !bilateralProduce && (motion.source === "sink" || motion.source === "board" ||
            (motion.source === "pantry" && (cargo === "beans" || cargo === "dry-pasta")) ||
            (motion.source === "cooler" && (cargo === "side-lemons" || cargo === "produce")) ||
            (motion.source === "soup" && cargo === "produce") ||
            (motion.source === "freezer" && cargo === "broccoli-stock") ||
            (motion.source === "pasta" && cargo === "pasta-pan") ||
            ((motion.source === "combi" || motion.source === "warmer") && cargo === "side-pan")) &&
            mass < HEAVY_DUAL_HAND_THRESHOLD_KG;
          this.crew.dispatch({
            staff_id: id,
            seq: ++this.commandSeq,
            goal: { x, y, yaw: motion.yaw },
            walk_facing_rad: motion.yaw,
            activity: "carry",
            carry_hand: bilateralProduce || !keepPinch ? "both" : "right",
            free_hand: keepPinch && motion.source === "cooler" ? "tuck" : undefined,
            keep_grip: keepPinch || cargo === "soup-pan" || bilateralProduce,
            grip_frame: bilateralProduce
              ? bilateralProduceGripFrame(bilateralProduceWristFlex(cookPreset, assignment, motion.source === "soup"), motion.source === "soup" ? 0.75 : undefined)
              : undefined,
            max_walk_accel_m_s2: bilateralProduce ? PRODUCE_CARRY_WALK_ACCEL_M_S2 : undefined,
            max_yaw_rate_rad_s: bilateralProduce ? PRODUCE_CARRY_YAW_RATE_RAD_S : undefined,
            max_yaw_accel_rad_s2: bilateralProduce ? PRODUCE_CARRY_YAW_ACCEL_RAD_S2 : undefined,
            max_hand_accel_m_s2: bilateralProduce ? PRODUCE_CARRY_HAND_ACCEL_M_S2 : undefined,
            load: this.measuredStaffLoad(id, cargo!) ??
              { id: cargo!, mass_kg: mass, size_m: [0.30, 0.22, 0.10] },
          });
        } else {this.options.controller.setTaskPath(id, [[x, y, 0]], "Clear the shelf", {
            yaw: motion.yaw,
            toleranceM: motion.opening ? .005 : toleranceM,
            faceDockOnApproach: backingFromRange || backingFromSink,
          });}
      }
      const arrival = motion.opening ? .005 : backingFromRange ? toleranceM : bilateralLift ? .032 : .055;
      const bilateralStillMoving = bilateralLift && (this.people.find(p => p.staff_id === id)?.speed_m_s ?? 0) > 0.06;
      if (Math.hypot(worker.position[0] - motion.exit[0], worker.position[1] - motion.exit[1]) > arrival || bilateralStillMoving) {
        return true;
      }
      if (backingFromSink) {
        // Keep the feet on the withdrawal dock for the turn. The walking
        // controller drives forward even when the next aisle is side-on.
        const heading = motion.yaw - Math.PI / 2;
        const midHeading = motion.yaw - Math.PI / 4;
        // Lifted out over the sink, the tray has Optimus bent forward at the waist. Carried so, its balance stood 9 to
        // 10 cm ahead of the middle of its feet, the soles ending at 9.5 cm: it fell turning here, and at its stops on
        // the way to the board. It straightens up here first, which leaves 4 cm, and only while it stands: with a step
        // still to come it fell in two of three test starts.
        const physics = this.options.controller.worldPhysics;
        if (physics?.has(id) && motion.upright !== "done") {
          const r = physics.read(id), bent = this.options.cadFleet.saveWorkGrip(id)?.waistPitch ?? 0;
          motion.upright = r?.controller.standing && !r.fallen ? "straightening" : undefined;
          if (!r || !motion.upright) return true;
          motion.straightenedS = (motion.straightenedS ?? 0) + this.stepSeconds;
          if ((bent < -.02 || (r.angles["waist.pitch"] ?? 0) < -.04) && motion.straightenedS < straightenMaxS) return true;
          motion.upright = "done";
          // The tray is let down for the walk with the waist as it is now, its elbow making up for the turn.
          if (motion.liftGrip) motion.liftGrip = straightened(motion.liftGrip, bent - (motion.liftGrip.waistPitch ?? 0), 3);
        }
        if (!motion.sinkCorner) {
          const [x, y] = motion.exit;
          // The return aisle runs to the right of the drainboard. Split the
          // 90-degree loaded pivot into two 45-degree stance targets so delayed
          // readback does not overspin into a self-collision.
          motion.sinkCorner = motion.exit;
          this.options.controller.setTaskPath(id, [[x, y, 0]], "Face the board aisle", {
            yaw: midHeading, toleranceM, faceDockOnApproach: true,
          });
          return true;
        }
        // Walk the load clear of the corner on short placement steps
        // before accelerating into the aisle with the arm extended.
        const stance = this.options.controller.worldPhysics?.read(id);
        if (!stance || stance.fallen) return true;
        if (!motion.sinkTurnedMid) {
          if (Math.cos(stance.yaw - midHeading) < Math.cos(.18) || Math.abs(stance.yawRate) > 0.35) return true;
          motion.sinkTurnedMid = true;
          const [x, y] = motion.sinkCorner;
          this.options.controller.setTaskPath(id, [[x, y, 0]], "Face the board aisle", {
            yaw: heading, toleranceM, faceDockOnApproach: true,
          });
          return true;
        }
        if (Math.cos(stance.yaw - heading) < Math.cos(.035)) return true;
        const sweep = this.loadedAisles.get(id);
        if (!sweep) return true;
        const [x, y] = motion.sinkCorner;
        const from = motion.exit;
        const advanced = Math.hypot(from[0] - x, from[1] - y);
        if (advanced < 1e-6 && Math.abs(stance.yawRate) > 0.15) return true;
        if (advanced < sweep.radius - 1e-6) {
          const d = nextDrainboardStepM(advanced, sweep.radius);
          const next: FloorPoint = [x + d * Math.cos(heading), y + d * Math.sin(heading)];
          if (!sweep.maps.some(map => map.clear(from, next))) return true;
          motion.exit = next;
          this.docks.set(id, next);
          this.options.controller.setTaskPath(id, [[...next, 0]], "Clear the drainboard", {
            yaw: heading, toleranceM, faceDockOnApproach: true,
          });
          return true;
        }
        // Undo the lifted shoulder compensation while still planted at the clear
        // placement dock so the tray does not drop during the first walking stride.
        if (motion.liftGrip) {
          const {feet} = stance.controller;
          if (!motion.sinkLowered && (Math.hypot(stance.vxBody, stance.vyBody) > 0.03 ||
              feet.length !== 2 || !feet.every(foot => foot.stance && foot.fz > 0 && foot.plan === null))) return true;
          motion.sinkLowered = true;
          return true;
        }
        // Let the pelvis height settle out of the stand-controller rise before
        // switching from placement to corridor walking. Because the biped starts
        // rising 0.4 s after the last step, use the full drainboardSettleS (0.45 s)
        // window so a brief pause at walking height cannot launch mid-rise.
        motion.sinkExitStance = observeSinkStance(motion.sinkExitStance, stance.t[2], this.stepSeconds);
        if (motion.sinkExitStance.stableS < drainboardSettleS) return true;
        // The fleet can counterbalance the load during placement only
        // with live readback. Otherwise wait for both feet to take weight
        // before switching from the placement target to a walking command.
        if (this.options.controller.worldPhysics?.synchronousReadback !== true) {
          const {feet} = stance.controller;
          if (feet.length !== 2 || !feet.every(foot => foot.stance && foot.fz > 0)) return true;
        }
      }
      if (motion.opening) {
        motion.exit = undefined;
        motion.opening = false;
        motion.blockedSince = undefined;
        return true;
      }
      if (bilateralSoupExit) {
        const cook = this.people.find(p => p.staff_id === id);
        if (cook) {
          if (!motion.tuckTarget) {
            const rims = this.props.produceCarry.grips();
            const mid = rims.right.clone().lerp(rims.left, 0.5);
            const carryReach = cook.preset === "p95" ? 0.50 : cook.preset === "p05" ? 0.42 : 0.44;
            const carryZ = cook.preset === "p95" ? 1.24 : cook.preset === "p05" ? 1.09 : 1.16;
            const desK = cookLocalToWorld(cook.root, [0, carryReach, carryZ]);
            const delta = new Vector3(desK[0], desK[2], -desK[1]).sub(mid);
            motion.tuckTarget = rims.right.clone().add(delta);
            motion.tuckLeft = rims.left.clone().add(delta);
            this.claimedTarget.set(id, motion.tuckTarget);
            this.crew.dispatch({
              staff_id: id,
              seq: ++this.commandSeq,
              goal: { x: cook.root.x, y: cook.root.y, yaw: motion.yaw },
              walk_facing_rad: motion.yaw,
              activity: "prep",
              gesture: "touch",
              carry_hand: "both",
              left_pinch: true,
              preserve_work_grip: true,
              work_point: { x: motion.tuckTarget.x, y: -motion.tuckTarget.z, z: motion.tuckTarget.y },
              left_work_point: { x: motion.tuckLeft.x, y: -motion.tuckLeft.z, z: motion.tuckLeft.y },
              grip_frame: bilateralProduceGripFrame(0, 0.75),
              max_walk_accel_m_s2: PRODUCE_CARRY_WALK_ACCEL_M_S2,
              max_yaw_rate_rad_s: PRODUCE_CARRY_YAW_RATE_RAD_S,
              max_yaw_accel_rad_s2: PRODUCE_CARRY_YAW_ACCEL_RAD_S2,
              max_hand_accel_m_s2: PRODUCE_CARRY_HAND_ACCEL_M_S2,
              load: this.measuredStaffLoad(id, "produce"),
            });
            return true;
          }
          if (!this.palm(id, this.at) || this.at.distanceTo(motion.tuckTarget) > 0.010 ||
              this.props.produceCarry.lastSpeedMps() >= 0.04) {
            return true;
          }
          // Recompute loaded turning circle from the tucked waist-level carry posture.
          const load = this.props.cargo.get("produce");
          if (load) {
            const b = new Box3().setFromObject(load);
            const [cx, cy] = worker.position;
            const atTuck = Math.hypot(
              Math.max(Math.abs(b.min.x - cx), Math.abs(b.max.x - cx)),
              Math.max(Math.abs(-b.min.z - cy), Math.abs(-b.max.z - cy)),
            );
            const fromHand = Math.hypot(
              Math.max(Math.abs(b.min.x - this.at.x), Math.abs(b.max.x - this.at.x)),
              Math.max(Math.abs(b.min.z - this.at.z), Math.abs(b.max.z - this.at.z)),
            );
            const radius = 0.05 + Math.max(atTuck, 0.36 + fromHand);
            const map = this.options.controller.map;
            const radii = [radius];
            for (let r = radius - 0.06; r > 0.52; r -= 0.06) radii.push(r);
            this.loadedAisles.set(id, {
              radius, cookware: [],
              maps: radii.map(r => new KitchenWalkMap(map.room_width_m, map.room_depth_m, map.static_aabbs, r, 1.85)),
            });
          }
        }
      }
      motion.sinkLowered = false;
      motion.cleared = true;
      this.routes.delete(id);
      return false;
    }
    const aim = motion.steps[motion.index]!, key = [assignment.id, "withdraw", motion.index].join("/");
    if (this.routes.get(id) === key) return true;
    this.routes.set(id, key);
    this.ready.delete(id);
    this.intermediate.delete(id);
    // A planted biped can be inside the 8 mm pickup dock but more than one
    // foot-placement increment from its centre. Reissuing the measured pose
    // as a new dock bends the knees and sweeps the loaded pan into the rest.
    // Keep the pickup goal through the lift, then back out from the actual stance.
    const pickup = this.docks.get(id);
    const hold = motion.source === "pasta" && cargo === "pasta-pan" && motion.liftHeight !== undefined &&
      pickup && Math.hypot(pickup[0] - motion.stance[0], pickup[1] - motion.stance[1]) <= precisionDockM
      ? pickup : motion.stance;
    this.docks.set(id, hold);
    this.claimedTarget.set(id, aim);
    const [x, y] = hold;
    if (worker.role === "cook") {
      const bilateralProduce = cargo === "produce" && isBilateralProduce(assignment);
      const cookPreset = this.people.find(p => p.staff_id === id)?.preset;
      const rims = cargo === "soup-pan" ? this.props.hotPan.grips()
        : bilateralProduce ? this.props.produceCarry.grips() : undefined;
      const left = rims?.left.sub(rims.right).add(aim);
      this.crew.dispatch({
        staff_id: id,
        seq: ++this.commandSeq,
        goal: { x, y, yaw: motion.yaw },
        activity: "prep",
        gesture: "touch",
        carry_hand: left ? "both" : undefined,
        work_point: { x: aim.x, y: -aim.z, z: aim.y },
        left_work_point: left && { x: left.x, y: -left.z, z: left.y },
        left_pinch: bilateralProduce,
        grip_frame: bilateralProduce
          ? bilateralProduceGripFrame(bilateralProduceWristFlex(cookPreset, assignment, motion.source === "soup"), motion.source === "soup" ? 0.75 : undefined)
          : undefined,
        max_hand_accel_m_s2: bilateralProduce ? PRODUCE_CARRY_HAND_ACCEL_M_S2 : undefined,
        load: bilateralProduce ? this.measuredStaffLoad(id, "produce") : undefined,
        free_hand: !left && motion.source === "cooler" ? "tuck" : undefined,
      });
    } else {this.options.controller.setTaskPath(
        id,
        [[x, y, 0]],
        "Withdraw " + this.batch!.label(assignment.id),
        { yaw: motion.yaw, toleranceM: 0.035 },
      );}
    return true;
  }
  private retreatFromStation(worker: MealWorker, stance: FloorPoint, yaw: number, footprint?: {halfX: number; halfY: number}) {
    const nearby: FloorPoint[] = [];
    for (const other of this.lastPanel) {
      if (
        other.id !== worker.id &&
        Math.hypot(other.position[0] - stance[0], other.position[1] - stance[1]) < 1.25
      ) {
        nearby.push(other.position);
      }
    }
    return this.walkMap.retreat(worker.position, stance, yaw, nearby, footprint);
  }
  private parkingAisleClear(robot: string, from: FloorPoint, bay: FloorPoint, radius: number,
    footprint = {halfX: radius, halfY: radius}) {
    if (!this.walkMap.clear(from, bay, footprint)) return false;
    const frame = this.contacts.last, world = this.contacts.world;
    if (!frame) return false;
    const peers = [...this.options.controller.robots.map(r => r.id), ...this.people.map(p => p.staff_id)];
    const dx = bay[0] - from[0], dy = bay[1] - from[1];
    for (const peer of peers) {
      if (peer === robot) continue;
      const accepted = frame.agents.get(peer);
      if (!accepted) return false;
      for (const id of [peer, ...Object.keys(accepted.carried)]) {
        const pose = world.committedPose(id);
        if (!pose) return false;
        const solids = world.agentSolids(id);
        if (!solids.length || solids.some(s => !pose.links[s.link])) return false;
        const outline = solidsFootprint(solids.map(s => ({shape: s.solid, pose: pose.links[s.link]!})));
        // Translating the peer's hull by the drive vector puts both endpoints in the
        // destination frame. Their convex hull encloses every intermediate position.
        const swept = convexHull([...outline, ...outline.map(([x, y]): FloorPoint => [x + dx, y + dy])]);
        if (hullDistance(bay, swept) <= radius) return false;
      }
    }
    return true;
  }
  private boardParking(worker: MealWorker, yaw: number) {
    const fixtures = this.options.controller.map.static_aabbs;
    const board = fixtures.find(f => f.id === this.stations.board.supportingFixture);
    if (!board) return;
    const opposite = fixtures.filter(f => f.id.startsWith("preptable-prep-") &&
      f.max_m[1] < board.min_m[1] && f.min_m[0] < board.max_m[0] && f.max_m[0] > board.min_m[0])
      .sort((a, b) => b.max_m[1] - a.max_m[1])[0];
    const north = fixtures.filter(f => f.id.startsWith("preptable-prep-") &&
      f.min_m[1] > board.max_m[1] && f.min_m[0] < board.max_m[0] && f.max_m[0] > board.min_m[0])
      .sort((a, b) => a.min_m[1] - b.min_m[1])[0];
    if (!opposite || !north) return;
    // Once the open pads clear the tray, back between the worktops. Round their west
    // end and wait on the far side so the cook has room to reach the board from the east.
    const aisleY = (board.min_m[1] + opposite.max_m[1]) / 2;
    const body = ARCHETYPE_CATALOG.optimus!;
    const turnRadius = Math.hypot(body.hull_half_len_m, body.hull_half_wid_m);
    const aligned = dockedChassisFootprint(Math.PI / 2, body);
    // Leave a turning radius at the wall and a north-facing half-chassis at the table edge.
    const laneX = (turnRadius + board.min_m[0] - aligned.halfX) / 2;
    const centre: FloorPoint = [worker.position[0], aisleY], corner: FloorPoint = [laneX, aisleY];
    const bay: FloorPoint = [laneX, (board.max_m[1] + north.min_m[1]) / 2];
    if ((aisleY - worker.position[1]) * Math.sin(yaw) >= 0) return;
    if (this.walkMap.clear(worker.position, centre, dockedChassisFootprint(yaw, body, 0)) &&
      this.parkingAisleClear(worker.id, centre, corner, turnRadius) &&
      this.parkingAisleClear(worker.id, corner, bay, turnRadius, aligned)) return {centre, corner, bay, turnRadius};
  }
  /** The empty arm stays extended during the backstep. Clear the entire
   * fitted leaf swing before the next worker can claim the cooler. */
  private coolerBackstep(worker: MealWorker, yaw: number): FloorPoint | undefined {
    const leaf = this.options.scene.getObjectByName(walkInLeaves.cooler);
    const local = leaf && this.walkInLeafLocalBox(walkInLeaves.cooler, leaf);
    const world = this.contacts.world, pose = world.committedPose(worker.id);
    const solids = world.agentSolids(worker.id);
    if (!leaf || !local || !pose || !solids.length || solids.some(s => !pose.links[s.link])) return;
    const hinge = leaf.getWorldPosition(new Vector3()), scale = leaf.getWorldScale(new Vector3());
    const radius = Math.hypot(Math.max(Math.abs(local.min.x), Math.abs(local.max.x)) * scale.x,
      Math.max(Math.abs(local.min.z), Math.abs(local.max.z)) * scale.z);
    // Separate along the withdrawal axis, even if a finger sweeps sideways.
    // The last 65 mm can be accepted by the exit controller, leaving 35 mm.
    const outline = solidsFootprint(solids.map(s => ({shape: s.solid, pose: pose.links[s.link]!})));
    if (!outline.length) return;
    const c = Math.cos(yaw), s = Math.sin(yaw);
    const reach = Math.max(...outline.map(([x, y]) => (x - hinge.x) * c + (y + hinge.z) * s));
    const back = Math.max(0, radius + reach + .10);
    const exit: FloorPoint = [worker.position[0] - back * c, worker.position[1] - back * s];
    if (this.walkMap.clear(worker.position, exit)) return exit;
  }
  private releasingHandle(worker: MealWorker, assignment?: MealAssignment) {
    const release = this.releasing.get(worker.id);
    if (!release || release.job === assignment?.id) return false;
    const valvePalm = (release.job === "soup-water" || release.job === "water") && worker.archetype === "g1";
    if (release.exit) {
      if (release.station === "combi" && !release.clearOfStation && worker.role !== "cook") {
        const oven = this.options.controller.map.static_aabbs.find(b => b.id === this.stations.combi.fixture);
        const pose = this.contacts.world.committedPose(worker.id);
        if (oven && pose) {
          const leaf = this.options.scene.getObjectByName("fx_combi_rollin_1_cavity_door");
          const swept = leaf ? new Box3().setFromObject(leaf, true) : null;
          const southEdge = Math.min(oven.min_m[1], swept && !swept.isEmpty() ? -swept.max.z : oven.min_m[1]);
          const doorRadius = oven.max_m[1] - oven.min_m[1];
          const westEdge = Math.min(oven.min_m[0] - doorRadius, swept && !swept.isEmpty() ? swept.min.x : oven.min_m[0] - doorRadius);
          const footprint = solidsFootprint(this.contacts.world.agentSolids(worker.id)
            .map(s => ({ shape: s.solid, pose: pose.links[s.link] ?? pose.root })));
          if (footprint.length) {
            const robotNorthY = Math.max(...footprint.map(([, y]) => y));
            const robotEastX = Math.max(...footprint.map(([x]) => x));
            if (robotNorthY <= southEdge - .10 || robotEastX <= westEdge - .10) release.clearOfStation = true;
          }
        }
      }
      // Reach the aisle centre before the far hand can swing back toward the soup rim.
      const tolerance = release.job === "soup-pass" ? 0.03 : 0.065;
      const dx = worker.position[0] - release.exit[0], dy = worker.position[1] - release.exit[1];
      let atExit = Math.hypot(dx, dy) <= tolerance;
      if (release.job === "produce" && release.station === "sink" && worker.archetype === "optimus" &&
          !release.unheld && this.options.controller.worldPhysics) {
        const reading = this.options.controller.worldPhysics.read(worker.id);
        if (reading?.fallen) release.fellOnExit = true;
        if (release.fellOnExit) {
          // Recovery can land the feet beside the waypoint. Require the
          // planned setback from the sink, but don't step sideways just
          // to regain the centreline once the whole body has cleared it.
          if (!reading || reading.fallen || reading.controller.feet.length !== 2 ||
              !reading.controller.feet.every(f => f.stance)) return true;
          const c = Math.cos(release.yaw), s = Math.sin(release.yaw);
          const depth = (release.stance[0] - worker.position[0]) * c + (release.stance[1] - worker.position[1]) * s;
          if (!atExit && (depth < .29 - tolerance || dx * c + dy * s > tolerance)) return true;
          const world = this.contacts.world, fixture = this.stations.sink.fixture;
          const tray = this.batch!.lots.produce;
          if (tray.holder || tray.at !== "sink" || !world.committedPose(worker.id) ||
              !this.contacts.supportsResting("produce", fixture) ||
              world.gapsBetween({agent: worker.id}, {fixture: "fx_" + fixture.replaceAll("-", "_")}, .055).length ||
              ["produce", "rinse-supply", "rinse-sprayer"].some(agent => !world.committedPose(agent) ||
                world.gapsBetween({agent: worker.id}, {agent}, .055).length)) return true;
          atExit = true;
        }
      }
      if (!atExit) {
        const stopped = this.contacts.last?.agents.get(worker.id);
        if (worker.role !== "cook" && release.clearOfStation && stopped && stopped.fraction < .02 &&
            this.batch!.elapsedS >= (release.cookwareCheckAt ?? 0)) {
          const robot = this.options.controller.robots.find(r => r.id === worker.id);
          const legGoal = robot?.active_path[robot.active_path_idx];
          const dx = (legGoal?.[0] ?? release.exit[0]) - worker.position[0];
          const dy = (legGoal?.[1] ?? release.exit[1]) - worker.position[1];
          const hit = stopped.contacts.find(c => {
            if (c.compliant || c.a.fixture || c.b.fixture) return false;
            const selfA = c.a.agent === worker.id, selfB = c.b.agent === worker.id;
            const peer = selfA ? c.b.agent : selfB ? c.a.agent : undefined;
            if (!peer || peer === worker.id || this.contacts.doorIds.has(peer)) return false;
            const sign = selfA ? 1 : -1;
            return dx * sign * c.normal[0] + dy * sign * c.normal[1] < -this.contacts.world.skin;
          });
          if (hit) {
            const retried = release.cookwareCheckAt !== undefined;
            release.cookwareCheckAt = this.batch!.elapsedS + 0.5;
            const sign = hit.a.agent === worker.id ? 1 : -1;
            const nx = sign * hit.normal[0], ny = sign * hit.normal[1];
            const nLen = Math.hypot(nx, ny);
            let detoured = false;
            if (!retried && nLen > 1e-6) {
              const ux = nx / nLen, uy = ny / nLen;
              const sideY = Math.abs(uy) > 0.25 ? Math.sign(uy) * 0.42 : 0;
              const via: FloorPoint = sideY !== 0
                ? [worker.position[0] + Math.max(0, ux) * 0.12, worker.position[1] + sideY]
                : [worker.position[0] + ux * 0.35, worker.position[1] + uy * 0.35];
              const shiftedExit: FloorPoint = sideY !== 0 ? [release.exit[0], via[1]] : release.exit;
              if (this.walkMap.clear(worker.position, via) && this.walkMap.clear(via, shiftedExit)) {
                release.exit = shiftedExit;
                this.options.controller.setTaskPath(worker.id, [[via[0], via[1], 0], [shiftedExit[0], shiftedExit[1], 0]],
                  "Clear peer on release exit", { yaw: release.yaw, toleranceM: 0.035, faceDockOnApproach: true });
                detoured = true;
              }
            }
            if (!detoured) {
              // Already physically clear of the station; hand off to traffic separation and relax the arm.
              this.releasing.delete(worker.id);
              this.routes.delete(worker.id);
              return false;
            }
          }
        }
        if (worker.role === "cook" && release.object.startsWith("stove-ladle-") && stopped && stopped.fraction < .02 &&
            this.batch!.elapsedS >= (release.cookwareCheckAt ?? 0)) {
          const dx = release.exit[0] - worker.position[0], dy = release.exit[1] - worker.position[1];
          const hit = stopped.contacts.find(c => c.a.agent === worker.id && c.b.fixture?.startsWith("vessel:") &&
            dx * c.normal[0] + dy * c.normal[1] < -this.contacts.world.skin);
          if (hit) {
            release.cookwareCheckAt = this.batch!.elapsedS + 1;
            const route = clearLadleExit(worker.id, worker.position, release.exit, release.yaw, hit,
              this.contacts.world, this.walkMap, STAFF_FACING_WALK_MAX_M);
            if (route) {
              release.exit = route.goal;
              this.crew.dispatch({
                staff_id: worker.id,
                seq: ++this.commandSeq,
                activity: "walk",
                walk_facing_rad: release.yaw,
                via: [{ x: route.via[0], y: route.via[1] }],
                goal: { x: route.goal[0], y: route.goal[1], yaw: release.yaw },
              });
            }
          }
        }
        return true;
      }
      if (worker.archetype === "quad-arm" && release.job === "dry" && !assignment &&
          this.options.controller.worldPhysics?.has(worker.id)) {
        const step = clearDockTurn(worker.position, release.yaw, ARCHETYPE_CATALOG["quad-arm"]!, this.walkMap, tolerance);
        if (step === null) return true;
        if (step) {
          // The middle of its feet is on the place as soon as the last foot lands, while the body still leans over the
          // other three. Sent on then, it lifted a foot that carried weight and fell. So one step from each stand.
          if (!this.options.controller.worldPhysics.read(worker.id)?.controller.standing) return true;
          release.exit = step;
          this.options.controller.setTaskPath(worker.id, [[step[0], step[1], 0]], "Clear the range before turning", {
            yaw: release.yaw, toleranceM: .035, faceDockOnApproach: true,
          });
          return true;
        }
      }
      if (release.rackPassage) {
        const path = release.rackPassage;
        release.rackPassage = undefined;
        release.exit = path[1];
        release.clearOfStation = true;
        this.options.controller.setTaskPath(worker.id, path.map(([x, y]): Vec3 => [x, y, 0]), "Clear the speed racks", {
          yaw: release.yaw, toleranceM: .035, faceDockOnApproach: true,
        });
        return true;
      }
      if (worker.role === "cook" && (release.station === "warmer" || release.station === "dish-return")) {
        this.waiting.set(worker.id, release.exit);
      }
      const parking = release.parking;
      if (parking && !assignment && this.parkingAisleClear(worker.id, worker.position, parking.corner, parking.turnRadius) &&
        this.parkingAisleClear(worker.id, parking.corner, parking.bay, parking.turnRadius, dockedChassisFootprint(Math.PI / 2, ARCHETYPE_CATALOG.optimus!))) {
        this.waiting.set(worker.id, parking.bay);
        this.boardParkingTurns.set(worker.id, parking);
      }
      this.releasing.delete(worker.id);
      this.routes.delete(worker.id);
      return false;
    }
    if (!this.palm(worker.id, this.at)) return true;
    if (valvePalm) release.target ??= this.at.clone();
    if (release.job === "soup-pass" && release.leftTarget) {
      const result = this.contacts.last?.agents.get(worker.id);
      const exit = this.passAisles?.backFromRack(worker.position);
      if (result && result.fraction < .98 && exit && this.walkMap.clear(worker.position, exit)) {
        const dx = exit[0] - worker.position[0], dy = exit[1] - worker.position[1];
        const contact = result.contacts.find(c => c.a.agent === worker.id && c.b.fixture === "vessel:soup-pan" &&
          /^forearm_[RL]$/.test(c.a.link ?? "") && c.normal[0] * dx + c.normal[1] * dy > this.contacts.world.skin);
        if (contact) {
          // The open hands are off the load. If lifting drives an elbow into the seated GN,
          // keep both accepted wrists and step away along the clear side of that rim.
          release.exit = exit;
          this.crew.dispatch({
            staff_id: worker.id, seq: ++this.commandSeq, goal: {x: exit[0], y: exit[1], yaw: release.yaw},
            walk_facing_rad: release.yaw, activity: "carry", carry_hand: "both", keep_grip: true,
          });
          return true;
        }
      }
    }
    if (!release.target) {
      const fromRack = release.object === "service-ladle" ? this.passAisles?.backFromRack(release.stance) : undefined;
      if (
        worker.role === "cook" &&
        (release.job === "soup-water" || release.job === "drain" || release.job === "probe" || fromRack)
      ) {
        // Back away before turning so the working wrist stays above the
        // rim and the free hand does not swing through the table.
        const exit: FloorPoint = fromRack ?? [
          release.stance[0] - 0.38 * Math.cos(release.yaw),
          release.stance[1] - 0.38 * Math.sin(release.yaw),
        ];
        if (this.walkMap.clear(worker.position, exit)) {
          release.exit = exit;
          release.target = this.at.clone();
          this.ready.delete(worker.id);
          this.crew.dispatch({
            staff_id: worker.id,
            seq: ++this.commandSeq,
            goal: { x: exit[0], y: exit[1], yaw: release.yaw },
            walk_facing_rad: release.yaw,
            activity: "carry",
            carry_hand: release.job === "probe" ? "both" : "right",
            keep_grip: true,
          });
          return true;
        }
      }
      // Clear the handling bar along its approach before raising the unloaded wrist.
      // The quadruped's roll housing passes just below the tray's horizontal rim.
      const dryOptimusRelease = worker.archetype === "optimus" && release.object === "dry-pasta";
      const retreat = worker.role === "cook" || worker.role === "arm-dog" && release.job === "broccoli-stock" ? 0.34 : dryOptimusRelease ? 0.16 : 0.19;
      const lift = worker.role === "cook" ? 0.125 : worker.role === "arm-dog" ? -0.008 : dryOptimusRelease ? 0.13 : 0.018;
      const out = new Vector3(-Math.cos(release.yaw), 0, Math.sin(release.yaw));
      const cargo = this.batch!.cargo(release.job);
      const load = cargo && this.props.cargo.get(cargo);
      if (load && (worker.role === "humanoid" || worker.role === "arm-dog" && release.job === "broccoli-stock")) {
        // The payload may have settled at an angle to the counter. Clear the actual
        // handling bar along the outward radius of the accepted vessel pose.
        const fromLoad = this.at.clone().sub(load.getWorldPosition(new Vector3()));
        fromLoad.y = 0;
        if (fromLoad.lengthSq() > 0.0004) out.copy(fromLoad).normalize();
      }
      if (worker.role === "cook" && isCookPinchTray(cargo) && load) {
        // Draw the pinched fingers off the free end without pushing the index
        // across it. The tray is already bearing on its assigned steel surface.
        const trayQ = load.getWorldQuaternion(new Quaternion());
        if (cargo === "beans") out.copy(beanHandleOut);
        else if (release.station === "sink") {
          // The sprayer is on the right of the handle. Bring the unloaded hand
          // back into the aisle on the open side of the tap.
          // The P05 index seats below the outer face. Drop out beneath it
          // without sweeping the knuckle right into the sprayer.
          if (cargo === "produce" && this.people.some(p => p.staff_id === worker.id && p.preset === "p05"))
            out.set(-.93, -.36, 0);
          else out.set(-.93,-.14,-.28);
        } else out.set(-.44,.23,.866);
        out.normalize().applyQuaternion(trayQ);
        release.target = this.at.clone().addScaledVector(out,.16);
        if (cargo === "produce" && release.job === "return-veg-tray") {
          const cookFrame = this.people.find(p => p.staff_id === worker.id);
          if (cookFrame) {
            const outL = new Vector3(-.44, .23, -.866).normalize().applyQuaternion(trayQ);
            const lp = cookFrame.sockets.pinch_grip_L;
            release.leftTarget = new Vector3(lp[0], lp[2], -lp[1]).addScaledVector(outL, .16);
            release.leftPinch = true;
          }
        }
      } else if (worker.role === "cook" && release.job === "soup-pass") {
        // The two hands hold opposite steel lips. Raise each vertically before backing away.
        const left = this.people.find(p => p.staff_id === worker.id)!.sockets.grip_L;
        release.leftTarget = new Vector3(left[0], left[2] + lift, -left[1]);
        release.target = this.at.clone();
        release.target.y += lift;
      } else {
        release.target = this.at.clone().addScaledVector(out, retreat);
        release.target.y += lift;
        if (worker.archetype === "optimus" && release.object === "produce" && load) {
          const centre = load.getObjectByName("meal_grip")!.getWorldPosition(new Vector3());
          const tip = load.getObjectByName("free grip end")!.getWorldPosition(new Vector3());
          const axial = tip.clone().sub(centre);
          release.clearFinger = tip.clone().addScaledVector(axial.normalize(), 0.050);
          release.target.add(tip.sub(centre));
          // Once off the end of the bar, raise the wrist housing over the
          // raised sink rim as the open hand returns toward the aisle.
          if (release.job === "produce" && release.station === "sink") release.target.y += .080;
        }
        if (worker.archetype === "optimus" && release.job === "wash") {
          // Unload the underside before the return spring brings the lever down.
          // Keep the open thumb beside the knob as the index leaves the steel.
          const left = new Vector3(-Math.sin(release.yaw), 0, -Math.cos(release.yaw));
          release.clearFinger = this.props.rinse.lever.getWorldPosition(new Vector3()).addScaledVector(left, 0.040);
          release.clearFinger.y -= 0.035;
          release.target = release.clearFinger.clone().addScaledVector(out, 0.13);
        }
      }
      const aim = release.target, [x, y] = release.stance;
      const other = release.leftTarget;
      this.claimedTarget.set(worker.id, aim);
      this.intermediate.delete(worker.id);
      this.ready.delete(worker.id);
      if (worker.role === "cook") {
        const bilateralOpen = release.object === "produce" && release.job === "return-veg-tray" && Boolean(other);
        if (bilateralOpen) {
          // Stage 0: hold both wrists on the seated knobs while both gloves open flat,
          // then retract outboard so neither thumb catches its sphere.
          const cookFrame = this.people.find(p => p.staff_id === worker.id);
          const lp = cookFrame?.sockets.pinch_grip_L;
          release.retractTarget = aim.clone();
          release.retractLeftTarget = other!.clone();
          release.target = this.at.clone();
          release.leftTarget = lp ? new Vector3(lp[0], lp[2], -lp[1]) : other!.clone();
          release.openElapsedS = 0;
          this.claimedTarget.set(worker.id, release.target);
        }
        const curAim = release.target!;
        const curLeft = release.leftTarget;
        this.crew.dispatch({
          open_pinch: release.object === "produce" && (release.station === "sink" || release.job === "return-veg-tray"),
          open_left_pinch: bilateralOpen,
          staff_id: worker.id,
          seq: ++this.commandSeq,
          goal: { x, y, yaw: release.yaw },
          activity: "prep",
          gesture: "touch",
          work_point: { x: curAim.x, y: -curAim.z, z: curAim.y },
          left_work_point: curLeft && { x: curLeft.x, y: -curLeft.z, z: curLeft.y },
          left_pinch: release.leftPinch,
        });
      } else {
        // Replacing a settled dock with the measured position restarts foot
        // placement. The ensuing squat can trap the hand on a paddle
        // or tray bar before the fingers have opened.
        const controller = this.options.controller;
        const seatedRobot = release.job === "board" && release.object === "produce" && !release.unheld
          ? controller.robots.find(r => r.id === worker.id) : undefined;
        const seatedTray = Boolean(seatedRobot?.joints.world_root);
        const seatedBoardHeld = Boolean(
          seatedTray && seatedRobot!.joints.world_settled !== false &&
          Math.hypot(seatedRobot!.pose.t[0] - seatedRobot!.goal_pos_m[0], seatedRobot!.pose.t[1] - seatedRobot!.goal_pos_m[1]) <= sinkStanceToleranceM &&
          Math.cos(seatedRobot!.yaw_rad - this.stations.board.yaw) >= Math.cos(0.035),
        );
        const keepDock = worker.archetype === "optimus" && (
          ((release.job === "produce" || release.job === "dry" || seatedTray || (release.job === "wash" && controller.worldPhysics)) &&
            controller.isTaskDocked(worker.id)) || seatedBoardHeld);
        if (!keepDock) {
          controller.setTaskPath(worker.id, [[x, y, 0]], "Release and retract", {
            yaw: release.yaw,
            toleranceM: 0.035,
          });
        }
      }
    }
    if (worker.role === "cook" && release.retractTarget && release.retractLeftTarget) {
      release.openElapsedS = (release.openElapsedS ?? 0) + this.stepSeconds;
      if (release.openElapsedS < 0.22) return true;
      release.target = release.retractTarget;
      release.leftTarget = release.retractLeftTarget;
      release.retractTarget = undefined;
      release.retractLeftTarget = undefined;
      this.claimedTarget.set(worker.id, release.target);
      const [rx, ry] = release.stance;
      this.crew.dispatch({
        open_pinch: true,
        open_left_pinch: true,
        staff_id: worker.id,
        seq: ++this.commandSeq,
        goal: { x: rx, y: ry, yaw: release.yaw },
        activity: "prep",
        gesture: "touch",
        work_point: { x: release.target.x, y: -release.target.z, z: release.target.y },
        left_work_point: { x: release.leftTarget.x, y: -release.leftTarget.z, z: release.leftTarget.y },
        left_pinch: true,
      });
      return true;
    }
    const paddle = worker.archetype === "optimus" && release.job === "wash";
    const openWidth = paddle || (release.unheld && !release.unopposedPad && release.object !== "beans") ? 0.048 :
      worker.archetype === "optimus" && release.object === "dry-pasta" ? 0.038 : 0.055;
    const opened = worker.role === "cook" ||
      this.options.cadFleet.workContactReached(worker.id, this.at, openWidth);
    // Withdraw both pads before the first step raises the chassis. At the sink
    // the wrist also needs to clear the rim and faucet before backing up.
    const unheldClear = Boolean(release.unheld &&
      this.contacts.world.committedPose(release.object) &&
      !this.contacts.world.gapsBetween({agent: worker.id}, {agent: release.object}, openWidth).length);
    if (release.liftingOffTray && !unheldClear) return true;
    // Beside an unheld tray at the sink it is enough that the whole robot can go straight back, with room for the
    // hand to give a little as the knees bend.
    const [backX, backY] = [-.3 * Math.cos(release.yaw), -.3 * Math.sin(release.yaw)], give = .015;
    const wayBack = this.leavesTrayAtSink(release, this.options.controller.robots.find(r => r.id === worker.id)) &&
      this.contacts.world.translationClear(worker.id, [[0, 0, -give], [0, 0, give], [backX, backY, -give], [backX, backY, give]]);
    if (!wayBack && ((!opened && (!unheldClear || release.unopposedPad)) || release.clearFinger)) return true;
    // The pads can clear the bar while the wrist is still below the raised
    // rim. Finish the lift before the knees bend on the first backward step.
    // The retreat servo can make up the last half jaw of vertical travel.
    if (worker.archetype === "optimus" && release.job === "produce" && release.station === "sink" &&
        !release.unheld && this.at.y + openWidth / 2 < release.target.y &&
        this.options.controller.robots.find(r => r.id === worker.id)?.joints.world_root) return true;
    // A shoulder or an external obstacle can stop an empty arm well before its pads reach the pickup.
    // Back out at the accepted joint angles when every solid of the unheld robot
    // is already clear of the registered vessel. The station stays reserved.
    if (release.blockedByOwnArm) {
      const world = this.contacts.world;
      if (!world.committedPose(release.object) ||
        world.gapsBetween({agent: worker.id}, {agent: release.object}, openWidth).length) return true;
      if (release.armBodyClear) {
        const cleared = this.at.clone().sub(release.armBodyClear.origin).dot(release.armBodyClear.normal);
        const last = this.contacts.last?.agents.get(worker.id);
        const touchingLeg = Boolean(last && last.fraction < 0.95 && last.contacts.some(c =>
          c.a.agent === worker.id && c.b.agent === worker.id && isArmLegPair(c.a.link, c.b.link)));
        if ((cleared < 0.05 || touchingLeg) && this.batch!.elapsedS < release.armBodyClear.deadlineS) return true;
      }
    } else if (unheldClear || wayBack) {
      // Every solid already clears the unheld vessel; step straight back out of the bay.
    } else if (paddle) {
      // The fingers already have their open working aperture. Unload the spring,
      // then back the chassis only after every solid clears both paddle and pipe.
      const all = { agent: worker.id };
      // As in the walking servo, leave another half-jaw for the knee bend
      // on the first world step. Measure the steel, not the palm waypoint.
      const clearance = this.options.controller.worldPhysics ? openWidth * 1.5 : openWidth;
      if (this.props.rinse.flowFraction > 0 || ["rinse-sprayer", "rinse-supply"].some(agent =>
        this.contacts.world.gapsBetween(all, { agent }, clearance).length)) return true;
    } else if (this.at.distanceTo(release.target) > 0.03) {
      const tray = release.object === "pasta-pan" && (release.station === "pass" || release.station === "pasta") ? "pasta-pan" :
        release.object === "produce" && (release.station === "sink" || release.station === "board") ? "produce" :
        release.object === "side-dressing" && release.station === "combi" ? "side-dressing" :
        release.object === "dry-pasta" && release.station === "pasta" ? "dry-pasta" : undefined;
      if (worker.archetype !== "optimus" || !tray) return true;
      const handle = this.props.cargoGripWorld(tray, new Vector3(), tray === "side-dressing" ? "cook" : worker.role);
      const away = handle && release.target.clone().sub(handle).setY(0).normalize();
      // If every robot solid is over half the open jaw width from every part of the
      // tray, the bar has cleared both pads. Back the chassis away with that open hand.
      const clearHoriz = handle && away && this.at.clone().sub(handle).dot(away) > this.contacts.world.skin;
      const clearAbove = handle && tray === "dry-pasta" && this.at.y - handle.y >= openWidth;
      if ((!clearHoriz && !clearAbove) ||
          this.contacts.world.gapsBetween({agent: worker.id}, {agent: tray}, openWidth / 2).length) return true;
    }
    // The jaw can clear the pan while still over the worktop. The first
    // backward step bends the knees and swings the fingers towards the lip.
    // Leave a jaw width for that swing and half a jaw for the fingers.
    // The pass faces south, so the hand's northing is -this.at.z.
    if (release.job === "pasta-pass" && release.station === "pass" && !release.unheld &&
        worker.archetype === "optimus" && this.options.controller.worldPhysics?.has(worker.id)) {
      const {map} = this.options.controller, {fixture} = this.stations.pass;
      const pass = map.static_aabbs.find(b => b.id === fixture);
      if (pass && pass.min_m[1] + this.at.z < 1.5 * openWidth) return true;
    }
    if (worker.archetype === "optimus" && release.job === "board" && release.station === "board" && !release.unheld) {
      // The open hand can clear the bar with the waist still bent forward.
      // Starting the first step then lowers the pelvis as the arm rises and
      // sends the robot into the table. Straighten over both planted feet.
      const ctrl = this.options.controller;
      const lowWrist = this.at.y < release.target.y + openWidth / 2;
      if ((ctrl.worldPhysics || (lowWrist && ctrl.robots.find(r => r.id === worker.id)?.joints.world_root)) &&
          (this.options.cadFleet.saveWorkGrip(worker.id)?.waistPitch ?? 0) < 0) {
        release.liftingPastEnd = true;
        return true;
      }
      if (ctrl.worldPhysics) {
        const r = ctrl.worldPhysics.read(worker.id);
        if (!r || r.fallen || !r.controller.standing || r.controller.feet.length !== 2 ||
            !r.controller.feet.every(f => f.stance && f.fz > 0) ||
            !(Math.abs(r.angles["waist.pitch"] ?? Infinity) <= .015 && Math.hypot(r.vxBody, r.vyBody) <= .025)) return true;
      }
    }
    if (release.leftTarget) {
      const sockets = this.people.find(p => p.staff_id === worker.id)!.sockets;
      const [x, y, z] = release.leftPinch ? sockets.pinch_grip_L : sockets.grip_L;
      if (release.leftTarget.distanceTo(new Vector3(x, z, -y)) > 0.03) return true;
    }
    const ovenYaw = this.stations.combi.yaw;
    const awayFromOvenHinge: FloorPoint = [
      release.stance[0] + 0.46 * Math.sin(ovenYaw),
      release.stance[1] - 0.46 * Math.cos(ovenYaw),
    ];
    const broadsidePan = worker.role === "arm-dog" && release.object === "broccoli-stock" && release.station === "combi";
    if (broadsidePan) {
      const oven = this.options.controller.map.static_aabbs.find(b => b.id === this.stations.combi.fixture);
      // Leave the door reserved until the whole chassis, including the hind shanks, is south of the hinge sweep.
      if (oven) awayFromOvenHinge[1] = oven.min_m[1] - ARCHETYPE_CATALOG["quad-arm"]!.hull_half_len_m - .10;
    }
    const clearsOven = broadsidePan || worker.archetype === "optimus" &&
      release.object === "side-dressing" && release.station === "combi";
    const body = ARCHETYPE_CATALOG[broadsidePan ? "quad-arm" : "optimus"]!;
    const c = Math.abs(Math.cos(release.yaw)), s = Math.abs(Math.sin(release.yaw));
    let exitHalfX = c * body.hull_half_len_m + s * body.hull_half_wid_m;
    let exitHalfY = s * body.hull_half_len_m + c * body.hull_half_wid_m;
    if (clearsOven && !broadsidePan) {
      // Include the raised arm's actual committed CAD footprint when choosing the
      // westbound exit lane so the held shoulder/elbow clears any cook standing south of the warmer.
      const pose = this.contacts.world.committedPose(worker.id);
      if (pose) {
        for (const [fx, fy] of solidsFootprint(this.contacts.world.agentSolids(worker.id)
          .map(solid => ({ shape: solid.solid, pose: pose.links[solid.link] ?? pose.root })))) {
          exitHalfX = Math.max(exitHalfX, Math.abs(fx - worker.position[0]));
          exitHalfY = Math.max(exitHalfY, Math.abs(fy - worker.position[1]));
        }
      }
    }
    const exitCrew = this.people.map(person => {
      const box = staffFootprint(person);
      if (broadsidePan) return box;
      // Leave room for a standing cook's turning arm sweep while the humanoid crosses with its arm raised.
      const pad = 0.22;
      return {
        ...box,
        min_m: [box.min_m[0] - pad, box.min_m[1] - pad, box.min_m[2]] as Vec3,
        max_m: [box.max_m[0] + pad, box.max_m[1] + pad, box.max_m[2]] as Vec3,
      };
    });
    const corridor = clearsOven && combiServiceExit(this.options.controller.map.static_aabbs, release.stance, {
      halfX: exitHalfX,
      halfY: exitHalfY,
      broadside: broadsidePan,
    }, exitCrew);
    const bayExit: [FloorPoint, FloorPoint] | undefined =
      corridor && !broadsidePan && worker.archetype === "optimus" && release.object === "side-dressing"
        ? [[release.stance[0] - 0.14 * Math.cos(ovenYaw), corridor[0][1]], corridor[1]]
        : corridor || undefined;
    const egress = bayExit && this.walkMap.clear(worker.position, bayExit[0]) &&
      this.walkMap.clear(bayExit[0], bayExit[1]) ? bayExit : undefined;
    const passBody = release.station === "pass" && worker.archetype ? ARCHETYPE_CATALOG[worker.archetype] : undefined;
    const cook = worker.role === "cook" ? this.people.find(person => person.staff_id === worker.id) : undefined;
    const leavingCombi = cook?.preset === "p95" && release.station === "combi" && release.object === "broccoli-stock";
    const leaf = cook && (release.station === "warmer" || leavingCombi) &&
      this.options.scene.getObjectByName(leavingCombi ? "fx_combi_rollin_1_cavity_door" : "fx_holding_cab_1_door");
    // The oven faces a narrow aisle. Step south of its hinge sweep before the glass closes on the torso.
    const beyondLeaf = cook && leaf && clearCabinetDoor(leaf, worker.position,
      leavingCombi ? release.yaw + Math.PI / 2 : this.stations.warmer.yaw, staffFootprint(cook));
    const cabinetExit = beyondLeaf &&
      Math.hypot(beyondLeaf[0] - worker.position[0], beyondLeaf[1] - worker.position[1]) <= STAFF_FACING_WALK_MAX_M &&
      this.walkMap.clear(worker.position, beyondLeaf) ? beyondLeaf : undefined;
    const parking = !assignment && worker.archetype === "optimus" && release.job === "board" && release.station === "board"
      ? this.boardParking(worker, release.yaw) : undefined;
    const coolerExit = release.liftingOffTray && release.station === "cooler"
      ? this.coolerBackstep(worker, release.yaw) : undefined;
    if (release.liftingOffTray && release.station === "cooler" && !coolerExit) return true;
    const passFootprint = passBody && dockedChassisFootprint(release.yaw, passBody);
    const passRetreat = () => {
      const yaw = valvePalm ? this.stations[release.station].yaw : release.yaw;
      const direct = this.retreatFromStation(worker, release.stance, yaw, passFootprint);
      if (direct || !passBody || !passFootprint) return direct;
      // The measured pass stance can sit inside the 8 mm dock tolerance of the table edge.
      // Sweep out with the actual aligned chassis while keeping the full placement allowance at the exit.
      const snug = this.retreatFromStation(worker, release.stance, yaw, dockedChassisFootprint(release.yaw, passBody, 0));
      return snug && this.walkMap.clear(snug, snug, passFootprint) ? snug : undefined;
    };
    const exit = coolerExit ?? parking?.centre ?? cabinetExit ?? egress?.[1] ?? (
      release.station === "combi" && (release.object === "side-dressing" || broadsidePan) &&
        this.walkMap.clear(worker.position, awayFromOvenHinge)
        ? awayFromOvenHinge
        : passRetreat()
    );
    // Keep the released hand clear at the dock until there is room to move the whole chassis.
    if (!exit && (passBody || valvePalm)) return true;
    if (exit) {
      release.exit = exit;
      release.parking = parking;
      if (worker.role === "cook") {
        // Keep the open working hand above the dish table until the cook has
        // backed out. Starting the arm swing here lowers the ring finger into steel.
        const leavingSink = release.station === "sink" && release.object === "produce";
        const leavingBoard = release.station === "board" && release.object === "produce";
        const hand = release.leftTarget ? "both" : release.station === "dish-return" || leavingSink || leavingBoard ? "right" : undefined;
        this.crew.dispatch({
          staff_id: worker.id,
          seq: ++this.commandSeq,
          goal: { x: exit[0], y: exit[1], yaw: release.yaw },
          walk_facing_rad: release.yaw,
          activity: hand ? "carry" : "walk",
          carry_hand: hand,
          keep_grip: Boolean(hand),
          open_pinch: leavingSink,
        });
      } else {
        const vis = this.options.cadFleet.visuals.get(worker.id);
        if (vis) release.retreatLocal = vis.container.worldToLocal(this.at.clone());
        if (release.job === "produce" && release.station === "sink" && this.produceExit?.worker === worker.id) {
          this.produceExit.retreat = this.props.cargo.get("produce")!.worldToLocal(this.at.clone());
        }
        const path = egress ?? [exit];
        if (egress && !broadsidePan) {
          const passage = combiRackPassage(this.options.controller.map.static_aabbs, exit);
          if (passage && this.walkMap.clear(exit, passage[0]) && this.walkMap.clear(passage[0], passage[1])) {
            release.rackPassage = passage;
          }
        }
        // With the hotel seated, back down the chosen aisle on the feet's fore-aft track.
        // A diagonal sidestep facing the counter can carry the swing toe across the planted ankle.
        const departingPasta = worker.archetype === "optimus" && release.job === "pasta-pass";
        const yaw = departingPasta
          ? Math.atan2(release.stance[1] - exit[1], release.stance[0] - exit[0]) : release.yaw;
        this.options.controller.setTaskPath(worker.id, path.map(([x,y]): Vec3 => [x,y,0]), "Clear the work surface", {
          yaw,
          faceDockOnApproach: Boolean(egress || parking || release.blockedByOwnArm || release.unheld) || valvePalm,
          toleranceM: 0.035,
        });
      }
      return true;
    }
    this.releasing.delete(worker.id);
    this.routes.delete(worker.id);
    return false;
  }
  /** Optimus in the world gave back the washed tray at the sink and its empty hand is still at the bar. */
  private leavesTrayAtSink(release: {unheld?: boolean; station?: MealAssignment["station"]; object?: string; blockedByOwnArm?: boolean},
    robot?: {archetype_id: string; joints: {world_root?: unknown}}) {
    return Boolean(release.unheld && release.station === "sink" && release.object === "produce" && !release.blockedByOwnArm &&
      robot?.archetype_id === "optimus" && robot.joints.world_root);
  }
  /** Moves that hand straight back towards the robot, without a turn and off all the steel around it at once. A way over
   * a point above the bar, or a turn of the wrist on it, can press one finger into the bar while another leaves it. */
  private backOffTheTray(id: string, release: {object: string; yaw: number; waistPitch?: number}) {
    const {world} = this.contacts, dt = this.stepSeconds, room = 2 * world.skin, push = .18 * dt;
    const steel = world.gapsBetween({agent: id}, {agent: release.object}, .03).filter(c => c.a.link?.includes(".hand."))
      .map(c => ({off: new Vector3(c.normal[0], c.normal[2], -c.normal[1]), least: Math.min(room - c.gap_m, push)}));
    const step = new Vector3(-Math.cos(release.yaw), 0, Math.sin(release.yaw)).multiplyScalar(.28 * dt);
    for (let pass = 0; pass < 16; pass++) for (const {off, least} of steel) {
      step.addScaledVector(off, Math.max(0, least - step.dot(off)));
    }
    // With the bar between finger and thumb there may be no such step. The hand then opens about the bar first.
    const pinched = steel.some(({off, least}) => step.dot(off) < least - .0002);
    const selfContacts = this.contacts.last?.agents.get(id)?.contacts.filter(c => c.a.agent === id && c.b.agent === id);
    this.options.cadFleet.setWorkTarget(id, this.at.clone().add(step.clampLength(0, .28 * dt)), .055, dt, release.waistPitch,
      pinched ? {precision: "approach", selfContacts} :
        {precision: "carry", attitude: this.toolAttitude, shortStep: true, selfContacts});
  }
  private approachHoldingRack(worker: MealWorker, cook: StaffFrame, assignment: MealAssignment, motion: Withdrawal) {
    const [x, y] = worker.position;
    if (!motion.warmerApproach) {
      const centre = this.props.cargo.get("side-pan")!.getWorldPosition(this.at);
      motion.warmerApproach = warmerShelfApproach(this.options.controller.map.static_aabbs,
        worker.position, cook.root.yaw, motion.deliveryYaw ?? this.stations.warmer.yaw,
        [centre.x, -centre.z], -this.target(assignment).z);
    }
    const steps = motion.warmerApproach?.steps, step = steps?.[0];
    if (!steps || !step) return false;
    const [nx, ny] = step.point;
    if (Math.hypot(x - nx, y - ny) < .046 && Math.cos(cook.root.yaw - step.facing) > Math.cos(.045)) {
      steps.shift();
      this.routes.delete(worker.id);
      return true;
    }
    const key = "warmer/face-rack/" + steps.length;
    if (this.routes.get(worker.id) !== key) {
      this.routes.set(worker.id, key);
      this.ready.delete(worker.id);
      this.crew.dispatch({
        staff_id: worker.id, seq: ++this.commandSeq, goal: { x: nx, y: ny, yaw: step.facing },
        walk_facing_rad: step.facing, activity: "carry", carry_hand: "right", keep_grip: !step.lowerToSlide,
        carry_pinch_height_m: step.lowerToSlide ? this.target(assignment).y + warmerTransitClearanceM : undefined,
        load: this.measuredStaffLoad(worker.id, "side-pan"),
      });
    }
    return true;
  }
  /** Forward offset of the active arm-dog's shoulder mount relative to the authored quad-arm chassis [m]. */
  private armDogShoulderDelta(worker: MealWorker): number {
    return worker.role === "arm-dog" && this.options.cadFleet.armDogBody === "spot"
      ? SPOT_ARM_SHOULDER[0] - 0.018
      : 0;
  }
  private direct(worker: MealWorker, assignment: MealAssignment | undefined) {
    const b = this.batch!, ctrl = this.options.controller;
    if (this.fallenS.has(worker.id) || b.down.has(worker.id)) {
      const key = "down";
      if (this.routes.get(worker.id) !== key) {
        this.routes.set(worker.id, key);
        const robot = ctrl.robots.find(r => r.id === worker.id);
        if (robot) {
          ctrl.setTaskPath(worker.id, [[worker.position[0], worker.position[1], 0]], "Down",
            { yaw: robot.yaw_rad, toleranceM: 0.05 });
        }
      }
      return;
    }
    if (worker.archetype === "mobile-manipulator" && assignment?.id === "water") {
      const mobile = ctrl.robots.find(r => r.id === worker.id)!;
      const filler = this.props.pastaFiller, plan = filler.mobilePlan(worker.id, this.stations.pasta);
      const docked = Math.hypot(worker.position[0] - plan.stand[0], worker.position[1] - plan.stand[1]) < .004 &&
        Math.cos(mobile.yaw_rad - plan.yaw) > Math.cos(.012);
      const q = mobile.joints.arm_joints_rad;
      if (q?.length === 7) ctrl.setWorkArmCommand(worker.id,
        filler.commandMobile(q, this.stepSeconds, docked, minestroneIngredients.pastaWaterKg));
    }
    if (this.releasingHandle(worker, assignment)) return;
    if (this.withdrawing(worker, assignment)) return;
    const localParking = this.boardParkingTurns.get(worker.id);
    if (localParking && (assignment || localParking.bay !== this.waiting.get(worker.id))) {
      this.boardParkingTurns.delete(worker.id);
    }
    const parked = !assignment && !this.yieldBays.has(worker.id)
      ? this.waiting.get(worker.id) : undefined;
    const cook = worker.role === "cook" ? this.people.find((p) => p.staff_id === worker.id) : undefined;
    if (parked && cook?.phase === "walking" && !cook.carried && !this.traffic?.current(worker.id)?.waitFor) {
      const remaining = Math.hypot(parked[0] - cook.root.x, parked[1] - cook.root.y);
      const prior = this.contacts.last?.agents.get(worker.id);
      // A waiting spot can be close enough for the feet but too close for the swinging hand.
      // Plant at the last accepted pose instead of walking the glove farther into the fixture.
      if (remaining > SEPARATION_DOCK_M && remaining < this.crew.rig(cook.preset).profile.hand &&
          prior?.fraction === 0 && !Object.keys(prior.carried).length && prior.contacts.some(c => {
            const hand = c.a.agent === worker.id ? c.a : c.b.agent === worker.id ? c.b : undefined;
            const surface = hand === c.a ? c.b : c.a;
            return !c.compliant && (surface.fixture?.startsWith("fx_") ||
              surface.agent && this.contacts.doorIds.has(surface.agent)) &&
              handModel(cook.preset).bones.some(bone => bone.name === hand?.link);
          })) {
        this.waiting.set(worker.id, [...worker.position]);
        this.routes.delete(worker.id);
      }
    }
    // If a yielding cook is still touching the parked G1, walk it out of the hot-line approach.
    if (parked && worker.archetype === "g1" && ctrl.isTaskDocked(worker.id) && this.people.some(cook => {
      const plan = this.traffic?.current(cook.staff_id), stopped = this.contacts.last?.agents.get(cook.staff_id);
      return plan?.state === "yield" && plan.waitFor === worker.id && stopped && stopped.fraction < .98 &&
        stopped.contacts.some(c => c.a.agent === worker.id || c.b.agent === worker.id);
    })) {
      const rack = ctrl.map.static_aabbs.find(f => f.id === "speedrack-5");
      if (rack) {
        const radius = trafficChassisFootprint(0, ARCHETYPE_CATALOG.g1!).turnRadius;
        const stand: FloorPoint = [rack.max_m[0] + radius + .24, (rack.min_m[1] + rack.max_m[1]) / 2];
        if (Math.hypot(stand[0] - parked[0], stand[1] - parked[1]) > .24 &&
            this.walkMap.clear(stand, stand, {halfX: radius, halfY: radius})) {
          this.waiting.set(worker.id, stand);
          this.routes.delete(worker.id);
        }
      }
    }
    if (parked && this.passAisles && [...b.assignments.values()].some(job =>
      job.id === "serve" || job.id === "broccoli-serve" || job.id === "broccoli-pass" && job.phase === "deliver")) {
      const body = worker.archetype && ARCHETYPE_CATALOG[worker.archetype];
      const bay = body
        ? this.passAisles.robotWaitingBay(parked, body, .24)
        : this.passAisles.waitingBay(parked);
      if (bay && this.walkMap.clear(bay, bay)) {
        this.waiting.set(worker.id, bay);
        this.routes.delete(worker.id);
      }
    }
    if (parked && [...b.assignments.values()].some(job =>
      job.station === "combi" && job.phase === "deliver")) {
      const oven = ctrl.map.static_aabbs.find(f => f.id === this.stations.combi.fixture);
      const warmer = ctrl.map.static_aabbs.find(f => f.id === "holding-cab-1");
      if (oven && warmer &&
          parked[0] >= warmer.max_m[0] - .10 && parked[0] <= oven.min_m[0] + .10 &&
          parked[1] >= Math.min(oven.min_m[1], warmer.min_m[1]) - .50 && parked[1] <= oven.max_m[1] + .50) {
        const bay: FloorPoint = [warmer.max_m[0] + .25, Math.min(oven.min_m[1], warmer.min_m[1]) - 2.6];
        if (this.walkMap.clear(bay, bay)) {
          this.waiting.set(worker.id, bay);
          this.routes.delete(worker.id);
        }
      }
    }
    if (parked && this.fallenS.size > 0 && this.traffic?.parkBlockedByDown(worker.id, parked)) {
      const avoid: FloorPoint[] = [this.stations.sink.approach, this.stations.board.approach];
      for (const [otherId, dock] of this.docks) {
        if (otherId !== worker.id && b.assignments.has(otherId)) avoid.push(dock);
      }
      const bay = this.traffic.clearParkingBay(worker.id, avoid);
      if (bay && Math.hypot(bay[0] - parked[0], bay[1] - parked[1]) > 0.25) {
        this.waiting.set(worker.id, bay);
        this.routes.delete(worker.id);
      }
    }
    const priorDock = this.docks.get(worker.id);
    const near = assignment && priorDock &&
      Math.hypot(worker.position[0] - priorDock[0], worker.position[1] - priorDock[1]) < 0.10;
    const washedPanPickup = cook && assignment?.id === "board" && this.sinkPickup(assignment);
    const loadMotion = this.withdrawals.get(worker.id);
    const pastaHotel = worker.archetype === "optimus" && assignment?.id === "pasta-pass";
    const dryDeliver = worker.archetype === "optimus" && assignment?.id === "dry" && assignment.phase === "deliver";
    if (pastaHotel && assignment.phase === "deliver" && loadMotion?.cleared && !loadMotion.placingOnPass && near &&
      ctrl.isTaskDocked(worker.id) && ctrl.robots.some(r => r.id === worker.id && r.goal_waypoint === b.label(assignment.id))) {
      // Finish the aisle turn before taking the short, shelf-facing step that aligns the working shoulder.
      loadMotion.placingOnPass = true;
    }
    if (dryDeliver && loadMotion?.cleared && !loadMotion.placingOnPass &&
      ctrl.isTaskDocked(worker.id) &&
      ctrl.robots.some(r => r.id === worker.id &&
        Math.hypot(worker.position[0] - r.goal_pos_m[0], worker.position[1] - r.goal_pos_m[1]) < 0.08 &&
        Math.hypot(worker.position[0] - this.stations.pasta.approach[0], worker.position[1] - this.stations.pasta.approach[1]) < 1.2 &&
        Math.cos(r.yaw_rad - this.stations.pasta.yaw) >= Math.cos(0.08) &&
        (!r.joints.world_root || r.joints.world_settled === true))) {
      // Once settled and facing east on the open aisle apron, raise the waist and tray in place before stepping in.
      loadMotion.placingOnPass = true;
    }
    if (dryDeliver && loadMotion?.cleared && loadMotion.placingOnPass && !loadMotion.dryLifted &&
      this.palm(worker.id, this.at) &&
      ctrl.robots.some(r => r.id === worker.id &&
        this.at.y >= this.stations.pasta.work[2] + (r.joints.world_root ? 0.205 : 0.115) &&
        (loadMotion.dryWaistUp || (this.options.cadFleet.saveWorkGrip(worker.id)?.waistPitch ?? 0) >= -0.02) &&
        (!r.joints.world_root || r.joints.world_settled === true))) {
      loadMotion.dryLifted = true;
    }
    if (dryDeliver && loadMotion?.cleared && loadMotion.dryLifted && priorDock) {
      const offAxis = Math.abs((worker.position[0] - priorDock[0]) * Math.sin(this.stations.pasta.yaw) -
        (worker.position[1] - priorDock[1]) * Math.cos(this.stations.pasta.yaw));
      if (!loadMotion.dryAligned && offAxis <= 0.020) loadMotion.dryAligned = true;
      else if (loadMotion.dryAligned && offAxis > 0.060) loadMotion.dryAligned = false;
    }
    if (cook && assignment?.id === "broccoli-hold" && assignment.phase === "deliver" && loadMotion?.cleared &&
      this.approachHoldingRack(worker, cook, assignment, loadMotion)) return;
    if (cook && assignment?.id === "broccoli-finish" && this.props.broccoliFinish.phase === "pan-grip") {
      const range = ctrl.map.static_aabbs.find(w => w.id === this.stations.soup.fixture);
      const oven = ctrl.map.static_aabbs.find(w => w.id === this.stations.combi.fixture);
      const exit = range && oven && combiCookExit(range, oven, worker.position,
        new Box3().setFromObject(this.props.vegetablePour.rack).min.x);
      if (exit && this.walkMap.clear(worker.position, exit.point)) {
        const key = exit.backing ? "combi/clear-range" : "combi/pass-range";
        if (this.routes.get(worker.id) !== key) {
          this.routes.set(worker.id, key);
          this.ready.delete(worker.id);
          this.crew.dispatch({
            staff_id: worker.id, seq: ++this.commandSeq,
            goal: { x: exit.point[0], y: exit.point[1], yaw: exit.backing ? cook.root.yaw : Math.PI / 2 },
            walk_facing_rad: exit.backing ? cook.root.yaw : undefined, activity: "walk",
          });
        }
        return;
      }
    }
    const ovenCargo = assignment?.phase === "deliver" && assignment.station === "combi"
      ? b.cargo(assignment.id)
      : null;
    const faceOven = worker.role === "arm-dog" && ovenCargo === "broccoli-stock" ||
      worker.archetype === "optimus" && ovenCargo === "side-dressing";
    const dogApron = worker.role === "arm-dog" && ovenCargo === "broccoli-stock"
      ? combiBroadsideApron(ctrl.map.static_aabbs, this.loadedAisles.get(worker.id)?.radius ?? .66)
      : null;
    // The full GN projects beyond the elbow. Offset the broadside stance toward the
    // warmer so its leading corner clears the parked cookware and oven control bank.
    if (dogApron) dogApron[0] -= .125;
    const trafficApron = dogApron && !(Math.abs(worker.position[0] - dogApron[0]) < .055 &&
      worker.position[1] >= dogApron[1] - .04 && worker.position[1] < this.stations.combi.work[1] + .38)
      ? dogApron : null;
    const alignPan = cook && ovenCargo === "broccoli-stock";
    const sinkCargo = cook && assignment?.station === "sink" && assignment.phase === "deliver" &&
      (assignment.id === "lemon-wash" || assignment.id === "produce") ? b.cargo(assignment.id) : null;
    const ovenLift = cook && (ovenCargo === "broccoli-stock" || ovenCargo === "side-dressing")
      ? combiTransitPinchM(ovenCargo, this.stations.combi)
      : undefined;
    const bilateralProduceHeld = Boolean(cook && assignment && b.lots.produce.holder === worker.id && isBilateralProduce(assignment));
    const pour = atSoupPot(assignment) ? this.props.vegetablePour.plan(worker.role, bilateralProduceHeld) : undefined;
    // At the cook's dock the front lip overlaps the stockpot rim / rear bracket in plan when carried
    // at board-lift height (or for P05). Raise the tray on the free apron before the final stride.
    const liftTray = Boolean(cook && (cook.preset === "p05" || bilateralProduceHeld) && pour?.phase === "approach");
    const transitPinch = liftTray && cook && pour
      ? (bilateralProduceHeld ? pour.stancePoint.y + 0.045 : Math.min(pour.stancePoint.y, this.crew.rig(cook.preset).profile.eye))
      : ovenLift ?? (sinkCargo && assignment ? this.target(assignment).y + .03 : undefined);
    const holdingLift = cook && assignment?.id === "broccoli-hold" && assignment.phase === "deliver"
      ? this.target(assignment).y + warmerTransitClearanceM : undefined;
    const valve = worker.archetype === "mobile-manipulator" && assignment?.id === "water"
      ? this.props.pastaFiller.mobilePlan(worker.id, this.stations.pasta) : worker.archetype === "g1" && assignment
      ? this.g1ValvePlan(assignment, this.options.cadFleet) : undefined;
    const dockYaw = assignment &&
      (valve?.yaw ?? this.withdrawals.get(worker.id)?.deliveryYaw ?? this.stations[assignment.station].yaw);
    const tool = assignment && this.toolPlan(b, assignment, cook?.preset);
    const boardKnife = assignment?.id === "knife" && assignment.station === "board";
    const rangeTool = Boolean(
      tool && (assignment?.station === "pasta" || assignment?.station === "soup" ||
        assignment?.id === "broccoli-finish"),
    );
    const emptyTrayPickup = cook && assignment?.id === "return-veg-tray" && assignment.phase === "collect";
    const trayStance = cook && (pour || emptyTrayPickup) ? vegetablePourStance(cook.preset) : undefined;
    const onFulcrum = pour && pour.phase !== "approach" && pour.phase !== "seat";
    const apron = this.staffAprons.get(worker.id);
    // The drain sequence backs away from the basket, steps along the aisle,
    // then approaches the oil. Starting a second range approach at the tool
    // change would turn the cook's hand into the oven door before that retreat.
    const approachKey = assignment &&
      [assignment.id, assignment.station, rangeTool && assignment.id !== "drain" ? tool?.toolId : ""].join("/");
    // A detour around a carrier can put a swinging shoe against the pantry
    // wall just as the cook turns back towards the shelf.
    const pantryPickup = assignment?.station === "pantry" && assignment.phase === "collect";
    if ((boardKnife || pantryPickup) && cook && !cook.carried && !tool?.held && apron && apron.task === approachKey &&
        !this.traffic?.current(worker.id)?.waitFor) {
      const planting = approachKey + "/plant-feet";
      if (this.routes.get(worker.id) === planting) {
        if (cook.phase !== "standing") return;
        this.routes.delete(worker.id);
      } else if ((cook.phase === "walking" || cook.phase === "turning" || cook.phase === "settling") &&
          shoeBlockedByFixture(this.contacts.last?.agents.get(worker.id))) {
        // Finish the step in place before changing its direction. Turning toward the worktop now
        // would lift the trailing shoe into the steel or abruptly redirect a foot close to touchdown.
        apron.aligned = false;
        this.ready.delete(worker.id);
        this.routes.set(worker.id, planting);
        this.crew.dispatch({staff_id: worker.id, seq: ++this.commandSeq, goal: cook.root,
          activity: "walk", walk_facing_rad: cook.root.yaw});
        return;
      }
    }
    if (cook && apron && apron.task === approachKey && !apron.aligned && !cook.carried &&
        tool && !tool.held && tool.key.startsWith("stove-ladle-") &&
        !this.claimedTarget.has(worker.id) && !this.traffic?.current(worker.id)?.waitFor) {
      const prior = this.contacts.last?.agents.get(worker.id);
      // While leaving a stove, turning an extended empty hand can catch its
      // fingertips beneath a utensil rest. Back onto the aisle before turning.
      if (!apron.emptyHandExit && prior?.fraction === 0 && !Object.keys(prior.carried).length && prior.contacts.some(c =>
        c.a.agent === worker.id && c.b.fixture?.startsWith("vessel:") && c.b.fixture.endsWith("-rest") &&
        handModel(cook.preset).bones.some(bone => bone.name === c.a.link))) {
        const yaw = cook.root.yaw;
        const distance = this.crew.rig(cook.preset).profile.hand + SEPARATION_DOCK_M;
        const exit: FloorPoint = [cook.root.x - distance * Math.cos(yaw), cook.root.y - distance * Math.sin(yaw)];
        if (this.walkMap.clear(worker.position, exit)) {
          apron.emptyHandExit = {x: exit[0], y: exit[1], yaw};
        }
      }
      const exit = apron.emptyHandExit;
      if (exit) {
        const key = approachKey + "/empty-hand-exit";
        const remaining = Math.hypot(cook.root.x - exit.x, cook.root.y - exit.y);
        if (remaining > SEPARATION_DOCK_M && remaining < STAFF_FACING_WALK_MAX_M - .02 &&
            this.walkMap.clear(worker.position, [exit.x,exit.y])) {
          if (this.routes.get(worker.id) !== key) {
            this.routes.set(worker.id,key);
            this.ready.delete(worker.id);
            this.crew.dispatch({staff_id: worker.id, seq: ++this.commandSeq, activity: "walk",
              goal: exit, walk_facing_rad: exit.yaw});
          }
          return;
        }
        delete apron.emptyHandExit;
        this.routes.delete(worker.id);
      }
    }
    const atApron = cook && apron && !apron.aligned && apron.task === approachKey &&
      Math.hypot(cook.root.x - apron.at[0], cook.root.y - apron.at[1]) < 0.055 &&
      Math.cos(cook.root.yaw - apron.facing) > Math.cos(0.045) &&
      !(bilateralProduceHeld && cook.speed_m_s > 0.04);
    if (atApron) {
      const transitCargo = liftTray ? "produce" : ovenCargo ?? sinkCargo;
      const bilateralLiftSettling = liftTray && bilateralProduceHeld &&
        this.routes.get(worker.id) === approachKey + "/lift" &&
        this.props.produceCarry.lastSpeedMps() >= 0.04;
      const liftTol = liftTray && bilateralProduceHeld ? 0.008 : 0.012;
      const curMidK: Vec3 | undefined = liftTray && bilateralProduceHeld
        ? [
            0.5 * (cook.sockets.pinch_grip_R[0] + cook.sockets.pinch_grip_L[0]),
            0.5 * (cook.sockets.pinch_grip_R[1] + cook.sockets.pinch_grip_L[1]),
            0.5 * (cook.sockets.pinch_grip_R[2] + cook.sockets.pinch_grip_L[2]),
          ]
        : undefined;
      const curLocal = curMidK ? worldToCookLocal(cook.root, curMidK) : undefined;
      const wantReach = curLocal && cook.preset === "p05" && trayStance
        ? Math.min(curLocal[1], trayStance.reachM)
        : curLocal?.[1];
      const needsReachPull = Boolean(curLocal && wantReach !== undefined && Math.abs(curLocal[1] - wantReach) > liftTol);
      if (transitPinch !== undefined && transitCargo &&
          (Math.abs(cook.sockets.pinch_grip_R[2] - transitPinch) > liftTol || needsReachPull || bilateralLiftSettling)) {
        // Set the held load's height (and for P05, bring board-extended reach inside the arm envelope)
        // on the free floor before crossing the appliance face.
        const liftKey = approachKey + "/lift";
        if (this.routes.get(worker.id) !== liftKey) {
          this.routes.set(worker.id, liftKey);
          this.ready.delete(worker.id);
          if (liftTray && bilateralProduceHeld && curMidK && curLocal && wantReach !== undefined) {
            const rp = cook.sockets.pinch_grip_R, lp = cook.sockets.pinch_grip_L;
            const desMidK = cookLocalToWorld(cook.root, [curLocal[0], wantReach, transitPinch]);
            const sx = desMidK[0] - curMidK[0], sy = desMidK[1] - curMidK[1], sz = desMidK[2] - curMidK[2];
            this.crew.dispatch({
              staff_id: worker.id,
              seq: ++this.commandSeq,
              goal: { x: cook.root.x, y: cook.root.y, yaw: apron.facing },
              walk_facing_rad: apron.facing,
              activity: "prep",
              gesture: "touch",
              carry_hand: "both",
              left_pinch: true,
              preserve_work_grip: true,
              work_point: { x: rp[0] + sx, y: rp[1] + sy, z: rp[2] + sz },
              left_work_point: { x: lp[0] + sx, y: lp[1] + sy, z: lp[2] + sz },
              grip_frame: bilateralProduceGripFrame(bilateralProduceWristFlex(cook.preset, assignment, true), 0.75),
              max_walk_accel_m_s2: PRODUCE_CARRY_WALK_ACCEL_M_S2,
              max_yaw_rate_rad_s: PRODUCE_CARRY_YAW_RATE_RAD_S,
              max_yaw_accel_rad_s2: PRODUCE_CARRY_YAW_ACCEL_RAD_S2,
              max_hand_accel_m_s2: PRODUCE_CARRY_HAND_ACCEL_M_S2,
              load: this.measuredStaffLoad(worker.id, transitCargo),
            });
          } else {
            this.crew.dispatch({
              staff_id: worker.id,
              seq: ++this.commandSeq,
              goal: { x: apron.at[0], y: apron.at[1], yaw: apron.facing },
              walk_facing_rad: apron.facing,
              activity: "carry",
              carry_hand: "right",
              carry_pinch_height_m: transitPinch,
              load: this.measuredStaffLoad(worker.id, transitCargo),
            });
          }
        }
        return;
      }
      apron.aligned = true;
      this.routes.delete(worker.id);
    }
    const placing = cook && near && (!apron || apron.aligned && !atApron) &&
      (assignment?.phase === "deliver" || tool?.held) &&
      (cook.phase === "holding" || cook.phase === "working") &&
      dockYaw !== undefined && Math.cos(cook.root.yaw - dockYaw) > Math.cos(0.05);
    const leaving = worker.id === "chef-prep" && b.prepHandoffDue && !assignment && this.prepExit;
    const taskKey = assignment
      ? [assignment.id, assignment.phase, assignment.station, valve?.key ?? tool?.key ?? pour?.key ?? ""]
        .join("/")
      : leaving ? "clock-out" : "idle";
    let stage = this.handStages.get(worker.id);
    if (!stage || stage.key !== taskKey) {
      const last = stage?.key.split("/");
      const sameOperation = last?.[0] === assignment?.id;
      const atSameVessel = sameOperation && last?.[1] === assignment?.phase &&
        last?.[2] === assignment?.station;
      // A returned tin and a racked ladle can be a metre apart on the same range.
      // Approach the new handle from above before reaching over the parked vessels.
      const continuingTool = tool && atSameVessel && stage?.implement === tool.toolId;
      stage = { key: taskKey, implement: tool?.toolId, step: continuingTool || pour && atSameVessel ? 2 : 0 };
      this.handStages.set(worker.id, stage);
    }
    const washedTray = worker.archetype === "optimus" && assignment?.id === "board";
    const priorExit = washedTray && this.produceExit?.worker === worker.id && this.produceExit.retreat ? this.produceExit : undefined;
    // Losing the wet dock retracts the working hand. A slide under the paddle
    // assumes an already raised wrist. Approach above the lip again after
    // withdrawal, and measure a new stance and contact before opening the valve.
    if (assignment?.id === "wash" && worker.archetype === "optimus" && stage.step > 0 &&
        ctrl.worldPhysics?.has(worker.id) && this.options.cadFleet.visuals.get(worker.id)?.workGrip?.active() === false &&
        this.palm(worker.id, this.at) && this.at.y < this.target(assignment).y - .14) {
      stage.step = 0;
      stage.rinseStance = undefined;
      stage.rinseAnchor = undefined;
    }
    // A lost stance can return the empty arm to gait without changing
    // the assignment. Restart before looking up the cached route: from
    // below the first waypoint a straight reach strikes the sink rim.
    if (priorExit?.cap && assignment && this.sinkPickup(assignment) && stage.step >= 2 && !b.lots.produce.holder &&
        ctrl.isTaskDocked(worker.id) && this.options.cadFleet.visuals.get(worker.id)?.workGrip?.active() === false &&
        this.palm(worker.id, this.at) && this.at.y < this.target(assignment).y - .14) {
      stage.step = 0;
      stage.closing = false;
      stage.sinkRetry = true;
      stage.rinseStance = undefined;
    }
    // If the back of the held ladle reaches the cook's chest, make room for the
    // same scoop by stepping back half a hand. The original hand target and all
    // swept contacts still govern the utensil. Keep this stance for this stroke.
    if (cook && tool?.held && tool.key.startsWith("service-ladle/scoop/") && !stage.ladleStance &&
      this.contacts.last?.contacts.some(({a, b, compliant}) => !compliant && (
        a.agent === tool.toolId && b.agent === worker.id && b.link === "torso_upper" ||
        b.agent === tool.toolId && a.agent === worker.id && a.link === "torso_upper"))) {
      const back = this.crew.rig(cook.preset).profile.hand / 2;
      const stand: FloorPoint = [cook.root.x - back * Math.cos(cook.root.yaw), cook.root.y - back * Math.sin(cook.root.yaw)];
      if (this.walkMap.clear(worker.position, stand)) stage.ladleStance = stand;
    }
    // A cook receives the entire route in one dispatch. A robot can keep
    // taking clear steps while a leaf swings across a later part of its path.
    const openDoorState = cook ? walkIns.map(k => {
      const angle = this.contacts.applianceDoors()[k] ?? 0;
      return angle > 1.0 ? 2 : angle > 0.1 ? 1 : 0;
    }).join("") : "00";
    const dryLiftingInPlace = worker.archetype === "optimus" && assignment?.id === "dry" && assignment.phase === "deliver" &&
      Boolean(loadMotion?.placingOnPass && !loadMotion.dryLifted);
    const dryAligningInAisle = worker.archetype === "optimus" && assignment?.id === "dry" && assignment.phase === "deliver" &&
      Boolean(loadMotion?.dryLifted && !loadMotion.dryAligned);
    const routeKey = [taskKey, placing || loadMotion?.placingOnPass ? "place" : "route", stage.step].join("/") +
      (dryLiftingInPlace ? "/dry-lift" : dryAligningInAisle ? "/dry-align" : "") +
      (trafficApron ? "/apron" : "") + (openDoorState !== "00" ? "/doors:" + openDoorState : "");
    const key = routeKey + "/" + (this.traffic?.revision(worker.id) ?? 0) + (stage.ladleStance ? "/ladle-clear" : "");
    // Keep the accepted intermediate foot target until the cook has reached it.
    if (this.routes.get(worker.id) === key + "/side-step" && priorDock &&
      Math.hypot(worker.position[0] - priorDock[0], worker.position[1] - priorDock[1]) > .04) return;
    if (this.routes.get(worker.id) === key && (cook || !this.walkInBlocksStep(worker))) {
      const control = assignment && fixedControlFor(assignment.id);
      const stand = this.docks.get(worker.id);
      if (cook?.phase === "working" && control && stand && stage.step >= 2) {
        const touch = this.contacts.grasp.staffIndexGap(worker.id, control, .018);
        if (touch && (control !== "rinse-sprayer" || touch.normal[2] < -0.35)) {
          // Keep the root at its existing dock and regulate half a millimetre of index compression.
          const [x, y, z] = cook.sockets.pinch_grip_R;
          const [nx, ny, nz] = touch.normal;
          const speedStep = .045 * this.stepSeconds;
          const move = Math.max(-speedStep, Math.min(speedStep, (touch.gap_m + .0005) * .65));
          this.crew.dispatch({
            staff_id: worker.id,
            seq: ++this.commandSeq,
            goal: { x: stand[0], y: stand[1], yaw: dockYaw },
            activity: "prep",
            gesture: "touch",
            work_point: { x: x - nx * move, y: y - ny * move, z: z - nz * move },
          });
        }
      }
      const prior = this.claimedTarget.get(worker.id);
      if (!pour || !near || !prior || prior.distanceTo(pour.target) < 0.012) return;
    }
    let point: FloorPoint = leaving || this.waiting.get(worker.id) || worker.position,
      yaw: number | undefined,
      target: Vector3 | undefined;
    const articulatedSink = worker.archetype === "optimus" && assignment?.station === "sink" && ctrl.worldPhysics?.has(worker.id);
    const loadedSinkStance = articulatedSink && assignment?.id === "produce" && assignment.phase === "deliver";
    const loadedDryStance = worker.archetype === "optimus" && assignment?.id === "dry" && assignment.phase === "deliver" &&
      Boolean(ctrl.worldPhysics?.has(worker.id));
    if (valve) {
      point = valve.stand;
      yaw = valve.yaw;
      target = valve.target;
    } else if (assignment) {
      const dock = this.stations[assignment.station];
      point = dock.approach;
      yaw = dockYaw!;
      target = tool?.target ?? pour?.target ?? this.target(assignment);
      const serviceFace = dock.yaw + (assignment.id === "broccoli-pass" && assignment.phase === "deliver" ? Math.PI : 0);
      const bilateralBoardOrDish = Boolean(cook && isBilateralProduce(assignment) &&
        (assignment.station === "board" || assignment.station === "dish-return"));
      let bilateralMidSeat: Vector3 | undefined;
      if (bilateralBoardOrDish && target) {
        if (assignment.phase === "collect") {
          const gl = this.props.cargoCarryLeftGripWorld("produce", new Vector3());
          if (gl) bilateralMidSeat = target.clone().lerp(gl, 0.5);
        } else {
          // At dish-return set-down, midpoint sits halfway between meal_grip_cook and meal_grip_cook_carry_left.
          const tray = this.props.cargo.get("produce")!;
          const rObj = tray.getObjectByName("meal_grip_cook"), lObj = tray.getObjectByName("meal_grip_cook_carry_left");
          if (rObj && lObj) {
            const half = lObj.position.clone().sub(rObj.position).multiplyScalar(0.5)
              .applyQuaternion(new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), dock.yaw));
            bilateralMidSeat = target.clone().add(half);
          }
        }
      }
      const n: FloorPoint = [Math.cos(serviceFace), Math.sin(serviceFace)],
        seat = bilateralMidSeat ?? tool?.stancePoint ?? pour?.stancePoint ?? target;
      // Choose a real reach point along the front of this fixture, with clearance on both sides.
      // The support height and arm configuration determine how far back a worker can stand.
      const cold = assignment.station === "cooler" || assignment.station === "freezer";
      const hotLine = assignment.station === "soup" || assignment.station === "pasta";
      const rinse = assignment.id === "wash" && worker.role === "humanoid",
        retrieve = worker.role === "humanoid" && this.sinkPickup(assignment);
      const delivery = worker.role === "humanoid" && assignment.phase === "deliver";
      const hand = delivery ? this.options.cadFleet.saveWorkGrip(worker.id)?.hand : undefined;
      const citrusBody = worker.archetype === "optimus" &&
        (assignment.id === "lemon-wash" || assignment.id === "lemon-dressing")
        ? ARCHETYPE_CATALOG.optimus : undefined;
      const alignHotel = pastaHotel && (assignment.phase === "collect" || loadMotion?.placingOnPass);
      const alignDry = worker.archetype === "optimus" && assignment.id === "dry" &&
        (assignment.phase === "collect" || assignment.phase === "deliver");
      // The short cook needs to stand nearer the pan for the oil pour.
      // Move sideways too, so the returning bottle clears the chest.
      const shortOil = cook?.preset === "p05" && tool?.toolId === "pasta-oil-bottle";
      const shoulder = cook && assignment.id === "broccoli-hold" && loadMotion?.warmerApproach
        ? -seat.z - loadMotion.warmerApproach.standY
        : cook && assignment.id === "soup-pass" && assignment.phase === "deliver" ? -0.22 : rinse
        ? 0.20
        // Centre the bar on the left shoulder's pitch and roll axes (165 and
        // 215 mm from the centreline). A cross-body pinch brings the knuckle
        // into the steel before both fingertips can contact its round surface.
        : alignHotel ? (hand === 0 ? -0.19 : 0.19)
        : alignDry ? (assignment.phase === "deliver" ? (hand === 0 ? -0.24 : 0.24) : (hand === 0 ? -0.19 : 0.19))
        : worker.archetype === "optimus" && assignment.id === "lemon-dressing" && assignment.station === "combi" && assignment.phase === "deliver"
        ? (hand === 0 ? -0.38 : 0.38)
        : worker.archetype === "optimus" && assignment.id === "lemon-dressing"
        ? (hand === 0 ? -0.19 : 0.19)
        : worker.archetype === "optimus" && (assignment.id === "produce" || assignment.id === "lemon-wash") && cold ? 0.14 : retrieve
        ? 0.14
        : worker.archetype === "optimus" && assignment.id === "produce" && assignment.station === "sink"
        // Align the pitch and roll axes above the central bar.
        ? (hand === 1 ? .19 : -.19)
        : delivery
        ? (hand === 1 ? 0.14 : -0.14)
        // The P05 carries the beans below the pasta pan's rolled rim. Align
        // the loaded hand with its seat before the last stride past the pan.
        : cook && (ovenCargo === "broccoli-stock" ||
          cook.preset === "p05" && assignment.id === "beans" && assignment.phase === "deliver")
        ? -CHEST_CARRY_RIGHT_M * this.crew.rig(cook.preset).profile.scale
        // Keep the right shoulder behind the grip to clear the paddle or
        // the raised tray bar. Keep that stance through the ladle pickup
        // so the empty hand doesn't swing through the parked carton.
        : washedPanPickup || (cook?.preset === "p05" && assignment.id === "pasta-in")
        ? -this.crew.rig(cook.preset).profile.breadth / 2
        : shortOil ? 0.22
        : bilateralBoardOrDish ? 0
        : trayStance ? (cook?.preset === "p05" && isBilateralProduce(assignment) ? -0.19 : trayStance.shoulderM)
        : worker.role === "cook" && assignment.phase === "deliver"
        ? -0.16
        : 0;
      const armDogShoulderDelta = this.armDogShoulderDelta(worker);
      let distance = rinse
        ? 0.587
        : delivery && assignment.station === "board"
        ? 0.665
        : citrusBody && assignment.id === "lemon-dressing" && assignment.phase === "collect"
        ? 0.57
        : citrusBody && assignment.id === "lemon-dressing" && assignment.station === "combi" && assignment.phase === "deliver"
        ? 0.55
        : retrieve || delivery && !alignHotel
        ? 0.50
        : alignDry && assignment.phase === "collect"
        ? 0.45
        : worker.role === "arm-dog" && assignment.id === "produce" && ctrl.worldPhysics
        ? DOG_TRAY_REACH_M + armDogShoulderDelta
        : worker.role === "arm-dog"
        ? (hotLine && assignment.phase === "deliver" ? 0.84 : hotLine ? 0.65 : 0.81) + armDogShoulderDelta
        : worker.role === "cook"
        ? (ovenCargo === "side-dressing"
          ? 0.54
          : trayStance
          ? trayStance.reachM
          : bilateralBoardOrDish
          ? (assignment.station === "board" ? 0.44 : cook?.preset === "p95" ? 0.50 : cook?.preset === "p05" ? 0.42 : 0.44)
          // Set the feet before lifting. The far end of the basket's
          // tipping arc reaches past the initial grip.
          : cook?.preset === "p05" && tool?.toolId === "pasta-drain-basket"
          ? 0.31
          : shortOil ? 0.30
          : cold || assignment.station === "pantry" ||
              (assignment.phase === "deliver" && (assignment.station === "sink" || assignment.station === "dish-return"))
          ? 0.50
          : 0.36)
        : cold
        ? (citrusBody ? 0.60 : worker.archetype === "optimus" && assignment.id === "produce" ? 0.59 : 0.52)
        : 0.39;
      // Allow for the dock's translation and 0.035 rad of yaw. Keep the full CAD hull
      // clear throughout that window while the accepted hand, caddy and shoes move independently.
      const c = Math.cos(.035), s = Math.sin(.035);
      const dockingBody = citrusBody && (assignment.station === "sink" || assignment.station === "combi")
        ? citrusBody : alignHotel || alignDry || (worker.archetype === "optimus" && (
          retrieve && assignment.id === "board" ||
          delivery && (assignment.station === "sink" || assignment.station === "board") && b.cargo(assignment.id) === "produce"))
        ? ARCHETYPE_CATALOG.optimus : undefined;
      if (dockingBody) {
        const fixture = ctrl.map.static_aabbs.find(box => box.id === (dock.supportingFixture ?? dock.fixture));
        if (fixture) {
          const face = (n[0] >= 0 ? fixture.min_m[0] : fixture.max_m[0]) * n[0] +
            (n[1] >= 0 ? fixture.min_m[1] : fixture.max_m[1]) * n[1];
          const forward = dockingBody.hull_half_len_m * c + dockingBody.hull_half_wid_m * s +
            (loadedSinkStance || loadedDryStance ? sinkStanceToleranceM : .008);
          distance = Math.max(distance, seat.x * n[0] - seat.z * n[1] - face + forward);
        }
      }
      // The handle projects behind the pinch while a cook raises a full ladle.
      // Leave half a hand of room ahead of the actual torso, including at a
      // reused dock between the pan and a nearby bowl.
      const scooping = cook && tool?.toolId === "service-ladle" &&
        /^service-ladle\/(over-pan|scoop|lift-scoop)\//.test(tool.key);
      const profile = scooping ? this.crew.rig(cook.preset).profile : undefined;
      const clearsLadle = (stand: FloorPoint) => !profile ||
        (target!.x - stand[0]) * n[0] + (-target!.z - stand[1]) * n[1] >= profile.torsoRadius + profile.hand / 2;
      for (let reach = distance; reach < 1.05 + armDogShoulderDelta; reach += 0.025) {
        const candidate: FloorPoint = [
          seat.x - reach * n[0] + shoulder * n[1],
          -seat.z - reach * n[1] - shoulder * n[0],
        ];
        if (clearsLadle(candidate) && this.walkMap.clear(candidate, candidate)) {
          point = candidate;
          break;
        }
      }
      const coolerCook = cook && assignment.station === "cooler" ? this.crew.rig(cook.preset).profile : undefined;
      // During the last stride the free glove still swings beside the shoulder.
      // Reserve half a hand beyond it before the cook tucks the arm for the reach.
      const doorwayHalfWidth = citrusBody
        ? citrusBody.hull_half_wid_m * c + citrusBody.hull_half_len_m * s + .008
        : coolerCook ? (coolerCook.breadth + coolerCook.hand) / 2 : undefined;
      if (doorwayHalfWidth !== undefined && this.coldPickup(assignment)) {
        const fixture = this.options.manifest.fixtures.find(f => f.fixture_id === dock.fixture);
        const aligned = fixture && coldPickupStance(fixture, point, doorwayHalfWidth);
        if (aligned && this.walkMap.clear(aligned, aligned)) point = aligned;
      }
      if (dogApron) {
        const broadside: FloorPoint = [dogApron[0], point[1]];
        if (this.walkMap.clear(broadside, broadside)) {
          point = broadside;
          yaw = dock.yaw - Math.PI / 2;
        }
      }
      // The soup pot clears the forearm by a centimetre at full tilt, with the feet where that step of the tilt wants them.
      const exact = tool && "exactStance" in tool && tool.exactStance;
      if (tool && near && priorDock && !exact && clearsLadle(priorDock) && Math.hypot(priorDock[0] - point[0], priorDock[1] - point[1]) < 0.04) {
        point = priorDock;
      }
    }
    if (stage.ladleStance) point = stage.ladleStance;
    let approachFacing: number | undefined = cook && assignment?.id === "broccoli-hold" &&
      loadMotion?.warmerApproach?.steps.length === 0 ? dockYaw : undefined;
    const liftServiceLadle = tool?.key.startsWith("service-ladle/pickup/");
    // The pasta hotel turns on the same free floor as the soup hotel and keeps that facing through placement.
    // Walked to the point 0.65 m behind the dock instead, the cook faces the opposite prep table and the hotel
    // reaches into its food processor. Backed off that, the cook stood at the dock and turned the hotel into a
    // serving bowl, where every later step was refused and the shift stalled.
    const cookHotel = assignment?.id === "pasta-pass" && assignment.phase === "deliver";
    if (
      cook && assignment && yaw !== undefined && (
        (assignment.station === "pantry" && assignment.phase === "collect") ||
        (assignment.id === "pasta-pass" && assignment.phase === "collect") ||
        rangeTool || boardKnife || emptyTrayPickup || transitPinch !== undefined || liftServiceLadle ||
        (assignment.id === "broccoli-pass" && assignment.phase === "deliver") || (assignment.phase === "deliver" &&
          (assignment.station === "soup" || assignment.station === "pasta" || assignment.station === "board" ||
            assignment.id === "soup-pass" || cookHotel || assignment.station === "dish-return"))
      )
    ) {
      // Turn on the free floor before the last step. A cook turning at the dock
      // would swing the contents across the neighbouring range or shelving.
      // Keep the open hand one forearm to the side of the rack while turning,
      // then walk the last 39 cm facing its handle over the steel edge.
      const forearm = this.crew.rig(cook.preset).profile.forearm;
      const nominal: FloorPoint = liftServiceLadle
        ? [point[0] + forearm * Math.sin(yaw) - .39 * Math.cos(yaw),
          point[1] - forearm * Math.cos(yaw) - .39 * Math.sin(yaw)]
        // Keep both arms under the hotel and the planted heel clear of the opposite prep table's lower rail and processor.
        : (assignment.id === "soup-pass" || cookHotel) && assignment.phase === "deliver"
        ? [point[0] + 0.12 * Math.sin(yaw) - 0.31 * Math.cos(yaw), point[1] - 0.12 * Math.cos(yaw) - 0.31 * Math.sin(yaw)]
        : assignment.id === "pasta-pass" && assignment.phase === "collect"
        ? [point[0] - 0.35 * Math.cos(yaw), point[1] - 0.35 * Math.sin(yaw)]
        // Bring the pasta carton past the holding cabinet before facing the range.
        // The carton projects ahead of the cook while walking up this aisle.
        : assignment.id === "dry" && assignment.phase === "deliver" && assignment.station === "pasta"
        ? [point[0] - .47*Math.cos(yaw) + .34*Math.sin(yaw), point[1] - .47*Math.sin(yaw) - .34*Math.cos(yaw)]
        : alignPan
        ? combiPanApron(point, yaw)
        : ovenCargo === "side-dressing"
        ? combiCaddyApron(point, yaw)
        : sinkCargo
        ? [point[0] - forearm * Math.cos(yaw), point[1] - forearm * Math.sin(yaw)]
        : [point[0] - 0.65 * Math.cos(yaw), point[1] - 0.65 * Math.sin(yaw)];
      const turnAisles = cook.preset === "p95" ? this.tallCookAisles : this.transitMaps.get("cook");
      const position = boardKnife && turnAisles
        ? turnAisles.turnOnApproach(nominal, point, this.walkMap) ?? nominal
        : rangeTool && !tool?.held && turnAisles
        ? rangeTurnApron(nominal, point, yaw, turnAisles, this.walkMap, STAFF_FACING_WALK_MAX_M - .02)
        : nominal;
      if (this.walkMap.clear(position, point)) {
        // The pasta carton and ladle share one stance. Reach for the new handle
        // from that stance without walking back through the carton to realign.
        const stillAligned = Boolean(
          apron?.aligned && near &&
            Math.hypot(cook.root.x - point[0], cook.root.y - point[1]) < 0.12 &&
            Math.cos(cook.root.yaw - yaw) > Math.cos(0.075),
        );
        const entry = apron && apron.task === approachKey
          ? apron
          : { task: approachKey!, at: position, facing: yaw, aligned: stillAligned };
        this.staffAprons.set(worker.id, entry);
        if (!entry.aligned) {
          point = entry.at;
          target = undefined;
        } else if (
          Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]) <
            STAFF_FACING_WALK_MAX_M - 0.02
        ) {
          approachFacing = yaw;
        }
      }
    } else this.staffAprons.delete(worker.id);
    // This carrier cannot use a shorter diagonal to its dock. An idle worker on its turning apron
    // must clear the real load footprint before the carrier can back into the oven passage.
    const traffic = this.traffic?.plan(worker.id, worker.position, trafficApron ?? point, yaw);
    // A cleared reservation resumes the worker's own approach. In particular the
    // P95 cook and a loaded arm dog need wider static aisles than the bare traffic map.
    const decision = traffic && (traffic.waitFor || traffic.state === "detour")
      ? trafficDispatch(traffic, worker.position) : undefined;
    const dispatchKey = routeKey + "/" + (traffic?.revision ?? 0);
    const bay = this.yieldBays.get(worker.id);
    if (bay && (assignment || !traffic?.waitFor)) {
      this.yieldBays.delete(worker.id);
      const nearBusySink = this.fallenS.size > 0 && !b.completed.has("board") &&
        Math.hypot(worker.position[0] - this.stations.sink.approach[0], worker.position[1] - this.stations.sink.approach[1]) < 1.25;
      if (
        !assignment && !nearBusySink &&
        Math.hypot(worker.position[0] - bay[0], worker.position[1] - bay[1]) <
          (worker.role === "cook" ? 0.12 : 0.26) &&
        this.traffic?.canPark(worker.id, worker.position) !== false
      ) {
        // A completed yield becomes the idle worker's new parking position only when
        // it stands clear of firm/fallen obstacles and does not trap the active sink bay.
        this.waiting.set(worker.id, [...worker.position]);
        this.routes.delete(worker.id);
        return;
      }
    }
    if (decision && !decision.toGoal) {
      // A facing-held yield is a short contact step-back so the worker can turn
      // and continue to its bay, not a new parking spot beside the obstruction.
      if (!assignment && (traffic?.state === "make-way" ||
          (traffic?.state === "yield" && decision.facing === undefined))) {
        this.yieldBays.set(worker.id, [...decision.stand]);
      }
      this.givingWay.add(worker.id);
      this.routes.set(worker.id, dispatchKey);
      this.docks.set(worker.id, point);
      this.ready.delete(worker.id);
      this.claimedTarget.delete(worker.id);
      this.intermediate.delete(worker.id);
      const cargo = assignment && b.cargo(assignment.id);
      const loaded = cargo && b.lots[cargo].holder === worker.id;
      if (worker.role === "cook") {
        // A kettle in the middle of a pour belongs to the tool action, not
        // the delivery lot. A traffic hold must keep both accepted grips.
        const pairedTool = tool?.held && "leftTarget" in tool && tool.leftTarget instanceof Vector3;
        const bilateralProduce = Boolean(loaded && cargo === "produce" && isBilateralProduce(assignment));
        const hotel = pairedTool ? this.measuredStaffLoad(worker.id, tool.toolId)
          : loaded && (cargo === "soup-pan" || cargo === "pasta-pan" || cargo === "produce")
          ? this.measuredStaffLoad(worker.id, cargo) : undefined;
        const heldKg = loaded ? hotel?.mass_kg ?? this.carriedMass(worker.id, b.lots[cargo].kg) : undefined;
        const oneHand = !pairedTool && !bilateralProduce && cargo !== "soup-pan" &&
          (heldKg === undefined ? Boolean(tool?.held) : heldKg < HEAVY_DUAL_HAND_THRESHOLD_KG);
        // A ladle has a measured centre but no load box. Keep its working
        // pinch through a traffic pause just as on the walk to the range.
        const keepGrip = hotel || (oneHand && tool?.held && "preserveGripDuringWalk" in tool && tool.preserveGripDuringWalk);
        const shortHold = keepGrip && !decision.via.length &&
          Math.hypot(decision.stand[0] - worker.position[0], decision.stand[1] - worker.position[1]) < STAFF_FACING_WALK_MAX_M - .02;
        const facing = decision.facing ?? (shortHold ? cook?.root.yaw : undefined);
        const preserveDetour = bilateralProduce && facing === undefined;
        this.crew.dispatch({
          staff_id: worker.id,
          seq: ++this.commandSeq,
          goal: { x: decision.stand[0], y: decision.stand[1], yaw: decision.facing ?? decision.yaw },
          via: decision.via.map(([x, y]) => ({ x, y })),
          walk_facing_rad: facing,
          activity: preserveDetour ? "prep" : loaded || tool?.held ? "carry" : "walk",
          carry_hand: oneHand ? "right" : "both",
          keep_grip: Boolean(keepGrip && facing !== undefined),
          preserve_work_grip: preserveDetour,
          grip_frame: bilateralProduce && cook
            ? bilateralProduceGripFrame(
                bilateralProduceWristFlex(cook.preset, assignment, cook.sockets.pinch_grip_L[2] > 1.24),
                cook.sockets.pinch_grip_L[2] > 1.24 || (cook.preset === "p05" && assignment?.id === "return-veg-tray") ? 0.75 : undefined,
              )
            : undefined,
          max_walk_accel_m_s2: bilateralProduce
            ? (traffic?.state === "hold" ? PRODUCE_CARRY_HOLD_BRAKE_M_S2 : PRODUCE_CARRY_WALK_ACCEL_M_S2)
            : undefined,
          brake_to_stop: bilateralProduce && traffic?.state === "hold" && !decision.via.length ? true : undefined,
          max_yaw_rate_rad_s: bilateralProduce ? PRODUCE_CARRY_YAW_RATE_RAD_S : undefined,
          max_yaw_accel_rad_s2: bilateralProduce ? PRODUCE_CARRY_YAW_ACCEL_RAD_S2 : undefined,
          max_hand_accel_m_s2: bilateralProduce ? PRODUCE_CARRY_HAND_ACCEL_M_S2 : undefined,
          load: hotel ?? (cargo && heldKg !== undefined
            ? { id: cargo, mass_kg: heldKg, size_m: [0.30, 0.22, 0.10] }
            : undefined),
        });
      } else {
        const robot = ctrl.robots.find((r) => r.id === worker.id)!;
        const yielding = traffic!.state === "yield" || traffic!.state === "make-way";
        // An empty legged robot can park facing the way it walked. Holding its old
        // heading through the last metre of a sideways yield can cross its ankles.
        const followRoute = yielding && !loaded && ARCHETYPE_CATALOG[robot.archetype_id]?.motionClass === "legged";
        // A loaded carrier already facing the range can sidestep out of a
        // cook's way. Turning towards the escape aisle swings a forward-held
        // tray into the holding cabinet back or reverses yaw under load.
        const alongRange = (yielding || (traffic!.state === "queue" && robot.archetype_id === "optimus")) &&
          decision.facing === undefined && loaded &&
          (robot.archetype_id === "quad-arm" || robot.archetype_id === "optimus") &&
          assignment?.id === "dry" && assignment.phase === "deliver" && ctrl.worldPhysics?.has(worker.id) &&
          yaw !== undefined && Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]) < .90 &&
          Math.cos(robot.yaw_rad - yaw) > Math.cos(.25);
        const heading = decision.facing ?? (alongRange ? yaw : followRoute ? undefined : robot.yaw_rad);
        const aisle = this.loadedAisles.get(worker.id);
        const backOut = yielding && loaded && aisle && decision.facing === undefined && !decision.via.length &&
          backOutWithLoad(worker.position, decision.stand, robot.yaw_rad, ARCHETYPE_CATALOG[robot.archetype_id]!,
            aisle.radius, this.walkMap, SEPARATION_DOCK_M);
        ctrl.setTaskPath(
          worker.id,
          [...decision.via, decision.stand].map(([x, y]): Vec3 => [x, y, 0]),
          "Give way to " + traffic!.waitFor,
          { yaw: heading, toleranceM: SEPARATION_DOCK_M, faceDockOnApproach: alongRange || backOut ? "throughout" : decision.facing !== undefined },
        );
      }
      return;
    }
    this.givingWay.delete(worker.id);
    // Sidestep along the counter from the ladle stand to the hotel pan. Turning
    // to walk sideways here sweeps the empty cook's fingers through the counter.
    const alongSideBowls = assignment?.id === "broccoli-serve" && tool?.held &&
      this.passAisles?.onServingFrontage(worker.position) && this.passAisles.onServingFrontage(point) &&
      this.walkMap.clear(worker.position, point);
    const passDistance = Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]);
    const sideStep = alongSideBowls && passDistance >= STAFF_FACING_WALK_MAX_M - .02;
    if (sideStep) {
      // A long sideways trip must stay inside the staff rig's per-command limit.
      // Turning into the opposite prep aisle catches the trailing shoe on its lower rail.
      const segments = Math.ceil(passDistance / (STAFF_FACING_WALK_MAX_M - .04));
      point = [worker.position[0] + (point[0] - worker.position[0]) / segments,
        worker.position[1] + (point[1] - worker.position[1]) / segments];
      target = undefined;
    }
    const passStep = worker.role === "cook" && assignment?.station === "pass" &&
      (tool?.held || tool?.toolId === "soup-pan" ||
        liftServiceLadle && cook && yaw !== undefined && Math.cos(cook.root.yaw - yaw) > Math.cos(.075)) &&
      Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]) <
        STAFF_FACING_WALK_MAX_M - 0.02 &&
      this.walkMap.clear(worker.position, point);
    let route = passStep ? [point] : this.path(worker.position, point, worker);
    const panPickup = worker.archetype === "optimus" && assignment?.id === "pasta-pass" && assignment.phase === "collect";
    const uprightTray = worker.archetype === "optimus" && assignment?.phase === "deliver" && b.cargo(assignment.id) === "produce";
    const dryDelivery = worker.archetype === "optimus" && assignment?.id === "dry" && assignment.phase === "deliver";
    const dryTurnPhase = Boolean(dryDelivery && loadMotion?.cleared && !loadMotion.placingOnPass);
    const dryLiftPhase = Boolean(dryDelivery && loadMotion?.cleared && loadMotion.placingOnPass && !loadMotion.dryLifted);
    const dryAlignPoint: FloorPoint | undefined = dryDelivery && loadMotion?.dryLifted && !loadMotion.dryAligned && yaw !== undefined
      ? [point[0] - 0.42 * Math.cos(yaw), point[1] - 0.42 * Math.sin(yaw)]
      : undefined;
    const dryNeedsAlign = Boolean(dryAlignPoint &&
      this.walkMap.clear(worker.position, dryAlignPoint) && this.walkMap.clear(dryAlignPoint, point));
    const squareAtApron = panPickup || uprightTray || dryTurnPhase || dryLiftPhase;
    const robot = squareAtApron && ctrl.robots.find(r => r.id === worker.id);
    const turnAtApron = robot && yaw !== undefined && (dryTurnPhase || dryLiftPhase || Math.cos(robot.yaw_rad - yaw) < Math.cos(.08));
    const loadedPass = pastaHotel && assignment?.phase === "deliver" && assignment.station === "pass" && !loadMotion?.placingOnPass;
    const passTurn = loadedPass ? this.passAisles?.backFromRack(point) : undefined;
    let turnPoint: FloorPoint | undefined;
    let coldEntry: FloorPoint | undefined;
    const coldStation = assignment?.station === "cooler" || assignment?.station === "freezer" ? assignment.station : undefined;
    const coldOffAxis = coldStation && yaw !== undefined &&
      Math.abs((worker.position[0] - point[0]) * Math.sin(yaw) - (worker.position[1] - point[1]) * Math.cos(yaw)) >= 0.25;
    if (
      !passStep && !(boardKnife && cook && this.staffAprons.has(worker.id)) && assignment && yaw !== undefined &&
      (turnAtApron || coldOffAxis || Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]) > 0.90)
    ) {
      const cold = coldStation !== undefined;
      // The open walk-in leaf projects more than a metre into the aisle. Line up any
      // approaching stride with the doorway while the leading edge is still beyond the leaf.
      const apron = cold ? 1.65 : 0.65;
      const forward: FloorPoint = [Math.cos(yaw), Math.sin(yaw)];
      const side: FloorPoint = [forward[1], -forward[0]];
      const loadedRange = worker.role === "arm-dog" && assignment.phase === "deliver" &&
        (assignment.station === "soup" || assignment.station === "pasta");
      // Turn an extended tray toward the range while still on the open side of the cabinet.
      // The last leg then falls inside the legged chassis's precision sidestep envelope.
      const fromSide = (worker.position[0] - point[0]) * side[0] + (worker.position[1] - point[1]) * side[1];
      const behind = (worker.position[0] - point[0]) * -forward[0] + (worker.position[1] - point[1]) * -forward[1];
      const inColdDoorway = cold && behind > 0 && Math.abs(fromSide) < 0.25 &&
        this.walkMap.clear(worker.position, point);
      const dogExtra = this.armDogShoulderDelta(worker);
      const inset = loadedRange ? Math.max(0.08, 0.32 - dogExtra) : dryDelivery ? 0.42 : apron;
      const along = loadedRange ? (0.48 + dogExtra) * Math.sign(fromSide) : dryDelivery ? 0.34 : 0;
      // 0.65 m behind a stance at the pass, a cook's trailing shoe lands under the opposite prep table and lifting it
      // meets the table's rail. Turn on the centreline between the two tables instead.
      const entry: FloorPoint = (cook && this.passAisles?.backFromRack(point)) || [
        point[0] - inset * forward[0] + along * side[0],
        point[1] - inset * forward[1] + along * side[1],
      ];
      if (robot) turnPoint = robotDockApron(entry, point, yaw, ARCHETYPE_CATALOG[robot.archetype_id]!, this.walkMap);
      if (cold && !turnPoint && this.walkMap.clear(entry, point)) coldEntry = entry;
      if (inColdDoorway && !turnPoint) {
        const openDoors = this.openWalkInDoors();
        const doorCheck = openDoors.length
          ? new KitchenWalkMap(ctrl.map.room_width_m, ctrl.map.room_depth_m, openDoors, worker.role === "cook" ? 0.22 : 0.32, 1.85)
          : undefined;
        if (doorCheck && !this.routeClearOfDoors(worker.position, [point], doorCheck)) {
          this.holdBlockedRoute(worker);
          return;
        }
        route = [point];
      } else if (!inColdDoorway && !turnPoint && this.walkMap.clear(entry, point)) {
        const openDoors = cold ? this.openWalkInDoors() : [];
        const doorCheck = openDoors.length
          ? new KitchenWalkMap(ctrl.map.room_width_m, ctrl.map.room_depth_m, openDoors, worker.role === "cook" ? 0.22 : 0.32, 1.85)
          : undefined;
        const align = coldStation && this.walkInCorner(coldStation, worker.position, entry, yaw);
        const toEntry = align && (!doorCheck || this.routeClearOfDoors(worker.position, [align, entry], doorCheck))
          ? [align, entry]
          : cold ? this.pathClearOfWalkInDoors(worker.position, entry, worker)
          : this.path(worker.position, entry, worker);
        if (toEntry.length) route = [...toEntry, point];
        else if (cold) {
          this.holdBlockedRoute(worker);
          return;
        }
      }
    }
    let trafficVia = decision?.toGoal ? decision.via : [];
    // When a hand stage advances mid-approach (changing routeKey without a new traffic revision),
    // retain only the unpassed suffix of detour waypoints on the active path instead of turning back to idx 0.
    const activeRobot = worker.role !== "cook" ? ctrl.robots.find(r => r.id === worker.id) : undefined;
    if (activeRobot && trafficVia.length &&
        Math.hypot(activeRobot.goal_pos_m[0] - point[0], activeRobot.goal_pos_m[1] - point[1]) < 1e-4 &&
        this.routes.get(worker.id)?.endsWith("/" + (traffic?.revision ?? 0))) {
      const remaining = activeRobot.active_path.slice(activeRobot.active_path_idx);
      const matchStart = remaining.length
        ? trafficVia.findIndex(wp => Math.hypot(remaining[0]![0] - wp[0], remaining[0]![1] - wp[1]) < 1e-5)
        : -1;
      if (matchStart >= 0 && trafficVia.slice(matchStart).every((wp, i) =>
          i < remaining.length && Math.hypot(remaining[i]![0] - wp[0], remaining[i]![1] - wp[1]) < 1e-5)) {
        trafficVia = trafficVia.slice(matchStart);
      } else if (activeRobot.active_path_idx > 0 || remaining.length <= 2) {
        trafficVia = [];
      }
    }
    // A cook's next command replaces her whole walk, so a corner she has already turned would send her back to it.
    const walk = cook && trafficVia.length ? this.crew.walkAhead(worker.id) : undefined;
    if (walk && Math.hypot(walk.goal.x - point[0], walk.goal.y - point[1]) < 1e-4 &&
        this.routes.get(worker.id)?.endsWith("/" + (traffic?.revision ?? 0))) {
      const next = walk.ahead[0], from = next ? trafficVia.findIndex(p => Math.hypot(next.x - p[0], next.y - p[1]) < 1e-5) : -1;
      if (from >= 0) trafficVia = trafficVia.slice(from);
      else if (walk.ahead.length <= 1) trafficVia = [];
    }
    let passApproach: FloorPoint[] | undefined;
    if (passTurn) {
      // Turn between the two table rows before advancing toward the pass. Allow the apron
      // waypoint's 35 mm error around the floor solver's full rotating chassis.
      const body = ARCHETYPE_CATALOG.optimus!;
      const radius = Math.hypot(body.hull_half_len_m, body.hull_half_wid_m) + .035;
      if (this.walkMap.clear(passTurn, passTurn, {halfX: radius, halfY: radius}) && this.walkMap.clear(passTurn, point)) {
        passApproach = this.passEntry(trafficVia.at(-1) ?? worker.position, passTurn, worker);
      }
    }
    const aroundCrew = (from: FloorPoint, to: FloorPoint) =>
      this.routeAroundCrew({ ...worker, position: from }, this.path(from, to, worker),
        (cook?.preset === "p95" || worker.role === "arm-dog") && ovenCargo === "broccoli-stock");
    const toLadle = cook && liftServiceLadle ? this.passAisles?.rackRoute(worker.position, point) : undefined;
    const hotPan = assignment?.id === "broccoli-hold" && b.lots["side-pan"].holder === worker.id;
    const fittedPan = hotPan && this.props.cargo.get("side-pan");
    let sweepRadius = 0;
    if (fittedPan) {
      const bounds = new Box3().setFromObject(fittedPan,true), [x,y] = worker.position;
      sweepRadius = Math.hypot(Math.max(Math.abs(bounds.min.x-x), Math.abs(bounds.max.x-x)),
        Math.max(Math.abs(-bounds.min.z-y), Math.abs(-bounds.max.z-y)));
    }
    const departure = cook && !tool?.held && (hotPan || !Object.values(b.lots).some((lot) => lot.holder === worker.id))
      ? combiDepartureRoute(ctrl.map.static_aabbs, worker.position, trafficVia[0] ?? coldEntry ?? point, aroundCrew,
        sweepRadius)
      : null;
    const ovenRoute = !(ovenLift !== undefined && this.staffAprons.get(worker.id)?.aligned) &&
        (ovenCargo === "broccoli-stock" || ovenCargo === "side-dressing")
      ? combiDeliveryRoute(
        ctrl.map.static_aabbs,
        trafficVia.at(-1) ?? worker.position,
        point,
        this.loadedAisles.get(worker.id)?.radius ?? 0.66,
        aroundCrew,
        this.options.scene.getObjectByName("fx_combi_rollin_1_cavity_door"),
        ovenCargo,
        faceOven,
      )
      : null;
    const parkRoute = !assignment && localParking?.bay === point && !trafficVia.length ? localParking : undefined;
    if (parkRoute) {
      // On a traffic replan halfway up the narrow wall aisle, keep walking north.
      const [cx, cy] = parkRoute.corner;
      const onNorthLane = Math.abs(worker.position[0] - cx) < .08 && worker.position[1] > cy + .08;
      route = onNorthLane ? [point] : [parkRoute.corner, point];
    } else if (toLadle) {
      route = this.routeAroundCrew(worker, toLadle);
      if (!route.length) {
        this.holdBlockedRoute(worker);
        return;
      }
    } else if (alignPan && this.staffAprons.get(worker.id)?.aligned && yaw !== undefined) {
      const entry = combiPanEntry(point, yaw);
      const dx = worker.position[0] - entry[0], dy = worker.position[1] - entry[1];
      // Square the full GN pan to the open rail before advancing past the control fascia.
      const inLine = dx * Math.cos(yaw) + dy * Math.sin(yaw) >= -0.03 &&
        Math.abs(-dx * Math.sin(yaw) + dy * Math.cos(yaw)) < 0.035;
      route = inLine ? [point] : [entry, point];
    } else if (passApproach?.length) {
      route = [...trafficVia, ...passApproach, point];
    } else if (dryLiftPhase && turnPoint) {
      route = [...trafficVia, turnPoint];
    } else if (dryNeedsAlign && dryAlignPoint) {
      route = [...trafficVia, dryAlignPoint];
    } else if (turnPoint) {
      const from = trafficVia.at(-1) ?? worker.position;
      const approach = this.path(from, turnPoint, worker);
      if (!approach.length) return;
      const via = decision?.toGoal || this.loadedAisles.has(worker.id) ? approach
        : this.routeAroundCrew({ ...worker, position: from }, approach);
      if (!via.length) {
        this.holdBlockedRoute(worker);
        return;
      }
      const dryPreTurn: FloorPoint | undefined = dryTurnPhase && yaw !== undefined
        ? [turnPoint[0] + 0.08 * Math.sin(yaw), turnPoint[1] - 0.08 * Math.cos(yaw)]
        : undefined;
      route = dryTurnPhase
        ? [...trafficVia, ...(dryPreTurn && this.walkMap.clear(dryPreTurn, turnPoint) ? [...this.path(from, dryPreTurn, worker), turnPoint] : via)]
        : [...trafficVia, ...via, point];
    } else if (departure) {
      if (!departure.length) return;
      // The route out of the oven bay must approach the open cold-room leaf
      // along its doorway. A new path straight to the shelf cuts across the leaf.
      route = trafficVia.length ? [...departure, ...trafficVia.slice(1), point] :
        coldEntry ? [...departure, point] : departure;
    } else if (ovenRoute) {
      if (!ovenRoute.length) return;
      route = [...trafficVia, ...ovenRoute];
    } else {
      if (!route.length) return;
      // Traffic already observes the carrier's posed links and all four corners of its load.
      // After a peer gives way, resume the loaded aisle instead of cutting a chassis-width
      // corner around the peer's old position and swinging the rim into the next fixture.
      if (decision?.toGoal && !traffic?.waitFor && cook && cookHotel && this.loadedAisles.has(worker.id)) {
        // Traffic found a way past a peer for the cook's body. The inside
        // corner can still catch the pan. Replan the loaded aisle around
        // the crew without committing to the narrower grid's waypoints.
        route = this.routeAroundCrew(worker, route, true);
        if (!route.length) {
          this.holdBlockedRoute(worker);
          return;
        }
      } else if (decision?.toGoal) {
        const detourEnd = trafficVia.at(-1) ?? worker.position;
        const detourBehind = yaw !== undefined
          ? (detourEnd[0] - point[0]) * -Math.cos(yaw) + (detourEnd[1] - point[1]) * -Math.sin(yaw)
          : 0;
        const detourAcross = yaw !== undefined
          ? Math.abs((detourEnd[0] - point[0]) * Math.sin(yaw) - (detourEnd[1] - point[1]) * Math.cos(yaw))
          : Infinity;
        const detourInColdDoorway = detourBehind > 0 && detourAcross < 0.25 &&
          this.walkMap.clear(detourEnd, point);
        const openDoors = coldEntry && !detourInColdDoorway ? this.openWalkInDoors() : [];
        const doorCheck = openDoors.length
          ? new KitchenWalkMap(ctrl.map.room_width_m, ctrl.map.room_depth_m, openDoors, worker.role === "cook" ? 0.22 : 0.32, 1.85)
          : undefined;
        const detourAlign = coldStation && coldEntry && !detourInColdDoorway && yaw !== undefined
          ? this.walkInCorner(coldStation, detourEnd, coldEntry, yaw) : undefined;
        const approachCold = coldEntry && !detourInColdDoorway
          ? (detourAlign && (!doorCheck || this.routeClearOfDoors(detourEnd, [detourAlign, coldEntry], doorCheck))
            ? [detourAlign, coldEntry]
            : this.pathClearOfWalkInDoors(detourEnd, coldEntry, worker))
          : undefined;
        if (coldEntry && !detourInColdDoorway && !approachCold?.length) {
          this.holdBlockedRoute(worker);
          return;
        }
        route = approachCold?.length ? [...trafficVia, ...approachCold, point] : [...trafficVia, point];
      }
      // With the stockpot in both hands the cook takes a short step facing the range. The margin around a peer that has just
      // made way can still reach over the cook's own feet. A way around it would be long enough for the cook to turn, and
      // turning presses a thumb into the pot's handle. Traffic has cleared the straight step already.
      else if (cook && approachFacing !== undefined && tool?.held && "leftTarget" in tool && tool.leftTarget &&
        traffic?.state === "go" && route.length === 1) {
        // Keep the step.
      } else if (traffic?.state !== "go" || !this.loadedAisles.has(worker.id)) {
        route = this.routeAroundCrew(worker, route);
        if (!route.length) {
          this.holdBlockedRoute(worker);
          return;
        }
      }
    }
    this.routes.set(worker.id, sideStep ? dispatchKey + "/side-step" : dispatchKey);
    this.docks.set(worker.id, point);
    this.ready.delete(worker.id);
    this.claimedTarget.delete(worker.id);
    this.intermediate.delete(worker.id);
    const produceCarry = cook && b.lots.produce.holder === worker.id
      ? this.measuredStaffLoad(worker.id, "produce") : undefined;
    // Keep the same foot dock. Set the shorter cook's approach and pressing
    // points in the valve frame before index-gap feedback takes over.
    const lowFiller = assignment?.id === "water" && cook?.preset === "p05";
    if (lowFiller) target = this.props.shortCookFillerPinch();
    let aim = target;
    if (target && yaw !== undefined) {
      this.claimedTarget.set(worker.id, target);
      // A replacement cook reaches past the same paddle even if the
      // previous carrier never gripped the tray or recorded an exit pose.
      // The arm-dog seats the tray a few mm off its place too, and in two of eight shifts the ring finger met the paddle.
      const seatedByRobot = ctrl.worldPhysics && (this.produceExit?.retreat ||
        ctrl.robots.some(r => r.archetype_id === "quad-arm" && b.history.some(h => h.id === "produce" && h.worker === r.id)));
      const aroundPaddle = washedPanPickup && cook?.preset === "p50" &&
        (b.pickupHandoffs.some(h => h.job === "board") || seatedByRobot);
      if (assignment && worker.role === "humanoid" && this.sinkPickup(assignment) &&
          !takesRaisedCaddyBail(worker.archetype, assignment) &&
          stage.step < (priorExit ? 7 : washedTray ? 4 : 3)) {
        const cargo = this.props.cargo.get(b.cargo(assignment.id)!)!;
        const exit = priorExit;
        if (exit?.cap && exit.retreat) {
          const cap = cargo.localToWorld(exit.cap.clone());
          const high = cargo.localToWorld(exit.retreat.clone());high.y=Math.max(high.y,cap.y)+.055;
          if(stage.step<=2){
            const inward=new Vector3(Math.cos(yaw),0,-Math.sin(yaw));
            const depth=high.clone().sub(new Vector3(point[0],high.y,-point[1])).dot(inward);
            // Extend the unloaded elbow outside the sink front before raising
            // the open fingers over its lip.
            const depthM=[.37,.43,.56][stage.step]!;
            aim=high.addScaledVector(inward,depthM-depth);
            if(stage.step===0)aim.y=target.y-.14;
          }else if(stage.step===3){aim=cap.clone();aim.y+=.045;}
          else aim=stage.step===4 ? cap : cap.lerp(target,stage.step===5?.50:.80);
        } else {
        const inward = new Vector3(1, 0, 0).applyQuaternion(cargo.getWorldQuaternion(new Quaternion()));
        inward.y = 0;
        inward.normalize();
        // On the near drainboard the lower finger has a direct approach to the bar.
        // Lifting the elbow high beside the hip first folds the wrist against its cuff.
        const [back, up] = (washedTray
          ? [[.38, -.14], [.23, .018], [.12, .006], [.075, .003]]
          : [[.31, .18], [.20, .10], [.075, .003]])[stage.step]!;
        // Follow the seated tray's own handling bar after it has turned during transport.
        aim = target.clone().addScaledVector(inward, -back!);
        aim.y += up!;
        if (washedTray && stage.step === 0) {
          const side = new Vector3(-inward.z, 0, inward.x);
          const offset = (target.x - point[0]) * side.x + (target.z + point[1]) * side.z;
          aim.addScaledVector(side, .17 * Math.sign(offset));
        }
        }
        this.intermediate.set(worker.id, aim);
      } else if (worker.archetype === "optimus" && assignment?.id === "produce" &&
        assignment.phase === "collect" && this.coldPickup(assignment) && stage.step < 4) {
        // The central bail sits behind the solid near rim. Lift the open hand
        // in its own plane, advance over the rim, then lower it onto the bar.
        const inward = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
        const base = new Vector3(point[0], target.y, -point[1]);
        const approachDepth = target.clone().sub(base).dot(inward);
        const back = [approachDepth - .20, .225, .115, .020][stage.step]!;
        aim = target.clone().addScaledVector(inward, -back);
        aim.y += [0, .018, .045, .025][stage.step]!;
        this.intermediate.set(worker.id, aim);
      } else if (worker.archetype === "optimus" && (assignment?.id === "lemon-wash" || assignment?.id === "lemon-dressing") && assignment.phase === "collect" && stage.step < 2) {
        const ahead = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
        const left = new Vector3(-Math.sin(yaw), 0, -Math.cos(yaw));
        // Extend in the shoulder plane before approaching the raised bail from the aisle.
        aim = stage.step === 0 ? new Vector3(point[0], target.y - .10, -point[1])
          .addScaledVector(ahead, .38).addScaledVector(left, .17)
          : target.clone().addScaledVector(ahead, -.070);
        this.intermediate.set(worker.id, aim);
      } else if (cook && assignment?.phase === "collect" && isCookPinchTray(b.cargo(assignment.id)) &&
          stage.step < (aroundPaddle ? 4 : 3)) {
        // Enter the free side of the fitted knob past its weld. A vertical
        // descent drives a finger into the steel before the thumb can seat.
        const id = b.cargo(assignment.id)!;
        const tray = this.props.cargo.get(id)!;
        // The P95 thumb needs a level approach. When a robot seated the tray
        // at the jets, keep the P50 rising stroke but pass the ring finger
        // about 10 mm farther from the paddle at the last 32 mm waypoint.
        // Once past the paddle, straighten the P50 approach between the
        // welded shaft under the thumb and the knob above the index.
        const out = stage.step === 3 ? new Vector3(-1, 0.07, 0.1)
          : id === "beans" ? beanHandleOut.clone() : washedPanPickup
          ? cook.preset === "p95" ? new Vector3(-1, 0, -.08) : new Vector3(-1, -Math.tan(Math.PI / 12), aroundPaddle ? -.34 : 0)
          : new Vector3(-.22,.28,.94);
        out.normalize().applyQuaternion(tray.getWorldQuaternion(new Quaternion()));
        if (stage.step === 0) {
          // Raise the empty hand in the aisle first, before reaching over the board or rack.
          aim = new Vector3(point[0]+.20*Math.cos(yaw),target.y+.14,-point[1]-.20*Math.sin(yaw));
          if (id === "produce" && assignment.id === "return-veg-tray" && assignment.station === "soup") {
            const forward = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
            const sideways = target.clone().sub(aim);
            sideways.y = 0;
            sideways.addScaledVector(forward, -sideways.dot(forward));
            aim.add(sideways);
          }
        } else {
          // The cold shelf end panel leaves 65 mm of lateral approach for the open glove.
          const approachM = assignment.station === "cooler" ? .065 : .13;
          aim = target.clone().addScaledVector(out, stage.step === 1 ? approachM : stage.step === 2 ? .032 : 0.012);
        }
        this.intermediate.set(worker.id,aim);
      } else if (assignment?.id === "board-setup" && cook?.preset === "p05" && stage.step === 1) {
        // The shorter forearm presents the middle knuckle first on a vertical descent.
        // Line up the index at knob height on the aisle side before pressing in.
        aim = this.props.boardBrushEntry();
        this.intermediate.set(worker.id, aim);
      } else if (assignment?.id === "wash" && worker.role === "cook" && stage.step < 2) {
        // Enter below the pivot. Arriving from the overhead tool hover exposes the
        // same index skin to the top of the knob, which cannot lift the lever.
        const inward = new Vector3(Math.cos(yaw),0,-Math.sin(yaw));
        aim = target.clone().addScaledVector(inward,stage.step === 0 ? -.10 : -.012);
        aim.y -= stage.step === 0 ? .002 : .010;
        this.intermediate.set(worker.id, aim);
      } else if (assignment?.id === "wash" && worker.archetype === "optimus" && stage.step < 2) {
        const inward = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
        const left = new Vector3(-Math.sin(yaw), 0, -Math.cos(yaw));
        // Raise the hand on the aisle side of the steel lip. Leave room for
        // the knees to straighten before sliding the index under the lever.
        aim = target.clone().addScaledVector(left, 0.040);
        if (stage.step === 0) aim.addScaledVector(inward, articulatedSink ? -rinseApproachM : -rinseHoverM);
        aim.y -= articulatedSink ? .030 : stage.step === 0 ? .040 : .035;
        this.intermediate.set(worker.id, aim);
      } else if (!valve && stage.step < 2 && (!pour || pour.phase === "approach")) {
        const n = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
        const precisionPickup = assignment?.phase === "collect" &&
          (assignment.id === "produce" || assignment.id === "pasta-pass" || assignment.id === "dry") &&
          this.options.controller.robots.some(robot => robot.id === worker.id && robot.archetype_id === "optimus");
        const barAhead = precisionPickup || worker.role === "arm-dog" && assignment?.phase === "collect";
        const frontal = assignment?.id === "water" || barAhead;
        aim = target.clone();
        const soupSetdown = assignment?.id === "soup-pass" && assignment.phase === "deliver";
        const beanSetdown = Boolean(cook && assignment?.id === "beans" && assignment.phase === "deliver");
        const toolLift = tool && "approachLiftM" in tool ? tool.approachLiftM : undefined;
        aim.y = pour ? aim.y + .012 : transitPinch ?? holdingLift ?? aim.y + (barAhead || lowFiller ? 0 : frontal ? 0.015 : soupSetdown ? 0.085 : toolLift ?? 0.14);
        // Keep the loaded macaroni carrier or hot side pan over its seat.
        // Bringing either bail back to the empty-hand staging point pulls the steel into the chest.
        const seatFromAbove = cook && assignment?.phase === "deliver" &&
          (assignment.id === "dry" || assignment.id === "broccoli-pass");
        if (stage.step === 0 && !seatFromAbove) {
          if (beanSetdown && cook) aim.y = Math.max(aim.y, cook.sockets.pinch_grip_R[2]);
          const pointWorld = new Vector3(point[0], aim.y, -point[1]);
          // Raise the empty hand on the aisle side of the macaroni carrier rim first.
          const carton = tool?.toolId === "macaroni-carton" && !tool.held;
          // Lift a side-held bin without drawing its rear edge across the cook's chest.
          // The loaded pinch already cleared the real steel during the approach.
          const boardSetdown = assignment?.id === "board" && assignment.phase === "deliver";
          const loadedReach = cook && (pour || boardSetdown || assignment?.station === "dish-return") &&
            (produceCarry?.side_grip || bilateralProduceHeld)
            ? Math.max(produceCarry?.side_grip?.pinch_ahead_m ?? 0.20, worldToCookLocal(cook.root, cook.sockets.pinch_grip_R)[1])
            : undefined;
          // The soup hotel and carried bean tray also need their leading rim to stay ahead of the chest.
          const apronReach = (soupSetdown || beanSetdown) && cook ? Math.max(0.20, worldToCookLocal(cook.root, cook.sockets.pinch_grip_R)[1])
            : carton ? 0.055 : worker.role === "arm-dog" ? 0.44 + this.armDogShoulderDelta(worker) : 0.20;
          aim.copy(pointWorld).addScaledVector(n, loadedReach ?? apronReach);
          const applianceDelivery = worker.role === "cook" && assignment?.phase === "deliver" &&
            (assignment.station === "soup" || assignment.station === "pasta" ||
              assignment.station === "combi" || assignment.station === "warmer" || assignment.station === "dish-return" ||
              boardSetdown || sinkCargo || assignment.id === "soup-pass");
          if (carton || (assignment?.id === "wash" && worker.role === "humanoid") || applianceDelivery || precisionPickup) {
            // Raise the pinching hand in the plane of its bar so the fingers clear the hip.
            // Align the load in front of the opening. A diagonal reach can sweep a full
            // pan into a neighboring stockpot or the wall of the combi's rail pocket.
            const sideways = target.clone().sub(pointWorld);
            sideways.y = 0;
            sideways.addScaledVector(n, -sideways.dot(n));
            aim.add(sideways);
          }
        } else if (frontal) {
          aim.addScaledVector(n, -0.10);
          if (precisionPickup && assignment?.id === "dry") aim.y -= 0.008;
        }
        this.intermediate.set(worker.id, aim);
      }
    }
    if (worker.role === "cook") {
      const cargo = assignment && b.cargo(assignment.id);
      const holding = cargo && b.lots[cargo].holder === worker.id;
      const bilateralProduce = Boolean(holding && cargo === "produce" && isBilateralProduce(assignment));
      const bilateralProduceCollect = Boolean(assignment?.phase === "collect" && cargo === "produce" && isBilateralProduce(assignment));
      if (holding && placing && aim && stage.step >= 2 && !pour) {
        aim = aim.clone();
        aim.y -= assignment?.id === "soup-pass" || assignment?.id === "return-veg-tray" ? 0.004 : 0.015;
      }
      const walkLength = route.reduce((total, p, i) => {
        const from = route[i - 1] ?? worker.position;
        return total + Math.hypot(p[0] - from[0], p[1] - from[1]);
      }, 0);
      let left = assignment?.id === "soup-pass" && holding && aim && tool && "leftTarget" in tool && tool.leftTarget instanceof Vector3
        ? tool.leftTarget.clone().sub(tool.target).add(aim) :
        stage.step >= 2 && aim && tool && "leftTarget" in tool && tool.leftTarget instanceof Vector3
          ? tool.leftTarget
          : pour?.leftTarget;
      let bilateralLeftPinch = false;
      const soupReturnCollect = Boolean(bilateralProduceCollect && assignment?.station === "soup");
      if (bilateralProduceCollect && aim && yaw !== undefined) {
        const leftGoal = this.props.cargoCarryLeftGripWorld("produce", new Vector3());
        const tray = this.props.cargo.get("produce");
        if (leftGoal && tray) {
          const trayQ = tray.getWorldQuaternion(new Quaternion());
          const outL = (soupReturnCollect ? new Vector3(-0.44, 0.23, -0.866) : bilateralCarryOutL.clone())
            .normalize().applyQuaternion(trayQ);
          if (stage.step === 0) {
            const forward = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
            const base = new Vector3(point[0], leftGoal.y + .14, -point[1]).addScaledVector(forward, .20);
            const sideways = leftGoal.clone().sub(base);
            sideways.y = 0;
            sideways.addScaledVector(forward, -sideways.dot(forward));
            left = base.add(sideways);
          } else if (stage.step === 1) {
            left = leftGoal.clone().addScaledVector(outL, .13);
          } else if (stage.step === 2) {
            left = leftGoal.clone().addScaledVector(outL, .032);
          } else {
            left = leftGoal;
            if (soupReturnCollect && stage.step === 3) this.intermediate.set(worker.id, aim);
          }
          bilateralLeftPinch = true;
        }
      } else if (bilateralProduce && !onFulcrum && aim) {
        if (pour?.key === "seat/rear-pad" && pour.leftTarget && stage.step >= 2) {
          left = pour.leftTarget;
        } else {
          // Keep the left pinch locked to the exact rigid carry span throughout approach, seat, and dish-return set-down.
          const rims = this.props.produceCarry.grips();
          left = rims.left.sub(rims.right).add(aim);
        }
        bilateralLeftPinch = true;
      }
      if ((holding && assignment?.id === "soup-pass" || bilateralProduce) && !aim && cook && yaw !== undefined) {
        // At the end of the turn, keep both actual sockets in the same positions
        // on the steel. An empty prep target would drop the far hand at the waypoint.
        const apronRoot = { x: point[0], y: point[1], yaw };
        const arrivedGrip = (socket: typeof cook.sockets.grip_L) => {
          const [x, y, z] = cookLocalToWorld(apronRoot, worldToCookLocal(cook.root, socket));
          return new Vector3(x, z, -y);
        };
        aim = arrivedGrip(cook.sockets.pinch_grip_R);
        left = arrivedGrip(bilateralProduce ? cook.sockets.pinch_grip_L : cook.sockets.grip_L);
        if (bilateralProduce) bilateralLeftPinch = true;
      }
      stage.leftApproach = (holding && assignment?.id === "soup-pass" && stage.step < 2) ||
        (bilateralProduceCollect && stage.step < (soupReturnCollect ? 4 : 3)) ||
        (bilateralProduce && !onFulcrum && stage.step < 2 && Boolean(left))
        ? left : undefined;
      stage.leftPinch = Boolean(stage.leftApproach && bilateralLeftPinch);
      if (tool?.toolId === "soup-pan" && "leftTarget" in tool && tool.leftTarget instanceof Vector3 &&
        !tool.held && aim && yaw !== undefined && stage.step < 2) {
        // Lift both empty hands on the aisle side before reaching over the
        // steel. The rear hand otherwise crosses the tabletop from below.
        left = tool.leftTarget.clone();
        left.y = aim.y;
        if (stage.step === 0) {
          const inward = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
          left.addScaledVector(inward, aim.clone().sub(left).dot(inward));
        }
        stage.leftApproach = left;
        stage.leftPinch = false;
      }
      const measuredLoad = produceCarry ?? (holding && (cargo === "soup-pan" || cargo === "pasta-pan" || cargo === "beans")
        ? this.measuredStaffLoad(worker.id, cargo)
        : left && tool?.held
        ? this.measuredStaffLoad(worker.id, tool.toolId)
        : ovenCargo && holding && !placing && approachFacing !== undefined
        ? this.measuredStaffLoad(worker.id, ovenCargo)
        : undefined);
      // Hold the accepted grip through aisle turns until the cook has a set-down target.
      const keepWorkingGrip = Boolean(tool && "preserveGripDuringWalk" in tool && tool.preserveGripDuringWalk ||
        holding && cargo === "dry-pasta" && !placing && !aim ||
        bilateralProduce && !onFulcrum);
      const heldKg = measuredLoad?.mass_kg ?? (holding ? this.carriedMass(worker.id, b.lots[cargo].kg) : 0);
      const needsBothHands = Boolean(left) || bilateralProduce || (holding && cargo === "soup-pan") ||
        heldKg >= HEAVY_DUAL_HAND_THRESHOLD_KG;
      const dispatched = this.crew.dispatch({
        staff_id: worker.id,
        seq: ++this.commandSeq,
        goal: { x: point[0], y: point[1], yaw },
        via: route.slice(0, -1).map((p) => ({ x: p[0], y: p[1] })),
        walk_facing_rad: walkLength <= STAFF_FACING_WALK_MAX_M - 0.02
          ? (passStep ? yaw : approachFacing)
          : undefined,
        activity: (holding || tool?.held) && !placing && !onFulcrum && !rangeTool && !keepWorkingGrip
          ? "carry"
          : assignment
          ? "prep"
          : "walk",
        carry_hand: needsBothHands
          ? "both"
          : tool?.held || (holding && (assignment?.station === "soup" || assignment?.station === "pasta" ||
              // Keep the welded bar in the short cook's right pinch. At
              // elbow height the pan base clips the pass during the turn.
              (cook?.preset === "p05" && cargo === "pasta-pan") ||
              assignment?.station === "board" ||
              (cargo === "side-lemons" && assignment?.station === "sink") || cargo === "produce" ||
                  cargo === "side-pan" || ovenCargo === "side-dressing" || ovenCargo === "broccoli-stock"))
          ? "right"
          : "both",
        gesture: stage.step < 2 || !assignment || assignment.phase === "deliver"
          ? "touch"
          : tool?.gesture ?? gestures[assignment.id] ?? "touch",
        free_hand: !left && (assignment?.id === "knife" || rangeTool || assignment?.station === "cooler" ||
          cargo === "side-dressing" || holding && (assignment?.id === "produce" ||
            cargo === "broccoli-stock" && cook?.preset === "p95")) ? "tuck" : undefined,
        carry_pinch_height_m: !needsBothHands && holding && !placing && approachFacing !== undefined && walkLength <= STAFF_FACING_WALK_MAX_M - 0.02
            ? transitPinch ?? holdingLift
            : undefined,
        work_point: aim ? { x: aim.x, y: -aim.z, z: aim.y } : undefined,
        left_work_point: left ? { x: left.x, y: -left.z, z: left.y } : undefined,
        left_pinch: Boolean((bilateralLeftPinch || pour?.leftPinch || (tool && "leftPinch" in tool && tool.leftPinch)) && left),
        open_pinch: Boolean(soupReturnCollect && cook?.preset === "p05" && stage.step < 4),
        open_left_pinch: Boolean((bilateralProduce && pour && pour.phase === "release-carry-left") || (soupReturnCollect && stage.step < 4)),
        grip_frame: tool && "gripFrame" in tool
          ? (tool.gripFrame as Parameters<KitchenStaffCrew["dispatch"]>[0]["grip_frame"])
          : bilateralProduce && !onFulcrum
          ? bilateralProduceGripFrame(
              bilateralProduceWristFlex(cook?.preset, assignment, Boolean(pour && (pour.phase === "approach" || pour.phase === "seat"))),
              (pour && (pour.phase === "approach" || pour.phase === "seat")) ||
                (cook?.preset === "p05" && assignment?.id === "return-veg-tray") ? 0.75 : undefined,
            )
          : bilateralProduceCollect
          ? bilateralProduceGripFrame(
              bilateralProduceWristFlex(cook?.preset, assignment, assignment?.station === "soup"),
              assignment?.station === "soup" ? 0.75 : undefined,
            )
          : bilateralProduce && pour && pour.phase === "release-carry-left"
          ? bilateralProduceGripFrame(bilateralProduceWristFlex(cook?.preset, assignment, true), 0.75)
          : undefined,
        preserve_work_grip: keepWorkingGrip,
        max_walk_accel_m_s2: bilateralProduce && !onFulcrum ? PRODUCE_CARRY_WALK_ACCEL_M_S2 : undefined,
        max_yaw_rate_rad_s: bilateralProduce && !onFulcrum ? PRODUCE_CARRY_YAW_RATE_RAD_S : undefined,
        max_yaw_accel_rad_s2: bilateralProduce && !onFulcrum ? PRODUCE_CARRY_YAW_ACCEL_RAD_S2 : undefined,
        max_hand_accel_m_s2: bilateralProduce && !onFulcrum ? PRODUCE_CARRY_HAND_ACCEL_M_S2 : undefined,
        torso_yaw_rad: tool && "torsoYawRad" in tool && typeof tool.torsoYawRad === "number"
          ? tool.torsoYawRad : undefined,
        right_elbow_swivel_rad: tool && "rightElbowSwivelRad" in tool && typeof tool.rightElbowSwivelRad === "number"
          ? tool.rightElbowSwivelRad
          // The raised oil-bottle grip is under the pouring forearm.
          : cook?.preset === "p05" && tool?.toolId === "macaroni-carton" &&
              ["tilt", "drain", "lower"].includes(this.props.pastaPour.phase)
          ? Math.PI / 3
          : undefined,
        load: measuredLoad ??
          (holding && !placing
            ? { id: cargo, mass_kg: heldKg, size_m: [0.30, 0.22, 0.10] }
            : undefined),
      });
      if (dispatched) this.traffic?.dispatchedWalk(worker.id, route);
    } else {
      const lastGoal = route.at(-1);
      const atSameDock = ctrl.isTaskDocked(worker.id) && (
        (priorDock && priorDock[0] === point[0] && priorDock[1] === point[1] &&
          Math.hypot(worker.position[0] - point[0], worker.position[1] - point[1]) < 0.045) ||
        (dryLiftPhase && lastGoal !== undefined && ctrl.robots.some(r => r.id === worker.id &&
          Math.hypot(r.goal_pos_m[0] - lastGoal[0], r.goal_pos_m[1] - lastGoal[1]) < 1e-4))
      );
      if (!atSameDock) {
        // Close any residual with the hand. Release still requires measured
        // support within 2 mm of the steel and an upward surface normal.
        ctrl.setTaskPath(
          worker.id,
          route.map(([x, y]): Vec3 => [x, y, 0]),
          assignment ? b.label(assignment.id) : "Hold for service",
          assignment && yaw !== undefined
            ? {
              yaw,
              balanceReach: (articulatedSink && assignment.id === "wash") ||
                (washedTray && assignment.phase === "deliver" && assignment.station === "board"),
              retryEmptyStance: assignment.phase === "collect" && (
                articulatedSink && (assignment.id === "wash" || Boolean(priorExit)) ||
                Boolean(valve && "retryEmptyStance" in valve && valve.retryEmptyStance)
              ),
              faceDockOnApproach: dryDelivery && loadMotion?.placingOnPass
                ? "throughout"
                : !dryTurnPhase && (squareAtApron || passApproach?.length || valve && worker.role === "mobile-arm")
                ? "at-apron"
                : faceOven,
              toleranceM: loadedSinkStance || loadedDryStance || (articulatedSink && assignment.id === "wash") ? sinkStanceToleranceM :
                valve && worker.role === "mobile-arm" ? .002 : worker.role === "arm-dog" ? armDogDockM :
                valve || assignment.id === "wash" || this.sinkPickup(assignment) ||
                  this.coldPickup(assignment) || (worker.archetype === "optimus" && (assignment.id === "pasta-pass" || assignment.id === "dry")) ||
                  (worker.role === "humanoid" && assignment.phase === "deliver")
                ? precisionDockM
                : 0.035,
            }
            : parkRoute ? {yaw: Math.PI / 2, faceDockOnApproach: "at-apron", toleranceM: .035} : undefined,
        );
        // Both turns use fitted aisles. The traffic grid's direct path
        // can start on the other side of the holding cabinet.
        if (panPickup || loadedPass) this.traffic?.dispatchedWalk(worker.id, route);
      }
    }
  }
  private clearBlockedPickups(
    batch: KitchenMealService,
    members: MealWorker[],
    packet: FleetPacket,
    dt: number,
  ) {
    for (const robot of packet.robots) {
      const id = robot.id, a = batch.assignments.get(id), cargo = a && batch.cargo(a.id);
      const resolved = this.contacts.last?.agents.get(id);
      const washedTray = a?.id === "board" && a.station === "sink" && robot.archetype_id === "optimus";
      const worldSettled = !robot.joints.world_root || robot.joints.world_settled === true;
      const dock = this.docks.get(id), stage = this.handStages.get(id);
      // A fully accepted motion can leave one pad in air. Once docked and
      // closing, measure progress at the bar instead of testing for a missed dock.
      const closingAtSink = washedTray && stage?.closing && this.options.controller.isTaskDocked(id);
      const target = this.claimedTarget.get(id), pose = robot.pose_blender_m;
      // A hard shoulder stop can prevent the last few centimetres of docking.
      // The actual wrist must already be reaching for this station's commanded pickup.
      const distance = dock ? Math.hypot(pose.x - dock[0], pose.y - dock[1]) : Infinity;
      const stoppedAtDock = Boolean(dock && target &&
        Math.hypot(robot.goal_pos_m[0] - dock[0], robot.goal_pos_m[1] - dock[1]) < 1e-5 &&
        distance < .11 && robot.velocity.speed_mps < .025 && Math.abs(robot.velocity.angular_rps[2]) < .055);
      // The empty wrist can oscillate against its cuff on re-entry.
      // Watch progress to the first hover, even through clipped sweeps.
      const retryWaypoint = washedTray && stage?.sinkRetry && stage.step === 1 &&
        robot.joints.world_root && distance <= precisionDockM && this.options.controller.isTaskDocked(id)
        ? this.intermediate.get(id) : undefined;
      const freeHand = resolved?.fraction === 1 && washedTray && !retryWaypoint && !closingAtSink &&
        robot.joints.world_root && robot.joints.world_settled === true;
      const stoppedAtGoal = Boolean(stoppedAtDock && stage && (stage.step >= 2 || retryWaypoint || (freeHand && stage.sinkRetry)));
      const kinematicCandidate = Boolean(!freeHand && resolved && resolved.fraction >= .02 &&
        stoppedAtGoal && this.options.controller.isTaskDocked(id) && worldSettled &&
        !this.givingWay.has(id) && (retryWaypoint || !this.intermediate.has(id)));
      // At the sink the wrist can reach the bar while the rigid thumb
      // stops the index pad short. Keep observing that stopped reach.
      // The vessel contact below still requires a missing opposed pinch.
      const reached = this.ready.get(id);
      const stoppedOnTray = washedTray && stoppedAtGoal && resolved && resolved.fraction < .02 &&
        this.options.controller.isTaskDocked(id) && !this.givingWay.has(id) && !this.intermediate.has(id);
      const checkPinch = closingAtSink && kinematicCandidate;
      if (a?.phase !== "collect" || !cargo || batch.lots[cargo].holder || (reached && !stoppedOnTray && !checkPinch) ||
          !resolved || (!freeHand && !kinematicCandidate && resolved.fraction >= .02) || Object.keys(resolved.carried).length ||
          (washedTray && !this.contacts.supportsResting(cargo, this.stations.sink.fixture)) ||
          this.props.loadFor(batch, id) || !this.palm(id, this.at)) {
        this.blockedPickups.delete(id);
        continue;
      }
      const atVesselReach = Boolean(stoppedAtDock && this.at.distanceTo(target!) < .24);
      const atFinalReach = stoppedAtGoal && atVesselReach;
      const last = this.blockedPickups.get(id);
      // Time with a retracted hand is never evidence of sustained contact.
      const prior = Boolean(last?.missedDock) === Boolean(freeHand) && Boolean(last?.kinematic) === Boolean(kinematicCandidate)
        ? last : undefined;
      const stationary = prior?.job === a.id && prior.hand.distanceTo(this.at) < .01 &&
        Math.hypot(pose.x - prior.base[0], pose.y - prior.base[1]) < .01;
      const strike = freeHand || kinematicCandidate ? undefined : resolved.contacts.find(c => {
          if (c.a.agent !== id || c.compliant) return false;
          if (reached && c.b.fixture !== "vessel:" + cargo) return false;
          if (c.b.fixture) return (c.b.fixture !== "vessel:" + cargo ||
            (atVesselReach && !this.contacts.grasp.opposedPinch(id, cargo, this.options.cadFleet))) &&
            /hand|finger|index|middle|thumb|jaw|gripper|wrist/i.test(c.a.link ?? "");
          return c.b.agent === id && target && (this.options.controller.isTaskDocked(id) || atFinalReach) &&
            [c.a.link, c.b.link].some(link => isArmLink(link));
      });
      let contact = strike;
      let selfStop: string | undefined;
      let unopposedPad = false;
      if (kinematicCandidate) {
        // An accepted step with no collision can still be kinematically blocked by a
        // joint limit or unaligned chassis stance. Refuse only after sustained zero
        // reduction in target residual with no opposed grasp.
        const residualM = this.at.distanceTo(retryWaypoint ?? target!);
        const unopposed = workToolForArchetype(robot.archetype_id) === "pinch" &&
          !this.contacts.grasp.opposedPinch(id, cargo, this.options.cadFleet);
        if ((checkPinch && !unopposed) || (residualM <= HANDLE_TOLERANCE_M && (!stage?.closing || !unopposed))) {
          this.blockedPickups.delete(id);
          continue;
        }
        const baseStationary = Boolean(prior?.job === a.id &&
          Math.hypot(pose.x - prior.base[0], pose.y - prior.base[1]) < .01);
        const noReduction = Boolean(baseStationary && prior && (!checkPinch || stationary) &&
          residualM >= (prior.minResidualM ?? Infinity) - 0.002);
        const seconds = noReduction ? prior!.seconds + dt : dt;
        const margins = this.options.cadFleet.workJointMargins(id);
        const stationFixture = this.stations[a.station].fixture;
        const fixture = margins && margins.minMarginRad <= 0.05
          ? `kinematic:${stationFixture}:${margins.limitingJoint}`
          : `kinematic:${stationFixture}`;
        this.blockedPickups.set(id, {
          job: a.id, fixture, seconds, kinematic: true,
          minResidualM: noReduction ? prior!.minResidualM : residualM,
          hand: noReduction ? prior!.hand : this.at.clone(),
          base: noReduction ? prior!.base : [pose.x, pose.y],
        });
        if (seconds < 8 || !batch.passBlockedPickup(id, fixture, members)) continue;
        unopposedPad = Boolean(checkPinch && reached);
      } else if (freeHand) {
        // The biped can settle inside its stance band but outside the tighter
        // pickup dock. Its reach then retracts without striking the tray.
        const sink = this.stations.sink.fixture;
        const raised = stage?.step === 2 && this.intermediate.has(id) &&
          !this.contacts.world.gapsBetween({agent: id}, {agent: cargo}, .055).length;
        if (!stoppedAtGoal || (atFinalReach && !raised) || distance <= precisionDockM || distance > sinkStanceToleranceM ||
            this.options.controller.isTaskDocked(id)) {
          this.blockedPickups.delete(id);
          continue;
        }
        const fixture = "stance:" + sink;
        const seconds = stationary ? prior.seconds + dt : dt;
        this.blockedPickups.set(id, {
          job: a.id, fixture, seconds, missedDock: true,
          hand: stationary ? prior.hand : this.at.clone(),
          base: stationary ? prior.base : [pose.x, pose.y],
        });
        if (seconds < 8 || !batch.passBlockedPickup(id, fixture, members)) continue;
      } else if (!strike) {
        // The first contact can alternate between a stopped joint and its loaded
        // pad. Preserve accumulated hard-stop time through those stationary
        // ticks without counting compliant time toward the hard-stop clock, and
        // hand off after sustained purely compliant unilateral pad exhaustion.
        const padHit = atFinalReach && workToolForArchetype(robot.archetype_id) === "pinch" &&
            !this.contacts.grasp.opposedPinch(id, cargo, this.options.cadFleet)
          ? resolved.contacts.find(c => c.compliant && c.a.agent === id && c.b.fixture === "vessel:" + cargo)
          : undefined;
        if (!padHit) {
          this.blockedPickups.delete(id);
          continue;
        }
        if (stationary && prior.seconds > 0) {
          prior.unopposedPad = true;
          continue;
        }
        const padContinues = prior?.job === a.id && stationary && prior.seconds === 0;
        const padSeconds = padContinues ? (prior.padSeconds ?? 0) + dt : dt;
        const fixture = "pad:" + padHit.b.fixture;
        this.blockedPickups.set(id, {
          job: a.id, fixture, seconds: 0, padSeconds, unopposedPad: true,
          hand: padContinues ? prior.hand : this.at.clone(),
          base: padContinues ? prior.base : [pose.x, pose.y],
        });
        if (padSeconds < 8 || !batch.passBlockedPickup(id, fixture, members)) continue;
        contact = padHit;
        unopposedPad = true;
      } else {
        const fixture = strike.b.fixture ?? `self:${strike.a.link}/${strike.a.shape}:${strike.b.link}/${strike.b.shape}`;
        // The earliest hard contact can alternate across successive sweeps. Count the
        // same failed reach only while both the accepted hand and chassis stay put.
        const continues = prior?.job === a.id && prior.seconds > 0 &&
          (atFinalReach || (atVesselReach && strike.b.fixture === "vessel:" + cargo) ? stationary : prior.fixture === fixture);
        const seconds = continues ? prior.seconds + dt : dt;
        selfStop = !strike.b.fixture ? fixture : continues && stationary ? prior.selfStop : undefined;
        // A hard thumb stop can coincide with compression of the other
        // lining. Unload it with the normal pad withdrawal before backing up.
        unopposedPad = Boolean(reached || (continues && prior.unopposedPad));
        this.blockedPickups.set(id, {
          job: a.id, fixture, seconds, selfStop, unopposedPad,
          hand: continues ? prior.hand : this.at.clone(),
          base: continues ? prior.base : [pose.x, pose.y],
        });
        if (seconds < 8 || !batch.passBlockedPickup(id, selfStop ?? fixture, members)) continue;
      }
      // Open the unloaded hand along the measured normal. A strike out in the aisle
      // reserves the withdrawing robot, but a clear source is available to its replacement.
      const offset = new Vector3(-0.12 * Math.cos(pose.yaw), 0.025, 0.12 * Math.sin(pose.yaw));
      // Fixture normals point off the external surface. When an arm link contacts a
      // leg/hip link, separate the hand outward from the leg before walking back so
      // the swinging hip does not lock against the held fingers.
      let armBodyClear: { origin: Vector3; normal: Vector3; deadlineS: number } | undefined;
      // A jaw straddling the bar needs the same clearance as a stopped
      // thumb. Measure the upper housing before it strikes. The withdrawal
      // servo unloads the lower lining before lifting over the rim.
      const upper = checkPinch && unopposedPad && this.contacts.world.gapsBetween(
        {agent: id}, {agent: cargo, shape: this.contacts.grasp.handleOf(cargo, "optimus")}, this.contacts.grasp.give,
      ).filter(c => c.a.link?.includes(".hand.") && c.normal[2] > 0)
        .sort((a, b) => b.normal[2] - a.normal[2])[0];
      const surface = upper || contact;
      if (surface?.b.fixture) {
        const [nx, ny, nz] = surface.normal;
        const normal = new Vector3(nx, nz, -ny);
        offset.addScaledVector(normal, Math.max(0, 0.08 - offset.dot(normal)));
      } else if (contact && isArmLegPair(contact.a.link, contact.b.link)) {
        const [nx, ny, nz] = contact.normal;
        const normal = new Vector3(nx, nz, -ny);
        const armNormal = isArmLink(contact.a.link) ? normal.clone() : normal.clone().negate();
        offset.addScaledVector(armNormal, Math.max(0, 0.12 - offset.dot(armNormal)));
        offset.y = Math.max(offset.y, 0.08);
        armBodyClear = { origin: this.at.clone(), normal: armNormal, deadlineS: batch.elapsedS + 1.0 };
      }
      const station = this.stations[a.station];
      const fixtureBox = this.options.controller.map.static_aabbs.find(box => box.id === station.fixture);
      const operator = {halfX: COOK_SWING_CLEARANCE_M, halfY: COOK_SWING_CLEARANCE_M};
      for (const worker of members) {
        const body = worker.archetype && ARCHETYPE_CATALOG[worker.archetype];
        if (!body) continue;
        const size = dockedChassisFootprint(station.yaw, body);
        operator.halfX = Math.max(operator.halfX, size.halfX);
        operator.halfY = Math.max(operator.halfY, size.halfY);
      }
      const member = members.find(w => w.id === id);
      if (member) member.available = false;
      const retract = this.at.clone().add(offset);
      // A refused step can leave the feet a few centimetres past the last accepted pose. Every sweep from that pose to
      // where the robot stands then crosses the vessel again and the hand cannot move. Step back to the accepted place.
      const root = robot.joints.world_root;
      const held = root && resolved.fraction < .02 ? this.contacts.world.committedPose(id)?.root.p : undefined;
      const past = root && held ? [pose.x + root[0] - held[0], pose.y + root[1] - held[1]] as const : [0, 0] as const;
      const slid = Math.hypot(...past), stepBack = slid > this.contacts.world.skin && slid < refusedStrideM;
      const stance: FloorPoint = stepBack ? [pose.x - past[0], pose.y - past[1]] : [pose.x, pose.y];
      // Traffic protects the floor between this hand and its current target.
      // Replace the old source reach as soon as the hand begins withdrawing.
      this.claimedTarget.set(id, retract);
      this.intermediate.delete(id);
      this.releasing.set(id, {
        job: a.id,
        station: a.station,
        object: cargo,
        unheld: true,
        blockedByOwnArm: Boolean(selfStop),
        blockedOnVessel: Boolean(contact && !contact.compliant && contact.b.fixture === "vessel:" + cargo),
        armBodyClear,
        unopposedPad,
        waistPitch: this.options.cadFleet.saveWorkGrip(id)?.waistPitch,
        clearOfStation: clearOfPickupStation(this.contacts.world, resolved, station, fixtureBox,
          this.docks.get(id), operator, offset.length()),
        stance,
        yaw: pose.yaw,
        target: retract,
      });
      this.options.controller.setTaskPath(id, [[...stance, 0]], "Withdraw from blocked pickup", {
        yaw: pose.yaw,
        toleranceM: stepBack ? precisionDockM : 0.035,
      });
      this.blockedPickups.delete(id);
    }
  }
  private prepareStaffStep(step: StaffMotionProposal, batch: KitchenMealService): StaffMotionProposal {
    const id = step.staff_id;
    if (this.traffic?.waitingForSeparation(id)) return this.crew.previewFraction(id, 0);
    const yieldPlan = this.traffic?.current(id), lastMotion = this.contacts.last?.agents.get(id);
    if ((yieldPlan?.state === "yield" || yieldPlan?.state === "make-way") &&
        yieldPlan.facing !== undefined && yieldPlan.braceArm) {
      return this.crew.steadyFreeArm(id, yieldPlan.braceArm);
    }
    if (lastMotion && lastMotion.fraction < .02 && yieldPlan?.state === "make-way" && yieldPlan.waitFor &&
        this.traffic?.waitingForSeparation(yieldPlan.waitFor)) {
      const held = this.contacts.last?.agents.get(yieldPlan.waitFor)?.carried;
      for (const c of lastMotion.contacts) {
        const own = c.a.agent === id ? c.a : c.b.agent === id ? c.b : undefined, other = own === c.a ? c.b : c.a;
        if (own && other.agent && held?.[other.agent] &&
            (own.link === "forearm_L" || own.link === "forearm_R" || own.link === "upper_arm_L" || own.link === "upper_arm_R")) {
          return this.crew.steadyFreeArm(id, own.link.endsWith("_L") ? "L" : "R");
        }
      }
    }
    if (batch.lots.produce.holder !== id || isBilateralProduce(batch.assignments.get(id))) {
      this.blockedProduceLinks.delete(id);
      return step;
    }
    const last = this.contacts.last?.agents.get(id);
    if (last && last.fraction < 0.02) {
      for (const c of last.contacts) {
        const own = c.a.agent === "produce" ? c.b : c.b.agent === "produce" ? c.a : undefined;
        if (own?.agent === id && own.link && (own.link.startsWith("torso") ||
            batch.assignments.get(id)?.id === "produce" && own.link.endsWith("_L"))) {
          this.blockedProduceLinks.set(id, own.link);
          break;
        }
      }
    }
    const blockedLink = this.blockedProduceLinks.get(id);
    if (!blockedLink) return step;

    // The gait can sweep the chest or free glove into the bin. Extend the loaded
    // arm with planted feet until the contacting solid clears the rear edge.
    const world = this.contacts.world, tray = world.committedPose("produce");
    if (!tray) return step;
    const footprint = solidsFootprint(world.agentSolids("produce").map(({solid}) => ({shape: solid, pose: tray.root})));
    const {forward, pinch, rear, front} = chestReach(step.from, step.volumes_from, step.sockets_from.pinch_grip_R, footprint);
    const limb = world.committedPose(id)?.links[blockedLink];
    const blocked = limb && blockedLink.endsWith("_L") ? solidsFootprint(world.agentSolids(id)
      .filter(shape => shape.link === blockedLink).map(({solid}) => ({shape: solid, pose: limb}))) : [];
    const space = rear - Math.max(front, ...blocked.map(([x, y]) => forward(x, y)));
    if (space >= CARRY_CHEST_CLEARANCE_M) {
      this.blockedProduceLinks.delete(id);
      return step;
    }
    return this.crew.extendFromStance(id, pinch + CARRY_CHEST_CLEARANCE_M - space);
  }

  beforeStep(dt: number, packet: FleetPacket) {
    const b = this.batch;
    if (!b) return;
    this.stepSeconds = dt;
    this.props.update(b);
    if (b.prepHandoffDue && this.prepExit && !b.assignments.has("chef-prep") && !this.releasing.has("chef-prep")) {
      const cook = this.people.find(f => f.staff_id === "chef-prep");
      // Clock out at the inside of the authored receiving doors, using the last swept, accepted pose. A finger at the wall beside
      // the doors can refuse the last centimetres; the cook then stands there although the gait still asks for a step.
      if (cook && !cook.carried &&
          Math.hypot(cook.root.x - this.prepExit[0], cook.root.y - this.prepExit[1]) <= .05 &&
          cook.speed_m_s * (this.contacts.last?.agents.get(cook.staff_id)?.fraction ?? 1) < .02 && !this.contacts.world.hasCarriedVessel(cook.staff_id) &&
          !this.props.loadFor(b, cook.staff_id) && this.crew.release(cook.staff_id)) {
        b.prepClockOut = {atS: b.elapsedS, position: [cook.root.x, cook.root.y]};
        this.people = this.crew.frames();
        this.traffic?.forget(cook.staff_id);
      }
    }
    this.relieveFallen(b, dt, packet);
    const members = this.workers(packet);
    this.observeTraffic(dt, packet);
    this.clearBlockedPickups(b, members, packet, dt);
    const clearing = [...this.releasing.values()].filter(release => !release.clearOfStation).map(release => release.station);
    const water = [...b.assignments.values()].find(a => a.id === "water");
    const filler = this.props.pastaFiller;
    if (water || filler.active) {
      const touch = water && (filler.robotTouch(water.worker, this.options.cadFleet, this.contacts.grasp.pastaPalmContact(water.worker)) ??
        (this.ready.get(water.worker) ? this.contacts.grasp.staffControlContact(water.worker, "pasta-filler") : undefined));
      filler.advance(dt, touch, minestroneIngredients.pastaWaterKg);
      b.receivePastaWater(filler.snapshot());
    }
    const wash = [...b.assignments.values()].find(a => a.id === "wash"), rinse = this.props.rinse;
    const pressing = wash && (this.contacts.grasp.robotRinseContact(wash.worker) ??
      this.contacts.grasp.staffControlContact(wash.worker, "rinse-sprayer"));
    rinse.request(dt, pressing);
    b.advance(dt, members, "measured", clearing, this.contacts.applianceHeat(), () => this.props.rinseCoverage(),
      rinse.flowFraction, packet.robots.length);
    this.props.update(b);
    for (const r of packet.robots) {
      const load = this.props.loadFor(b, r.id), vis = this.options.cadFleet.visuals.get(r.id);
      if (load && vis) {
        const offset = vis.container.worldToLocal(load.centre);
        // The washed tray stays at arm's length over both the drainboard and
        // the prep table. Counterbalance it while planting the feet.
        const counterbalance = b.assignments.get(r.id)?.id === "board";
        this.options.controller.setPayload(r.id, load.kg, [offset.x, -offset.z, offset.y], counterbalance);
      } else this.options.controller.setPayload(r.id, 0);
    }
    for (const w of members) this.direct(w, b.assignments.get(w.id));
    for (const r of packet.robots) {
      if (r.archetype_id !== "quad-arm" && r.archetype_id !== "optimus") continue;
      const plan = this.traffic?.current(r.id);
      const last = this.contacts.last?.agents.get(r.id);
      let relief: { leg: string; normal: readonly [number, number, number] } | undefined;
      if (plan && plan.facing !== undefined && (plan.state === "yield" || plan.state === "make-way") &&
          plan.waitFor && last && last.fraction < 0.98) {
        const selfVessel = b.assignments.get(r.id)?.id ? `vessel:${b.assignments.get(r.id)!.id}` : undefined;
        let bestRank = Infinity, bestToi = Infinity, bestGap = Infinity;
        for (const c of last.contacts) {
          if (c.compliant || c.toi > last.fraction + 1e-6) continue;
          const selfA = c.a.agent === r.id, selfB = c.b.agent === r.id;
          if (!selfA && !selfB) continue;
          const link = selfA ? c.a.link : c.b.link;
          const otherSide = selfA ? c.b : c.a;
          const peer = otherSide.agent ?? otherSide.fixture;
          if (!link || !peer || peer === r.id || peer === selfVessel) continue;
          const s = selfA ? 1 : -1;
          if (r.archetype_id === "optimus") {
            // Only unload the toe that stopped this empty robot's fixture retreat.
            if (plan.state !== "yield" || otherSide.fixture !== plan.waitFor || Object.keys(last.carried).length ||
                (link !== "left.toe" && link !== "right.toe")) continue;
            relief = {leg: link, normal: [s * c.normal[0], s * c.normal[1], s * c.normal[2]]};
            break;
          }
          const match = /^((?:fore|hind)\.(?:left|right))\.(?:hip|thigh|shank)$/.exec(link);
          if (!match) continue;
          const rank = peer === plan.waitFor ? 0 : otherSide.agent ? 1 : 2;
          if (rank > bestRank || (rank === bestRank && (c.toi > bestToi || (c.toi === bestToi && c.gap_m >= bestGap)))) continue;
          bestRank = rank;
          bestToi = c.toi;
          bestGap = c.gap_m;
          relief = { leg: match[1]!, normal: [s * c.normal[0], s * c.normal[1], s * c.normal[2]] };
        }
      }
      this.options.controller.setLegContactRelief(r.id, relief);
    }
    this.lastPanel = members;
    this.pending = this.crew.propose(dt).map(step => this.prepareStaffStep(step, b));
  }
  /** Leaves every matrix under the CAD group up to date, and says so (true) to `ServiceContacts.resolve`. */
  private pose(packet: FleetPacket, advance: boolean) {
    const cad = this.options.cadFleet;
    cad.sync(packet.robots, packet.focal_robot, null, false);
    refreshSyncedFleet(cad);
    if (!advance) {
      for (const r of packet.robots) {
        const p = new Vector3();
        if (cad.readToolFrame(r.id, p, new Quaternion())) this.acceptedTool.set(r.id, p);
      }
      return true;
    }
    for (const r of packet.robots) {
      const a = this.batch?.assignments.get(r.id);
      const dock = a && this.docks.get(r.id);
      const separation = dock
        ? Math.hypot(r.pose_blender_m.x - dock[0], r.pose_blender_m.y - dock[1])
        : Infinity;
      const atWork = !this.givingWay.has(r.id);
      const near = atWork && separation < 0.36;
      const target = this.intermediate.get(r.id) ?? this.claimedTarget.get(r.id);
      const carry = this.carryLocal.get(r.id), vis = cad.visuals.get(r.id);
      const withdraw = this.withdrawals.get(r.id);
      // Once Optimus enters its 8 mm board dock under load, control.rs dock_off
      // holds both planted feet within 20 mm while the arm works. Keep lowering
      // through that settled band instead of deadlocking between 8 and 20 mm.
      if (withdraw?.cleared && a?.id === "board" && a.phase === "deliver" &&
          r.archetype_id === "optimus" && r.joints.world_root) {
        if (this.options.controller.isTaskDocked(r.id)) withdraw.boardDocked = true;
        else if (separation > sinkStanceToleranceM) withdraw.boardDocked = false;
      }
      const boardDockHeld = Boolean(
        withdraw?.boardDocked && a?.id === "board" && a.phase === "deliver" &&
        r.archetype_id === "optimus" && r.joints.world_root && r.joints.world_settled !== false &&
        separation <= sinkStanceToleranceM &&
        Math.cos(r.pose_blender_m.yaw - this.stations.board.yaw) >= Math.cos(0.035),
      );
      // A biped can have both soles planted while it is still at walking
      // height. The stand controller starts its rise after 0.4 s at rest.
      // Keep the load level until the pelvis has stopped lifting the hand.
      if (withdraw?.cleared && (a?.id === "produce" || a?.id === "board" || (a?.id === "dry" && withdraw.dryLifted)) && a.phase === "deliver" &&
          r.archetype_id === "optimus" && r.joints.world_root) {
        const height = r.joints.world_root[2], last = withdraw.drainboardStance;
        const docked = (this.options.controller.isTaskDocked(r.id) || boardDockHeld) && (a.id !== "dry" || separation < 0.15);
        if (!docked) withdraw.drainboardStance = undefined;
        else if (!last || last.stableS < drainboardSettleS) {
          withdraw.drainboardStance = observeSinkStance(last, height, this.stepSeconds);
          if (withdraw.loadUpInWrist) {
            // Lower the arm as the knees straighten, staying above the
            // seat while the biped settles.
            const seat = this.props.seatDelta(this.batch!, a, new Vector3());
            cad.levelWorkLoad(r.id, withdraw.loadUpInWrist, this.stepSeconds,
              seat ? (a.id === "dry" ? Math.max(0, seat.y + .075) : Math.min(0, seat.y + .080)) : 0);
          }
          continue;
        } else if (a.id === "board" && withdraw.loadUpInWrist) {
          // Allow the loaded stance to settle through the last 25 mm.
          // Further lean can move the feet off the dock. Ease the arm
          // down in the same small increments as on the pasta grate, unless
          // a rigid self-contact blocks pure pitch descent and needs
          // setWorkTarget's selfContacts projection. Within the final few
          // millimetres above the board, scale the descent below the live
          // clearance so a 0.4 mm step cannot overshoot and get refused at
          // fraction 0 while still outside the 0.1 mm placement tolerance.
          const seat = this.props.seatDelta(this.batch!, a, new Vector3());
          const move = this.contacts.last?.agents.get(r.id);
          const selfBlocked = Boolean(move && move.fraction < 0.05 &&
            move.contacts.some(c => !c.compliant && c.a.agent === r.id && c.b.agent === r.id));
          if (!selfBlocked && seat && seat.y >= -.025 && Math.hypot(seat.x, seat.z) < .035) {
            const boardFixture = "fx_" + this.stations.board.fixture.replaceAll("-", "_");
            const boardBlocked = Boolean(move && move.fraction < 0.05 &&
              move.contacts.some(c => !c.compliant && c.a.agent === "produce" && c.b.fixture === boardFixture && c.normal[2] >= 0.88));
            const support = this.contacts.world.hasFixture(boardFixture) && this.contacts.world.hasAgent("produce")
              ? this.contacts.world.restingSupport("produce", null, boardFixture, 0.003, 0.88)
              : null;
            const stepDown = support && support.gap_m > 0.0001
              ? Math.min(0.0004, Math.max(0.00002, support.gap_m * (boardBlocked ? 0.25 : 0.5)))
              : 0.0004;
            cad.levelWorkLoad(r.id, withdraw.loadUpInWrist, this.stepSeconds, -stepDown);
            continue;
          }
        }
      }
      const releasing = this.releasing.get(r.id);
      // The range valve faces the G1's right side. Keep the released palm above
      // the broth tote while sidestepping off the range before restoring the gait.
      if (releasing?.job === "soup-water" && r.archetype_id === "g1") continue;
      // Keep the accepted load rigid relative to the chassis while backing out of a
      // pedestrian contact. Raising it toward the shelf here can pin the cook in place.
      // Pull any non-working free arm off a peer contact so mutual shoulder pins can open.
      if (!atWork && carry && withdraw?.cleared && a?.phase === "deliver") {
        const move = this.contacts.last?.agents.get(r.id);
        cad.clearFreeHandContacts(r.id, move && move.fraction < 0.95 ? move.contacts : undefined, this.stepSeconds);
        continue;
      }
      // Hold an unassigned robot's accepted arm joints while executing a facing-held
      // contact step-back or waiting for a separating peer; relaxing toward gait
      // here sweeps an outstretched hand back into the person it is clearing.
      if (!a && !releasing &&
          ((!atWork && this.traffic?.current(r.id)?.facing !== undefined) ||
            this.traffic?.waitingForSeparation(r.id))) continue;
      // Counter the first knee bend with the loaded arm while over the
      // shelf. Holding only the joint angles lowers the tray into its support.
      if (withdraw && !withdraw.cleared && !withdraw.sinkLowered && withdraw.index === withdraw.steps.length && carry) {
        if (withdraw.liftHeight !== undefined && cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
          const height = withdraw.liftHeight;
          // At full extension over the sink, wrist IK folds the loaded
          // hand into its own forearm. Counter the first knee bend with
          // the shoulder and elbow, keeping the grip on the tray bar.
          if ((withdraw.source === "sink" && a?.id === "board" ||
              withdraw.source === "pasta" && a?.id === "pasta-pass" && this.at.y >= height) && withdraw.loadUpInWrist &&
              r.archetype_id === "optimus") {
            const grip = withdraw.upright === "straightening" ? cad.saveWorkGrip(r.id) : undefined;
            if (grip?.waistPitch !== undefined && grip.waistPitch < 0) {
              // The shoulder turns back no further than it was at the lift, the upper arm clear of the chest there; the
              // elbow does the rest.
              const turn = Math.min(-grip.waistPitch, straightenRadS * this.stepSeconds);
              const lifted = withdraw.liftGrip?.angles[grip.hand]?.[0] ?? -Infinity;
              const shoulder = Math.min(turn, Math.max(0, grip.angles[grip.hand]![0]! - lifted));
              cad.restoreWorkGrip(r.id, grip, 1, straightened(straightened(grip, shoulder, 0), turn - shoulder, 3));
            }
            cad.levelWorkLoad(r.id, withdraw.loadUpInWrist, this.stepSeconds, Math.max(0, height - this.at.y));
            continue;
          }
          const target = this.at.clone();
          target.y += Math.min(.24 * this.stepSeconds, Math.max(0, height - target.y));
          cad.setWorkTarget(r.id, target, .024, this.stepSeconds, a?.id === "pasta-pass" ? .06 : withdraw.liftGrip?.waistPitch,
            { attitude: withdraw.liftAttitude, precision: "carry" });
        }
        continue;
      }
      // Once the waist has straightened and the hand has centered onto the pasta seat lane,
      // lift the tray via shoulder-elbow opposition so wrist pitch/yaw stay off the forearm cuff.
      if (r.archetype_id === "optimus" && a?.id === "dry" && a.phase === "deliver" &&
          withdraw?.cleared && withdraw.placingOnPass && !withdraw.dryLifted && withdraw.loadUpInWrist && vis &&
          cad.readToolFrame(r.id, this.at, new Quaternion())) {
        if (!withdraw.dryWaistUp && (cad.saveWorkGrip(r.id)?.waistPitch ?? -1) >= 0.01 &&
            vis.container.worldToLocal(this.at.clone()).z <= -0.23) {
          withdraw.dryWaistUp = true;
        }
        if (withdraw.dryWaistUp) {
          const wantY = this.stations.pasta.work[2] + (r.joints.world_root ? 0.22 : 0.13);
          cad.levelWorkLoad(r.id, withdraw.loadUpInWrist, this.stepSeconds, Math.max(0, wantY - this.at.y));
          continue;
        }
      }
      // Keep the settled pinch through the final chassis turn. Reaching for the pass
      // while still sideways can fold the loaded shoulder into the waist housing.
      const loweringAtSink = Boolean(withdraw?.sinkLowered && !withdraw.cleared);
      if (r.archetype_id === "optimus" && a?.phase === "deliver" && withdraw && (withdraw.cleared || loweringAtSink) && carry &&
          (a.id === "pasta-pass" || (a.id === "produce" || a.id === "lemon-wash") && withdraw.source === "cooler" ||
            a.id === "dry" && withdraw.source === "pantry" && (!withdraw.placingOnPass || withdraw.dryLifted) ||
            a.id === "board" && withdraw.source === "sink" ||
            a.id === "lemon-dressing" && withdraw.source === "sink" && separation >= 0.70) &&
          !(!loweringAtSink && (this.options.controller.isTaskDocked(r.id) || boardDockHeld) && (a.id !== "dry" || separation < 0.15))) {
        if (withdraw.loadUpInWrist) {
          // Once clear, undo the knee compensation without opening the hand.
          // Limit the whole move by its largest joint change at the loaded
          // lift rate. Each increment still goes through the contact sweep.
          const lift = withdraw.liftGrip;
          if (lift) {
            const now = cad.saveWorkGrip(r.id);
            if (now && now.rig === lift.rig && now.hand === lift.hand) {
              let angle = Math.abs((now.waistPitch ?? 0) - (lift.waistPitch ?? 0));
              for (const [i, value] of now.angles[now.hand]!.entries()) {
                angle = Math.max(angle, Math.abs(value - lift.angles[now.hand]![i]!));
              }
              if (angle > 1e-8) {
                const angles = now.angles.map((v, i) => i === now.hand ? lift.angles[i]! : v);
                const target = { ...now, angles, waistPitch: lift.waistPitch };
                if (cad.restoreWorkGrip(r.id, now, Math.min(1, .35 * this.stepSeconds / angle), target)) continue;
              }
            }
            withdraw.liftGrip = undefined;
          }
          // A walking biped carries the washed tray below the prep table.
          // Raise its leading edge before the turn, as at the drainboard.
          const board = a.id === "board" && a.station === "board" && r.joints.world_root;
          const seat = (board || (a.id === "produce" && a.station === "sink" && r.joints.world_root) ||
            (a.id === "dry" && a.station === "pasta" && withdraw.dryLifted)) && separation < 1.25
            ? this.props.seatDelta(this.batch!, a, new Vector3()) : null;
          const yaw = this.stations.sink.yaw;
          const leftM = seat && a.id === "produce" && separation < .20 && Math.cos(r.pose_blender_m.yaw - yaw) > .98
            ? Math.max(0, -seat.x * Math.sin(yaw) - seat.z * Math.cos(yaw) - .090) : 0;
          cad.levelWorkLoad(r.id, withdraw.loadUpInWrist, this.stepSeconds,
            seat ? Math.max(0, seat.y + (a.id === "dry" ? (r.joints.world_root ? .10 : .075) : .025)) : 0, leftM);
        }
        const move = this.contacts.last?.agents.get(r.id);
        cad.clearFreeHandContacts(r.id, move && move.fraction < 0.95 ? move.contacts : undefined, this.stepSeconds);
        continue;
      }
      // A walking biped lowers its pelvis to start a step. Track the open
      // hand relative to the foot station through that drop, or the knuckles
      // sweep back through the seated tray even at fixed joint angles.
      const steppingFromSink = (releasing?.job === "produce" || releasing?.job === "wash") && releasing.station === "sink" &&
        r.archetype_id === "optimus" && r.joints.world_root && releasing.retreatLocal;
      // Only straighten after the open hand clears the bar. The first
      // backward step lowers the knees by 10 cm, and lifting the wrist
      // alone can fold the elbow against the shoulder.
      if (releasing?.job === "board" && releasing.station === "board" && !releasing.unheld &&
          r.archetype_id === "optimus" && r.joints.world_root && (releasing.liftingPastEnd || releasing.exit)) {
        const grip = cad.saveWorkGrip(r.id);
        if (grip?.waistPitch !== undefined && grip.waistPitch < 0) {
          const waistPitch = Math.min(0, grip.waistPitch + .35 * this.stepSeconds);
          cad.restoreWorkGrip(r.id, grip, 1, {...grip, waistPitch});
        }
        continue;
      }
      if (releasing?.exit && (releasing.blockedByOwnArm || releasing.unheld || (releasing.job === "wash" && !steppingFromSink) ||
          releasing.job === "produce" && releasing.station === "sink" && !steppingFromSink ||
          r.archetype_id === "optimus" && releasing.object === "pasta-pan" ||
          r.archetype_id === "optimus" && releasing.object === "dry-pasta" ||
          r.archetype_id === "optimus" && releasing.object === "side-dressing" && releasing.station === "combi" ||
          r.archetype_id === "optimus" && releasing.job === "board" && releasing.station === "board")) {
        const move = (releasing.blockedByOwnArm || releasing.unheld) ? this.contacts.last?.agents.get(r.id) : undefined;
        const bodyHit = move && move.fraction < 0.05
          ? move.contacts.find(c => c.a.agent === r.id && c.b.agent === r.id && isArmLegPair(c.a.link, c.b.link))
          : undefined;
        if (move && bodyHit && cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
          const [nx, ny, nz] = bodyHit.normal;
          const out = new Vector3(nx, nz, -ny);
          if (!isArmLink(bodyHit.a.link)) out.negate();
          const selfContacts = move.contacts.filter(c => c.a.agent === r.id && c.b.agent === r.id);
          const shift = out.multiplyScalar(0.06);
          shift.y += 0.025;
          cad.setWorkTarget(r.id, this.at.clone().add(shift), 0.048, this.stepSeconds,
            releasing.waistPitch, { precision: "carry", selfContacts });
        } else if (releasing.unheld && r.archetype_id === "optimus" && move && move.fraction < 1 &&
            move.contacts.some(c => !c.compliant && c.a.agent === r.id && isArmLink(c.a.link) && c.b.fixture?.startsWith("fx_"))) {
          // After a failed pickup both hands are empty. Freezing them on
          // the first step back can pin the other glove to a rack. Let the
          // arm motors withdraw along the measured fixture normal.
          cad.setWorkTarget(r.id, null, .048, this.stepSeconds, undefined, { returnToGait: true });
        } else if (releasing.unheld && r.archetype_id === "optimus" && r.joints.world_root &&
            (releasing.blockedOnVessel || this.leavesTrayAtSink(releasing, r)) &&
            cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
          // The first step back bends the knees and lowers the body by ten centimetres. An arm that kept its
          // angles would put the open hand down on the tray, so the hand keeps its height in the room.
          releasing.exitHandHeightM ??= this.at.y;
          const atSink = this.leavesTrayAtSink(releasing, r) && releasing.retreatLocal && vis;
          const keep = atSink ? vis.container.localToWorld(releasing.retreatLocal!.clone()) : this.at.clone();
          keep.setY(atSink ? releasing.exitHandHeightM : Math.max(this.at.y, releasing.exitHandHeightM));
          keep.sub(this.at).clampLength(0, .28 * this.stepSeconds).add(this.at);
          const selfContacts = move?.contacts.filter(c => c.a.agent === r.id && c.b.agent === r.id);
          if (!atSink) cad.setWorkTarget(r.id, keep, .055, this.stepSeconds, releasing.waistPitch, { precision: "carry", selfContacts });
          else if (this.contacts.world.gapsBetween({agent: r.id}, {agent: releasing.object}, .04).length) {
            cad.setWorkTarget(r.id, keep, .055, this.stepSeconds, releasing.waistPitch,
              { precision: "carry", shortStep: true, keepRoll: true, selfContacts });
          }
        }
        continue;
      }
      const release = releasing?.retreatLocal && vis
        ? vis.container.localToWorld(releasing.retreatLocal.clone())
        : releasing?.target;
      // Leave an extra half jaw above the rim as the knees flex. The
      // position servo runs at the camera cadence and the wrist may have
      // to yield to its own forearm while tracking that first step.
      if (release && steppingFromSink && releasing?.exit && vis) release.y += .055 / 2;
      if (release && cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
        if (releasing && this.leavesTrayAtSink(releasing, r)) {
          this.backOffTheTray(r.id, releasing);
          continue;
        }
        if ((releasing?.object === "pasta-pan" || releasing?.object === "produce" || releasing?.object === "side-dressing" ||
            releasing?.object === "dry-pasta" && !releasing.liftingPastEnd) && r.archetype_id === "optimus") {
          // Retain the wrist attitude that placed the vessel on the shelf while the
          // fingers open and the arm withdraws over the rolled transport bar.
          releasing.wristAtRelease ??= this.toolAttitude.clone();
        }
        const sinkRelease = releasing?.job === "produce" && releasing.station === "sink" && r.archetype_id === "optimus";
        if (sinkRelease && r.joints.world_root && !releasing.unheld && releasing.clearFinger) {
          // A yielding finger can slide farther along the bar than its
          // planned exit. Keep that clearance while aligning above the rim.
          const tray = this.props.cargo.get("produce")!;
          const tip = tray.getObjectByName("free grip end")!.getWorldPosition(new Vector3());
          const axial = tip.sub(tray.getObjectByName("meal_grip")!.getWorldPosition(new Vector3())).normalize();
          const extra = this.at.clone().sub(releasing.clearFinger).dot(axial);
          if (extra > .009) releasing.liftingPastEnd = true;
          if (releasing.liftingPastEnd && extra > 0) releasing.clearFinger.addScaledVector(axial, extra);
          // The open jaw can reach its waypoint with a knuckle still under
          // the handle. Slide one arrival window clear of it before lifting.
          const move = this.contacts.last?.agents.get(r.id);
          if (!releasing.liftingPastEnd && this.at.distanceTo(releasing.clearFinger) < .009 &&
              move && move.fraction < .95 && move.contacts.some(c =>
                c.a.agent === r.id && c.a.link?.includes(".hand.") && c.normal[2] < 0 &&
                c.b.fixture === "vessel:produce" && this.contacts.grasp.handleOf("produce", "optimus").includes(c.b.shape))) {
            releasing.clearFinger.addScaledVector(axial, 2 * .009);
            releasing.liftingPastEnd = true;
          }
        }
        if ((releasing?.object === "produce" || releasing?.object === "dry-pasta") && releasing.clearFinger &&
            (this.at.distanceTo(releasing.clearFinger) < 0.009 ||
              releasing.object === "dry-pasta" && r.archetype_id === "optimus" && this.at.y >= releasing.clearFinger.y ||
              sinkRelease && this.contacts.world.committedPose("produce") &&
              !this.contacts.world.gapsBetween({agent: r.id}, {agent: "produce"}, .055 / 2).length)) {
          if (releasing.job === "produce" && releasing.station === "sink") {
            // Begin the lift at the end of the slide. A wrist already
            // withdrawing from its cuff must keep its accepted approach.
            if (sinkRelease && r.joints.world_root && !releasing.unheld) releasing.liftingPastEnd = true;
            const tray = this.props.cargo.get("produce")!;
            this.produceExit = {worker:r.id,cap:tray.worldToLocal(this.at.clone()),pitch:releasing.waistPitch,
              attitude:tray.getWorldQuaternion(new Quaternion()).invert().multiply(this.toolAttitude)};
          }
          if (releasing.object === "dry-pasta" && r.archetype_id === "optimus") {
            releasing.liftingPastEnd = true;
            releasing.wristAtRelease = undefined;
          }
          releasing.clearFinger = undefined;
        }
        if (releasing && !releasing.exit && (releasing.job === "wash" || releasing.job === "lemon-wash" ||
            releasing.job === "board" && releasing.object === "produce")) {
          if (releasing.clearFinger && this.at.distanceTo(releasing.clearFinger) < 0.009) {
            releasing.clearFinger = undefined;
          }
          const move = this.contacts.last?.agents.get(r.id);
          const sink = "fx_" + this.stations.sink.fixture.replaceAll("-", "_");
          const caddy = releasing.job === "lemon-wash" ? "vessel:side-dressing" :
            releasing.object === "dry-pasta" ? "vessel:dry-pasta" : "vessel:produce";
          const touch = move && move.fraction < 0.95 &&
            move.contacts.find((c) =>
              c.a.agent === r.id && (c.a.link?.includes(".hand.") ||
                releasing.job === "wash" && r.archetype_id === "optimus" && c.a.link?.includes(".wrist.")) &&
              (c.b.fixture === caddy || (releasing.job === "lemon-wash" && c.b.fixture === sink))
            );
          if (!releasing.clearFinger && touch) {
            const [nx, ny, nz] = touch.normal, normal = new Vector3(nx, nz, -ny);
            const toward = release.clone().sub(this.at).dot(normal);
            const wrist = touch.a.link?.includes(".wrist.");
            // Rotating toward the palm target can sweep the wrist housing into the rim.
            // Keep its accepted attitude and translate off the measured tray surface first.
            if (wrist) releasing.wristAtRelease ??= this.toolAttitude.clone();
            if (wrist || toward < 0.035) {
              releasing.clearFinger = this.at.clone().addScaledVector(normal, 0.05);
              if (toward < 0.035) release.addScaledVector(normal, 0.05 - toward);
            }
          }
        }
        const delta = (releasing?.clearFinger ?? release).clone().sub(this.at).clampLength(
          0,
          0.28 * this.stepSeconds,
        );
        // Even without bar contact, knee motion can lower the wrist into
        // the rim. Lift before sweeping back across the end of the bar.
        if (sinkRelease && releasing.liftingPastEnd &&
            !releasing.clearFinger && !releasing.exit && this.at.y < release.y - .055 / 2) {
          delta.set(0, Math.min(.28 * this.stepSeconds, release.y - this.at.y), 0);
        }
        // Lift a knuckle touching the drainboard with the accepted grip before opening its fingers.
        const leavingPaddle = r.archetype_id === "optimus" && releasing?.job === "wash";
        const opening = releasing?.object === "produce" && releasing.clearFinger && !sinkRelease ? 0.036 :
          releasing?.object === "dry-pasta" && r.archetype_id === "optimus" ? 0.038 :
          leavingPaddle || (releasing?.unheld && !releasing.unopposedPad && releasing.object !== "beans") ? 0.048 : releasing?.job === "lemon-wash" && releasing.clearFinger
          ? r.archetype_id === "optimus" ? raisedBailDiameterM : .024 : .055;
        if (releasing?.unheld && (releasing.station === "cooler" && releasing.object === "produce" ||
            releasing.station === "pantry" && releasing.object === "beans") &&
            r.archetype_id === "optimus" && !releasing.exit && !releasing.unopposedPad && !releasing.armBodyClear) {
          // Retracting the wrist alone can fold the elbow into the shoulder.
          // A finger below the rim must slide out before we lift the arm.
          const near = this.contacts.world.gapsBetween({agent: r.id}, {agent: releasing.object}, opening);
          const above = (c: ContactPoint) => c.a.agent === r.id && c.a.link?.includes(".hand.") &&
            c.b.fixture === "vessel:" + releasing.object && c.normal[2] > .9;
          const last = this.contacts.last?.agents.get(r.id);
          const nearest = near.sort((a, b) => a.gap_m - b.gap_m)[0];
          if (nearest && above(nearest) && (releasing.blockedOnVessel ||
              last && last.fraction < .05 && last.contacts.some(above))) releasing.liftingOffTray = true;
          if (releasing.liftingOffTray) {
            // Propose one bounded waist step with both hands unchanged. The
            // normal articulated contact sweep still decides how much moves.
            if (!nearest) continue;
            const grip = cad.saveWorkGrip(r.id);
            if (grip?.waistPitch !== undefined && grip.waistPitch < .08) {
              const waistPitch = Math.min(.08, grip.waistPitch + .35 * this.stepSeconds);
              if (cad.restoreWorkGrip(r.id, grip, 1, {...grip, waistPitch})) {
                releasing.waistPitch = waistPitch;
                continue;
              }
            }
            // The pantry knob can still be inside a jaw width when the
            // waist reaches its travel limit. Keep moving off the nearest
            // surface instead of driving back toward the failed grasp.
            if (releasing.object === "beans") {
              const [nx, ny, nz] = nearest.normal;
              delta.set(nx, nz, -ny).multiplyScalar(.18 * this.stepSeconds);
              const selfContacts = last?.contacts.filter(c => c.a.agent === r.id && c.b.agent === r.id);
              cad.setWorkTarget(r.id, this.at.clone().add(delta), opening, this.stepSeconds,
                releasing.waistPitch, {precision: "carry", selfContacts});
              continue;
            }
          }
        }
        // Open the pinch around the seated dry-pasta handle before retreating west-and-up,
        // so neither curled finger hooks the 24 mm horizontal bar on the first tick.
        if (releasing?.job === "dry" && releasing.object === "dry-pasta" && r.archetype_id === "optimus" &&
            !releasing.exit && !cad.workContactReached(r.id, this.at, opening)) {
          delta.set(0, 0, 0);
        }
        if (releasing?.blockedByOwnArm && releasing.armBodyClear && !releasing.exit) {
          const selfContacts = this.contacts.last?.agents.get(r.id)?.contacts.filter(c => c.a.agent === r.id && c.b.agent === r.id);
          cad.setWorkTarget(r.id, this.at.clone().add(delta), opening, this.stepSeconds,
            releasing.waistPitch, { precision: "carry", selfContacts });
          continue;
        }
        if ((releasing?.blockedByOwnArm || releasing?.blockedOnVessel || releasing?.unopposedPad) &&
            this.contacts.world.gapsBetween({agent:r.id}, {agent:releasing.object}, opening).length) {
          if (releasing.unopposedPad) {
            // While the opposite jaw is in air, unload the pad along the steel
            // normal and let the arm motors separate their contacting housings.
            const hand = this.contacts.grasp.hand(r.id, cad, releasing.object);
            const gap = 2 * this.contacts.world.skin;
            const pads = hand.selectors.flatMap(s => this.contacts.world.gapsBetween(s, {agent: releasing.object}, gap));
            // A finger can also lie on the steel behind its pad, slid over the bar. Opening would press it in.
            const nearby = pads.length ? pads : this.contacts.world.gapsBetween({agent: r.id}, {agent: releasing.object}, gap)
              .filter(c => c.a.link?.includes(".hand."));
            const touch = nearby.sort((a,b) => a.gap_m-b.gap_m)[0];
            // With the bar between finger and thumb, a step off the one presses the other into the steel, and the
            // sweep refuses all of it. The hand then opens about the bar first.
            const between = touch && this.contacts.world.gapsBetween({agent: r.id}, {agent: releasing.object}, gap)
              .some(c => new Vector3(...c.normal).dot(new Vector3(...touch.normal)) < 0);
            if (touch) {
              const [nx, ny, nz] = touch.normal, n = new Vector3(nx, nz, -ny);
              const travel = Math.min(gap - touch.gap_m, .18 * this.stepSeconds);
              delta.addScaledVector(n, Math.max(0, travel - delta.dot(n)));
            }
            const selfContacts = this.contacts.last?.agents.get(r.id)?.contacts.filter(c => c.a.agent === r.id && c.b.agent === r.id);
            cad.setWorkTarget(r.id, this.at.clone().add(delta), opening, this.stepSeconds,
              releasing.waistPitch, {precision: touch && !between ? "carry" : "approach", selfContacts});
            continue;
          }
          // Keep the actual thumb, fingers and wrist orientation while pulling the empty
          // hand away. Opening the digits first can sweep the little finger into its neighbor.
          const blocked = this.contacts.last?.agents.get(r.id)?.contacts.find(c => c.b.fixture && c.a.agent === r.id);
          if (blocked) {
            const n = new Vector3(blocked.normal[0], blocked.normal[2], -blocked.normal[1]);
            delta.addScaledVector(n, Math.max(0, .054 * this.stepSeconds - delta.dot(n)));
          }
          cad.setWorkTarget(r.id, this.at.clone().add(delta), opening, this.stepSeconds,
            releasing.waistPitch, {precision:"carry"});
          continue;
        }
        // A planted biped can shift its wrist relative to the seated bar as the load
        // comes off. Relieve a trapped pad before following the bar to its free end.
        // Use the accepted arm contacts to keep the wrist off its own forearm.
        const boardRelease = releasing?.job === "board" && releasing.station === "board" &&
          releasing.object === "produce" && !releasing.unheld && r.archetype_id === "optimus" && r.joints.world_root;
        const pastaRelease = releasing?.job === "pasta-pass" && releasing.station === "pass" &&
          releasing.object === "pasta-pan" && !releasing.unheld && r.archetype_id === "optimus";
        const stopped = (sinkRelease || boardRelease || pastaRelease || releasing?.object === "dry-pasta" && r.archetype_id === "optimus") &&
          this.contacts.last?.agents.get(r.id);
        const contacts = stopped && stopped.fraction < .95 ? stopped.contacts : undefined;
        const selfContacts = contacts?.filter(c => c.a.agent === r.id && c.b.agent === r.id);
        const pastaHandles = pastaRelease ? this.contacts.grasp.handleOf("pasta-pan", "optimus") : undefined;
        const pad = contacts?.find(c => c.a.agent === r.id && c.b.fixture && (!boardRelease || c.b.fixture === "vessel:produce") &&
          (!pastaRelease || (c.b.fixture === "vessel:pasta-pan" && c.b.shape !== undefined && !pastaHandles!.includes(c.b.shape))) &&
          (c.a.link?.includes(".hand.") || c.a.link?.includes(".wrist.")) && c.gap_m <= this.contacts.world.skin + 1e-6);
        if (pad) {
          const [nx, ny, nz] = pad.normal, normal = new Vector3(nx, nz, -ny);
          const relief = Math.min(.18 * this.stepSeconds, 2 * this.contacts.world.skin - pad.gap_m);
          if (stopped && ((stopped.fraction === 0 && (pad.b.fixture === "vessel:produce" || pad.b.fixture === "vessel:dry-pasta")) ||
              (stopped.fraction < .5 && pad.b.fixture === "vessel:pasta-pan"))) {
            delta.copy(normal).multiplyScalar(.18 * this.stepSeconds);
          } else if (stopped && stopped.fraction < .5 && pad.b.fixture === "vessel:dry-pasta") {
            delta.addScaledVector(normal, Math.max(0, .18 * this.stepSeconds - delta.dot(normal)));
          } else delta.addScaledVector(normal, Math.max(0, relief - delta.dot(normal)));
          delta.clampLength(0, .28 * this.stepSeconds);
        }
        // A partial stop can still make progress. With delayed readings
        // compare the height at successive cuff strikes, since free steps
        // between strikes may lose all the height gained on the last one.
        const openAtSink = (sinkRelease || releasing?.object === "dry-pasta" && r.archetype_id === "optimus") &&
          cad.workContactReached(r.id, this.at, opening);
        if (openAtSink && stopped && selfContacts?.some(({a, b}) =>
          a.link?.includes(".wrist.") && b.link?.includes(".forearm.") ||
          b.link?.includes(".wrist.") && a.link?.includes(".forearm."))) {
          if (stopped.fraction < .05 || (releasing.cuffHeight !== undefined && this.at.y <= releasing.cuffHeight)) {
            releasing.liftingOffCuff = true;
          }
          releasing.cuffHeight = this.at.y;
        }
        const attitude = openAtSink ? (releasing.liftingOffCuff ? this.toolAttitude : undefined) : releasing?.wristAtRelease;
        const keepPinch = Boolean(pad) && (releasing?.object !== "dry-pasta" || openAtSink);
        cad.setWorkTarget(r.id, this.at.clone().add(delta), opening, this.stepSeconds, releasing?.waistPitch,
          releasing?.wristAtRelease ? { precision: keepPinch ? "carry" : "approach", attitude, selfContacts } :
            leavingPaddle || r.archetype_id === "optimus" && releasing?.object === "produce" ? { precision: "approach" } : undefined);
        continue;
      }
      if (r.archetype_id === "g1" && a && (a.id === "soup-water" || a.id === "water")) {
        const valve = this.g1ValvePlan(a, cad);
        const aligned = valve && (valve.engageDistanceM > 0.05 ||
          Math.cos(r.pose_blender_m.yaw - valve.yaw) > Math.cos(0.05));
        cad.setWorkTarget(
          r.id,
          valve && atWork && aligned && separation < valve.engageDistanceM ? valve.target : null,
          0.024,
          this.stepSeconds,
          undefined,
          valve?.contactMotion,
        );
        continue;
      }
      const carriedGrip = carry && vis ? vis.container.localToWorld(carry.clone()) : undefined;
      if (carriedGrip && vis && r.archetype_id === "quad-arm" && a?.id === "broccoli-stock" &&
        a.phase === "deliver" && separation < 2.05) {
        // Turn the shoulder as the chassis lines up broadside. A pan left pointing down the
        // cooking line would sweep across the worker at the range before the chassis reaches its bay.
        const centre = vis.container.getWorldPosition(new Vector3());
        const ovenYaw = this.stations.combi.yaw;
        carriedGrip.sub(centre).applyAxisAngle(new Vector3(0, 1, 0), ovenYaw - r.pose_blender_m.yaw).add(centre);
        // Keep the entire pan in front of the oven until the chassis has centred it on the rail.
        const handle = this.claimedTarget.get(r.id) ?? this.target(a);
        const apron = combiPanApron([handle.x, -handle.z], ovenYaw);
        const normal = new Vector3(Math.cos(ovenYaw), 0, -Math.sin(ovenYaw));
        const excess = (carriedGrip.x - apron[0]) * normal.x + (carriedGrip.z + apron[1]) * normal.z;
        if (excess > 0) carriedGrip.addScaledVector(normal, -excess);
        // Keep transport height beside the occupied range. Lower only when aligned
        // in front of the open steam-pan rails.
        if (separation < .085) carriedGrip.y = handle.y + .085;
      }
      let caddyEntry: { at: Vector3; normal: Vector3; across: Vector3; yawError: number; wrist?: Quaternion } | undefined;
      if (carriedGrip && takesRaisedCaddyBail(r.archetype_id, a) && a?.station === "combi" && a.phase === "deliver" &&
        withdraw?.cleared && separation < 2.10) {
        const dock = this.stations.combi, handle = this.claimedTarget.get(r.id) ?? this.target(a);
        const normal = new Vector3(Math.cos(dock.yaw), 0, -Math.sin(dock.yaw));
        const across = new Vector3(-normal.z, 0, normal.x);
        const [x, y] = combiPanEntry([handle.x, -handle.z], dock.yaw);
        const entry = new Vector3(x, handle.y, -y).addScaledVector(normal, squareCaddyInsertionM);
        caddyEntry = {at: entry, normal, across, yawError: 0};
        const wrist = new Quaternion();
        if (separation < 0.70 && cad.readToolFrame(r.id, this.at, wrist)) {
          const caddy = this.props.cargo.get("side-dressing")!;
          const caddyQuat = caddy.getWorldQuaternion(new Quaternion());
          const axis = new Vector3(1, 0, 0).applyQuaternion(caddyQuat);
          const delta = dock.yaw - Math.atan2(-axis.z, axis.x);
          caddyEntry.yawError = Math.atan2(Math.sin(delta), Math.cos(delta));
          // Keep the carried caddy both level (up = +Y) and squared to the combi bay.
          const desiredCaddy = new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), dock.yaw);
          caddyEntry.wrist = desiredCaddy.multiply(caddyQuat.clone().invert()).multiply(wrist).normalize();
        }
        const seat = this.props.seatDelta(this.batch!, a, new Vector3());
        const prevTool = this.acceptedTool.get(r.id);
        // The dressing shelf runs from `inside` (sx - 0.142) to `outer` (sx + 0.1565), so its
        // geometric bay centre sits 7.25 mm toward the outer wall from `dressingSeat.along`.
        const acrossErr = seat ? seat.dot(across) + 0.010 : Infinity;
        if (vis && prevTool && Number.isFinite(acrossErr) && separation < 0.70 && !this.options.controller.isTaskDocked(r.id)) {
          // Keep the carried caddy in the left arm's reachable envelope while locking its
          // hull centreline onto the bay's geometric centre.
          const wantAcross = prevTool.dot(across) + Math.max(-0.08, Math.min(0.08, 0.85 * acrossErr));
          const shifted = carriedGrip.clone().addScaledVector(across, wantAcross - carriedGrip.dot(across));
          const local = vis.container.worldToLocal(shifted);
          local.z = Math.max(-0.43, Math.min(-0.20, local.z));
          local.x = Math.max(0.58, Math.min(0.60, local.x));
          carriedGrip.copy(vis.container.localToWorld(local));
        }
        const lateral = Math.abs(acrossErr);
        const alignedWithBay = Boolean(seat && lateral <= 0.022 && Math.abs(caddyEntry.yawError) <= 0.05 && seat.y <= -0.015);
        const maxDepth = handle.clone().addScaledVector(normal, squareCaddyInsertionM).dot(normal);
        const mouthDepth = entry.dot(normal) + 0.01;
        const minReachDepth = vis ? vis.container.localToWorld(new Vector3(0.58, handle.y, -0.37)).dot(normal) : -Infinity;
        const depthLimit = alignedWithBay ? maxDepth : Math.min(maxDepth, Math.max(mouthDepth, minReachDepth));
        const over = carriedGrip.dot(normal) - depthLimit;
        if (over > 0) carriedGrip.addScaledVector(normal, -over);
        carriedGrip.y = handle.y + 0.030;
      }
      let requested = withdraw?.steps[withdraw.index] ??
        (near && target
          ? target
          : a?.phase === "deliver" && carriedGrip
          ? carriedGrip
          : null);
      const retrieve = this.sinkPickup(a) && r.archetype_id === "optimus";
      const precisionTray = r.archetype_id === "optimus" && a &&
        (this.batch!.cargo(a.id) === "produce" || a.id === "pasta-pass" || a.id === "dry" || a.id === "lemon-wash" || a.id === "lemon-dressing");
      const alignPickup = (r.archetype_id === "quad-arm" || precisionTray) && a?.phase === "collect";
      const atShelf = r.archetype_id === "optimus" && this.coldPickup(a);
      const undocked = (a?.id === "wash" || retrieve || atShelf || alignPickup) &&
        !this.options.controller.isTaskDocked(r.id);
      if (undocked) {
        const step = this.handStages.get(r.id)?.step;
        // Raising the empty arm can shift the planted pelvis a few mm.
        // Keep the open arm raised while the feet settle, including
        // the descent to the free end of the bar. Returning to gait
        // here swings the little and ring fingers through the sink lip.
        // Once sliding onto the bar, use the normal grip recovery.
        if (retrieve && a?.id === "board" && r.joints.world_root && !r.payload &&
            this.produceExit?.worker === r.id && this.produceExit.retreat && !this.batch!.lots.produce.holder &&
            atWork && separation < 3 * sinkStanceToleranceM && vis?.workGrip?.active() &&
            step !== undefined && step < 5) {
          // A replant can lower the pelvis by 100 mm. Above the lip,
          // recover height only. Stop at the bar's height so the thumb
          // stays below the sprayer. Wait for the dock to advance or close.
          if (step >= 2 && cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
            const rise = this.target(a).y - this.at.y;
            if (rise > 0) {
              this.at.y += Math.min(rise, .24 * this.stepSeconds);
              cad.setWorkTarget(r.id, this.at, step === 4 ? .036 : .055, this.stepSeconds,
                cad.saveWorkGrip(r.id)?.waistPitch, { precision: "approach" });
            }
          }
          continue;
        }
        requested = null;
      }
      if (
        (retrieve || (a?.id === "produce" && atShelf && a.phase === "collect")) && requested &&
        (this.handStages.get(r.id)?.step ?? 0) > 0 &&
        cad.readToolFrame(r.id, this.at, new Quaternion())
      ) {
        // Sliding under the handle twists the planted hip. Ease the
        // unloaded wrist as the hip turns, without stopping the servo.
        const reach = this.handStages.get(r.id);
        const sliding = retrieve && a?.id === "board" && r.joints.world_root &&
          this.options.controller.worldPhysics && reach && reach.step >= 5 && !reach.closing;
        const yaw = Math.abs(r.joints.leg_angles_rad?.["left.hip.yaw"] ?? 0);
        const speed = sliding ? Math.max(.006, Math.min(.18, (.11 - yaw) * 2.2)) : .24;
        const delta = requested.clone().sub(this.at).clampLength(0, speed * this.stepSeconds);
        requested = this.at.clone().add(delta);
      }
      let gentleSeat: Quaternion | undefined;
      if (
        atWork && separation < 1.20 && a?.phase === "deliver" && withdraw?.cleared &&
        cad.readToolFrame(r.id, this.at, this.toolAttitude)
      ) {
        const pouring = atSoupPot(a), docked = (this.options.controller.isTaskDocked(r.id) || boardDockHeld) && separation < 0.15;
        const delta = pouring
          ? this.props.vegetablePour.plan(r.archetype_id === "quad-arm" ? "arm-dog" : "humanoid").target.sub(
            this.at,
          )
          : this.props.seatDelta(this.batch!, a, new Vector3());
        if (delta) {
          if (caddyEntry) {
            delta.addScaledVector(caddyEntry.normal, squareCaddyInsertionM);
            delta.addScaledVector(caddyEntry.across, 0.00725);
          }
          // Decide once as the knees finish rising. The direct descent lowers
          // while it still corrects, and the steel stops the tray wherever it
          // first touches: 12 mm along the counter is enough to take food out
          // of two of the seven jets. Unless the tray is already within 8 mm of
          // its seat, use the slower, flatter descent that centres it first.
          const stance = withdraw.drainboardStance;
          if (stance && stance.recenter === undefined) stance.recenter = Math.hypot(delta.x, delta.z) > .008;
          const sinkTray = stance?.recenter;
          // In the world the arm-dog's arm ends 13 cm above the tray's seat in the sink: 10 cm clears the 5 cm rim
          // within its reach.
          const overhead = caddyEntry ? 0.030 : r.archetype_id === "quad-arm" && a.station === "sink" && this.options.controller.worldPhysics ? 0.10 :
            a.station === "board" || a.station === "sink" ? 0.16 :
            r.archetype_id === "optimus" && a.id === "dry" && a.station === "pasta"
              ? (!withdraw?.dryLifted && r.joints.world_root ? 0.16 : 0.060)
              : 0.085;
          if (!docked && carriedGrip) {
            const alignDrainboard = r.archetype_id === "optimus" && a.id === "produce" &&
              a.station === "sink" && separation < .55;
            const inward = new Vector3(Math.cos(this.stations.sink.yaw), 0, -Math.sin(this.stations.sink.yaw));
            const across = new Vector3(-inward.z, 0, inward.x);
            const crossError = delta.dot(across), depthError = delta.dot(inward);
            if (r.archetype_id === "optimus" && a.id === "dry" && a.station === "pasta" && vis) {
              const local = vis.container.worldToLocal(carriedGrip.clone());
              if (!withdraw?.dryLifted) {
                // Keep horizontal reach free while raising waist toward upright, but shift
                // laterally to the pasta seat lane (-0.24 m) so the tray clears stockpot-pasta.
                local.x = vis.container.worldToLocal(this.at.clone()).x;
                local.z = Math.min(local.z, -0.24);
              } else {
                local.x = Math.min(Math.max(local.x, 0.46), 0.56);
                local.z = Math.min(local.z, -0.24);
              }
              carriedGrip.copy(vis.container.localToWorld(local));
            }
            delta.x = carriedGrip.x - this.at.x;
            delta.z = carriedGrip.z - this.at.z;
            delta.y = Math.max(carriedGrip.y - this.at.y, delta.y + overhead);
            if (alignDrainboard) {
              // Centre the long rim before advancing beside the sprayer post.
              delta.addScaledVector(across, crossError - delta.dot(across));
              if (Math.abs(crossError) > .030)
                delta.addScaledVector(inward, Math.min(0, depthError - .16 - delta.dot(inward)));
            }
          } else if (!pouring) {
            // Ease the tray down as its centre aligns. At the sink clear the
            // 50 mm rim and keep the load over the narrow spray footprint.
            const radius = Math.hypot(delta.x, delta.z);
            const alignment = Math.min(1, Math.max(0, sinkTray ? (radius - .008) / .060 : (radius - .035) / .10));
            const height = alignment * alignment * (3 - 2 * alignment);
            delta.y += -0.008 + ((sinkTray ? .05 : overhead) + 0.008) * height;
            // Hold the tray's height until the chest has turned to reach its seat.
            if (sinkTray && docked && a.id === "produce" && this.sinkChestTurn(r.id, Boolean(r.joints.world_root))?.turning) {
              delta.y = Math.max(delta.y, 0);
            }
            // The arm lags when the dog steps sideways onto its dock, and the tray then comes in from one side: 35 mm
            // off, the end of its handle meets the rinse pipe 10 cm short of the seat. Centre it before it passes the pipe.
            if (r.archetype_id === "quad-arm" && a.id === "produce" && a.station === "sink" && this.options.controller.worldPhysics) {
              const inward = new Vector3(Math.cos(this.stations.sink.yaw), 0, -Math.sin(this.stations.sink.yaw));
              const aside = Math.abs(delta.dot(new Vector3(-inward.z, 0, inward.x)));
              delta.addScaledVector(inward, -.16 * Math.min(1, Math.max(0, (aside - .010) / .015)));
            }
            // Clear the leading ends of the rails before feeding the broadside
            // dog's pan into the oven. A diagonal from below catches the drawn steel.
            if (r.archetype_id === "quad-arm" && a.id === "broccoli-stock" &&
                alignment === 1 && delta.y > .035) {
              delta.x = 0;
              delta.z = 0;
            }
          }
          if (caddyEntry && docked) {
            // A yawed caddy catches the control-side wall. Align it outside the mouth
            // before advancing in cabinet depth; use the accepted load and pad poses.
            const {normal, at, yawError} = caddyEntry;
            const lateral = Math.abs(-normal.z * delta.x + normal.x * delta.z);
            if (lateral > .007 || Math.abs(yawError) > .022) {
              // Stop feeding at the accepted depth while correcting a small lateral error.
              // Pulling all the way back to the mouth on each crossing repeatedly retracts the caddy.
              const clearDepth = Math.max(0, at.clone().sub(this.at).dot(normal));
              delta.addScaledVector(normal, Math.min(0, clearDepth - delta.dot(normal)));
            }
          }
          if (caddyEntry) {
            // If chassis stride sway brushes the caddy against a lateral combi bay wall,
            // pause forward feed and shift off that measured wall normal back toward bay centre.
            const move = this.contacts.last?.agents.get(r.id);
            const combiFixture = "fx_" + this.stations.combi.fixture.replaceAll("-", "_");
            const sideWall = move && move.fraction < 0.05
              ? move.contacts.find(c => !c.compliant && c.a.agent === "side-dressing" &&
                  c.b.fixture === combiFixture && Math.abs(c.normal[2]) < 0.5)
              : undefined;
            if (sideWall) {
              const wallNormal = new Vector3(sideWall.normal[0], sideWall.normal[2], -sideWall.normal[1]).normalize();
              if (Math.abs(wallNormal.dot(caddyEntry.across)) > 0.7) {
                delta.addScaledVector(wallNormal, Math.max(0, 0.012 - delta.dot(wallNormal)));
                delta.addScaledVector(caddyEntry.normal, Math.min(0, -delta.dot(caddyEntry.normal)));
              }
            }
          }
          if (docked && r.archetype_id === "optimus" && a.id === "dry" && a.station === "pasta" &&
              delta.y < 0 && Math.hypot(delta.x, delta.z) < 0.06) {
            const move = this.contacts.last?.agents.get(r.id);
            const stationFixture = "fx_" + this.stations[a.station].fixture.replaceAll("-", "_");
            if (move && move.fraction < 0.05 && move.contacts.some(c =>
                !c.compliant && c.a.agent === "dry-pasta" && c.b.fixture === stationFixture && c.normal[2] > 0.88)) {
              // The tray is already horizontally over its seat and within millimetres of the grate;
              // hold the current level wrist attitude and ease straight down in sub-millimetre steps
              // so a saturated wrist joint does not tilt an edge into the 1.5 mm contact skin.
              delta.set(0, Math.max(delta.y, -0.0004), 0);
              gentleSeat = this.toolAttitude.clone();
            }
          }
          // Braking the loaded arm limits its swing across the shower.
          delta.clampLength(0, (sinkTray ? .16 : caddyEntry && !docked ? 0.65 : 0.24) * this.stepSeconds);
          requested = this.at.clone().add(delta);
        }
      }
      if (
        requested && withdraw?.steps[withdraw.index] && cad.readToolFrame(r.id, this.at, new Quaternion())
      ) {
        const delta = requested.clone().sub(this.at), distance = delta.length();
        if (distance > 0) {
          requested = this.at.clone().addScaledVector(delta, Math.min(1, 0.22 * this.stepSeconds / distance));
        }
      }
      const lowBoard = a?.station === "board" && a.phase === "deliver" && withdraw?.cleared &&
        r.archetype_id === "optimus" && (this.options.controller.isTaskDocked(r.id) || boardDockHeld);
      const stage = this.handStages.get(r.id);
      const raisedCaddy = takesRaisedCaddyBail(r.archetype_id, a);
      const wash = r.archetype_id === "optimus" && a?.id === "wash";
      let opening = wash ? 0.048 : raisedCaddy ? raisedBailDiameterM : .024;
      if (wash && requested && stage?.step === 1 && r.joints.world_root &&
          cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
        // Cross the lip at lever height even as the knees flex. Descend
        // 30 mm to pass under the paddle just before the open jaw reaches it.
        const delta = requested.clone().sub(this.at);
        const remaining = Math.sqrt(delta.x * delta.x + delta.z * delta.z);
        delta.clampLength(0, .11 * this.stepSeconds);
        delta.y = requested.y - this.at.y + Math.min(.030, Math.max(0, remaining - opening));
        requested = this.at.clone().add(delta);
      }
      if (wash && !requested && stage && (stage.step < 2 || !stage.rinseAnchor) && r.joints.world_root &&
          !this.options.controller.isTaskDocked(r.id) && cad.visuals.get(r.id)?.workGrip?.active() &&
          cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
        // Keep an empty arm on the aisle side during a small replant. Dropping
        // to gait here makes the next lift push the feet off station again.
        const replanting = atWork && separation < 3 * sinkStanceToleranceM;
        if (replanting && stage.step === 0) continue;
        // The feet can slip after insertion but before the first pressure
        // sample. There is no anchor to hold under the paddle yet. Retrace
        // the slide with the jaw open before the knees drop for another step.
        if (replanting && stage.step >= 2) stage.step = 1;
        const yaw = r.pose_blender_m.yaw;
        const out = new Vector3(-Math.cos(yaw), 0, Math.sin(yaw));
        const lever = this.props.rinse.lever.getWorldPosition(new Vector3());
        const back = this.at.clone().sub(lever).dot(out);
        if (stage.step === 1 && replanting && this.at.y > lever.y - .09 && back < opening) {
          // With the paddle between the fingers, levelling the wrist can
          // trap the thumb on top. Pull straight out by one jaw width first.
          requested = this.at.clone().addScaledVector(out, .22 * this.stepSeconds);
        } else if (stage.step === 1 && replanting && this.at.y > lever.y - .09) {
          // The short hover sits over the rim when the knees flex. Back
          // out to the aisle-side approach at the height of the lever.
          // Never advance toward the paddle before the feet settle again.
          const hover = lever.clone().addScaledVector(out, rinseApproachM)
            .addScaledVector(new Vector3(out.z, 0, -out.x), -.040);
          const delta = hover.sub(this.at);
          if (back > rinseApproachM) delta.addScaledVector(out, back - rinseApproachM);
          const rise = delta.y;
          delta.clampLength(0, .22 * this.stepSeconds).setY(rise);
          requested = this.at.clone().add(delta);
        } else if (stage.step === 1 && back < rinseApproachM && this.at.y > lever.y - .14) {
          requested = this.at.clone().addScaledVector(out, Math.min(rinseApproachM - back, .22 * this.stepSeconds));
        }
      }
      if (wash && requested && stage && stage.step >= 2) {
        requested = null;
        if (cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
          requested = this.at.clone();
          const hand = this.contacts.grasp.hand(r.id, cad);
          const pad = hand.selectors.find(s => s.link === hand.side + ".hand.index.pip");
          const lever = { agent: "rinse-sprayer", shape: this.contacts.grasp.handleOf("rinse-sprayer") };
          const touch = pad && this.contacts.world.gapsBetween(pad, lever, 0.16)[0];
          if (touch && touch.normal[2] < -0.35) {
            // Close the last few millimetres gradually. The metal finger
            // housing follows the pad and the paddle moves against a spring.
            const n = new Vector3(touch.normal[0], touch.normal[2], -touch.normal[1]);
            const limit = 0.22 * this.stepSeconds;
            const travel = r.joints.world_root
              ? Math.max(-limit, Math.min(limit, .35 * (touch.gap_m + this.contacts.grasp.give / 4)))
              : Math.max(-limit, Math.min(limit, 2.5 * (touch.gap_m + 0.0012)));
            requested.addScaledVector(n, -travel);
            if (r.joints.world_root && touch.gap_m < 0) {
              // A planted biped still drifts. Hold the position where pressure
              // began along the paddle, leaving normal travel to the spring.
              stage.rinseAnchor ??= this.at.clone();
              const correction = stage.rinseAnchor.clone().sub(this.at).setY(0).projectOnPlane(n);
              correction.multiplyScalar(.35).clampLength(0, limit - Math.abs(travel));
              requested.add(correction);
            }
          } else if (pad && !touch && r.joints.world_root) {
            // After re-docking the index can be outside the lever's entire
            // feedback range. Raise it on the aisle side again before sliding
            // under the paddle. The spring and measured contact still gate flow.
            stage.step = 0;
            stage.rinseStance = undefined;
            stage.rinseAnchor = undefined;
          }
        }
      } else if (wash && stage?.rinseAnchor && stage.step >= 2 && !requested &&
          cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
        const lower = stage.rinseAnchor.clone().sub(this.at);
        if (this.contacts.grasp.robotRinseContact(r.id)) {
          // Unload the index at its contact point while the spring comes down.
          lower.y = -.22 * this.stepSeconds;
          requested = this.at.clone().add(lower.clampLength(0, .22 * this.stepSeconds));
        } else if (r.joints.world_root && atWork && separation < 3 * sinkStanceToleranceM) {
          // A small slip can interrupt pressure mid-rinse. Stay under the
          // paddle until re-docked. Dropping into gait sweeps the fingers
          // through the lip, and backing out here can trap the wrist.
          const lever = this.props.rinse.lever.getWorldPosition(new Vector3());
          lower.setY(0).clampLength(0, .22 * this.stepSeconds);
          requested = this.at.clone().add(lower).setY(lever.y - .006);
        }
      }
      if (alignPickup && target && stage) {
        // The wrist can coast onto the bar during a corrective step.
        // Wait for a new docked command before starting to close.
        const missedDock = undocked && retrieve && a?.id === "board" && r.joints.world_root;
        // Insert the lower finger under the bar while the upper finger is open.
        // Sliding an already closed jaw against the cylinder catches its mounting steel.
        if (
          !missedDock && stage.step >= 2 && !this.intermediate.has(r.id) &&
          cad.readToolFrame(r.id, this.at, new Quaternion()) &&
          this.at.distanceTo(target) < (precisionTray ? 0.002 : 0.010)
        ) stage.closing = true;
        if (!stage.closing) opening = retrieve && a?.id === "board" && this.produceExit?.retreat
          ? (stage.step <= 3 ? .055 : stage.step===4 ? .036 : .048)
          : r.archetype_id === "optimus" && a?.id === "dry" && a.phase === "collect" ? 0.055
          : precisionTray ? 0.048 : 0.065;
      }
      const lemonDock = r.archetype_id === "optimus" && a?.id === "lemon-wash" &&
        this.options.controller.isTaskDocked(r.id);
      const dressSink = raisedCaddy && a?.id === "lemon-dressing" && (a.phase === "collect" || withdraw?.source === "sink" && !withdraw.cleared) &&
        this.options.controller.isTaskDocked(r.id);
      const dressCombi = Boolean(caddyEntry) ||
        (raisedCaddy && a?.id === "lemon-dressing" && a.phase === "deliver" && Boolean(withdraw?.cleared) && separation < 2.8);
      const plantedReach = retrieve && a?.id === "board" && r.joints.world_root && this.options.controller.worldPhysics;
      const returning = retrieve && a?.id === "board" && (stage?.step ?? 0) >= (plantedReach ? 1 : 3) &&
        this.produceExit?.worker === r.id && this.produceExit.retreat ? this.produceExit : undefined;
      const loweringToSink = a?.id === "produce" && a.phase === "deliver" && withdraw?.cleared &&
        this.options.controller.isTaskDocked(r.id);
      // Keep the same shallow lean from the shelf to the drainboard. Bowing over the
      // caddy during set-down folds the loaded elbow against its shoulder cover.
      // Share the approach speed between the arm and the waist. A rapid
      // change in lean can drive a planted biped back onto a stepping foot.
      // The empty arm, too, must ease back to the saved waist angle
      // after a loss of stance or the feet can start stepping again.
      const reapproach = (stage?.sinkRetry || plantedReach) && returning?.pitch !== undefined;
      const lean = (loweringToSink || lowBoard || reapproach) && r.joints.world_root ? cad.saveWorkGrip(r.id)?.waistPitch : undefined;
      const goalLean = lowBoard ? -.38 : returning?.pitch ?? -.22;
      const trayPitch = lean === undefined ? goalLean :
        lean + Math.max(-.15 * this.stepSeconds, Math.min(.15 * this.stepSeconds, goalLean - lean));
      const dryPantry = r.archetype_id === "optimus" && a?.id === "dry" &&
        (a.phase === "collect" || withdraw?.source === "pantry" && !withdraw.cleared) &&
        this.options.controller.isTaskDocked(r.id);
      const dryRange = r.archetype_id === "optimus" && a?.id === "dry" && a.phase === "deliver" &&
        Boolean(withdraw?.cleared && withdraw.placingOnPass);
      const dryLean = dryRange && r.joints.world_root ? cad.saveWorkGrip(r.id)?.waistPitch : undefined;
      const dryPitchTarget = dryRange && withdraw?.dryLifted && this.options.controller.isTaskDocked(r.id) && separation < 0.15
        ? -.05
        : (!withdraw?.dryLifted && r.joints.world_root ? .06 : .02);
      const dryPitch = dryLean === undefined ? dryPitchTarget : dryLean + Math.max(-.15 * this.stepSeconds, Math.min(.15 * this.stepSeconds, dryPitchTarget - dryLean));
      const hotelLift = a?.id === "pasta-pass" && withdraw?.liftHeight !== undefined && !withdraw.cleared;
      const sinkLiftPitch = withdraw?.source === "sink" && a?.id === "board" && !withdraw.cleared
        ? withdraw.liftGrip?.waistPitch : undefined;
      // The reaching lean can keep sliding both soles during the long
      // press. Once drift passes half the dock band (10 mm), hold Optimus's
      // resting pitch so delayed neutralPitch sag cannot creep far enough back
      // to drag left.wrist.yaw onto the sink rim (y = 18.770) before 16 mm.
      // Going fully upright leaves the elbow at its stop before the index
      // can clear the underside of the paddle on withdrawal.
      const steadyRinse = wash && stage?.rinseAnchor && r.joints.world_root &&
        separation > .5 * sinkStanceToleranceM;
      const pitch = steadyRinse ? -.035 : sinkLiftPitch !== undefined ? sinkLiftPitch : hotelLift ? .06 : lowBoard || loweringToSink || reapproach ? trayPitch : dryPantry ? -.30 : dryRange ? dryPitch :
        dressSink ? -.15 : dressCombi ? .08 : lemonDock ? -.15 : returning?.pitch;
      const precision = precisionTray ? (a.phase === "deliver" ? "carry" : "approach")
        : r.archetype_id === "optimus" && a?.id === "wash" ? "approach" : undefined;
      const savedPinch = this.producePinch;
      const trayFrame = retrieve && a?.id === "board" ? this.props.cargo.get("produce")?.getWorldQuaternion(new Quaternion()) : undefined;
      const regrip = retrieve && a?.id === "board" && savedPinch?.worker === r.id &&
        (stage?.step ?? 0) >= 5 && trayFrame && cad.saveWorkGrip(r.id)?.hand === savedPinch.hand
        // On the pitched drainboard, lead with the lining by one pad thickness
        // across the open jaw span before closing against the fixed bar.
        ? trayFrame.multiply(new Quaternion().setFromAxisAngle(new Vector3(1,0,0),Math.atan2(this.contacts.grasp.give,.055)))
          .multiply(savedPinch.inTray) : undefined;
      // Approach the low pantry bar with a 9 deg flatter wrist pitch around the horizontal bar axis
      // (zero roll, natural 20 deg left-shoulder yaw, -68.8 deg pitch) so both pads clear the 24 mm bar
      // cleanly while preserving +6 cm of upward level-carry clearance above the pasta range.
      const dryPantryAttitude = dryPantry && a.phase === "collect"
        ? new Quaternion()
          .setFromAxisAngle(new Vector3(0, 1, 0), this.stations.pantry.yaw + 0.35)
          .multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 0, 1), -1.20))
        : undefined;
      let liftAttitude = caddyEntry?.wrist ?? (withdraw && !withdraw.cleared ? withdraw.liftAttitude :
        regrip ?? (returning && (stage?.step ?? 0)>=4 ?
          this.props.cargo.get("produce")!.getWorldQuaternion(new Quaternion()).multiply(returning.attitude) : undefined));
      const closingOnBar = precisionTray && a.phase === "collect" && stage?.closing;
      let seatPinch = false;
      let fineSeat = false;
      let holdWrist = false;
      let gripStep = this.stepSeconds;
      let seatContacts: WorkGripOptions["seatContacts"];
      if (closingOnBar && requested) {
        const cargo = this.batch!.cargo(a.id)!;
        const pads = this.contacts.grasp.pinchWitnesses(r.id, cargo, cad, 0.015);
        if (pads && cad.readToolFrame(r.id, this.at, this.toolAttitude)) {
          const {index, thumb} = pads;
          const loose = index.gap_m > thumb.gap_m ? index : thumb;
          const preloadM = this.contacts.grasp.give / 16;
          // Once there is enough compression on one side, hold the aperture and
          // move the accepted wrist just far enough to seat the other lining.
          // Equalising the pressures can run a rigid distal shell into the steel.
          const netGapM = index.gap_m + thumb.gap_m;
          const firm = loose === thumb ? index : thumb;
          // On the 18 mm caddy bail one pad can bottom out before the other seats.
          // When the compression covers the opposing air gap, roll the wrist with the
          // existing aperture. Pickup still requires both linings to touch the same bar.
          // At full reach the sink bar can sit between a compressed index pad and a free thumb.
          // Use the available compression to seat the other pad at the measured wrist angle.
          const atExtension = retrieve && netGapM < 0 && cad.workJointMargins(r.id)?.joints.some(
            j => j.name.endsWith(".elbow") && j.side === "low" && j.marginRad < .002);
          // Between the 6 mm placement resolution and the 8 mm pickup
          // limit, the hip has little room to turn. Ease the jaws together
          // as at the cold shelf so the first pad can't push the feet out.
          const edgePickup = plantedReach && separation > BIPED_PLACEMENT_RESOLUTION_M;
          const slowClose = edgePickup || (atShelf && cargo === "produce") || (dryPantry && cargo === "dry-pasta");
          fineSeat = !!atExtension || slowClose;
          seatPinch = cargo === "side-lemons" || cargo === "side-dressing" || fineSeat
            ? netGapM < 0 : loose.gap_m <= this.contacts.world.skin && netGapM < -2 * preloadM;
          // Slow the last few millimetres of closure. A full-speed finger step
          // can use all the lining travel before the wrist can centre the bar.
          if (slowClose && !seatPinch) gripStep *= .1;
          const lastStep = this.contacts.last?.agents.get(r.id);
          const hardShell = lastStep && lastStep.fraction < 0.05
            ? lastStep.contacts.find(c => !c.compliant && c.a.agent === r.id && c.b.fixture === "vessel:" + cargo)
            : undefined;
          if ((cargo === "side-lemons" || (dryPantry && cargo === "dry-pasta")) && !seatPinch &&
              firm.gap_m < -this.contacts.grasp.give + preloadM &&
              loose.gap_m <= (cargo === "dry-pasta" ? 3 * this.contacts.grasp.give : this.contacts.grasp.give + preloadM)) {
            // One lining has used its travel before the other reaches the bail.
            // Hold the jaw aperture while shifting the wrist halfway between the
            // measured gaps. The finger motors can close once the lining unloads.
            const n = loose.normal;
            const travelM = (loose.gap_m - firm.gap_m) / 2;
            requested = this.at.clone().addScaledVector(new Vector3(n[0], n[2], -n[1]), -travelM);
            seatPinch = true;
          } else if (seatPinch && loose.gap_m <= GRASP_SURFACE_TOLERANCE_M) {
            // Both linings already bear on the same bar. Hold that grasp through the pickup dwell.
            requested = this.at.clone();
            holdWrist = Boolean(atExtension || (reapproach && stage.settleAtCap));
          } else if (seatPinch) {
            const n = loose.normal;
            // At the cooler, pantry or sink the pads can have only a few micrometres of combined
            // compression. Asking for more on the loose side lifts the other pad
            // off the bar, alternating the loaded finger every control tick.
            const preload = fineSeat
              ? Math.min(preloadM / 4, -netGapM / 2) : preloadM;
            const close = Math.max(0, loose.gap_m + preload);
            requested = this.at.clone().addScaledVector(new Vector3(n[0], n[2], -n[1]), -close);
            if (atExtension) holdWrist = true;
            const shell = this.contacts.world.gapsBetween({agent: r.id, link: loose.a.link},
              {agent: cargo, shape: loose.b.shape}, preloadM).find(c => c.a.shape !== loose.a.shape) ??
              (hardShell && (hardShell.a.link === loose.a.link || hardShell.a.link === firm.a.link) ? hardShell : undefined);
            const backing = reapproach && (firm === thumb || stage.settleAtCap) && this.contacts.world.gapsBetween({agent: r.id, link: firm.a.link},
              {agent: cargo, shape: firm.b.shape}, preloadM).find(c => c.a.shape !== firm.a.shape);
            if (backing && backing.normal[0] * n[0] + backing.normal[1] * n[1] + backing.normal[2] * n[2] < 0) {
              // With the shell behind the compressed pad, closing the air
              // gap moves the shell away from the steel. Preserve the
              // measured wrist angle instead of rolling back into the bar.
              holdWrist = true;
            } else if (shell) {
              // Only a wrist rotation can seat the curved lining once the adjacent rigid
              // finger shell reaches the bar. Keep the opposite pad pressed while it rolls.
              seatContacts = [{contact: shell, travelM: Math.max(0, preloadM / 4 - shell.gap_m)},
                {contact: firm, travelM: Math.min(preloadM / 4, Math.max(0, -firm.gap_m - preloadM))},
                {contact: loose, travelM: -close}];
            }
          } else if (hardShell && hardShell.a.link?.includes(".hand.") &&
              (stage.shellRolls ?? 0) < 8) {
            // A rigid finger shell stopped on the steel bar before opposing linings compressed.
            // Roll the accepted wrist about the bar using the measured 3D contact Jacobian so the
            // hard shell separates while its curved lining turns toward the bar.
            const same = hardShell.a.link.includes(".thumb.") ? thumb : index;
            const other = same === index ? thumb : index;
            stage.shellRolls = (stage.shellRolls ?? 0) + 1;
            seatContacts = [
              {contact: hardShell, travelM: Math.max(0, 0.002 - hardShell.gap_m)},
              {contact: other, travelM: Math.min(preloadM / 4, Math.max(-0.0005, -(other.gap_m + preloadM)))},
              {contact: same, travelM: -Math.min(0.002, Math.max(0.0005, same.gap_m))},
            ];
            requested = this.at.clone();
          } else {
            const across = new Vector3(index.normal[0] - thumb.normal[0], index.normal[2] - thumb.normal[2],
              thumb.normal[1] - index.normal[1]);
            requested = requested.clone().addScaledVector(across, (thumb.gap_m - index.gap_m) / across.lengthSq());
          }
          if (holdWrist) {
            // The gaps belong to the accepted pose. After recentering,
            // follow the bar through the remaining knee motion instead
            // of driving the seated pads back to the old rinse attitude.
            liftAttitude = this.toolAttitude.clone();
            const base = this.contacts.world.committedPose(r.id)?.root;
            if (base && r.joints.world_root) requested.y += base.p[2] - r.joints.world_root[2];
          }
        }
      }
      const dryMove = (dryPantry || dryRange || hotelLift || lowBoard)
        ? this.contacts.last?.agents.get(r.id) : undefined;
      const carrySelfContacts = dryMove && dryMove.fraction < 0.95
        ? dryMove.contacts.filter(c => !c.compliant && c.a.agent === r.id && c.b.agent === r.id)
        : undefined;
      cad.setWorkTarget(r.id, requested, opening, gripStep, pitch,
        { attitude: liftAttitude ?? gentleSeat ?? (!seatPinch ? dryPantryAttitude : undefined),
          precision: seatPinch ? "carry" : precision, seatContacts,
          selfContacts: carrySelfContacts?.length ? carrySelfContacts : undefined,
          positionToleranceM: seatPinch && fineSeat ? GRASP_SURFACE_TOLERANCE_M :
            (plantedReach && returning && stage && stage.step >= 5) ||
            seatPinch || lowBoard || Boolean(gentleSeat) || (wash && r.joints.world_root && stage && stage.step >= 2)
            ? this.contacts.grasp.give / 64 : undefined,
          returnToGait: r.archetype_id === "g1" || r.archetype_id === "optimus",
          chestTurn: loweringToSink ? this.sinkChestTurn(r.id, Boolean(r.joints.world_root))?.next : undefined });
    }
    // The loop above writes the CAD tree only through `setWorkTarget` and `levelWorkLoad`, and each ends with the
    // robot's `rigidInstances.update()`, which recomputes its whole link tree. That update returns early on a robot
    // without batched parts: bring such a robot's tree up to date here.
    for (const vis of cad.visuals.values()) {
      if (!vis.rigidInstances.groups.length && !vis.rigidInstances.articulated.length) vis.container.updateMatrixWorld(true);
    }
    return true;
  }
  private g1ValvePlan(a: MealAssignment, cad: KitchenCadFleet) {
    return a.id === "water"
      ? this.props.pastaFiller.robotPlan(a.worker, this.stations.pasta, cad, minestroneIngredients.pastaWaterKg)
      : this.props.soupAdditions.robotValvePlan(this.batch!, a, cad);
  }
  private toolPlan(batch: KitchenMealService, assignment: MealAssignment, preset?: StaffFrame["preset"]) {
    return this.props.tools.plan(batch, assignment) ?? this.props.soupPassPlan(batch, assignment) ??
      this.props.pastaPour.plan(batch, assignment) ?? this.props.pastaDrain.plan(batch, assignment) ??
      this.props.soupAdditions.plan(batch, assignment, preset) ??
      this.props.soupTransfer.plan(batch, assignment, preset) ??
      this.props.broccoliFinish.plan(batch, assignment, preset) ??
      this.props.stirring.plan(batch, assignment, preset);
  }
  private accept(a: FleetPacket, b: FleetPacket) {
    const cad = this.options.cadFleet, prior = new Map<string, WorkGripSnapshot | undefined>();
    const intent = new Map<string, string>();
    const valveRobot = a.robots.find((r) =>
      r.archetype_id === "g1" && this.batch!.assignments.get(r.id)?.id === "soup-water"
    );
    this.props.soupAdditions.prepareRobotValve(valveRobot && this.batch!.assignments.get(valveRobot.id), cad);
    for (const [worker, job] of this.batch!.assignments) {
      // Only rubber pad contact with the moving valve face can admit this stroke.
      if (worker === valveRobot?.id) continue;
      const cargo = this.batch!.cargo(job.id);
      const tool = this.toolPlan(this.batch!, job);
      const fixedControl = fixedControlFor(job.id);
      if (tool) intent.set(worker, tool.toolId);
      else if (cargo) intent.set(worker, cargo);
      else if (fixedControl) intent.set(worker, fixedControl);
    }
    for (const [id, release] of this.releasing) {
      if (release.target && (!release.unheld || (release.unopposedPad && !release.exit))) {
        // The same steel caddy now holds the squeezed dressing on the sink.
        const object = release.object === "side-lemons" && this.batch!.side.completed.has("lemon-wash")
          ? "side-dressing"
          : release.object;
        intent.set(id, object);
      }
    }
    const doorAt: Partial<Record<MealAssignment["station"], string>> = {
      cooler: "walkin_door",
      freezer: "freezer_door",
      combi: "combi_door",
      warmer: "warmer_door",
    };
    const openDoors = [...this.batch!.assignments.values()].flatMap((job) => {
      const door = doorAt[job.station];
      if (!door) return [];
      if (job.station === "combi") {
        const worker = this.lastPanel.find(w => w.id === job.worker), [x, y] = this.stations.combi.approach;
        // A cook dressing the caddy at the sink cannot hold the oven open across the room.
        if (!worker || Math.hypot(worker.position[0] - x, worker.position[1] - y) >= 1.70) return [];
      }
      return [door];
    });
    for (const release of this.releasing.values()) {
      if (release.clearOfStation) continue;
      // The cook still occupies the doorway while retracting from the seated pan.
      const door = doorAt[release.station];
      if (door) openDoors.push(door);
    }
    for (const [id, withdraw] of this.withdrawals) {
      const door = doorAt[withdraw.source], worker = this.lastPanel.find((w) => w.id === id);
      if (
        door && worker &&
        Math.hypot(worker.position[0] - withdraw.stance[0], worker.position[1] - withdraw.stance[1]) < 1.70
      ) openDoors.push(door);
    }
    this.contacts.setCuttingPair(this.props.cutContact(this.batch!));
    this.produceCarryRefusedThisTick = false;
    this.latestStaffProposals = this.pending;
    const accepted = this.contacts.resolve(
      cad,
      a,
      b,
      this.pending,
      (p, advance) => {
        const current = this.pose(p, advance);
        // Saving a grip only reads its joint angles: the CAD matrices stay current.
        if (!advance && p === a) { for (const r of a.robots) prior.set(r.id, cad.saveWorkGrip(r.id)); }
        return current;
      },
      this.props.physical(this.batch!, this.pending),
      intent,
      this.stepSeconds,
      openDoors,
      (id, holder, grip, timeScale) => {
        if (id !== "produce") return null;
        const worker = this.lastPanel.find((w) => w.id === holder);
        if (!worker) return null;
        const assignment = this.batch!.assignments.get(holder);
        if (atSoupPot(assignment)) {
          const wrench = worker.role === "cook" ? this.produceWrenchContext(holder, false) : undefined;
          const contact = { world: this.contacts.world, carrier: "produce", holder, baseShape: this.props.produceBaseShape, wrench };
          const pourMotion = this.props.vegetablePour.motion(grip, worker.role, this.stepSeconds * timeScale, holder, contact);
          if (pourMotion) return pourMotion;
        }
        if (worker.role === "cook" && isBilateralProduce(assignment)) {
          const proposal = this.latestStaffProposals.find(p => p.staff_id === holder);
          if (!proposal) return null;
          const proposed = this.props.produceCarry.motion(proposal);
          if (timeScale < 1 - 1e-9) {
            // CCD refit bisection shortens a step along the same already-gated trajectory;
            // dividing a truncated displacement by the full tick duration fabricates a false
            // stopping deceleration against an external contact. Preserve the full-tick gate.
            return this.produceCarryRefusedThisTick ? { from: proposed.from, to: proposed.from } : proposed;
          }
          const input = this.produceFreeCarryInput(holder, assignment);
          if (!input) {
            this.produceCarryRefusedThisTick = true;
            return { from: proposed.from, to: proposed.from };
          }
          const gated = this.props.produceCarry.gateMotion(proposed, this.stepSeconds, input);
          this.produceCarryRefusedThisTick = gated.refused;
          return gated.motion;
        }
        return null;
      },
      {pose: (id, f) => this.crew.previewFraction(id, this.pending.find(p => p.staff_id === id)?.dt_s === 0 ? 0 : f),
       physical: people => { this.latestStaffProposals = people; return this.props.physical(this.batch!, people); },
       priorWork: prior,
       withdrawing: id => {
         const release = this.releasing.get(id);
         return Boolean(release?.unheld && release.target);
       },
       waitingForPeer: id => {
         const plan = this.traffic?.current(id);
         if (plan?.state !== "hold" || !this.traffic?.waitingForSeparation(id)) return;
         const robot = a.robots.find(r => r.id === id);
         if (robot?.payload || !this.batch!.assignments.has(id) && !this.releasing.has(id)) return plan.waitFor ?? undefined;
       },
       workArm: id => this.batch!.assignments.has(id) || this.releasing.has(id)},
    );
    for (const [id, checkpoint] of prior) cad.restoreWorkGrip(id, checkpoint, accepted.get(id) ?? 0);
    for (const r of b.robots) {
      if (r.archetype_id === "quad-arm") {
        this.options.controller.setWorkArmCommand(
          r.id,
          this.batch!.assignments.has(r.id) || this.releasing.has(r.id)
            ? cad.readWorkArmCommand(r.id)
            : undefined,
        );
      }
      // A world biped/quadruped braking from f = 0 can finish its stride a few cm past its
      // contact-accepted pose. When later commanded to retreat along a separating normal,
      // the sweep from accepted -> world + step still crosses the blocker; let the world
      // chassis translate purely back toward its accepted pose until it clears naturally.
      let unwind: [number, number] | undefined;
      const before = a.robots.find(p => p.id === r.id);
      const frac = accepted.get(r.id) ?? 1;
      const committed = before?.joints.physics === "frankensim-world" && frac < 0.02
        ? this.contacts.world.committedPose(r.id)?.root
        : undefined;
      const move = committed ? this.contacts.last?.agents.get(r.id) : undefined;
      if (before && committed && move) {
        const bodyX = before.pose_blender_m.x + (before.joints.world_root?.[0] ?? 0);
        const bodyY = before.pose_blender_m.y + (before.joints.world_root?.[1] ?? 0);
        const driftX = bodyX - committed.p[0], driftY = bodyY - committed.p[1];
        const driftDist = Math.hypot(driftX, driftY);
        const stepX = r.pose_blender_m.x - before.pose_blender_m.x;
        const stepY = r.pose_blender_m.y - before.pose_blender_m.y;
        const stepDist = Math.hypot(stepX, stepY);
        if (driftDist > 0.001 && stepDist > 1e-5 && stepX * driftX + stepY * driftY < 0) {
          const stepUx = stepX / stepDist, stepUy = stepY / stepDist;
          const toX = committed.p[0] + 0.02 * stepUx - bodyX;
          const toY = committed.p[1] + 0.02 * stepUy - bodyY;
          const toDist = Math.hypot(toX, toY);
          const dirX = toDist > 1e-6 ? toX / toDist : stepUx;
          const dirY = toDist > 1e-6 ? toY / toDist : stepUy;
          let externalCount = 0, coastedIntoBlocker = false, selfBlocked = false, allSeparate = dirX * stepUx + dirY * stepUy > 0;
          for (const c of move.contacts) {
            if (c.compliant || c.toi >= 1) continue;
            const selfA = c.a.agent === r.id || Boolean(c.a.agent && Object.hasOwn(move.carried, c.a.agent));
            const selfB = c.b.agent === r.id || Boolean(c.b.agent && Object.hasOwn(move.carried, c.b.agent));
            if (selfA && selfB) { selfBlocked = true; break; }
            if (!selfA && !selfB) continue;
            externalCount++;
            const s = selfA ? 1 : -1;
            const nx = s * c.normal[0], ny = s * c.normal[1], nLen = Math.hypot(nx, ny);
            if (nLen < 1e-4) { allSeparate = false; break; }
            const ax = nx / nLen, ay = ny / nLen;
            if (driftX * ax + driftY * ay < -1e-4) coastedIntoBlocker = true;
            if (stepUx * ax + stepUy * ay <= 0.1 || dirX * ax + dirY * ay <= 0.1) { allSeparate = false; break; }
          }
          if (!selfBlocked && externalCount > 0 && coastedIntoBlocker && allSeparate &&
              this.walkMap.clear([bodyX, bodyY], [committed.p[0], committed.p[1]])) {
            const speed = Math.min(0.18, Math.max(0.08, stepDist / Math.max(this.stepSeconds, 1e-3)));
            const vxW = dirX * speed, vyW = dirY * speed;
            const yaw = before.pose_blender_m.yaw, c = Math.cos(yaw), sn = Math.sin(yaw);
            unwind = [c * vxW + sn * vyW, -sn * vxW + c * vyW];
          }
        }
      }
      this.options.controller.setWorldCoastUnwind(r.id, unwind);
    }
    for (const agent of this.contacts.last!.agents.values()) {
      for (const [id, pose] of Object.entries(agent.carried)) {
        this.props.accept(id, pose);
        if (id === "soup-pan") this.props.advanceSoupCarry(this.batch!, agent.id, this.stepSeconds);
      }
    }
    this.props.soupTransfer.setKettleSupport(
      this.contacts.supportsResting("stockpot-soup", this.stations.soup.fixture),
    );
    if (this.contacts.last?.contacts.length) this.contactTicks++;
    for (const proposal of this.pending) {
      const r = this.contacts.last!.agents.get(proposal.staff_id);
      const fraction = r?.fraction ?? 0;
      this.crew.commitFraction(proposal.staff_id, proposal.dt_s === 0 ? 0 : fraction);
    }
    this.pending = [];
    return accepted;
  }
  afterStep(packet: FleetPacket) {
    if (!this.batch) return;
    this.people = this.crew.frames();
    const cook = this.props.tools.cutting &&
      this.people.find((person) =>
        person.phase === "working" && person.gesture === "chop" &&
        this.batch!.assignments.get(person.staff_id)?.id === "knife"
      );
    if (this.cuttingWorker && this.cuttingWorker !== (cook && cook.staff_id)) this.batch.cutting.endStroke();
    this.cuttingWorker = cook ? cook.staff_id : undefined;
    if (cook) {
      const knife = this.props.knife;
      this.batch.cutting.observe(
        cook.time_s,
        knife.socketWorld("blade_belly", this.blade.belly),
        knife.socketWorld("blade_heel", this.blade.heel),
        knife.socketWorld("blade_tip", this.blade.tip),
        this.contacts.bladeTouch(cook.staff_id)?.gap_m ?? null,
      );
    }
    const cad = this.options.cadFleet;
    this.pose(packet, false);
    const carrier = this.batch.lots.produce.holder;
    // Keep the proven opposition in the tray's frame, so turning the pan on the
    // sink does not change how these same two fingers meet its round bar.
    if (!this.producePinch && carrier && this.batch.lots.produce.at === "cooler" &&
        cad.visuals.get(carrier)?.archetypeId === "optimus" && this.contacts.grasp.opposedPinch(carrier, "produce", cad)) {
      const hand = cad.saveWorkGrip(carrier)?.hand, wrist = new Quaternion(), tray = this.props.cargo.get("produce");
      if (hand !== undefined && tray && cad.readToolFrame(carrier, this.at, wrist)) {
        const inTray = tray.getWorldQuaternion(new Quaternion()).invert().multiply(wrist);
        this.producePinch = {worker: carrier, hand, inTray};
      }
    }
    const pouringWorker = carrier && atSoupPot(this.batch.assignments.get(carrier)) && this.palm(carrier, this.at)
      ? this.lastPanel.find(w => w.id === carrier) : undefined;
    if (pouringWorker) {
      const wrench = pouringWorker.role === "cook" ? this.produceWrenchContext(pouringWorker.id, false) : undefined;
      const transfer = this.props.vegetablePour.observe(
        this.stepSeconds, this.batch.vegetableLoadKg, pouringWorker.role, this.at,
        {world:this.contacts.world,carrier:"produce",holder:pouringWorker.id,baseShape:this.props.produceBaseShape,wrench},
      );
      this.vegetableTransfer = { ...transfer, phase: this.props.vegetablePour.plan(pouringWorker.role).phase };
      this.batch.receiveVegetables(pouringWorker.id, transfer.receivedKg, transfer.spilledTotalKg);
    } else this.props.vegetablePour.releaseGrip();
    // Audit unconstrained free bilateral carry separately from the explicitly supported rack pour.
    const freeCarryAssignment = carrier ? this.batch.assignments.get(carrier) : undefined;
    const onSupportedRack = Boolean(pouringWorker && this.vegetableTransfer &&
      !["approach", "seat"].includes(this.vegetableTransfer.phase));
    if (carrier && isBilateralProduce(freeCarryAssignment) && !onSupportedRack &&
        this.people.some(p => p.staff_id === carrier)) {
      const tray = this.props.cargo.get("produce");
      const input = this.produceFreeCarryInput(carrier, freeCarryAssignment);
      if (tray && input) {
        const acceptedPose = kitchenLocalPoseFromThreeMatrix(tray.matrixWorld);
        // When seat descent contacts the tipping rest (gap <= 2 mm), include the actual measured
        // unilateral rack supports so the steel rack — not mid-air finger pinch — absorbs touchdown deceleration.
        const rackSupports = pouringWorker && this.vegetableTransfer?.phase === "seat" && !this.produceCarryRefusedThisTick
          ? this.props.vegetablePour.rackSupportsAt(
              { world: this.contacts.world, carrier: "produce", baseShape: this.props.produceBaseShape },
              acceptedPose,
            )
          : undefined;
        this.props.produceCarry.observeAccepted(
          acceptedPose,
          this.stepSeconds,
          rackSupports && (rackSupports.roller.length || rackSupports.rear.length)
            ? { ...input, rackSupports }
            : input,
          this.produceCarryRefusedThisTick,
        );
      }
    } else {
      this.props.produceCarry.clearKinematics();
    }
    this.produceCarryRefusedThisTick = false;
    const setDown = (id: string) => {
      const b = this.batch!, a = b.assignments.get(id);
      if (a?.phase !== "deliver" || this.withdrawals.get(id)?.cleared !== true) return false;
      const cargo = b.cargo(a.id);
      if (atSoupPot(a)) {
        return this.vegetableTransfer?.complete === true &&
          this.contacts.supportsPlacement("produce", id, "vessel:soup-tipping-rest");
      }
      return Boolean(
        cargo && b.lots[cargo].holder === id && this.props.nearSeat(b, a) &&
          this.contacts.supportsPlacement(cargo, id, this.stations[a.station].fixture,
            cargo==="produce"&&a.station==="board" ? 0.0001 : undefined),
      );
    };
    for (const w of packet.robots) {
      if (this.releasing.get(w.id)?.target) {
        this.ready.set(w.id, false);
        continue;
      }
      const withdrawing = this.withdrawals.get(w.id);
      if (withdrawing && !withdrawing.cleared) {
        this.ready.set(w.id, false);
        continue;
      }
      const target = this.claimedTarget.get(w.id),
        via = this.intermediate.get(w.id),
        stage = this.handStages.get(w.id);
      const a = this.batch.assignments.get(w.id);
      if (a?.id === "water" && w.archetype_id === "mobile-manipulator") {
        const filler = this.props.pastaFiller, read = filler.snapshot();
        const clear = read.receivedKg >= minestroneIngredients.pastaWaterKg - 1e-8 && !read.valveTravelM &&
          !read.airborneKg && filler.mobileClear(w.joints.arm_joints_rad ?? []) &&
          !this.contacts.world.gapsBetween({agent:w.id},{agent:"pasta-filler"}, .015).length;
        const wet = read.drawnKg - read.spilledKg < minestroneIngredients.pastaWaterKg - 1e-8 &&
          filler.robotTouch(w.id, cad, this.contacts.grasp.pastaPalmContact(w.id));
        this.ready.set(w.id, Boolean(clear || wet));
        continue;
      }
      if (a?.id === "water" && w.archetype_id === "g1") {
        const filler = this.props.pastaFiller, dose = minestroneIngredients.pastaWaterKg;
        filler.observeApproach(w.id, this.stations.pasta, cad, dose);
        const read = filler.snapshot(), received = read.receivedKg >= dose - 1e-8;
        const clear = received && !read.valveTravelM && !read.airborneKg &&
          !this.contacts.world.gapsBetween({agent: w.id}, {agent: "pasta-filler"}, .015).length;
        const wet = read.drawnKg - read.spilledKg < dose - 1e-8 &&
          filler.robotTouch(w.id, cad, this.contacts.grasp.pastaPalmContact(w.id));
        this.ready.set(w.id, Boolean(wet || clear));
        if (clear && !this.releasing.has(w.id)) {
          const {x, y, yaw} = w.pose_blender_m;
          this.releasing.set(w.id, {job: a.id, station: a.station, object: "pasta-filler", unheld: true, stance: [x, y], yaw});
        }
        continue;
      }
      if (a?.id === "soup-water" && w.archetype_id === "g1") {
        const dose = this.props.soupAdditions.observeRobotWater(this.batch, a, cad, this.stepSeconds,
          w.joints.world_settled);
        const accepted = dose &&
          this.batch.receiveSoupAddition(w.id, dose.received, dose.spilled, dose.complete);
        this.ready.set(w.id, Boolean(accepted && dose?.complete));
        if (accepted && dose?.complete && !this.releasing.has(w.id)) {
          const { x, y, yaw } = w.pose_blender_m;
          this.releasing.set(w.id, {
            job: a.id, station: a.station, object: "soup-addition-water-valve",
            unheld: true, stance: [x, y], yaw,
          });
        }
        continue;
      }
      // The feet can slip between issuing the reach and sampling the
      // accepted wrist. Resume at this waypoint once the dock is stable.
      const sinkReturn = w.archetype_id === "optimus" && w.joints.world_root &&
        a?.id === "board" && this.sinkPickup(a);
      const needsAlign = sinkReturn || w.archetype_id === "quad-arm" && a?.phase === "collect" ||
        w.archetype_id === "optimus" && this.coldPickup(a);
      let atPickup = !needsAlign || this.options.controller.isTaskDocked(w.id);
      if (stage?.sinkRetry && stage.step === 3 && w.joints.world_root) {
        // Once the feet drift into the fleet's recentering band during
        // re-entry, wait above the bar for a stable base on this and
        // subsequent descents. A fresh approach restarts the height sample.
        const p = w.pose_blender_m, goal = w.goal_pos_m;
        if (Math.hypot(p.x - goal[0], p.y - goal[1]) > .8 * precisionDockM) stage.settleAtCap = true;
      }
      if (((a?.id === "wash" && stage?.step === 0) || (stage?.settleAtCap && stage.step === 3) ||
          (sinkReturn && this.options.controller.worldPhysics && (stage?.step === 2 || stage?.step === 4)) ||
          (a?.id === "dry" && a.phase === "collect" && stage?.step === 1)) &&
          w.archetype_id === "optimus" && w.joints.world_root) {
        // Keep the open hand on the aisle side until straightening the legs
        // can no longer carry the raised thumb or index finger into the paddle or bar.
        stage.rinseStance = this.options.controller.isTaskDocked(w.id)
          ? observeSinkStance(stage.rinseStance, w.joints.world_root[2], this.stepSeconds) : undefined;
        atPickup = (stage.rinseStance?.stableS ?? 0) >= drainboardSettleS;
      }
      const barAxis = w.archetype_id === "optimus" && a?.id === "produce" && this.coldPickup(a) &&
        a.phase === "collect" && !via ? new Vector3(0, 0, 1).applyQuaternion(
          this.props.cargo.get("produce")!.getWorldQuaternion(new Quaternion())) : undefined;
      // Record the low aisle-side lift even as the knees straighten.
      // Repeating that lift can destabilize the stance. The arm still
      // waits for the dock before advancing toward the rim.
      const aisleLift = sinkReturn && stage?.step === 0;
      if (via && stage && (atPickup || aisleLift) && cad.readToolFrame(w.id, this.at, new Quaternion())) {
        if ((this.sinkPickup(a) || a?.id === "wash" ||
            (a?.id === "produce" && this.coldPickup(a) || a?.id === "dry" && a.phase === "collect" && Boolean(w.joints.world_root)) && stage.step > 0) &&
            w.archetype_id === "optimus") {
          if (this.at.distanceTo(via) < 0.012) stage.step++;
        } else if (target && this.at.distanceTo(target) < 0.04) stage.step = 2;
        else if (this.at.distanceTo(via) < 0.055) stage.step++;
      }
      this.ready.set(
        w.id,
        a?.phase === "deliver" ? ((a.id !== "produce" && a.id !== "dry" && a.id !== "board") || w.archetype_id !== "optimus" || !w.joints.world_root ||
          (this.withdrawals.get(w.id)?.drainboardStance?.stableS ?? 0) >= drainboardSettleS) && setDown(w.id) : Boolean(
          !via && target && (!sinkReturn || atPickup) && (a?.id === "wash" && w.archetype_id === "optimus"
            ? this.options.controller.isTaskDocked(w.id) && this.contacts.grasp.robotRinseContact(w.id)
            : cad.workContactReached(w.id, target, takesRaisedCaddyBail(w.archetype_id, a) ? raisedBailDiameterM : .024,
                undefined, barAxis) && (a?.id !== "wash" || this.options.controller.isTaskDocked(w.id))),
        ),
      );
      if (a && this.ready.get(w.id)) {
        const item = a.phase === "deliver"
          ? this.batch.cargo(a.id)
          : a.id === "wash"
          ? "rinse-sprayer"
          : null;
        if (item) {
          this.releasing.set(w.id, {
            job: a.id,
            station: a.station,
            object: item,
            stance: [w.pose_blender_m.x, w.pose_blender_m.y],
            yaw: w.pose_blender_m.yaw,
            waistPitch: cad.saveWorkGrip(w.id)?.waistPitch,
          });
        }
      }
    }
    for (const f of this.people) {
      if (this.releasing.get(f.staff_id)?.target) {
        this.ready.set(f.staff_id, false);
        continue;
      }
      const withdrawing = this.withdrawals.get(f.staff_id);
      if (withdrawing && !withdrawing.cleared) {
        this.ready.set(f.staff_id, false);
        continue;
      }
      const a = this.batch.assignments.get(f.staff_id), target = this.claimedTarget.get(f.staff_id);
      if (!a || !target) {
        this.ready.delete(f.staff_id);
        continue;
      }
      const hand = f.sockets.pinch_grip_R;
      this.at.set(hand[0], hand[2], -hand[1]);
      const via = this.intermediate.get(f.staff_id), stage = this.handStages.get(f.staff_id);
      // The bean tray clears the neighboring hotel's rolled lip by 17.5 mm at its nominal seat.
      // The caddy has 16 mm of pocket clearance. Before lowering the full soup hotel,
      // both wrists must reach the hover together to keep stock below the low flange.
      const brushEntry = a.id === "board-setup" && f.preset === "p05" && stage?.step === 1;
      const bilateralHeldApproach = a.phase === "deliver" && isBilateralProduce(a) && this.batch.lots.produce.holder === f.staff_id;
      const tolerance = a.phase === "collect" && isCookPinchTray(this.batch.cargo(a.id)) ? .006 : a.id === "wash" || brushEntry ? .012 : a.phase === "deliver" &&
          (a.station === "combi" || a.station === "warmer" || a.id === "broccoli-pass" || a.id === "soup-pass" || a.id === "beans" || bilateralHeldApproach)
        ? 0.008 : 0.065;
      // Keep the container above the pitched steel until its base is over the seat.
      // Lowering during a diagonal approach can catch a corner on the drainboard.
      if (via && stage && this.at.distanceTo(via) < tolerance &&
          (!bilateralHeldApproach || this.props.produceCarry.lastSpeedMps() < 0.05)) {
        const loweringAtSink = a.station === "sink" && a.phase === "deliver" && stage.step === 1 &&
          (a.id === "lemon-wash" || a.id === "produce");
        const alignedOverSink = !loweringAtSink || Math.hypot(this.at.x - via.x, this.at.z - via.z) < .008;
        const left = stage.leftPinch ? f.sockets.pinch_grip_L : f.sockets.grip_L;
        if (alignedOverSink &&
            (!stage.leftApproach || stage.leftApproach.distanceTo(new Vector3(left[0], left[2], -left[1])) < tolerance)) stage.step++;
      }
      const residual = f.audit.task_error_m.right;
      const bilateralCollectReady = !(a.phase === "collect" && isBilateralProduce(a)) || (() => {
        const gl = this.props.cargoCarryLeftGripWorld("produce", new Vector3());
        const lp = f.sockets.pinch_grip_L;
        return Boolean(gl && new Vector3(lp[0], lp[2], -lp[1]).distanceTo(gl) < 0.035);
      })();
      const touching = (f.gesture === "touch"
        ? this.at.distanceTo(target) < 0.035
        : residual !== null && residual < 0.035 && this.at.distanceTo(target) < 0.16) && bilateralCollectReady;
      const pasta = a.id === "pasta-in" && !this.props.pastaPour.complete;
      if (pasta) {
        const transfer = this.props.pastaPour.observe(this.batch, a, f, this.stepSeconds);
        if (transfer) this.batch.receiveMacaroni(f.staff_id, transfer.receivedKg, transfer.spilledTotalKg);
      }
      const supported = (tool: string, holder: string, fixture: string) =>
        this.contacts.supportsPlacement(tool, holder, fixture);
      const addition = this.props.soupAdditions.observe(this.batch, a, f, this.stepSeconds, supported);
      const added = addition &&
        this.batch.receiveSoupAddition(f.staff_id, addition.received, addition.spilled, addition.complete);
      const drain = this.props.pastaDrain.observe(this.batch, a, f, this.stepSeconds);
      const drained = drain && this.batch.receivePastaDrain(f.staff_id, drain) && drain.complete;
      const kettleSupported = this.contacts.supportsResting("stockpot-soup", this.stations.soup.fixture);
      const bilateralKettleGrip = Boolean(this.contacts.grasp.stockpotGrips(f.staff_id));
      const scoop = this.props.soupTransfer.observe(this.batch, a, f, this.stepSeconds, kettleSupported, bilateralKettleGrip);
      const ladled = scoop && this.batch.receiveSoupLadle(f.staff_id, scoop) && scoop.complete;
      const dressing = this.props.broccoliFinish.observe(this.batch, a, f, this.stepSeconds, supported);
      const dressed = dressing && this.batch.side.receiveFinish(dressing) && dressing.complete;
      const fixedControl = fixedControlFor(a.id);
      const toolReady = via || pasta || addition && !addition.complete
        ? false
        : fixedControl
        ? f.phase === "working" && Boolean(this.contacts.grasp.staffControlContact(f.staff_id, fixedControl))
        : a.id === "soup-water"
        ? Boolean(added && addition?.complete)
        : a.id === "drain"
        ? Boolean(drained)
        : a.id === "probe"
        ? Boolean(ladled)
        : a.id === "broccoli-finish"
        ? Boolean(dressed)
        : a.id === "soup-pass" && a.phase === "collect"
        ? f.phase === "working" && this.props.hotPan.atGrip(f)
        : this.props.tools.observe(this.batch, a, f, Boolean(this.contacts.bladeTouch(f.staff_id)), supported) ??
          this.props.stirring.observe(this.batch, a, f);
      this.ready.set(
        f.staff_id,
        a.phase === "deliver" ? setDown(f.staff_id) : (toolReady ?? (f.phase === "working" && touching)),
      );
      if (this.ready.get(f.staff_id)) {
        const item = a.phase === "deliver"
          ? this.batch.cargo(a.id)
          : fixedControl
          ? fixedControl
          // Back straight off the range before turning from the pot filler so no cook's
          // relaxing fingers clip the stock tray at 30 Hz or 32 Hz.
          : a.id === "soup-water"
          ? "soup-addition-water-valve"
          : a.id === "drain"
          ? "pasta-oil-bottle"
          : a.id === "probe" && scoop && scoop.tippedKg > 0
          ? "stockpot-soup"
          : a.id === "knife"
          ? "prep-knife"
          : (a.id === "serve" || a.id === "broccoli-serve") && this.passAisles?.backFromRack([f.root.x, f.root.y])
          ? "service-ladle"
          : a.id === "pasta-in" || a.id === "broth" || a.id === "beans-in"
          ? this.props.stirring.plan(this.batch, a)?.toolId
          : null;
        if (item) {
          this.releasing.set(f.staff_id, {
            job: a.id,
            station: a.station,
            object: item,
            unheld: a.id === "soup-water" || a.id === "probe" || item === "service-ladle",
            stance: [f.root.x, f.root.y],
            yaw: f.root.yaw,
          });
        }
      }
    }
  }
  syncVisuals() {
    if (!this.batch) return;
    this.staff?.sync(this.people);
    this.props.update(this.batch);
    this.panel?.update(
      this.batch,
      this.lastPanel,
      this.canAdvanceHeat(),
      this.contacts.last?.contacts.length ?? 0,
      false,
      this.contacts.grasp.last,
      this.options.controller.focal_robot,
    );
  }
  private canAdvanceHeat() {
    const cabinets = this.contacts.applianceHeat();
    return Boolean(
      this.batch && !this.options.clockHeld?.() && !this.batch.finished && !this.batch.assignments.size &&
        (this.batch.menu === "minestrone" || cabinets.steamOn && cabinets.holdingOn) &&
        !this.batch.prepHandoffDue && !this.releasing.size && [...this.manualDispatches].every(id => this.options.controller.isTaskDocked(id)) &&
        this.people.every((f) => f.speed_m_s < 0.02) &&
        this.options.controller.robots.every((r) => Math.hypot(...r.linear_vel_mps) < 0.02),
    );
  }
  /** Advance only unattended cooking while all workers and robots are parked. Stop at the next actionable job. */
  advanceCooking() {
    if (!this.canAdvanceHeat() || !this.batch) return 0;
    const before = this.batch.elapsedS, packet = this.options.controller.snapshot(), workers = this.workers(packet);
    const cabinets = this.contacts.applianceHeat();
    for (let i = 0; i < 900 && !this.batch.assignments.size && !this.batch.finished; i++) {
      this.batch.advance(1, workers, "measured", [], cabinets, undefined, undefined, packet.robots.length);
    }
    const change = this.batch.elapsedS - before;
    this.heatOnlyS += change;
    this.panel?.update(
      this.batch,
      workers,
      this.canAdvanceHeat(),
      this.contacts.last?.contacts.length ?? 0,
      true,
      this.contacts.grasp.last,
      this.options.controller.focal_robot,
    );
    return change;
  }
  soupCarryGripErrorM(worker: string) {
    const person = this.people.find(frame => frame.staff_id === worker);
    return person && this.props.hotPan.gripErrorM(person.sockets);
  }
  equipmentState() {
    const batch = this.batch;
    return batch?.appliances?.snapshot(batch) ?? null;
  }
  /** Static gravity load of the carried produce about the actual index and thumb witnesses, in kitchen axes. */
  trayGripFor(worker: string) {
    const batch = this.batch, cad = this.options.cadFleet;
    if (!batch || batch.lots.produce.holder !== worker || cad.visuals.get(worker)?.archetypeId !== "optimus" ||
        !this.contacts.last?.agents.get(worker)?.carried.produce) return null;
    const load = this.props.loadFor(batch, worker);
    if (!load) return null;
    const weightN = 9.80665 * load.kg, side = cad.saveWorkGrip(worker)?.hand === 1 ? "left" : "right";
    const pads = this.contacts.grasp.pinchWitnesses(worker, "produce", cad, 0.008);
    const reading = {worker, side, massKg: load.kg, weightN, indexGapM: pads?.index.gap_m ?? null,
      thumbGapM: pads?.thumb.gap_m ?? null};
    if (!pads || Math.max(pads.index.gap_m, pads.thumb.gap_m) > GRASP_SURFACE_TOLERANCE_M) {
      return {...reading, gravityMomentNm: null, twistNm: null};
    }
    const a = pads.index.point, b = pads.thumb.point;
    const [x, y] = kitchenFromThree(load.centre.x, load.centre.y, load.centre.z);
    const tx = -weightN * (y - (a[1] + b[1]) / 2), ty = weightN * (x - (a[0] + b[0]) / 2);
    const dx = b[0] - a[0], dy = b[1] - a[1], dz = b[2] - a[2];
    const span = Math.hypot(dx, dy, dz);
    return {...reading, gravityMomentNm: Math.hypot(tx, ty),
      twistNm: span > 0 ? Math.abs(tx * dx + ty * dy) / span : null};
  }
  snapshot() {
    if (!this.batch) return null;
    const b = this.batch;
    // The batch logs a deposit before the carrier has withdrawn. Recheck
    // the unheld load's actual support after the release motion finishes.
    const resting = (cargo: "produce" | "soup-pan" | "pasta-pan", station: "board" | "pass") => {
      const lot = b.lots[cargo];
      return lot.at === station && lot.holder === null &&
        ![...this.releasing.values()].some(r => r.object === cargo) &&
        this.contacts.supportsResting(cargo, this.stations[station].fixture);
    };
    return {
      mode: b.mode,
      menu: b.menu,
      manualDispatches: [...this.manualDispatches],
      startAt: b.startAt,
      elapsedS: b.elapsedS,
      prepClockOut: b.prepClockOut,
      heatOnlyS: this.heatOnlyS,
      completed: b.history.map((entry) => entry.id),
      boardTrayClear: b.completed.has("board") && resting("produce", "board"),
      passPanClear: {
        soup: b.completed.has("soup-pass") && !b.soupHeldAtPass && resting("soup-pan", "pass"),
        pasta: b.completed.has("pasta-pass") && resting("pasta-pan", "pass"),
      },
      finished: b.finished,
      graspContacts: [...this.contacts.grasp.audit.values()],
      trayGrip: this.trayGripFor(this.options.controller.focal_robot),
      traffic: this.traffic?.snapshot(),
      releases: [...this.releasing.entries()].map(([id, r]) => ({
        id,
        object: r.object,
        exit: r.exit,
        target: r.target?.toArray(),
        hand: r.target && this.palm(id, this.at) ? this.at.toArray() : undefined,
        fingerTarget: r.clearFinger?.toArray(),
        accepted: this.contacts.last?.agents.get(id)?.fraction,
        contacts: this.contacts.last?.agents.get(id)?.contacts.slice(0, 4),
      })),
      people: this.people.map((f) => ({
        id: f.staff_id,
        preset: f.preset,
        phase: f.phase,
        root: f.root,
        volumes: f.volumes.length,
      })),
      assignments: [...b.assignments.values()].map((a) => {
        const goal = this.docks.get(a.worker) ?? this.stations[a.station].approach,
          worker = this.lastPanel.find((w) => w.id === a.worker);
        const target = this.claimedTarget.get(a.worker),
          hand = new Vector3(),
          person = this.people.find((p) => p.staff_id === a.worker);
        let errorM: number | null = null;
        if (target) {
          if (person) {
            const h = person.sockets.pinch_grip_R;
            errorM = hand.set(h[0], h[2], -h[1]).distanceTo(target);
          } else if (this.options.cadFleet.readToolFrame(a.worker, hand, new Quaternion())) {
            errorM = hand.distanceTo(target);
          }
        }
        const motion = this.contacts.last?.agents.get(a.worker);
        const blocked = motion?.contacts.find((c) => !c.penetrating) ?? motion?.contacts[0];
        const cargo = b.cargo(a.id);
        const jointMargins = !person ? this.options.cadFleet.workJointMargins(a.worker) : null;
        const pads = !person && cargo
          ? this.contacts.grasp.pinchWitnesses(a.worker, cargo, this.options.cadFleet, 0.05)
          : null;
        return {
          ...a,
          handReady: this.ready.get(a.worker) === true,
          gripErrorM: errorM,
          cargoMotion: cargo ? this.contacts.cargoMotion(cargo) : undefined,
          accepted: motion?.fraction,
          blocking: blocked
            ? [blocked.a.link, blocked.b.agent ?? blocked.b.fixture, blocked.b.node ?? blocked.b.link]
            : null,
          goal,
          target: target?.toArray(),
          hand: errorM === null ? null : hand.toArray(),
          ...(jointMargins ? { selectedHand: jointMargins.hand, jointMargins } : {}),
          ...(pads ? {
            pinchPads: {
              opposed: this.contacts.grasp.opposedPinch(a.worker, cargo!, this.options.cadFleet),
              indexLink: pads.index.a.link,
              thumbLink: pads.thumb.a.link,
              handleShape: pads.index.b.shape,
              indexGapM: pads.index.gap_m,
              thumbGapM: pads.thumb.gap_m,
            },
          } : {}),
          approachStage: this.handStages.get(a.worker)?.step,
          withdraw: this.withdrawals.get(a.worker)?.index,
          via: this.intermediate.get(a.worker)?.toArray(),
          goalDistanceM: worker
            ? Math.hypot(worker.position[0] - goal[0], worker.position[1] - goal[1])
            : null,
        };
      }),
      lots: b.lots,
      dishes: b.dishes,
      portions: {
        soup: b.portionsServed("soup"),
        pasta: b.portionsServed("pasta"),
        broccoli: b.portionsServed("broccoli"),
      },
      heatJ: b.heatJ,
      spilledSoupHeatJ: b.spilledSoupHeatJ,
      carriedSoupSpilledKg: b.carriedSoupSpilledKg,
      servingSoup: b.soupAtPass,
      servingPasta: b.pastaAtPass,
      passHeatJ: b.soup.passHeatJ + b.pasta.passHeatJ + b.side.passHeatJ,
      temperaturesC: { soup: b.soup.temperatureC, pasta: b.pasta.temperatureC },
      cabinets: this.contacts.applianceHeat(),
      appliances: this.equipmentState(),
      lab: this.lab,
      side: b.menu === "soup-and-broccoli"
        ? {
          stage: b.side.stage,
          temperatureC: b.side.temperatureC,
          steamSeconds: b.side.steamSeconds,
          steamHeatJ: b.side.steamHeatJ,
          served: b.side.dishes,
          drainedKg: b.side.drainedKg,
          rindKg: b.side.rindKg,
        }
        : null,
      contacts: this.contacts.last?.contacts.slice(0, 12) ?? [],
      contactStats: this.contacts.last?.stats ?? null,
      contactTicks: this.contactTicks,
      cutting: this.people.map((f) => this.contacts.bladeTouch(f.staff_id)).find(Boolean) ?? null,
      carrotCuts: b.cutting.snapshot(),
      vegetableTransfer: this.vegetableTransfer ?? null,
      produceCarryWrench: this.props.produceCarry.snapshot(),
      pastaTransfer: this.props.pastaPour.snapshot(),
      pastaFill: this.props.pastaFiller.snapshot(),
      pastaDrain: this.props.pastaDrain.snapshot(),
      soupTransfer: this.props.soupTransfer.snapshot(),
      soupAdditions: this.props.soupAdditions.snapshot(),
      broccoliFinish: this.props.broccoliFinish.snapshot(),
      stoveTools: this.props.stirring.snapshot(),
      humanWorkS: b.humanWorkS,
      robotWorkS: b.robotWorkS,
      humanOnShiftS: b.humanOnShiftS,
      robotOnShiftS: b.robotOnShiftS,
      history: b.history,
      pickupHandoffs: b.pickupHandoffs,
      takeovers: b.takeovers,
      down: [...b.down],
    };
  }
  get running() {
    return this.batch !== null;
  }
  isManuallyDispatched(id: string) {
    return this.manualDispatches.has(id);
  }
  /** A new robot waits at its clear spawn until dispatch or a recipe job gives it a destination. */
  addStandbyRobot(archetype: string) {
    const ctrl = this.options.controller;
    const id = ctrl.addRobot(archetype);
    ctrl.setTaskPath(id, [], "Service staging");
    if (archetype === "mobile-manipulator" || workToolForArchetype(archetype)) {
      const spawn = ctrl.robots.find(r => r.id === id)!.pose.t;
      this.waiting.set(id, [spawn[0], spawn[1]]);
    }
    return id;
  }
  /** Hold a robot at the operator's destination, including observers without a meal tool. */
  dispatchRobot(id: string, destination: string | Vec3): boolean {
    if (!this.batch) return false;
    const ctrl = this.options.controller;
    const robot = ctrl.robots.find(r => r.id === id);
    if (!robot) throw new Error(`Unknown robot · ${id}`);
    const worker = this.workers(ctrl.snapshot(), true).find(w => w.id === id && w.role !== "cook");
    this.assertRobotCanChange(id);
    if (this.releasing.has(id)) throw new Error("Wait for the robot to clear its last handoff before dispatching it");
    const point = typeof destination === "string"
      ? ctrl.map.waypoints.find(w => w.node === destination)?.pos_m
      : destination;
    if (!point || point.length !== 3 || !point.every(Number.isFinite)) {
      throw new Error("Select a valid destination for this robot");
    }
    const goal: FloorPoint = [point[0], point[1]];
    if (goal[0] < 0.45 || goal[0] > ctrl.map.room_width_m - 0.45 ||
        goal[1] < 0.45 || goal[1] > ctrl.map.room_depth_m - 0.45) {
      throw new Error("Choose a destination inside the kitchen floor");
    }
    const walkingWorker = worker && worker.role !== "mobile-arm" ? worker : undefined;
    const route = walkingWorker ? this.path(walkingWorker.position, goal, walkingWorker) :
      observationStationRoute(ctrl.map, ARCHETYPE_CATALOG[robot.archetype_id]!,
        [robot.pose.t[0], robot.pose.t[1]], robot.yaw_rad, goal);
    if (!route.length) throw new Error("No service aisle reaches this destination");
    const label = typeof destination === "string" ? destination : `(${goal.map(n => n.toFixed(2)).join(", ")})`;
    ctrl.setTaskPath(id, route.map(([x, y]): Vec3 => [x, y, 0]), `Manual dispatch · ${label}`,
      walkingWorker ? undefined : {toleranceM: 0.04});
    this.bodyChanged(id);
    this.manualDispatches.add(id);
    // The next observation keeps its physical footprint but drops its old station reservation.
    this.traffic?.forget(id);
    this.trafficSeconds = 0.16;
    return true;
  }
  returnToService(id: string) {
    if (!this.manualDispatches.has(id)) throw new Error("This robot has no manual dispatch to end");
    const ctrl = this.options.controller;
    const robot = ctrl.robots.find(r => r.id === id);
    if (!robot) throw new Error(`Unknown robot · ${id}`);
    ctrl.setTaskPath(id, [robot.pose.t], "Returning to meal service");
    this.manualDispatches.delete(id);
  }
  assertRobotCanChange(id: string) {
    const job = this.batch?.assignments.get(id);
    if (job?.phase === "deliver" || (this.batch && this.props.loadFor(this.batch, id)) ||
        (job && this.props.tools.plan(this.batch!, job)?.held)) {
      throw new Error("Place the carried load before changing this robot");
    }
  }
  bodyChanged(id: string) {
    this.batch?.releaseWorker(id);
    this.props.soupAdditions.releaseWorker(id);
    this.props.pastaFiller.releaseWorker(id);
    this.manualDispatches.delete(id);
    this.blockedPickups.delete(id);
    this.blockedProduceLinks.delete(id);
    this.handStages.delete(id);
    this.routes.delete(id);
    this.ready.delete(id);
    this.claimedTarget.delete(id);
    this.intermediate.delete(id);
    this.docks.delete(id);
    this.acceptedTool.delete(id);
    this.boardParkingTurns.delete(id);
    this.releasing.delete(id);
    this.withdrawals.delete(id);
    this.carryLocal.delete(id);
    this.loadedAisles.delete(id);
    this.givingWay.delete(id);
    this.yieldBays.delete(id);
    const ctrl = this.options.controller;
    const robot = ctrl.robots.find(r => r.id === id);
    if (robot) {
      if (robot.archetype_id === "quad-arm" || robot.archetype_id === "mobile-manipulator") {
        ctrl.setWorkArmCommand(id, undefined);
      }
      if (robot.archetype_id === "quad-arm" || robot.archetype_id === "optimus") {
        ctrl.setLegContactRelief(id, undefined);
      }
      ctrl.setWorldCoastUnwind(id, undefined);
    } else {
      this.waiting.delete(id);
    }
    this.options.cadFleet.observeWorkContacts(id, []);
    const visual = this.options.cadFleet.visuals.get(id);
    if (!robot || (visual && visual.archetypeId !== robot.archetype_id)) {
      this.options.cadFleet.setWorkTarget(id, null);
    }
  }
  dispose() {
    this.stop();
    if (this.ownsLab) this.lab.disposeRange?.();
    this.options.controller.setMotionAcceptance(null);
    this.releaseBoardContact();
    this.props.soupAdditions.connectBearings(null);
    this.options.scene.remove(this.props.root);
    if (this.staff) this.options.scene.remove(this.staff.group);
  }
}
