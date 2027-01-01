/**
 * The live kitchen's legged robots on FrankenSim (`apps/kitchen_world_wasm`). Each G1, Optimus and quad-arm stands in
 * one physical world with the kitchen's fixtures and the other robots, and moves only because its feet push on the
 * floor under its whole-body controller (`src/control.rs`: CRBA mass matrix, Newton–Euler bias, a dual active-set QP
 * with friction cones and torque limits; capture-point walking, a Raibert trot).
 *
 * The fleet controller (`lie_fleet.ts`) supplies each robot's commanded body twist, after the scene has accepted the
 * motion it predicts, and the angles the task layer works an arm to; the world returns the base pose, every joint
 * angle, foot loads and contacts, which become the robot's packet.
 *
 * This module is plain data and arithmetic over the wasm world, so it runs in the page or in a worker
 * (`world_worker.ts`); the robots' descriptions come from `world_models.ts`, built on the page from the figures.
 *
 * Frames: the world is z-up with the kitchen's x and y (the fleet's `pose_blender_m`). A robot's base link is its
 * figure's root link (`robot_urdf.ts` writes the URDF from the figure's link tree); a figure vector v is C·v in URDF
 * axes, and three.js is Cᵀ of the kitchen, so a link's three.js orientation is Cᵀ·R·C.
 */
import { G1_JOINTS } from "../figures/g1_model";
import { movingBoxRows, type FixtureMotion } from "./moving_fixtures";
import { PATROL_FAMILY } from "./patrol_world_family";
import { bumperContact } from "./safety_labels";
import { addStance, floorZoneRows, hazardFloorZone, noSlip, type FloorZone, type SlipTotals } from "./floor_zones";
import { decodeMotorDuty, readBumper, readControllerState, readStances, readTorques, type ControllerState, type JointTorque, type KitchenWorldBindings, type KitchenWorldHandle, type StanceReading } from "./frankensim_world";

/** Archetypes with a URDF and a whole-body controller. */
export const WORLD_ARCHETYPES: ReadonlySet<string> = new Set(["g1", "optimus", "quad-arm"]);

/** Default integrator substep [s]: one per 4 ms control period. The crate's control suite passes at 2 ms and at 4 ms
 * (`WORLD_H=0.004`), and 4 ms costs a third less (native: world 0.224 against 0.342 s per simulated second, three robots
 * walking). */
export const WORLD_SUBSTEP_S = 0.004;
/** With explicit rotors, one solve per 4 ms destabilizes Optimus during placement.
 * The service crew's 0.25 m/s walk stays upright at 0.5 and 0.25 ms, but fails at
 * 1 and 2 ms. Keep the controller at 4 ms and resolve the drive motion within it. */
const COUPLED_SUBSTEP_S = 0.0005;
/** Standing settle after a robot is placed and given its controller [s]. */
export const WORLD_SETTLE_S = 0.5;
/** Continuous simulated seconds a robot must read `fallen` before its whole-body controller is removed and its joints
 * switch to zero stiffness with passive viscous damping (`effort / velocity` from its URDF limits). Long enough to
 * ignore a brief stumble, short enough that a fallen robot stops pushing itself across the kitchen well before the
 * 5 s crew takeover. */
export const WORLD_FALLEN_DAMP_S = 0.5;
const GRAVITY = 9.80665;
/** Dry quarry tile against shoe rubber, as the planar mechanics use (`frankensim_physics.DRY_FLOOR_MU`, where the
 * sources are). Chang et al. 2004 (Applied Ergonomics 35:401-408) measured fast-food quarry tile with a slipmeter at
 * 0.90-0.91 in dry areas and 0.71-0.79 in greasy ones, so 0.78 is a greasy-area reading. A slipmeter's Neolite pad is
 * not a robot's sole. */
const FLOOR_MU = 0.78;
/** Stainless and laminate fixtures against shoes, shells and grippers. */
const FIXTURE_MU = 0.5;
/** How far either side of its middle a humanoid's hands are taken to hold a load they share [m] (see `loadShares`). */
const HAND_HALF_SPAN_M = 0.12;

/**
 * The share of a carried load each hand of an archetype holds (left then right for a humanoid; the arm-dog's jaw), its
 * centre `left` of the robot's middle [m]. A humanoid's load between its hands is shared by the lever rule, its hands
 * taken 12 cm either side of its middle; one held out to a side hangs from that hand alone, as Optimus holds the
 * produce tray in its left hand, its centre 12 to 17 cm left of its middle (shared evenly, half of the tray's weight
 * hung from its empty right hand). In twentieths, so a load swaying in the hand is not re-hung every tick.
 */
export function loadShares(archetype: string, left: number): number[] {
  if (archetype === "quad-arm") return [1];
  const l = Number.isFinite(left) ? left : 0;
  const share = Math.round(20 * Math.min(1, Math.max(0, 0.5 + l / (2 * HAND_HALF_SPAN_M)))) / 20;
  return [share, 1 - share];
}

/** How the world's fixture twins are built from the scene's contact solids (`world_fixture_twins.ts`): 1 cm voxels,
 * sheets at least 2 mm thick, nothing above 2.2 m (no robot reaches the hoods or the ceiling). A thin sheet is thickened
 * about its middle, standing proud of the scene's own solid by half the difference: at 6 mm the pantry shelf's lip
 * stood 2.5 mm proud, and the arm-dog's wrist, clear of it in the scene, pressed on it in the world. */
export const FIXTURE_TWIN_OPTIONS = { voxelM: 0.01, minThicknessM: 0.002, maxZ: 2.2 } as const;

/** The kitchen's fixtures as compact boxes (`static/kitchen/world/fixture_twins.json`). */
export interface FixtureTwinAsset {
  voxel_m: number;
  min_thickness_m: number;
  max_z_m: number;
  /** Per fixture of the scene's contact layer, boxes as `[minX, minY, minZ, maxX, maxY, maxZ]` sextets (kitchen frame). */
  fixtures: { id: string; boxes: number[] }[];
}

/** A robot's description for the world: its URDF with convex hulls, and its figure's standing root height. */
export interface WorldRobotModel {
  urdf: string;
  /** Unloaded mass from this URDF's link inertials, when supplied by the model builder. */
  massKg?: number;
  hullNames: string[];
  hullCounts: number[];
  /** Hull points, flat, in the order of `hullNames`. */
  hullPoints: number[];
  /** Height of the figure's root link above the floor when it stands (`Body.height`). */
  standHeight: number;
  /** Figure joint angles the robot starts in and holds when nothing is commanded (its controller's nominal posture);
   * joints not named start at zero. */
  restAngles?: Readonly<Record<string, number>>;
  /** Link groups whose pairwise self-contacts are excluded in the world (e.g., Menagerie's Spot body/thigh excludes). */
  selfContactExclusions?: readonly (readonly string[])[];
  /** Offsets added when reading world joint angles back into figure zero conventions (e.g., Spot's re-zeroed knees). */
  jointOffsets?: Readonly<Record<string, number>>;
}

export interface WorldBox {
  id: string;
  min_m: readonly [number, number, number];
  max_m: readonly [number, number, number];
}

export interface WorldRobotSpawn {
  id: string;
  archetype: string;
  /** First worker tick for this body. An ID can leave and return between two ticks. */
  spawnSeq?: number;
  x: number;
  y: number;
  yaw: number;
}

/** Physical ticks since this body joined the shift. Contacts count onsets. Peak and impulse include
 * even light touches, excluding the floor, self contacts and settling on placement. */
export interface ContactHistory {
  ticks: number;
  contacts: number;
  peakN: number;
  impulseNs: number;
  touching: boolean;
}

/** The job being commanded during a physical step, before the scene advances to the next assignment. */
export interface TorqueTick {
  tick: number;
  job: string | null;
  phase: string | null;
}

export interface WorldRobotReading {
  /** Base link position and orientation `[x, y, z, w]` in the kitchen frame. */
  t: [number, number, number];
  q: [number, number, number, number];
  /** The figure's base pose in the renderer's terms: container yaw, root roll and pitch, and the root's height
   * above the figure's standing height. */
  yaw: number;
  roll: number;
  pitch: number;
  heave: number;
  /** The centre of mass's planar velocity in the heading frame [m/s] and the base's yaw rate [rad/s]; roll and pitch
   * rates in the base frame. */
  vxBody: number;
  vyBody: number;
  yawRate: number;
  rollRate: number;
  pitchRate: number;
  /** Every joint's angle, by the figure's link name. */
  angles: Record<string, number>;
  /** Where the robot stands on the floor [m]: where its body rests over its feet (the middle of its feet, moved by the
   * body's rest offset). Its pelvis sways about it as it shifts its weight; this is the place a dock or a route
   * measures, and where a figure's root stands. */
  station: [number, number];
  controller: ControllerState;
  /** Base below 60 % of its standing height, or tipped past 40 degrees. */
  fallen: boolean;
  /** Its contacts over every substep of the last tick (the world's bumper, `readBumper`): the largest total force
   * between one of its links and one other body, the floor and what it stands on excluded [N], the link it bears on and
   * what it is from: "static" (a fixture or a wall), another robot's id, or "self" (two of its own links, reported only
   * when nothing else touched it). `lastN` is the largest such force in the tick's last substep, `impulseNs` the
   * tick's contact impulse with anything but itself [N·s], and `substepS` the substep the largest force was read in
   * [s]: an impact's peak force scales as 1/substep, its impulse does not. */
  bumper: { forceN: number; point: [number, number] | null; link: string | null; with: string | null; lastN: number;
    impulseNs: number; substepS: number; sinceSpawn: ContactHistory };
  /** With the torque readback on (`WorldFleetOptions.torqueReadback`): what each joint (by figure name) has delivered
   * since the world was built, its rated effort, largest |torque| and their ratio [N·m], time above the effort [s] and
   * mechanical energy [J]. The world adds its servo to the controller's clamped feedforward, so a joint can deliver more
   * than its effort. */
  torque?: Record<string, { effortNm: number; peakNm: number; peakRatio: number; overS: number; energyJ: number;
    peakAt?: TorqueTick; firstOver?: TorqueTick }>;
  /** With the slip readback on (`WorldFleetOptions.slipReadback`): what its feet have done on the floor since the world
   * was built, the stances they are in now included. */
  slip?: SlipTotals;
}

/** How a `WorldFleet` reads its world beyond the robots' motion. */
export interface WorldFleetOptions {
  /** Couple the duty study's motors to the actual solve. The default retains the original implicit servos. */
  drivetrains?: boolean;
  /** Read back the torque each robot joint delivers (`WorldRobotReading.torque`). Off by default: it costs a little per
   * substep and changes nothing in the motion. */
  torqueReadback?: boolean;
  /** Wet and greasy patches of the floor (`floor_zones.ts`). None by default. The controllers are not told of them. */
  floorZones?: readonly FloorZone[];
  /** Read back how far each planted foot slips (`WorldRobotReading.slip`). Off by default; it changes nothing in the
   * motion. */
  slipReadback?: boolean;
}

/** A direct consumer of every stance as it ends, and of the ones a rebuild or the end of a run cuts short. */
export type StanceSink = (id: string, archetype: string, stance: StanceReading) => void;

/** A direct consumer of the same physical step, before any controller reading delay. The callback stays
 * on the thread owning the world, separate from the options passed across a worker boundary. */
export type TorqueSink = (world: KitchenWorldHandle, id: string, archetype: string, spanS: number,
  joints: ReadonlyMap<string, JointTorque>) => void;

/** Add one step to a robot's totals, for either a world build or an entire shift. */
export function addJointTorques(totals: NonNullable<WorldRobotReading["torque"]>, archetype: string,
  joints: ReadonlyMap<string, JointTorque>, at?: TorqueTick) {
  for (const [joint, j] of joints) {
    const fig = figureJointName(archetype, joint), was = totals[fig];
    const row: typeof totals[string] = { effortNm: j.effortNm, peakNm: Math.max(was?.peakNm ?? 0, j.peakNm),
      peakRatio: Math.max(was?.peakRatio ?? 0, j.peakRatio), overS: (was?.overS ?? 0) + j.overS,
      energyJ: (was?.energyJ ?? 0) + j.energyJ };
    if (at) {
      // Keep the first tick of a tie. Only the integrated native duration establishes an exceedance.
      row.peakAt = !was || j.peakNm > was.peakNm ? at : was.peakAt;
      if (was?.firstOver || j.overS > 0) row.firstOver = was?.firstOver ?? at;
    }
    totals[fig] = row;
  }
}

export interface WorldDiagnostics {
  contacts: number;
  splits: number;
  /** Contacts dropped as more than eight between two things, or past the solver's row budget, so far. */
  culled: number;
  narrowphaseErrors: number;
  /** The link pairs with the most contacts in the last substep (`static` for a fixture or the floor). */
  pairs?: [string, number][];
  /** Each robot: base height [m], tilt [deg], fallen. */
  robots?: [string, number, number, boolean][];
}

/** What the fleet controller needs of the world, in the page or behind a worker (`world_worker.ts`). */
export interface WorldPhysics {
  /** A read after step returns that step's pose and support forces, with no ticks in flight. */
  readonly synchronousReadback?: boolean;
  /** Older packaged modules only know fixed fixture boxes. */
  readonly movingBoxSupport?: boolean;
  readonly builds: number;
  readonly lastStepMs: number;
  has(id: string): boolean;
  /** Stop publishing a removed body's readings immediately, before the next roster sync. */
  retire(id: string): void;
  figureJoints(id: string): string[];
  sync(robots: readonly WorldRobotSpawn[], boxes: readonly WorldBox[]): void;
  command(id: string, vx: number, vy: number, wz: number): void;
  posture(id: string, angles: Readonly<Record<string, number>> | null): void;
  /** A load the task layer has put in the robot's hands [kg] (0 when empty), its centre `left` [m] of the robot's middle. */
  payload(id: string, kg: number, left?: number): void;
  /** A place to stand: the middle of the feet and a heading, for a quadruped's final dock; null clears it.
   * When `holdFresh` is true on a loaded robot, workers keep 1-tick fresh readback even while `target` is null. */
  stance(id: string, target: readonly [number, number, number] | null, holdFresh?: boolean): void;
  step(dt: number, moving?: readonly FixtureMotion[]): void;
  /** How many more kitchen ticks the world can take now without merging them or losing their time (unbounded for a
   * world stepped in place). The page ticks no more than this, so a world slower than the clock slows the clock. */
  room(): number;
  read(id: string): WorldRobotReading | null;
  /** Start the next shift with no bodies, payloads or solver history. */
  reset(): void;
  dispose(): void;
}

/** A robot's palm (`<side>.wrist.yaw`) and finger links (`<side>.hand.*`) in its URDF, for one side. */
function handLinks(urdf: string, side: string): string[] {
  return [...urdf.matchAll(/<link name="([^"]+)"/g)].map((m) => m[1]!)
    .filter((n) => n === `${side}.wrist.yaw` || n.startsWith(`${side}.hand.`));
}

/** The figure's name for a world joint: Unitree's `left_hip_pitch_joint` is the G1 figure's `left.hip.pitch`
 * (`figures/g1.ts`); Optimus and the quad-arm's URDFs are written with their figures' names. */
export function figureJointName(archetype: string, joint: string): string {
  if (archetype !== "g1") return joint;
  const named: Record<string, string> = { head_joint: "head", left_hand_palm_joint: "left.hand", right_hand_palm_joint: "right.hand" };
  return named[joint] ?? joint.replace(/_joint$/, "").replace(/_/g, ".");
}

/** The G1 figure turns each joint about the figure axis its URDF axis maps to (figure = URDF x, z, −y), so a joint
 * whose URDF axis is +y turns the figure the other way: figure angle = sign × URDF angle (`figures/g1.ts` `axle`). */
const g1Sign = new Map(G1_JOINTS.filter((j) => j.type === "revolute").map((j) => {
  const a = j.axis ?? [1, 0, 0];
  return [j.name, Math.sign(a[0] || a[2] || -a[1]) || 1] as const;
}));
/** Figure angle per URDF angle for a world joint. */
export function figureJointSign(archetype: string, joint: string): number {
  return archetype === "g1" ? g1Sign.get(joint) ?? 1 : 1;
}

type M3 = [number, number, number, number, number, number, number, number, number];
/** Rotation matrix (row-major) of a quaternion `[x, y, z, w]`. */
function quatMatrix(x: number, y: number, z: number, w: number): M3 {
  return [
    1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w),
    2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w),
    2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y),
  ];
}

/** Container yaw, root roll and pitch of a base orientation (kitchen frame, `[x, y, z, w]`), as the renderer composes
 * them: three.js Ry(yaw)·Rx(roll)·Rz(pitch) = Cᵀ·R·C, with C taking figure (x forward, y up, z right) to URDF. */
export function figureEuler(q: readonly [number, number, number, number]) {
  const r = quatMatrix(q[0], q[1], q[2], q[3]);
  // C: urdf = C·fig, rows (1 0 0) (0 0 −1) (0 1 0). M = Cᵀ·R·C, entry (i, j) = Σ Cᵀ[i][k] R[k][l] C[l][j].
  const C = [1, 0, 0, 0, 0, -1, 0, 1, 0];
  const m = (i: number, j: number) => {
    let s = 0;
    for (let k = 0; k < 3; k++) for (let l = 0; l < 3; l++) s += C[3 * k + i]! * r[3 * k + l]! * C[3 * l + j]!;
    return s;
  };
  // three.js Euler.setFromRotationMatrix, order YXZ.
  const m23 = m(1, 2);
  const roll = Math.asin(-Math.max(-1, Math.min(1, m23)));
  if (Math.abs(m23) < 0.9999999) return { yaw: Math.atan2(m(0, 2), m(2, 2)), roll, pitch: Math.atan2(m(1, 0), m(1, 1)) };
  return { yaw: Math.atan2(-m(2, 0), m(0, 0)), roll, pitch: 0 };
}

/** Base below 60 % of its standing height, or its up axis (URDF z) tipped past 0.7 rad (~40 deg) from vertical. */
function isFallenPose(q: ArrayLike<number>, standHeight: number): boolean {
  const qx = q[4]!, qy = q[5]!, r22 = 1 - 2 * (qx * qx + qy * qy);
  return q[2]! < 0.6 * standHeight || Math.acos(Math.max(-1, Math.min(1, r22))) > 0.7;
}

/**
 * Per-dof viscous damping `[N·m·s/rad]` for a fallen robot's joints, in local dof order (6 zero root dofs, then one
 * per scalar joint in `joints`). Each joint's damping comes from its own URDF data: `effort / velocity` from
 * `<limit>` (the passive viscous slope that stays within rated effort up to rated speed), or `<dynamics damping>`
 * when a URDF supplies explicit damping without limits.
 */
export function urdfJointDamping(urdf: string, joints: readonly string[]): Float64Array {
  const byJoint = new Map<string, number>();
  for (const match of urdf.matchAll(/<joint\b([^>]*)>([\s\S]*?)<\/joint>/g)) {
    const attrs = match[1]!, body = match[2]!;
    const name = attrs.match(/\bname=["']([^"']+)["']/)?.[1];
    if (!name) continue;
    const lim = body.match(/<limit\b([^>]*)\/?>/)?.[1];
    if (lim) {
      const effort = Number(lim.match(/\beffort=["']([^"']+)["']/)?.[1]);
      const velocity = Number(lim.match(/\bvelocity=["']([^"']+)["']/)?.[1]);
      if (Number.isFinite(effort) && effort > 0 && Number.isFinite(velocity) && velocity > 0) {
        byJoint.set(name, effort / velocity);
        continue;
      }
    }
    const dyn = body.match(/<dynamics\b([^>]*)\/?>/)?.[1];
    if (dyn) {
      const damping = Number(dyn.match(/\bdamping=["']([^"']+)["']/)?.[1]);
      if (Number.isFinite(damping) && damping > 0) byJoint.set(name, damping);
    }
  }
  const kd = new Float64Array(6 + joints.length);
  for (let k = 0; k < joints.length; k++) {
    const d = byJoint.get(joints[k]!);
    if (d === undefined) {
      throw new Error(`URDF joint ${joints[k]} is missing positive effort/velocity limits or dynamics damping`);
    }
    kd[6 + k] = d;
  }
  return kd;
}

export type BumperTick = Omit<WorldRobotReading["bumper"], "sinceSpawn">;

interface Member {
  id: string;
  archetype: string;
  spawnSeq?: number;
  /** World joint names in body_q order (after the 7 root coordinates). */
  joints: string[];
  /** Figure name → world joint name. */
  byFigure: Map<string, string>;
  /** Figure link names whose posture the task layer holds now. */
  held: Set<string>;
  /** The load in its hands now [kg], and the share of it its left hand (side 0) holds. */
  payloadKg: number;
  payloadLeft: number;
  standHeight: number;
  jointOffsets?: Readonly<Record<string, number>>;
  linkRange: [number, number];
  linkNames: string[];
  /** World link name by the figure link that moves with it. */
  linkOfFigure: Map<string, string>;
  /** Its bumper over the last step (taken from the world once per step: a reading takes it and starts a new one). */
  bump: BumperTick;
  contactHistory: ContactHistory;
  /** With the torque readback on: each joint's delivered torque since the build, by figure name. */
  torque?: NonNullable<WorldRobotReading["torque"]>;
  /** With the slip readback on: its ended stances since the build, and the ones its feet are in now. */
  slip?: SlipTotals;
  stances: StanceReading[];
  /** Native world time when this member first read `fallen` without interruption; null while upright. */
  fallenSinceS: number | null;
  /** True once its controller has been removed after a sustained fall and its joints switched to passive damping. */
  damped: boolean;
  /** Monotonic controller counters and foot count snapshotted right before removing the controller. */
  lastController: { stepsTaken: number; qpFailures: number; footCount: number } | null;
  /** Hand link names by side, snapshotted right before removing the controller so payload updates clear link loads. */
  handLinks: string[];
}

function addFixture(w: KitchenWorldHandle, b: WorldBox) {
  if (b.id === "hazard-spill-material") {
    w.set_floor_spill(b.min_m[0], b.min_m[1], b.max_m[0], b.max_m[1], PATROL_FAMILY.wet.friction);
    return;
  }
  if (b.max_m[2] <= 0.002) return;
  const half = [0, 1, 2].map((k) => Math.max(0.001, (b.max_m[k]! - b.min_m[k]!) / 2));
  const c = [0, 1, 2].map((k) => (b.max_m[k]! + b.min_m[k]!) / 2);
  w.add_static_box(half[0]!, half[1]!, half[2]!, c[0]!, c[1]!, c[2]!, 1, 0, 0, 0, FIXTURE_MU);
}

const NO_BUMP: BumperTick = { forceN: 0, point: null, link: null, with: null, lastN: 0, impulseNs: 0, substepS: 0 };

export class WorldFleet implements WorldPhysics {
  readonly synchronousReadback = true;
  get substepS() { return this.options.drivetrains ? COUPLED_SUBSTEP_S : WORLD_SUBSTEP_S; }
  private world: KitchenWorldHandle | null = null;
  private members = new Map<string, Member>();
  private readonly completedDrives: { id: string; archetype: string; build: number;
    motors: ReturnType<typeof decodeMotorDuty> }[] = [];
  private key = "";
  /** The fixtures of `key`, one entry per box. */
  private fixtureKeys: string[] = [];
  /** The floor zones the wet_floor hazard's boxes have put in this world (`hazardFloorBoxes`). */
  private hazardZones: FloorZone[] = [];
  /** Wall-clock milliseconds spent in the last `step`. */
  lastStepMs = 0;
  /** Rebuilds of the world (roster or fixture changes), including the first. */
  builds = 0;

  /** The fixture twins' boxes and fixture numbers, when the world is given them. */
  private readonly twinBoxes: Float64Array | null;
  private readonly twinGroups: Uint32Array | null;

  /**
   * `fixtures`: the kitchen's fixtures as the world holds them. Given, they stand in the world in place of the fixture
   * bounding boxes `sync` is passed (only the room's walls and the floor-level hazard zones are kept from those).
   */
  constructor(private readonly bindings: KitchenWorldBindings, private readonly models: Readonly<Record<string, WorldRobotModel>>,
    fixtures: FixtureTwinAsset | null = null, private readonly options: WorldFleetOptions = {},
    private readonly torqueSink?: TorqueSink, private readonly stanceSink?: StanceSink) {
    const world = bindings.KitchenWorld.prototype as Partial<KitchenWorldHandle> | undefined;
    if (options.drivetrains && !(world?.install_drivetrains && world.motor_names && world.motor_duty)) {
      throw new Error("This kitchen world has no coupled drivetrains. Supply a rebuilt --world-module.");
    }
    if (options.floorZones?.length && !world?.set_floor_zones) throw new Error("This kitchen world has no floor zones");
    if ((options.slipReadback || stanceSink) && !world?.take_stances) throw new Error("This kitchen world does not report its feet's slip");
    if (fixtures?.fixtures.length) {
      const bad = fixtures.fixtures.find((f) => f.boxes.length % 6 !== 0);
      if (bad) throw new Error(`fixture twin ${bad.id}: ${bad.boxes.length} box values, not whole sextets`);
      const n = fixtures.fixtures.reduce((a, f) => a + f.boxes.length / 6, 0);
      this.twinBoxes = new Float64Array(6 * n);
      this.twinGroups = new Uint32Array(n);
      let k = 0;
      fixtures.fixtures.forEach((f, g) => {
        this.twinBoxes!.set(f.boxes, 6 * k);
        this.twinGroups!.fill(g, k, k + f.boxes.length / 6);
        k += f.boxes.length / 6;
      });
    } else {
      this.twinBoxes = null;
      this.twinGroups = null;
    }
  }

  private currentDrives() {
    const w = this.world;
    if (!this.options.drivetrains || !w) return [];
    return [...this.members.values()].map(({ id, archetype }) => ({
      id, archetype, build: this.builds, motors: decodeMotorDuty(w.motor_names!(id), w.motor_duty!(id)),
    }));
  }

  /** Read once at the end of a service (or on abort), independent of delayed controller observations. */
  motorDuty() {
    return [...this.completedDrives, ...this.currentDrives()];
  }

  /** Whether the world holds the kitchen's fixtures as their twins. */
  get twinned(): boolean {
    return this.twinBoxes !== null;
  }

  get movingBoxSupport(): boolean {
    return typeof this.bindings.KitchenWorld.prototype.set_moving_boxes === "function";
  }

  /** Native time includes settling and any rounding to whole control periods. */
  get timeS(): number | null { return this.world?.time() ?? null; }

  has(id: string): boolean {
    return this.members.has(id);
  }

  /** Whether a fallen member's controller has been removed and its joints switched to passive damping. */
  isDamped(id: string): boolean {
    return this.members.get(id)?.damped ?? false;
  }

  retire(id: string) {
    // Flush active stances and current-build motor duty before dropping the member,
    // and force the next sync to rebuild even if the same ID and model return before a tick.
    const m = this.members.get(id);
    if (!m) return;
    for (const s of m.stances) this.stanceSink?.(m.id, m.archetype, s);
    m.stances = [];
    if (this.options.drivetrains && this.world) {
      this.completedDrives.push({
        id: m.id, archetype: m.archetype, build: this.builds,
        motors: decodeMotorDuty(this.world.motor_names!(m.id), this.world.motor_duty!(m.id)),
      });
    }
    this.members.delete(id);
    this.key = "";
  }

  /** A robot's joints, by figure link name. */
  figureJoints(id: string): string[] {
    return [...(this.members.get(id)?.byFigure.keys() ?? [])];
  }

  /**
   * Insert a new hazard into the running world. Removal, replacement or a change of roster still requires
   * rebuilding and settling the robots at their present floor poses for `WORLD_SETTLE_S`.
   */
  sync(robots: readonly WorldRobotSpawn[], given: readonly WorldBox[]) {
    // With the twins, a fixture's bounding box is not also a solid: only the room's walls and hazard zones stay.
    const boxes = this.twinBoxes ? given.filter((b) => b.id.startsWith("wall-") || b.id.startsWith("hazard-")) : given;
    const legged = robots.filter((r) => WORLD_ARCHETYPES.has(r.archetype) && this.models[r.archetype]);
    const roster = legged.map((r) => `${r.id}:${r.archetype}:${r.spawnSeq ?? ""}`).join("|") + "#";
    const fixtures = boxes.map((b) => `${b.id}:${b.min_m.join(",")}:${b.max_m.join(",")}`);
    const key = roster + fixtures.join("|");
    if (key === this.key) return;
    // Rebuilding here would erase momentum, gait phase and the entire sensor history in the hazard arm.
    // The native static grid can accept a new collider without changing any articulated state.
    // A hazard turned on can add several boxes at once (the wet floor's spill and zones).
    if (this.world) {
      const before = new Set(this.fixtureKeys);
      const fresh = boxes.map((b, i) => b.id.startsWith("hazard-") && !before.has(fixtures[i]!));
      if (fresh.some(Boolean) && roster + fixtures.filter((_, i) => !fresh[i]).join("|") === this.key) {
        for (const [i, b] of boxes.entries()) if (fresh[i]) this.addBox(this.world, b);
        this.key = key;
        this.fixtureKeys = fixtures;
        return;
      }
    }
    // Only reinstall a continuing body at its previous pose. A replacement has its own admitted spawn.
    const previous = new Map<string, WorldRobotReading | null>();
    for (const r of legged) {
      const old = this.members.get(r.id);
      if (old?.archetype === r.archetype && old.spawnSeq === r.spawnSeq) previous.set(r.id, this.read(r.id));
    }
    this.endStances();
    const oldDrives = this.currentDrives();
    this.completedDrives.push(...oldDrives);
    this.world?.free();
    this.world = null;
    this.hadMovers = false;
    this.members.clear();
    this.key = "";
    this.fixtureKeys = [];
    this.hazardZones = [];
    if (!legged.length) {
      this.key = key;
      this.fixtureKeys = fixtures;
      return;
    }
    const w = new this.bindings.KitchenWorld(this.substepS, 0, 0, -GRAVITY);
    try {
      w.add_floor(0, FLOOR_MU);
      if (this.options.floorZones?.length) w.set_floor_zones!(floorZoneRows(this.options.floorZones));
      if (this.options.torqueReadback || this.torqueSink) w.set_torque_readback(true);
      if (this.twinBoxes && this.twinGroups) w.add_static_boxes(this.twinBoxes, this.twinGroups, FIXTURE_MU);
      for (const b of boxes) this.addBox(w, b);
      for (const r of legged) {
        const m = this.models[r.archetype]!, was = previous.get(r.id);
        const x = was?.t[0] ?? r.x, y = was?.t[1] ?? r.y, yaw = was?.yaw ?? r.yaw;
        w.add_robot_urdf(r.id, m.urdf, m.hullNames.join("\n"), Uint32Array.from(m.hullCounts), Float64Array.from(m.hullPoints),
          x, y, 1.5, Math.cos(yaw / 2), 0, 0, Math.sin(yaw / 2), FLOOR_MU);
        if (this.options.drivetrains) {
          // A continuing robot keeps its winding temperatures. A replacement starts at ambient,
          // even when the scheduler gives it the previous robot's id.
          const prior = previous.has(r.id) ? oldDrives.find(d => d.id === r.id) : undefined;
          w.install_drivetrains!(r.id, r.archetype, Float64Array.from(prior?.motors.map(m => m.windingC) ?? []));
        }
        // A hand's palm and fingers do not collide with one another in the world: their hulls are coarser than the
        // fingers (the scene's CAD check keeps the drawn fingers apart).
        for (const side of ["left", "right"]) {
          const hand = handLinks(m.urdf, side);
          if (hand.length > 1) w.exclude_self_contacts(r.id, hand.join("\n"));
        }
        for (const group of m.selfContactExclusions ?? []) {
          if (group.length > 1) w.exclude_self_contacts(r.id, group.join("\n"));
        }
        if (m.restAngles) {
          const q = Float64Array.from(w.body_q(r.id)), joints = w.body_q_names(r.id);
          joints.forEach((j, k) => {
            const a = m.restAngles![figureJointName(r.archetype, j)];
            if (a !== undefined) q[7 + k] = a * figureJointSign(r.archetype, j);
          });
          w.set_body_q(r.id, q);
        }
        w.place_on(r.id, 0, 0.001);
      }
      const names = w.link_names();
      for (const r of legged) {
        w.add_controller(r.id);
        // No twist box: it slowed the G1 through corners (its 15.7 m service route went from 67.7 s to past 75 s) and
        // added falls in the paired shift ensemble. Its feet twist with their whole friction, as Optimus's do.
        w.set_twist_box?.(r.id, false);
        const joints = w.body_q_names(r.id);
        const byFigure = new Map(joints.map((j) => [figureJointName(r.archetype, j), j]));
        const range = w.link_range(r.id);
        const linkNames = names.slice(range[0]!, range[1]!).map((n) => n.slice(n.indexOf("/") + 1));
        this.members.set(r.id, {
          id: r.id, archetype: r.archetype, spawnSeq: r.spawnSeq, joints, byFigure, held: new Set(), payloadKg: 0, payloadLeft: 0,
          standHeight: this.models[r.archetype]!.standHeight, jointOffsets: this.models[r.archetype]!.jointOffsets,
          linkRange: [range[0]!, range[1]!],
          linkNames, linkOfFigure: new Map(w.joint_names(r.id).map((j, k) => [k ? figureJointName(r.archetype, j) : "base", linkNames[k]!])),
          bump: NO_BUMP, stances: [],
          contactHistory: previous.get(r.id)?.bumper.sinceSpawn ?? { ticks: 0, contacts: 0, peakN: 0, impulseNs: 0, touching: false },
          fallenSinceS: null, damped: false, lastController: null, handLinks: [],
        });
      }
      this.world = w;
      w.step_controlled(WORLD_SETTLE_S);
      // Drain the settle without counting it as a shift tick, leaking settle forces, or breaking a continuing contact.
      for (const m of this.members.values()) {
        w.take_bumper(m.id);
        m.bump = NO_BUMP;
      }
      // The settle's torques are the placement's, not the shift's.
      if (this.options.torqueReadback || this.torqueSink) for (const m of this.members.values()) {
        w.take_torques(m.id);
        if (this.options.torqueReadback) m.torque = {};
      }
      // Likewise its feet's: the readback starts with the shift.
      if (this.readsSlip) {
        w.set_slip_readback!(true);
        for (const m of this.members.values()) m.slip = noSlip();
      }
      this.builds++;
      this.key = key;
      this.fixtureKeys = fixtures;
    } catch (error) {
      w.free();
      this.world = null;
      this.members.clear();
      this.key = "";
      this.fixtureKeys = [];
      this.hazardZones = [];
      throw error;
    }
  }

  private get readsSlip(): boolean {
    return Boolean(this.options.slipReadback || this.stanceSink);
  }

  /** Give the sink the stances the feet are in now, as a rebuild or the end of a run cuts them short. */
  endStances() {
    for (const m of this.members.values()) {
      for (const s of m.stances) this.stanceSink?.(m.id, m.archetype, s);
      m.stances = [];
    }
  }

  /** Base twist command in the robot's heading frame: forward and lateral [m/s], yaw rate [rad/s]. */
  command(id: string, vx: number, vy: number, wz: number) {
    const m = this.members.get(id);
    if (!m || m.damped || ![vx, vy, wz].every(Number.isFinite)) return;
    this.world!.set_base_command(id, vx, vy, wz);
  }

  /**
   * Hold the named joints (figure link names) at these angles through the robot's own torques; joints held before and
   * not named now return to the controller's posture. `null` releases every held joint. Leg joints stay the gait's.
   */
  posture(id: string, angles: Readonly<Record<string, number>> | null) {
    const m = this.members.get(id);
    if (!m || m.damped) return;
    const names: string[] = [], q: number[] = [];
    const next = new Set<string>();
    for (const [fig, angle] of Object.entries(angles ?? {})) {
      const joint = m.byFigure.get(fig);
      if (!joint || !Number.isFinite(angle) || /hip|knee|ankle|toe|thigh|shank|foot/.test(fig)) continue;
      names.push(joint);
      q.push(angle * figureJointSign(m.archetype, joint));
      next.add(fig);
    }
    for (const fig of m.held) {
      if (next.has(fig)) continue;
      names.push(m.byFigure.get(fig)!);
      q.push(Number.NaN);
    }
    m.held = next;
    if (names.length) this.world!.set_joint_posture(id, names.join("\n"), Float64Array.from(q));
  }

  /**
   * A load in the robot's hands [kg], its centre `left` of the robot's middle [m]: its weight hangs from the hands that
   * hold it (see `loadShares`), and the robot's controller balances it as part of its body.
   */
  payload(id: string, kg: number, left = 0) {
    const m = this.members.get(id);
    const mass = Number.isFinite(kg) && kg > 0 ? kg : 0;
    if (!m) return;
    const shares = loadShares(m.archetype, left);
    if (Math.abs(m.payloadKg - mass) < 1e-9 && m.payloadLeft === shares[0]) return;
    m.payloadKg = mass;
    m.payloadLeft = shares[0]!;
    if (m.damped) {
      shares.forEach((s, side) => {
        const link = m.handLinks[side];
        if (link) this.world!.set_link_load(id, link, 0, 0, 0, mass * s);
      });
      return;
    }
    shares.forEach((s, side) => {
      this.world!.set_link_load(id, this.world!.hand_link(id, side), 0, 0, 0, mass * s);
      this.world!.set_payload(id, side, mass * s);
    });
  }

  stance(id: string, target: readonly [number, number, number] | null, _holdFresh = false) {
    const m = this.members.get(id);
    if (!m || m.damped) return;
    this.world!.set_stance_target(id, target?.[0] ?? 0, target?.[1] ?? 0, target?.[2] ?? 0, target !== null);
  }

  private hadMovers = false;

  /** Advance the fixtures over the exact same control periods as the robots. */
  step(dt: number, moving: readonly FixtureMotion[] | Float64Array = []) {
    if (!this.world || !Number.isFinite(dt) || dt <= 0) return;
    const start = performance.now();
    if (moving.length || this.hadMovers) {
      if (!this.world.set_moving_boxes) throw new Error("The loaded kitchen world cannot step moving fixtures");
      this.world.set_moving_boxes(moving instanceof Float64Array ? moving : movingBoxRows(moving), dt, FIXTURE_MU);
      this.hadMovers = moving.length > 0;
    }
    this.world.step_controlled(dt);
    this.lastStepMs = performance.now() - start;
    // Several ticks can finish between draws or before a worker reading reaches the controller.
    for (const m of this.members.values()) {
      const b = this.bumperOf(m), h = m.contactHistory;
      m.bump = b;
      const touching = bumperContact(b.forceN, b.with);
      if (touching && !h.touching) h.contacts++;
      h.touching = touching;
      h.ticks++;
      if (b.with !== "self") {
        h.peakN = Math.max(h.peakN, b.forceN);
        h.impulseNs += b.impulseNs;
      }
    }
    if (this.options.torqueReadback || this.torqueSink) this.takeTorques();
    if (this.readsSlip) this.takeStances();
    const nowS = this.world.time();
    for (const m of this.members.values()) {
      if (m.damped) continue;
      const q = this.world.body_q(m.id);
      if (isFallenPose(q, m.standHeight)) {
        if (m.fallenSinceS === null) m.fallenSinceS = nowS;
        else if (nowS - m.fallenSinceS + 1e-9 >= WORLD_FALLEN_DAMP_S) this.dampMember(m, q);
      } else {
        m.fallenSinceS = null;
      }
    }
  }

  /**
   * Cut a robot's whole-body controller after a sustained fall and switch its joints to zero stiffness with passive
   * viscous damping derived from its own URDF joint data (`urdfJointDamping`), zeroing residual feedforward torque.
   */
  private dampMember(m: Member, q: Float64Array) {
    const w = this.world!;
    const kd = urdfJointDamping(this.models[m.archetype]!.urdf, m.joints);
    const prev = readControllerState(w, m.id);
    const handCount = m.archetype === "quad-arm" ? 1 : 2;
    const handLinks: string[] = [];
    for (let side = 0; side < handCount; side++) {
      try {
        handLinks.push(w.hand_link(m.id, side));
      } catch {
        break;
      }
    }
    for (const s of m.stances) {
      if (m.slip) addStance(m.slip, s);
      this.stanceSink?.(m.id, m.archetype, s);
    }
    m.stances = [];
    m.lastController = {
      stepsTaken: prev.stepsTaken,
      qpFailures: prev.qpFailures,
      footCount: prev.feet.length,
    };
    m.handLinks = handLinks;
    w.remove_controller(m.id);
    const zeros = new Float64Array(6 + m.joints.length);
    w.set_feedforward(m.id, zeros);
    w.set_joint_targets(m.id, q, zeros, kd);
    m.damped = true;
    m.held.clear();
  }

  /** Each robot's stances that ended in the step just taken, added to its totals, and the ones it is in now. */
  private takeStances() {
    for (const m of this.members.values()) {
      if (m.damped) continue;
      m.stances = [];
      for (const s of readStances(this.world!, m.id)) {
        if (!s.ended) {
          m.stances.push(s);
          continue;
        }
        addStance(m.slip!, s);
        this.stanceSink?.(m.id, m.archetype, s);
      }
    }
  }

  /** Each robot's joint torques over the step just taken, added to what it has delivered since the build. */
  private takeTorques() {
    const world = this.world!;
    for (const m of this.members.values()) {
      const t = readTorques(world, m.id, m.joints);
      if (!t) throw new Error(`${m.id}: enabled torque readback returned no data`);
      if (m.torque) addJointTorques(m.torque, m.archetype, t.joints);
      this.torqueSink?.(world, m.id, m.archetype, t.spanS, t.joints);
    }
  }

  room(): number {
    return Infinity;
  }

  read(id: string): WorldRobotReading | null {
    const m = this.members.get(id);
    if (!m || !this.world) return null;
    const q = this.world.body_q(id), v = this.world.body_v(id);
    // body_q: position, quaternion [w, x, y, z], then one angle per scalar joint.
    const quat: [number, number, number, number] = [q[4]!, q[5]!, q[6]!, q[3]!];
    const { yaw, roll, pitch } = figureEuler(quat);
    const angles: Record<string, number> = {};
    m.joints.forEach((j, k) => {
      const fig = figureJointName(m.archetype, j);
      angles[fig] = figureJointSign(m.archetype, j) * q[7 + k]! + (m.jointOffsets?.[fig] ?? 0);
    });
    // The arm-dog's jaw is reported within its stops (closed to fully open): held against one, its servo rests a hair
    // past it, and the task layer reads the jaw's opening from the drawn figure.
    if (m.archetype === "quad-arm" && "arm.jaw" in angles) angles["arm.jaw"] = Math.max(0, Math.min(Math.PI / 2, angles["arm.jaw"]!));
    // body_v: world linear velocity, then body angular velocity.
    const rot = quatMatrix(...quat);
    const wz = rot[6]! * v[3]! + rot[7]! * v[4]! + rot[8]! * v[5]!;
    const c = Math.cos(yaw), s = Math.sin(yaw);
    const tz = q[2]!;
    let controller: ControllerState;
    let station: [number, number];
    let vx: number, vy: number;
    if (m.damped) {
      const prev = m.lastController!;
      station = [q[0]!, q[1]!];
      vx = v[0]!;
      vy = v[1]!;
      controller = {
        com: [q[0]!, q[1]!, q[2]!],
        comVel: [v[0]!, v[1]!, v[2]!],
        dcm: [q[0]!, q[1]!],
        dcmRef: [q[0]!, q[1]!],
        vrp: [q[0]!, q[1]!],
        standing: false,
        stepsTaken: prev.stepsTaken,
        qpFailures: prev.qpFailures,
        feet: Array.from({ length: prev.footCount }, () => ({
          stance: false, fz: 0, plan: null, at: [q[0]!, q[1]!] as [number, number],
        })),
        station: [q[0]!, q[1]!],
      };
    } else {
      controller = readControllerState(this.world, id);
      // Where the robot stands: where its body rests over its feet (a humanoid's pelvis rests some 3.5 cm behind the
      // middle of its feet), as a figure's root stands at its dock; the controller places its feet so for a stance target.
      station = Number.isFinite(controller.station[0]) && Number.isFinite(controller.station[1])
        ? [controller.station[0], controller.station[1]] : [q[0]!, q[1]!];
      // Walking, the body's travel is its centre of mass's (the pelvis sways over the feet by several cm/s as it
      // balances). Standing, every foot planted, the place it stands on (`station`) is still: the centre of mass moving
      // over the feet as an arm works, or as the body leans, is no travel.
      const still = controller.standing && controller.feet.every((f) => f.stance);
      vx = still ? 0 : controller.comVel[0];
      vy = still ? 0 : controller.comVel[1];
    }
    return {
      t: [q[0]!, q[1]!, q[2]!], q: quat, yaw, roll, pitch, heave: tz - m.standHeight,
      vxBody: c * vx + s * vy, vyBody: -s * vx + c * vy,
      yawRate: wz,
      // Figure roll is about the forward axis (URDF x), figure pitch about its right axis (URDF −y).
      rollRate: v[3]!, pitchRate: -v[4]!,
      angles, station, controller,
      fallen: m.damped || isFallenPose(q, m.standHeight),
      bumper: { ...m.bump, sinceSpawn: { ...m.contactHistory } },
      ...(m.torque && { torque: structuredClone(m.torque) }),
      ...(this.options.slipReadback && m.slip && { slip: m.stances.reduce(addStance, { ...m.slip }) }),
    };
  }

  /**
   * A robot's bumper as the world read it over every substep since it was last taken: the strongest total force
   * between one of its links and one other body. The world leaves out the floor and what the robot stands on (its feet
   * on what they stand on, and any link on the floor itself: the G1's shins brush it as it walks, 55 to 114 N a step,
   * and were read as bumps against something). A fall is the reading's `fallen`.
   */
  private bumperOf(m: Member): BumperTick {
    const b = readBumper(this.world!, m.id), lo = m.linkRange[0];
    const name = (k: number) => m.linkNames[k - lo] ?? null;
    const at = { lastN: b.lastN, impulseNs: b.impulseNs, substepS: b.peakN > 0 ? b.substepS : b.minSubstepS };
    if (b.peakN > 0) {
      return { forceN: b.peakN, point: [b.point[0], b.point[1]], link: name(b.link), with: this.linkOwner(b.other, m), ...at };
    }
    if (b.selfPeakN > 0) return { forceN: b.selfPeakN, point: null, link: name(b.selfLink), with: "self", ...at };
    return { ...NO_BUMP, ...at };
  }

  /** What world link `k` belongs to, seen from robot `m`: "static", "self", or the owning robot's id. */
  private linkOwner(k: number, m: Member): string {
    if (k < 0) return "static";
    if (k >= m.linkRange[0] && k < m.linkRange[1]) return "self";
    for (const [id, o] of this.members) if (k >= o.linkRange[0] && k < o.linkRange[1]) return id;
    return "static";
  }

  /** Link poses of one robot as `[x, y, z, qw, qx, qy, qz]` by link name, for checks. */
  linkPoses(id: string): Map<string, number[]> {
    const m = this.members.get(id);
    const out = new Map<string, number[]>();
    if (!m || !this.world) return out;
    const p = this.world.link_poses();
    for (let k = m.linkRange[0]; k < m.linkRange[1]; k++) out.set(m.linkNames[k - m.linkRange[0]]!, Array.from(p.subarray(7 * k, 7 * k + 7)));
    return out;
  }

  /**
   * The mass [kg] a contact at kitchen point `p` of a robot's figure link would meet along the unit direction `u`, from
   * the world's own mass matrix at the last step. Null for a robot the world does not hold or a link it does not have;
   * it throws on a world package built before the export.
   */
  effectiveMass(id: string, figureLink: string, p: readonly [number, number, number], u: readonly [number, number, number]): number | null {
    const link = this.members.get(id)?.linkOfFigure.get(figureLink);
    if (!this.world || link === undefined) return null;
    if (!this.world.point_effective_mass) throw new Error("this world package has no point_effective_mass");
    return this.world.point_effective_mass(id, link, p[0], p[1], p[2], u[0], u[1], u[2]);
  }

  narrowphaseErrors(): number {
    return this.world?.narrowphase_error_count() ?? 0;
  }

  /** Contacts in the last substep, substeps split so far, narrowphase refusals so far. */
  diagnostics(): WorldDiagnostics {
    const pairs = new Map<string, number>();
    if (this.world) {
      const names = this.world.link_names(), c = this.world.contacts();
      for (let i = 0; i + 18 <= c.length; i += 18) {
        const name = (k: number) => (k < 0 ? "static" : names[k] ?? String(k));
        const key = [name(c[i]!), name(c[i + 1]!)].sort().join(" | ");
        pairs.set(key, (pairs.get(key) ?? 0) + 1);
      }
    }
    return {
      contacts: this.world?.contact_count() ?? 0,
      splits: this.world?.split_substeps() ?? 0,
      culled: this.world?.contacts_culled() ?? 0,
      narrowphaseErrors: this.world?.narrowphase_error_count() ?? 0,
      pairs: [...pairs].sort((a, b) => b[1] - a[1]).slice(0, 6),
      robots: [...this.members.keys()].map((id) => {
        const r = this.read(id)!;
        const tilt = Math.acos(Math.max(-1, Math.min(1, quatMatrix(...r.q)[8]!))) * 180 / Math.PI;
        return [id, Math.round(r.t[2] * 1000) / 1000, Math.round(tilt * 10) / 10, r.fallen] as [string, number, number, boolean];
      }),
    };
  }

  /** A fixture box, or a wet zone of the floor for a `hazard-floor-<zone>` box: the zones this fleet was given keep
   * their frictions, and the hazard adds the others. */
  private addBox(w: KitchenWorldHandle, b: WorldBox) {
    const zone = hazardFloorZone(b);
    if (!zone) {
      addFixture(w, b);
      return;
    }
    if (!w.set_floor_zones) throw new Error("This kitchen world has no floor zones");
    this.hazardZones.push(zone);
    const given = this.options.floorZones ?? [];
    w.set_floor_zones(floorZoneRows([...given, ...this.hazardZones.filter((z) => !given.some((g) => g.id === z.id))]));
  }

  reset() {
    this.dispose();
    this.completedDrives.length = 0;
    this.builds = 0;
    this.lastStepMs = 0;
  }

  dispose() {
    this.world?.free();
    this.world = null;
    this.members.clear();
    this.key = "";
  }
}
