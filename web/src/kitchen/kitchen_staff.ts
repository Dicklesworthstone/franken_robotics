/**
 * Kitchen staff: FrankenSim's anthropometric chef rigs walking, carrying and prepping in the /kitchen scene.
 *
 * Source. The rigs are frankensim `assets/kitchens/staff/` exactly: `chef_rig_p05/p50/p95.glb` and
 * `staff_rig_manifest.json` (schema `fs.kitchen.staff_rig.v1`, copied byte for byte into
 * `web/static/kitchen/staff/`). Locomotion, gait, arm and leg IK, torso reach, centre-of-mass balance, carry
 * and knife-guard rules are ported from frankensim `crates/fs-mbd/src/kitchen_human/ik.rs`
 * (`solve_whole_body_pose`, `update_bipedal_gait`, `solve_arm_2link_ik`) and `kitchen_human.rs`
 * (`WalkTo` / `HeavyDualHandCarry` stepping: 0.025 m stop radius, 0.05 m arrival radius, 4 rad/s walking turn,
 * 3 rad/s arrival turn, carry speed `max(0.78 v, 0.45)`). Collision capsules are the manifest's 15 per rig,
 * with upstream `build_body_capsules_world` ids and radii, posed by the same bones that skin the mesh.
 *
 * Upstream's solver returns joint positions that are not one rigid skeleton, which a skinned mesh needs. Where
 * that matters this port departs from upstream, and says so here:
 *  1. Swing feet travel continuously from lift-off to touchdown. A foot touches down 0.6 step ahead of the root
 *     along the direction of travel and lifts 0.4 step behind it, which keeps hip extension inside the manifest's
 *     -15 degree limit (upstream plants 0.14 step ahead, which leaves the stance foot 0.36 m behind and makes the
 *     next swing foot jump back by about 0.3 m).
 *  2. The pelvis lowers just enough that both feet stay within 0.995 of leg length (upstream keeps hip height and
 *     clamps the leg, so its ankles leave their anchors late in stance).
 *  3. Free arms hang relaxed (elbow bent 25 degrees), swing opposite to the legs and hang symmetrically when
 *     standing. Upstream holds free hands 0.14 m above knuckle height, which bends the elbows to about 90 degrees and
 *     drives the shoulder to its -45 degree flexion limit; it swings the arm on the same side as the swinging leg;
 *     and it holds the right hand 0.12 m further forward than the left when standing.
 *  2b. A planted foot pivots on its ball (heel rise) or heel (toe rise) once the ankle reaches the end of its
 *     range, and a swinging foot pitches into range, so measured ankle angles stay inside the manifest's limits.
 *  4. The chest turns towards the hands' side (upstream's shoulder placement turns it away, opposite to the sign
 *     its neck yaw uses).
 *  5. Settling steps, not a snap, bring the feet back under the body after arriving or turning on the spot.
 *  6. Speed changes at up to 1.5 m/s^2, braking to stop at the goal (upstream starts and stops at full speed, which
 *     makes the first step from standing last 0.16 s).
 *  7. Hands land on their targets: fs-mbd's arm solver chooses the elbow direction, and an exact two-bone solve
 *     then places the grip on the target when it is in reach (upstream's four damped iterations leave carry grips
 *     3.5 to 4.6 cm short).
 *  8. The torso hinges further forward when a task target is out of the arms' reach from the upright shoulders
 *     (upstream flexes only by the forward distance, so a tall cook at a low board stays out of reach). Targets
 *     still out of reach are approached with a soft limit, so the elbow never snaps straight.
 *  9. Prep gestures beyond fs-mbd's chop. Each gesture names the socket it controls (pinch_grip_R for a grasp,
 *     stir, ladle or wash; grip_R for the default chop) and the arm solve places that socket, not the palm, on its
 *     target, with the wrist angle the gesture asks for.
 * 10. The balance shift and the torso hinge answer only a centre of mass ahead of or behind the feet. They move it
 *     fore and aft only. On a turning step it can leave the feet sideways instead, and upstream's fallback then
 *     slides the pelvis up to 0.12 m towards the feet's midpoint: forward, into a pan held in both hands.
 * Bone lengths are the GLB's; every reported joint angle, foot skate, gaze error and blade clearance is measured
 * from the posed bones, not copied from the commanded value.
 *
 * Frame. Kitchen x/y on the floor, z up, metres; yaw 0 faces +x. This is the rig's Blender frame and the frame of
 * `RobotPacket`. A three.js point is `(x, z, -y)`, which is the manifest's `blender_to_gltf_matrix`.
 */

import { handModel, handPoses, type StaffDigitAngles } from './staff_hand_contacts';
import { solidGap, type RigidPose } from './spatial_contacts';

export type Vec3 = [number, number, number];
/** Quaternion in three.js order: x, y, z, w. */
export type Quat = [number, number, number, number];

export const STAFF_MANIFEST_SCHEMA_ID = 'fs.kitchen.staff_rig.v1';
export const STAFF_PRESETS = ['p05', 'p50', 'p95'] as const;
export type StaffPreset = (typeof STAFF_PRESETS)[number];
export type StaffActivity = 'walk' | 'carry' | 'prep';
/** How a carry is held (`StaffDispatch.carry_hand`). */
export type StaffCarryHand = 'both' | 'right';
/**
 * What the hands do at a prep work point:
 * - `chop` (default): fs-mbd KnifePinchAndClaw. The right grip chops 7 cm right of the work point, and the left
 *   claw stays at least 25 mm behind the blade.
 * - `touch`: pinch_grip_R held still exactly on the work point (grasp, press, place). The left hand hangs free.
 * - `stir`: pinch_grip_R circles the work point (radius 35 mm, 0.7 Hz). The left hand hangs free.
 * - `wash`: both hands scrub around the work point, 60 mm either side of it, 30 mm fore and aft at 1.4 Hz, with
 *   the wrists rocking 10 degrees.
 * - `ladle`: pinch_grip_R scoops from the work point along a 0.10 m-radius arc towards the body and up (0.9 rad,
 *   0.4 Hz), tilting the wrist up to 25 degrees.
 */
export type StaffGesture = 'chop' | 'touch' | 'stir' | 'wash' | 'ladle';
export const STAFF_GESTURES: readonly StaffGesture[] = ['chop', 'touch', 'stir', 'wash', 'ladle'];
export type StaffPart = 'torso' | 'head' | 'arm' | 'hand' | 'leg' | 'foot';
export type StaffPhase = 'walking' | 'turning' | 'settling' | 'standing' | 'holding' | 'working';
export type StanceFoot = 'both' | 'left' | 'right';

/** fs-mbd kitchen_human constants. */
export const FOOT_SWING_CLEARANCE_M = 0.065;
export const MAX_FOOT_SKATE_M = 0.005;
export const MAX_STANCE_FOOT_Z_ERR_M = 0.001;
export const MIN_CLAW_BLADE_OFFSET_M = 0.025;
export const HEAVY_DUAL_HAND_THRESHOLD_KG = 5.0;
export const MAX_JOINT_OMEGA_RAD_S = 8.0;
/** fs-mbd `kitchen_human_motion` scenarios walk staff at 0.95 to 1.1 m/s. */
export const DEFAULT_MAX_WALK_SPEED_M_S = 1.05;
/** The walk speed a dispatch that names none uses [m/s]: the default, unless a shift scenario sets another
 * (`shift_factors.ts`, the headless runner's `--factors`). */
let scenarioWalkSpeedMps = DEFAULT_MAX_WALK_SPEED_M_S;
export function setScenarioWalkSpeed(mps: number = DEFAULT_MAX_WALK_SPEED_M_S) {
  if (!Number.isFinite(mps) || mps <= 0 || mps > 2) throw new RangeError(`staff walk speed ${mps} m/s is outside (0, 2]`);
  scenarioWalkSpeedMps = mps;
}
const WALK_TURN_RATE_RAD_S = 4.0;
const ARRIVE_TURN_RATE_RAD_S = 3.0;
const STOP_RADIUS_M = 0.025;
const ARRIVE_RADIUS_M = 0.05;
/** Body masses from fs-mbd `AnthropometricPreset::profile`; the manifest carries none. */
const BODY_MASS_KG: Record<StaffPreset, number> = {p05: 52.0, p50: 74.0, p95: 96.0};

const SETTLE_SPEED_M_S = 0.6;
const SETTLE_CLEARANCE_M = 0.035;
const SETTLE_TOLERANCE_M = 0.06;
const SETTLE_YAW_TOLERANCE_RAD = 0.35;
const LEG_REACH_FRACTION = 0.995;
const HAND_TARGET_SPEED_M_S = 2.5;
// A deliberate set-down must be able to brake to rest within the remaining reach.
const TOUCH_BRAKE_M_S2 = 6;
const TORSO_RATE_RAD_S = 1.5;
const NECK_RATE_RAD_S = 4.0;
const MAX_RIGHT_ELBOW_SWIVEL_RAD = 2.65;
const ELBOW_SWIVEL_RATE_RAD_S = 2.4;
const PELVIS_SHIFT_RATE_M_S = 0.5;
const STRIDE_LEAD_RATE_M_S = 2.0;
/** Touchdown lead as a fraction of the step (correction 1). */
const TOUCHDOWN_LEAD_STEPS = 0.6;
const CHOP_HZ = 2.2;
const RELAXED_ELBOW_DEG = 25;
const WALK_ACCEL_M_S2 = 1.5;
/** A hand moving between a free hang and a task grip takes this long, starting and ending at rest [s]. */
const HAND_TRANSITION_S = 0.6;
/**
 * One-handed carry (`carry_hand: 'right'`): the right pinch is held at chest height, this share of the way from the
 * elbow to the shoulder height (p50: 1.247 m), in front of the right chest.
 */
export const STAFF_CHEST_CARRY_SHARE = 0.52;
/** Of the one-handed hold: distance in front of the torso surface and right of the midline, at p50 size [m]. */
const CHEST_CARRY_AHEAD_M = 0.12;
export const CHEST_CARRY_RIGHT_M = 0.12;
/** Working distance between the posed chest and the rear of a loaded vessel [m]. */
export const CARRY_CHEST_CLEARANCE_M = 0.04;
/**
 * The tucked free hand (`free_hand: 'tuck'`): its grip rests this far in front of the torso surface at p50 size [m],
 * this fraction of the torso radius left of the midline, and this share of the way from elbow to shoulder height.
 */
const TUCK_AHEAD_M = 0.05;
const TUCK_RIGHT_FRACTION = 0.55;
const TUCK_HEIGHT_SHARE = 0.6;
/** Share of the hand-over by which a tucking hand's rise leads its forward travel. */
const TUCK_RISE_LEAD = 0.1;
/** Forward reach of a two-handed carry's load from the hips, for the balance model [m]. */
const BOTH_CARRY_AHEAD_M = 0.24;
/** Arm reach the torso hinge aims a task target inside, and where the soft reach limit starts (fractions). */
const ARM_TASK_REACH = 0.94;
const ARM_SOFT_FRACTION = 0.04;
/** Gesture paths (correction 9). */
const CHOP_SIDE_M = 0.07;
const STIR_RADIUS_M = 0.035;
const STIR_HZ = 0.7;
const WASH_HALF_SPAN_M = 0.06;
const WASH_AMPLITUDE_M = 0.03;
const WASH_HZ = 1.4;
const WASH_WRIST_RAD = 10 * (Math.PI / 180);
const LADLE_RADIUS_M = 0.1;
const LADLE_SWEEP_RAD = 0.9;
const LADLE_HZ = 0.4;
const LADLE_WRIST_RAD = 25 * (Math.PI / 180);
const WRIST_RATE_RAD_S = 3;
/** Fraction of a swing over which a toe bent at lift-off straightens. */
const TOE_RELAX_SWING = 0.5;
/**
 * Final fraction of a swing over which the toe bends to lie flat under a heel that will land raised (a backward or
 * turning step lands ball first), so touchdown does not snap it.
 */
const TOE_LAND_SWING = 0.5;
/** Length of a step taken straight backward, as a fraction of the forward step. */
const BACKSTEP_LENGTH_SCALE = 0.45;
/** A swing target keeps clear across the body of a stance foot pointing within this of the facing [rad]. */
const CROSS_GUARD_YAW_RAD = 0.2;
const MAX_HEEL_RISE_RAD = 30 * (Math.PI / 180);
const MAX_TOE_RISE_RAD = 15 * (Math.PI / 180);
/** A swinging foot, free of the floor, pitches no faster than this [rad/s]. */
const SWING_FOOT_PITCH_RATE_RAD_S = 6;
const CHOP_LIFT_M = 0.03;

// ---------------------------------------------------------------------------------------------------------------
// Manifest

export interface StaffManifestBone {
  name: string;
  parent: string | null;
  head_blender_m: Vec3;
  tail_blender_m: Vec3;
  length_m: number;
  use_deform: boolean;
}
export interface StaffManifestCapsule {
  bone_name: string;
  capsule_id: string;
  p0_m: Vec3;
  p1_m: Vec3;
  radius_m: number;
}
export interface StaffManifestRig {
  preset_key: StaffPreset;
  label: string;
  anthropometric_id: string;
  anthropometrics_si: Record<string, number>;
  bones: StaffManifestBone[];
  collision_capsules: StaffManifestCapsule[];
  joint_rom_deg: Record<string, [number, number]>;
  glb_filename: string;
  glb_sha256_hex: string;
  glb_bytes: number;
}
export interface StaffRigManifest {
  schema_id: string;
  schema_version: number;
  required_bone_names: string[];
  rigs: Record<StaffPreset, StaffManifestRig>;
}

const ANTHRO_KEYS = [
  'standing_height_m', 'eye_height_m', 'shoulder_height_m', 'elbow_height_m', 'knuckle_height_m', 'hip_height_m',
  'knee_height_m', 'ankle_height_m', 'shoulder_breadth_m', 'chest_depth_m', 'upper_arm_m', 'forearm_m',
  'hand_length_m', 'shoe_length_m', 'shoe_width_m', 'torso_capsule_radius_m',
] as const;
const ROM_KEYS = [
  'neck_pitch', 'neck_yaw', 'shoulder_flex', 'shoulder_abd', 'elbow_flex', 'wrist_flex', 'torso_flex', 'torso_yaw',
  'hip_flex', 'knee_flex', 'ankle_pitch',
] as const;
type RomKey = (typeof ROM_KEYS)[number];
export type JointRom = Record<RomKey, [number, number]>;
/** The capsule ids upstream `build_body_capsules_world` emits, in its order. */
export const STAFF_CAPSULE_IDS = [
  'torso_lower', 'torso_upper', 'head_neck', 'upper_arm_L', 'upper_arm_R', 'forearm_L', 'forearm_R', 'hand_L',
  'hand_R', 'thigh_L', 'thigh_R', 'shin_L', 'shin_R', 'foot_L', 'foot_R',
] as const;
const SOCKET_NAMES = ['gaze_target', 'carry_chest', 'grip_L', 'grip_R', 'claw_grip_L', 'pinch_grip_R'] as const;
export type StaffSocket = (typeof SOCKET_NAMES)[number] | 'pinch_grip_L';

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
const isFiniteNumber = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const isVec3 = (v: unknown): v is Vec3 => Array.isArray(v) && v.length === 3 && v.every(isFiniteNumber);

/** Validate the FrankenSim staff manifest; throws with the first problem found. */
export function parseStaffManifest(json: unknown): StaffRigManifest {
  const fail = (why: string): never => {
    throw new Error(`staff_rig_manifest: ${why}`);
  };
  if (!isRecord(json)) return fail('not an object');
  if (json.schema_id !== STAFF_MANIFEST_SCHEMA_ID) fail(`schema_id ${String(json.schema_id)} is not ${STAFF_MANIFEST_SCHEMA_ID}`);
  if (json.schema_version !== 1) fail(`schema_version ${String(json.schema_version)} is not 1`);
  const required = json.required_bone_names;
  if (!Array.isArray(required) || !required.every(n => typeof n === 'string')) return fail('required_bone_names missing');
  if (!isRecord(json.rigs)) return fail('rigs missing');
  for (const preset of STAFF_PRESETS) {
    const rig = json.rigs[preset];
    if (!isRecord(rig)) return fail(`rig ${preset} missing`);
    if (rig.preset_key !== preset) fail(`rig ${preset} has preset_key ${String(rig.preset_key)}`);
    const anthro = rig.anthropometrics_si;
    if (!isRecord(anthro)) return fail(`${preset}: anthropometrics_si missing`);
    for (const key of ANTHRO_KEYS) if (!isFiniteNumber(anthro[key]) || anthro[key] <= 0) fail(`${preset}: ${key} invalid`);
    const rom = rig.joint_rom_deg;
    if (!isRecord(rom)) return fail(`${preset}: joint_rom_deg missing`);
    for (const key of ROM_KEYS) {
      const r = rom[key];
      const [lo, hi] = Array.isArray(r) ? (r as unknown[]) : [];
      if (!Array.isArray(r) || r.length !== 2 || !isFiniteNumber(lo) || !isFiniteNumber(hi) || lo > hi) fail(`${preset}: rom ${key} invalid`);
    }
    const bones = rig.bones;
    if (!Array.isArray(bones)) return fail(`${preset}: bones missing`);
    const seen = new Set<string>();
    for (const b of bones) {
      if (!isRecord(b) || typeof b.name !== 'string') return fail(`${preset}: malformed bone`);
      if (!isVec3(b.head_blender_m) || !isVec3(b.tail_blender_m) || !isFiniteNumber(b.length_m)) fail(`${preset}: bone ${b.name} geometry`);
      if (b.parent !== null && (typeof b.parent !== 'string' || !seen.has(b.parent))) fail(`${preset}: bone ${b.name} parent ${String(b.parent)} not listed before it`);
      const len = Math.hypot(...sub(b.tail_blender_m as Vec3, b.head_blender_m as Vec3));
      if (Math.abs(len - (b.length_m as number)) > 1e-4) fail(`${preset}: bone ${b.name} length ${len} vs ${String(b.length_m)}`);
      seen.add(b.name);
    }
    for (const name of required as string[]) if (!seen.has(name)) fail(`${preset}: required bone ${name} missing`);
    const caps = rig.collision_capsules;
    if (!Array.isArray(caps)) return fail(`${preset}: collision_capsules missing`);
    const ids = caps.map(c => (isRecord(c) ? c.capsule_id : undefined));
    if (ids.join() !== STAFF_CAPSULE_IDS.join()) fail(`${preset}: capsule ids ${ids.join()} differ from fs-mbd's fifteen`);
    for (const c of caps as Record<string, unknown>[]) {
      if (typeof c.bone_name !== 'string' || !seen.has(c.bone_name)) fail(`${preset}: capsule ${String(c.capsule_id)} bone`);
      if (!isVec3(c.p0_m) || !isVec3(c.p1_m) || !isFiniteNumber(c.radius_m) || c.radius_m <= 0) fail(`${preset}: capsule ${String(c.capsule_id)} geometry`);
    }
    if (typeof rig.glb_filename !== 'string' || typeof rig.glb_sha256_hex !== 'string' || !/^[0-9a-f]{64}$/.test(rig.glb_sha256_hex)) fail(`${preset}: glb identity`);
    if (!isFiniteNumber(rig.glb_bytes)) fail(`${preset}: glb_bytes`);
  }
  return json as unknown as StaffRigManifest;
}

/** SHA-256 of a GLB against the manifest; throws on mismatch. Uses WebCrypto (browser and Bun). */
export async function verifyStaffGlb(manifest: StaffRigManifest, preset: StaffPreset, bytes: ArrayBuffer): Promise<void> {
  const rig = manifest.rigs[preset];
  if (bytes.byteLength !== rig.glb_bytes) throw new Error(`${rig.glb_filename}: ${bytes.byteLength} bytes, manifest says ${rig.glb_bytes}`);
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  const hex = Array.from(digest, b => b.toString(16).padStart(2, '0')).join('');
  if (hex !== rig.glb_sha256_hex) throw new Error(`${rig.glb_filename}: sha256 ${hex} is not the manifest's ${rig.glb_sha256_hex}`);
}

// ---------------------------------------------------------------------------------------------------------------
// Vector and quaternion helpers

const add = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const sub = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const scale = (a: Vec3, s: number): Vec3 => [a[0] * s, a[1] * s, a[2] * s];
const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: Vec3, b: Vec3): Vec3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const norm = (a: Vec3) => Math.hypot(a[0], a[1], a[2]);
const dist = (a: Vec3, b: Vec3) => norm(sub(a, b));
const unit = (a: Vec3): Vec3 => {
  const n = norm(a);
  return n > 1e-12 ? scale(a, 1 / n) : [0, 0, 0];
};
const clamp = (x: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, x));
const DEG = 180 / Math.PI;
const RAD = Math.PI / 180;
const wrapAngle = (a: number) => Math.atan2(Math.sin(a), Math.cos(a));
const angleDelta = (from: number, to: number) => wrapAngle(to - from);
const approach = (cur: number, target: number, maxStep: number) => cur + clamp(target - cur, -maxStep, maxStep);
const approachVec = (cur: Vec3, target: Vec3, maxStep: number): Vec3 => {
  const d = sub(target, cur);
  const n = norm(d);
  return n <= maxStep || n < 1e-12 ? target : add(cur, scale(d, maxStep / n));
};
const smoothstep = (u: number) => u * u * (3 - 2 * u);

const AXIS_X: Vec3 = [1, 0, 0];
const AXIS_Y: Vec3 = [0, 1, 0];
const AXIS_Z: Vec3 = [0, 0, 1];
export const QUAT_IDENTITY: Quat = [0, 0, 0, 1];

function qMul(a: Quat, b: Quat): Quat {
  const [ax, ay, az, aw] = a;
  const [bx, by, bz, bw] = b;
  return [
    aw * bx + ax * bw + ay * bz - az * by,
    aw * by - ax * bz + ay * bw + az * bx,
    aw * bz + ax * by - ay * bx + az * bw,
    aw * bw - ax * bx - ay * by - az * bz,
  ];
}
function qNormalize(q: Quat): Quat {
  const n = Math.hypot(q[0], q[1], q[2], q[3]);
  return n > 1e-12 ? [q[0] / n, q[1] / n, q[2] / n, q[3] / n] : [0, 0, 0, 1];
}
const qConj = (q: Quat): Quat => [-q[0], -q[1], -q[2], q[3]];
function qAxis(axis: Vec3, angle: number): Quat {
  const s = Math.sin(angle / 2);
  return [axis[0] * s, axis[1] * s, axis[2] * s, Math.cos(angle / 2)];
}
/** Rotate `v` by unit quaternion `q`. */
export function qRotate(q: Quat, v: Vec3): Vec3 {
  const u: Vec3 = [q[0], q[1], q[2]];
  const t = scale(cross(u, v), 2);
  return add(add(v, scale(t, q[3])), cross(u, t));
}
/** Shortest rotation taking unit vector `a` to unit vector `b`. */
function qFromTo(a: Vec3, b: Vec3): Quat {
  const d = dot(a, b);
  if (d < -1 + 1e-12) {
    let axis = cross(AXIS_X, a);
    if (norm(axis) < 1e-6) axis = cross(AXIS_Y, a);
    return qAxis(unit(axis), Math.PI);
  }
  const c = cross(a, b);
  return qNormalize([c[0], c[1], c[2], 1 + d]);
}
/** Geodesic angle between two rotations [rad]. */
export function qAngle(a: Quat, b: Quat): number {
  const d = Math.abs(a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]);
  return 2 * Math.acos(Math.min(1, d));
}

// ---------------------------------------------------------------------------------------------------------------
// Rig

export interface StaffRoot {
  x: number;
  y: number;
  yaw: number;
}

interface Profile {
  H: number;
  eye: number;
  shoulder: number;
  elbow: number;
  knuckle: number;
  hip: number;
  ankle: number;
  breadth: number;
  chest: number;
  upperArm: number;
  forearm: number;
  hand: number;
  shoeLength: number;
  shoeWidth: number;
  torsoRadius: number;
  mass: number;
  scale: number;
}

interface RigBone {
  name: string;
  parent: number;
  head: Vec3;
  tail: Vec3;
}

interface RigCapsule {
  capsule_id: string;
  part: StaffPart;
  bone: string;
  radius_m: number;
  p0: Vec3;
  p1: Vec3;
  b0: number;
  b1: number;
}

/** One FrankenSim rig prepared for posing. */
export interface StaffRig {
  preset: StaffPreset;
  label: string;
  profile: Readonly<Profile>;
  rom: JointRom;
  bones: readonly RigBone[];
  boneIndex: ReadonlyMap<string, number>;
  capsules: readonly RigCapsule[];
  glbFilename: string;
}

function partOf(capsuleId: string): StaffPart {
  if (capsuleId.startsWith('torso')) return 'torso';
  if (capsuleId === 'head_neck') return 'head';
  if (capsuleId.startsWith('upper_arm') || capsuleId.startsWith('forearm')) return 'arm';
  if (capsuleId.startsWith('hand')) return 'hand';
  if (capsuleId.startsWith('foot')) return 'foot';
  return 'leg';
}

function segmentDistance(p: Vec3, a: Vec3, b: Vec3): number {
  const ab = sub(b, a);
  const t = clamp(dot(sub(p, a), ab) / Math.max(dot(ab, ab), 1e-18), 0, 1);
  return dist(p, add(a, scale(ab, t)));
}

export function prepareStaffRig(manifest: StaffRigManifest, preset: StaffPreset): StaffRig {
  const m = manifest.rigs[preset];
  const a = m.anthropometrics_si as Record<(typeof ANTHRO_KEYS)[number], number>;
  const profile: Profile = {
    H: a.standing_height_m,
    eye: a.eye_height_m,
    shoulder: a.shoulder_height_m,
    elbow: a.elbow_height_m,
    knuckle: a.knuckle_height_m,
    hip: a.hip_height_m,
    ankle: a.ankle_height_m,
    breadth: a.shoulder_breadth_m,
    chest: a.chest_depth_m,
    upperArm: a.upper_arm_m,
    forearm: a.forearm_m,
    hand: a.hand_length_m,
    shoeLength: a.shoe_length_m,
    shoeWidth: a.shoe_width_m,
    torsoRadius: a.torso_capsule_radius_m,
    mass: BODY_MASS_KG[preset],
    scale: a.standing_height_m / 1.715,
  };
  const boneIndex = new Map<string, number>();
  const bones: RigBone[] = m.bones.map((b, i) => {
    boneIndex.set(b.name, i);
    return {name: b.name, parent: b.parent === null ? -1 : boneIndex.get(b.parent)!, head: b.head_blender_m, tail: b.tail_blender_m};
  });
  const children = (i: number) => bones.flatMap((b, j) => (b.parent === i ? [j] : []));
  const descendants = (i: number): number[] => children(i).flatMap(c => [c, ...descendants(c)]);
  // Each capsule end rides on the bone whose rest segment it lies on: the capsule's bone, its parent or a
  // descendant (ties go to the capsule's own bone). This keeps volumes and skin on the same bones.
  const attach = (point: Vec3, bone: number) => {
    const parent = bones[bone]!.parent;
    const candidates = [bone, ...(parent >= 0 ? [parent] : []), ...descendants(bone)];
    let best = bone;
    let bestD = Infinity;
    for (const c of candidates) {
      const b = bones[c]!;
      const d = segmentDistance(point, b.head, b.tail);
      if (d < bestD - 1e-9) {
        best = c;
        bestD = d;
      }
    }
    return best;
  };
  const capsules: RigCapsule[] = m.collision_capsules.map(c => {
    const bone = boneIndex.get(c.bone_name)!;
    return {
      capsule_id: c.capsule_id,
      part: partOf(c.capsule_id),
      bone: c.bone_name,
      radius_m: c.radius_m,
      p0: c.p0_m,
      p1: c.p1_m,
      b0: attach(c.p0_m, bone),
      b1: attach(c.p1_m, bone),
    };
  });
  return {
    preset,
    label: m.label,
    profile,
    rom: m.joint_rom_deg as JointRom,
    bones,
    boneIndex,
    capsules,
    glbFilename: m.glb_filename,
  };
}

const bone = (rig: StaffRig, name: string) => {
  const i = rig.boneIndex.get(name);
  if (i === undefined) throw new Error(`staff rig ${rig.preset} has no bone ${name}`);
  return i;
};

/** fs-mbd `cook_local_to_world`: local x right, y forward, z up. */
export function cookLocalToWorld(root: StaffRoot, local: Vec3): Vec3 {
  const s = Math.sin(root.yaw);
  const c = Math.cos(root.yaw);
  return [root.x + local[1] * c + local[0] * s, root.y + local[1] * s - local[0] * c, local[2]];
}
/** fs-mbd `world_to_cook_local`. */
export function worldToCookLocal(root: StaffRoot, world: Vec3): Vec3 {
  const s = Math.sin(root.yaw);
  const c = Math.cos(root.yaw);
  const dx = world[0] - root.x;
  const dy = world[1] - root.y;
  return [dx * s - dy * c, dx * c + dy * s, world[2]];
}
/** Rotation taking the rig's frame (facing +y) to the kitchen frame at `yaw` (facing (cos yaw, sin yaw)). */
const yawQuat = (yaw: number) => qAxis(AXIS_Z, yaw - Math.PI / 2);

// ---------------------------------------------------------------------------------------------------------------
// Gait (fs-mbd update_bipedal_gait, with corrections 1 and 5 from the header)

interface FootState {
  /** Floor point under the ankle; z is the lift. */
  pos: Vec3;
  yaw: number;
  liftPos: Vec3;
  liftYaw: number;
}
interface GaitState {
  swing: 'left' | 'right' | null;
  u: number;
  /** Root travel this swing lasts [m]: until the stance foot is (1 - lead) step behind; half a step when settling. */
  swingDist: number;
  /** Gait cycle phase in [0, 1): [0, 0.5) while the right foot swings. */
  phase: number;
  /** World-floor offset ahead of the root at touchdown [m]. Earlier captures store its length along the last stride. */
  lead: [number, number] | number;
  /** Path length left to the goal [m]; touchdowns are not predicted past it. */
  travelLeft: number;
  /** Root speed over swing speed: the root travel per unit of swing progress, as a fraction of swingDist. */
  travelRatio: number;
  left: FootState;
  right: FootState;
}

function kitchenStep(p: Profile) {
  return clamp(0.28 * p.H, 0.42, 0.54);
}

function nominalFoot(root: StaffRoot, p: Profile, side: 'left' | 'right'): Vec3 {
  const hx = 0.215 * p.breadth;
  return cookLocalToWorld(root, [side === 'left' ? -hx : hx, 0, 0]);
}

function footNeedsSettling(foot: FootState, root: StaffRoot, p: Profile, side: 'left' | 'right') {
  const nominal = nominalFoot(root, p, side);
  return (
    Math.hypot(foot.pos[0] - nominal[0], foot.pos[1] - nominal[1]) > SETTLE_TOLERANCE_M ||
    Math.abs(angleDelta(foot.yaw, root.yaw)) > SETTLE_YAW_TOLERANCE_RAD
  );
}

function newGait(root: StaffRoot, p: Profile): GaitState {
  const l = nominalFoot(root, p, 'left');
  const r = nominalFoot(root, p, 'right');
  return {
    swing: null,
    u: 0,
    swingDist: 0,
    phase: 0,
    lead: [0, 0],
    travelLeft: 0,
    travelRatio: 0,
    left: {pos: l, yaw: root.yaw, liftPos: l, liftYaw: root.yaw},
    right: {pos: r, yaw: root.yaw, liftPos: r, liftYaw: root.yaw},
  };
}

/** Root travel left before the current swing touches down [m]. */
function swingAhead(g: GaitState, walking: boolean) {
  return walking ? Math.min((1 - clamp(g.u, 0, 1)) * g.swingDist * g.travelRatio, g.travelLeft) : 0;
}

function strideLead(g: GaitState, direction: [number, number]): [number, number] {
  return typeof g.lead === 'number' ? [g.lead * direction[0], g.lead * direction[1]] : g.lead;
}

/**
 * Touchdown point, aimed at where the root will be when the swing ends so the foot lands at rest. It never crosses
 * the other foot: across the body it stays at least a shoe width (+1 cm) on its own side of it, so stepping sideways
 * is a step out with the leading foot and a step together with the trailing one.
 */
function swingTarget(g: GaitState, root: StaffRoot, moveDir: [number, number], walking: boolean, p: Profile, side: 'left' | 'right'): Vec3 {
  const ahead = swingAhead(g, walking);
  const n = nominalFoot({x: root.x + moveDir[0] * ahead, y: root.y + moveDir[1] * ahead, yaw: root.yaw}, p, side);
  const lead = strideLead(g, moveDir);
  const target: Vec3 = [n[0] + lead[0], n[1] + lead[1], 0];
  const other = side === 'left' ? g.right : g.left;
  // Only while the stance foot points where the body faces: mid-turn, across the body means nothing to it.
  if (Math.abs(angleDelta(other.yaw, root.yaw)) > CROSS_GUARD_YAW_RAD) return target;
  const rgt: [number, number] = [Math.sin(root.yaw), -Math.cos(root.yaw)];
  const across = (target[0] - other.pos[0]) * rgt[0] + (target[1] - other.pos[1]) * rgt[1];
  const gap = p.shoeWidth + 0.01;
  const push = side === 'left' ? Math.min(-gap - across, 0) : Math.max(gap - across, 0);
  return [target[0] + rgt[0] * push, target[1] + rgt[1] * push, 0];
}

function stepGait(g: GaitState, root: StaffRoot, speed: number, moveDir: [number, number], travelLeft: number, p: Profile, dt: number) {
  // Steps taken backward (travel against the facing: a backstep, or the first steps of a turn-around) shorten, so a
  // foot touches down within the leg's reach behind the hip; within 90 degrees of the facing the step is unchanged.
  const backward = clamp(-(moveDir[0] * Math.cos(root.yaw) + moveDir[1] * Math.sin(root.yaw)), 0, 1);
  const lengthScale = 1 - (1 - BACKSTEP_LENGTH_SCALE) * backward;
  const step = kitchenStep(p) * lengthScale;
  const walking = speed >= 0.03;
  g.travelLeft = travelLeft;
  // A swing never runs slower than a settling step, so when the root slows to a stop the step in flight finishes
  // at that pace instead of jumping to it.
  // A shorter backward step keeps the forward step's duration (cadence), so its swing floor pace scales with it.
  const effective = Math.max(speed, SETTLE_SPEED_M_S * lengthScale);
  g.travelRatio = walking ? speed / effective : 0;
  // The lead shrinks near the goal, so the last steps shorten and the feet end under the body.
  const leadWanted = walking ? Math.min(TOUCHDOWN_LEAD_STEPS * step, Math.max(travelLeft - swingAhead(g, walking), 0)) : 0;
  // A change of direction cannot move the intended touchdown through half a metre in a single frame.
  const oldLead = strideLead(g, moveDir), wanted: [number, number] = [leadWanted * moveDir[0], leadWanted * moveDir[1]];
  const dx = wanted[0] - oldLead[0], dy = wanted[1] - oldLead[1];
  const span = Math.hypot(dx, dy), stepLimit = STRIDE_LEAD_RATE_M_S * Math.max(dt, 0);
  g.lead = span > stepLimit ? [oldLead[0] + dx * stepLimit / span, oldLead[1] + dy * stepLimit / span] : wanted;
  const foot = (side: 'left' | 'right') => (side === 'left' ? g.left : g.right);
  const begin = (side: 'left' | 'right', u: number) => {
    const f = foot(side);
    f.liftPos = [f.pos[0], f.pos[1], 0];
    f.liftYaw = f.yaw;
    g.swing = side;
    g.u = u;
    if (walking) {
      // The first step from standing is short: it lasts until the stance foot is (1 - lead) step behind.
      const stanceFoot = foot(side === 'left' ? 'right' : 'left');
      const ahead = (stanceFoot.pos[0] - root.x) * moveDir[0] + (stanceFoot.pos[1] - root.y) * moveDir[1];
      // A leading foot stepping out first (sideways) has the whole step to cover: it takes at least half a step. A
      // first step back, landing out of sight on a raised heel, takes at least 0.4 of one.
      const leads = (f.pos[0] - root.x) * moveDir[0] + (f.pos[1] - root.y) * moveDir[1] > ahead;
      g.swingDist = clamp(ahead + (1 - TOUCHDOWN_LEAD_STEPS) * step, (leads ? 0.5 : backward > 0.5 ? 0.4 : 0.2) * step, 1.2 * step);
    } else g.swingDist = 0.5 * step;
  };
  if (g.swing === null) {
    const settleL = footNeedsSettling(g.left, root, p, 'left');
    const settleR = footNeedsSettling(g.right, root, p, 'right');
    if (!walking && !settleL && !settleR) return;
    let side: 'left' | 'right';
    if (walking) {
      // Swing the trailing foot first; stepping mostly sideways, the leading foot steps out first.
      const along = (f: FootState) => (f.pos[0] - root.x) * moveDir[0] + (f.pos[1] - root.y) * moveDir[1];
      const sideways = Math.abs(moveDir[0] * Math.sin(root.yaw) - moveDir[1] * Math.cos(root.yaw)) > Math.SQRT1_2;
      side = along(g.left) <= along(g.right) !== sideways ? 'left' : 'right';
    } else {
      const err = (side: 'left' | 'right') => dist(foot(side).pos, nominalFoot(root, p, side));
      side = settleL && (!settleR || err('left') >= err('right')) ? 'left' : 'right';
    }
    begin(side, 0);
  }
  g.u += (effective * Math.max(dt, 0)) / g.swingDist;
  while (g.swing !== null && g.u >= 1) {
    const planted = g.swing;
    const f = foot(planted);
    const overshoot = (g.u - 1) * g.swingDist; // root travel past touchdown this tick [m]
    g.u = 1;
    f.pos = swingTarget(g, root, moveDir, walking, p, planted);
    f.yaw = root.yaw;
    const other = planted === 'left' ? 'right' : 'left';
    if (walking || footNeedsSettling(foot(other), root, p, other)) {
      begin(other, 0);
      g.u = overshoot / g.swingDist;
    } else {
      g.swing = null;
      g.u = 0;
    }
  }
  if (g.swing !== null) {
    const side = g.swing;
    const f = foot(side);
    const u = clamp(g.u, 0, 1);
    const s = smoothstep(u);
    const target = swingTarget(g, root, moveDir, walking, p, side);
    const clearance = SETTLE_CLEARANCE_M + (FOOT_SWING_CLEARANCE_M - SETTLE_CLEARANCE_M) * clamp(speed / SETTLE_SPEED_M_S, 0, 1);
    const lift = clearance * Math.sin(Math.PI * u);
    f.pos = [f.liftPos[0] + (target[0] - f.liftPos[0]) * s, f.liftPos[1] + (target[1] - f.liftPos[1]) * s, lift];
    f.yaw = f.liftYaw + angleDelta(f.liftYaw, root.yaw) * s;
    g.phase = side === 'right' ? 0.5 * u : 0.5 + 0.5 * u;
  }
}

// ---------------------------------------------------------------------------------------------------------------
// fs-mbd solve_arm_2link_ik, ported line for line (cook-local frame)

interface ArmSolution {
  elbow: Vec3;
  hand: Vec3;
}

function solveArm2Link(shoulder: Vec3, target: Vec3, side: number, p: Profile, rom: JointRom): ArmSolution {
  const l1 = p.upperArm;
  const l2 = p.forearm + 0.48 * p.hand;
  const diff = sub(target, shoulder);
  let d = norm(diff);
  const maxReach = (l1 + l2) * 0.992;
  const minReach = Math.abs(l1 - l2) + 0.04;
  if (d < 1e-6) d = minReach;
  const cd = clamp(d, minReach, maxReach);
  const cosElbow = clamp((l1 * l1 + l2 * l2 - cd * cd) / (2 * l1 * l2), -1, 1);
  const elbowFlexDeg = clamp((Math.PI - Math.acos(cosElbow)) * DEG, rom.elbow_flex[0], rom.elbow_flex[1]);
  const dir = scale(diff, 1 / d);
  const rawFlexDeg = Math.atan2(dir[1], -dir[2]) * DEG;
  const cosAlpha = clamp((l1 * l1 + cd * cd - l2 * l2) / (2 * l1 * cd), -1, 1);
  const alphaDeg = Math.acos(cosAlpha) * DEG;
  const flexDeg = clamp(rawFlexDeg - 0.35 * alphaDeg, rom.shoulder_flex[0], rom.shoulder_flex[1]);
  const outward = side * dir[0];
  const lateralPlane = Math.max(Math.hypot(dir[1], -dir[2]), 1e-4);
  const abdDeg = clamp(Math.atan2(Math.max(outward, 0), lateralPlane) * DEG, rom.shoulder_abd[0], rom.shoulder_abd[1]);
  let fl = flexDeg * RAD;
  let ab = abdDeg * RAD;
  let el = elbowFlexDeg * RAD;
  const evalArm = (fl: number, ab: number, el: number): ArmSolution => {
    const sf = Math.sin(fl);
    const cf = Math.cos(fl);
    const sa = Math.sin(ab);
    const ca = Math.cos(ab);
    const uDir: Vec3 = [side * sa, sf * ca, -cf * ca];
    const elbow = add(shoulder, scale(uDir, l1));
    const sf2 = Math.sin(fl + el);
    const cf2 = Math.cos(fl + el);
    const fDir: Vec3 = [side * sa * 0.65, sf2 * ca, -cf2 * ca];
    const fNorm = Math.max(norm(fDir), 1e-6);
    return {elbow, hand: add(elbow, scale(fDir, l2 / fNorm))};
  };
  const eps = 1e-4;
  const lambda2 = 0.015;
  for (let k = 0; k < 4; k++) {
    const cur = evalArm(fl, ab, el).hand;
    const err = sub(target, cur);
    if (norm(err) < 0.002) break;
    const jf = scale(sub(evalArm(fl + eps, ab, el).hand, cur), 1 / eps);
    const ja = scale(sub(evalArm(fl, ab + eps, el).hand, cur), 1 / eps);
    const je = scale(sub(evalArm(fl, ab, el + eps).hand, cur), 1 / eps);
    const df = dot(jf, err) / (dot(jf, jf) + lambda2);
    const da = dot(ja, err) / (dot(ja, ja) + lambda2);
    const de = dot(je, err) / (dot(je, je) + lambda2);
    fl = clamp(fl + clamp(df, -0.25, 0.25), rom.shoulder_flex[0] * RAD, rom.shoulder_flex[1] * RAD);
    ab = clamp(ab + clamp(da, -0.25, 0.25), rom.shoulder_abd[0] * RAD, rom.shoulder_abd[1] * RAD);
    el = clamp(el + clamp(de, -0.25, 0.25), rom.elbow_flex[0] * RAD, rom.elbow_flex[1] * RAD);
  }
  return evalArm(fl, ab, el);
}

/** Two-bone leg in 3D: knee bends towards `pole`; reproduces fs-mbd `solve_leg_2link_ik` in the sagittal plane. */
function solveLeg(hip: Vec3, ankle: Vec3, l1: number, l2: number, pole: Vec3): Vec3 {
  const d = sub(ankle, hip);
  const n = norm(d);
  const u = n > 1e-9 ? scale(d, 1 / n) : ([0, 0, -1] as Vec3);
  const reach = clamp(n, Math.abs(l1 - l2) + 1e-6, l1 + l2);
  const cosA = clamp((l1 * l1 + reach * reach - l2 * l2) / (2 * l1 * reach), -1, 1);
  const sinA = Math.sqrt(1 - cosA * cosA);
  let perp = sub(pole, scale(u, dot(pole, u)));
  if (norm(perp) < 1e-9) perp = sub(AXIS_Y, scale(u, dot(AXIS_Y, u)));
  return add(hip, scale(add(scale(u, cosA), scale(unit(perp), sinA)), l1));
}

/** Winter anthropometric segment mass fractions matching `fs-mbd::kitchen_human::ik`. */
export const COOK_LEG_MASS_FRACTION = 0.32;
export const COOK_PELVIS_MASS_FRACTION = 0.14;
export const COOK_UPPER_BODY_MASS_FRACTION = 0.54;

/**
 * Project the combined cook + carried-load Center-of-Mass onto the cook-local forward (`+y`)
 * axis [m], weighting anthropometric body segments by `bodyMassKg` so body and load moments
 * share `kg * m` units before dividing by total mass. Mirrors `fs-mbd::kitchen_human::ik::projected_com_local_y_m`.
 */
export function cookProjectedComLocalY(
  torsoFlexDeg: number,
  pelvisShiftY: number,
  spineLenM: number,
  bodyMassKg: number,
  carriedMassKg: number,
  carryAheadM: number,
): number {
  const s = Math.sin(torsoFlexDeg * RAD);
  const c = Math.cos(torsoFlexDeg * RAD);
  const upperY = pelvisShiftY + 0.52 * spineLenM * s;
  const bodyM = Math.max(bodyMassKg, 0);
  const loadM = Math.max(carriedMassKg, 0);
  const loadY = pelvisShiftY + 0.72 * spineLenM * s + carryAheadM * c;
  const totalM = bodyM + loadM;
  if (totalM <= 1e-12) return 0;
  const bodyMoment =
    bodyM * (COOK_LEG_MASS_FRACTION * 0 + COOK_PELVIS_MASS_FRACTION * pelvisShiftY + COOK_UPPER_BODY_MASS_FRACTION * upperY);
  return (bodyMoment + loadM * loadY) / totalM;
}

/** Whether the projected centre of mass lies between the rear heel and the front toe along the cook's facing,
 * whatever its sideways position: the part of the support test a pelvis shift or a torso hinge can change. */
export function inForwardSupport(com: [number, number], left: Vec3, right: Vec3, yaw: number, p: Pick<Profile, 'shoeLength'>) {
  const along = (x: number, y: number) => x * Math.cos(yaw) + y * Math.sin(yaw);
  const l = along(left[0], left[1]), r = along(right[0], right[1]), c = along(com[0], com[1]);
  return c >= Math.min(l, r) - 0.32 * p.shoeLength - 1e-4 && c <= Math.max(l, r) + 0.78 * p.shoeLength + 1e-4;
}

/** fs-mbd `point_in_bipedal_support_polygon`. */
export function inSupportPolygon(com: [number, number], left: Vec3, right: Vec3, yaw: number, p: Pick<Profile, 'shoeLength' | 'shoeWidth'>) {
  const fwd: [number, number] = [Math.cos(yaw), Math.sin(yaw)];
  const rgt: [number, number] = [Math.sin(yaw), -Math.cos(yaw)];
  const heel = -0.32 * p.shoeLength;
  const toe = 0.78 * p.shoeLength;
  const hw = 0.55 * p.shoeWidth;
  let minF = Infinity;
  let maxF = -Infinity;
  let minR = Infinity;
  let maxR = -Infinity;
  for (const f of [left, right]) {
    for (const df of [heel, toe]) {
      for (const dr of [-hw, hw]) {
        const cx = f[0] + fwd[0] * df + rgt[0] * dr;
        const cy = f[1] + fwd[1] * df + rgt[1] * dr;
        const pf = cx * fwd[0] + cy * fwd[1];
        const pr = cx * rgt[0] + cy * rgt[1];
        minF = Math.min(minF, pf);
        maxF = Math.max(maxF, pf);
        minR = Math.min(minR, pr);
        maxR = Math.max(maxR, pr);
      }
    }
  }
  const cf = com[0] * fwd[0] + com[1] * fwd[1];
  const cr = com[0] * rgt[0] + com[1] * rgt[1];
  return cf >= minF - 1e-4 && cf <= maxF + 1e-4 && cr >= minR - 1e-4 && cr <= maxR + 1e-4;
}

// ---------------------------------------------------------------------------------------------------------------
// Public frame types

/** Per-hand articulated grip parameters for a two-handed prep touch (`StaffDispatch.grip_frame`). */
export interface StaffHandGripFrame {
  /** Target wrist flexion angle about the forearm flexion axis [rad], within the rig's `wrist_flex` ROM. */
  wrist_flex_rad?: number;
  /** Signed elbow swivel about the shoulder-to-hand axis [rad], within [-2.65, 2.65]. */
  elbow_swivel_rad?: number;
  /** Finger curl `[thumb, index]` in `[0, 1]` between open and closed postures. */
  finger_flex?: readonly [number, number];
}

/** World-frame hand orientation lock carried rigidly with a held two-handle vessel. */
export interface StaffHeldHandFrame {
  /** Kitchen-frame vector from the right controlled socket to the left controlled socket at grip admission [m]. */
  span: Vec3;
  /** Kitchen-frame world quaternion of `hand_L` at grip admission. */
  hand_L_q: Quat;
  /** Kitchen-frame world quaternion of `hand_R` at grip admission. */
  hand_R_q: Quat;
  /** Optional kitchen-frame tilt axis for the held vessel (default `[1, 0, 0]`, matching `stockpot_finish.ts`). */
  axis?: Vec3;
  /** Optional vessel cylinder reference for forearm clearance during online elbow swivel optimization. */
  pot?: {
    middle: Vec3;
    rest: RigidPose;
    radius_m: number;
    half_height_m: number;
  };
}

export interface StaffDispatch {
  /** Stable person id, e.g. `cook-01`. */
  staff_id: string;
  /** Increases with every accepted command for this person; a stale or repeated seq is ignored. */
  seq: number;
  /** Rig size; only read on the first dispatch (default p50). */
  preset?: StaffPreset;
  /** Where the person appears on the first dispatch (default: the goal). */
  at?: {x: number; y: number; yaw?: number};
  /** Accepted goal on the floor (kitchen frame); `yaw` is the facing on arrival. */
  goal: {x: number; y: number; yaw?: number};
  /** Accepted intermediate points, walked in order before the goal. */
  via?: {x: number; y: number}[];
  activity: StaffActivity;
  /** prep: the point the hands work at, e.g. on a counter (default: 0.45 m ahead at elbow height − 0.10 m). */
  work_point?: {x: number; y: number; z: number};
  /** Optional second handle for a prep touch. The authored left palm grip and right pinch follow separate targets. */
  left_work_point?: {x: number; y: number; z: number};
  /** When true with `left_work_point` on a prep touch, use the left thumb/index pinch socket (`pinch_grip_L`) instead of `grip_L`. */
  left_pinch?: boolean;
  /** prep: what the hands do at the work point (default `chop`); see `StaffGesture`. */
  gesture?: StaffGesture;
  /**
   * carry: the vessel; size_m = [handle-to-handle width, depth, height]. Held at both handles, or with
   * `carry_hand: 'right'` by its near edge in the right pinch.
   */
  load?: {id: string; mass_kg: number; size_m: Vec3; center_m?: Vec3;
    /** A side handle can leave steel behind the pinch. Distances in the accepted cook's forward direction. */
    side_grip?: {pinch_ahead_m: number; center_from_pinch_m: number}};
  /**
   * carry: `both` (default) holds `load` at both handles at elbow height. `right` carries one-handed: the right pinch
   * (`pinch_grip_R`) held still at chest height in front of the right chest (`STAFF_CHEST_CARRY_SHARE`; p50 1.247 m)
   * through walking, turning and standing. The free left hand hangs still by default or tucks on request. Without a `load`
   * this carries the utensil the workcell holds at `pinch_grip_R`, upright as for a pour; with one, the vessel (under
   * `HEAVY_DUAL_HAND_THRESHOLD_KG`, else refused) is held level by its near edge, extending ahead of the hand.
   */
  carry_hand?: StaffCarryHand;
  /** Absolute kitchen-floor height of the loaded right pinch on a short facing-held appliance approach [m].
   * The articulated arm moves there at its normal bounded speed. A blocked proposal keeps its accepted pose. */
  carry_pinch_height_m?: number;
  /**
   * prep: what the left hand does when the right works alone. `hang` (default): with `touch`, `stir` or `ladle` it
   * hangs at the side, and `chop` uses it as the claw. `tuck`: with `touch`, `stir`, `ladle` or `chop` (which then
   * drops the claw, e.g. taking a knife from a rack) its grip rests against the front of the lower chest, left of the
   * midline (p50: about 1.27 m high, 0.26 m ahead of the root, 0.11 m left), riding with the torso as it leans and
   * twists, so it cannot dangle under or reach over the edge of a counter. It sits above a counter in front, so a
   * tall vessel there can be in its way. A right-handed carry can also request the tuck. `wash` uses both hands.
   */
  free_hand?: 'hang' | 'tuck';
  /**
   * carry on a facing-held walk (`walk_facing_rad`, at most `STAFF_FACING_WALK_MAX_M`): keep the hands where they
   * are instead of moving them to the carry hold. At dispatch, each hand's controlled socket (e.g. the right pinch
   * that lifted a pan out of a sink) is taken as accepted on the last committed frame, relative to the root, with
   * its wrist flex; for this dispatch the hands hold those positions as the person backsteps, riding with the body,
   * so a load withdrawn from a sink or an oven comes straight back out, not swung to the side. The load hangs from the
   * kept pinch (`carry_hand: 'right'`) or between the kept grips (`both`) with its mass, and the balance model takes
   * its actual forward distance. A later dispatch without it hands over to the ordinary carry hold. Refused without
   * `walk_facing_rad`, for another activity, or for someone not yet on the floor.
   */
  keep_grip?: boolean;
  /** For a loaded prep transfer, preserve the last accepted grip coordinates on the walk
   * and engage the new work point when the cook reaches the station. */
  preserve_work_grip?: boolean;
  /** Uncurl the right glove while retracting after an accepted set-down. */
  open_pinch?: boolean;
  /** Uncurl the left glove to flat while releasing a left carry grip on an accepted support. */
  open_left_pinch?: boolean;
  /** Outward/upward swivel of the right elbow about the shoulder-to-hand axis [rad], clamped to [0, 2.65]. */
  right_elbow_swivel_rad?: number;
  /** Optional spine twist for a reach with planted feet [rad]. Negative brings the right shoulder forward. */
  torso_yaw_rad?: number;
  /** Per-hand articulated grip frame (wrist flex, elbow swivel, finger flex, and optional held orientation lock). */
  grip_frame?: {
    L?: StaffHandGripFrame;
    R?: StaffHandGripFrame;
    held?: StaffHeldHandFrame;
  };
  max_walk_speed_m_s?: number;
  /** Optional linear walking acceleration bound [m/s²] for smooth loaded carries. */
  max_walk_accel_m_s2?: number;
  /** Decelerate smoothly to a dead stop in place under `max_walk_accel_m_s2` without backtracking to the initial hold point. */
  brake_to_stop?: boolean;
  /** Optional yaw rate bound [rad/s] for smooth loaded turns. */
  max_yaw_rate_rad_s?: number;
  /** Optional yaw angular acceleration bound [rad/s²] for smooth loaded turns. */
  max_yaw_accel_rad_s2?: number;
  /** Optional bilateral hand linear acceleration bound [m/s²] for smooth loaded lifts and set-downs. */
  max_hand_accel_m_s2?: number;
  /**
   * Hold this facing (kitchen yaw [rad]) while walking the via points and goal, instead of turning to the direction
   * of travel: a short service backstep or sidestep, e.g. 0.45 m straight back out of a walk-in with a tray, keeping
   * the dock yaw. The feet step along the travel direction (backward placements for a backstep) and the gaze stays
   * ahead. Bounded: the path from where the person stands may be at most `STAFF_FACING_WALK_MAX_M` long (longer is
   * refused), and it is walked at most at `STAFF_FACING_WALK_MAX_SPEED_M_S`. On arrival the person faces `goal.yaw`
   * if given, else this facing.
   */
  walk_facing_rad?: number;
}

/** Longest path a facing-held walk (`StaffDispatch.walk_facing_rad`) may cover [m]. */
export const STAFF_FACING_WALK_MAX_M = 1.2;
/** Speed cap of a facing-held walk [m/s]: backward and side steps are short and slow. */
export const STAFF_FACING_WALK_MAX_SPEED_M_S = 0.4;

export interface StaffVolume {
  /** Stable `${staff_id}/${capsule_id}`. */
  id: string;
  staff_id: string;
  capsule_id: string;
  part: StaffPart;
  /** The bone the capsule belongs to in the manifest. */
  bone: string;
  p0: Vec3;
  p1: Vec3;
  radius_m: number;
}

export interface StaffCarriedVolume {
  /** Stable `${staff_id}/load/${load_id}`. */
  id: string;
  staff_id: string;
  load_id: string;
  mass_kg: number;
  center: Vec3;
  /** Unit box axes in the kitchen frame: across the handles, forward, up. */
  axes: [Vec3, Vec3, Vec3];
  /** The same orientation as a yaw about +z [rad] and a quaternion [x, y, z, w] (box frame to kitchen frame). */
  yaw: number;
  q: Quat;
  half_m: Vec3;
  /** Volume ids of the hands holding it (their contact with it is the grip, not a collision): both, or `hand_R` alone. */
  held_by: string[];
}

export interface StaffBonePose {
  head: Vec3;
  tail: Vec3;
  /** Rotation from the bind pose to now, in the kitchen frame (head moves rest → `head`). */
  q: Quat;
}

export interface StaffJointAnglesDeg {
  neck_pitch: number;
  neck_yaw: number;
  torso_flex: number;
  torso_yaw: number;
  shoulder_flex_l: number;
  shoulder_abd_l: number;
  elbow_flex_l: number;
  wrist_flex_l: number;
  shoulder_flex_r: number;
  shoulder_abd_r: number;
  elbow_flex_r: number;
  wrist_flex_r: number;
  hip_flex_l: number;
  knee_flex_l: number;
  ankle_pitch_l: number;
  hip_flex_r: number;
  knee_flex_r: number;
  ankle_pitch_r: number;
}

export interface StaffAudit {
  /** Measured from the posed bones against the manifest's joint_rom_deg. */
  joint_angles_deg: StaffJointAnglesDeg;
  rom_violations: string[];
  stance: StanceFoot;
  /** Horizontal slide of planted feet since the previous frame, at the sole point they pivot on [m]. */
  stance_skate_m: number;
  /** |height of the lowest sole point| of planted feet [m]. */
  stance_z_err_m: number;
  max_joint_omega_rad_s: number;
  /** Distance from each hand's controlled socket to its smoothed target, the arm solve's residual [m]. */
  hand_error_m: {left: number | null; right: number | null};
  /** Distance from each hand's controlled socket to the commanded target in `hand_targets` [m]; it falls to the
   *  solve's residual once a hand-over finishes (null when the hand is free). */
  task_error_m: {left: number | null; right: number | null};
  /** Angle between the head's forward axis and the eye-to-target ray [deg]. */
  gaze_error_deg: number;
  com_inside_support: boolean;
  /** prep: claw_grip_L distance behind the blade plane through pinch_grip_R [m]. */
  blade_claw_clearance_m: number | null;
}

export interface StaffFrame {
  staff_id: string;
  seq: number;
  preset: StaffPreset;
  label: string;
  activity: StaffActivity;
  phase: StaffPhase;
  time_s: number;
  root: StaffRoot;
  speed_m_s: number;
  gait_phase: number;
  bones: Record<string, StaffBonePose>;
  sockets: Record<StaffSocket, Vec3>;
  volumes: StaffVolume[];
  carried: StaffCarriedVolume | null;
  gaze_target: Vec3;
  audit: StaffAudit;
  /** The prep gesture being performed this frame (null while walking, turning, carrying or standing). */
  gesture: StaffGesture | null;
  /** The socket each hand places on its target (null for a free hand). */
  hand_sockets: {left: StaffSocket | null; right: StaffSocket | null};
  /** Where each controlled socket is commanded to be this frame, kitchen frame (null for a free hand). */
  hand_targets: {left: Vec3 | null; right: Vec3 | null};
  /** Accepted local finger rotations, in the kitchen frame. */
  digit_angles?: StaffDigitAngles;
}

export interface StaffMotionProposal {
  staff_id: string;
  dt_s: number;
  from: StaffRoot;
  to: StaffRoot;
  /** Posed at both ends of the step, for a swept test. */
  volumes_from: StaffVolume[];
  volumes_to: StaffVolume[];
  carried_from: StaffCarriedVolume | null;
  carried_to: StaffCarriedVolume | null;
  /** Socket points (grips, carry chest, gaze) at both ends of the step. */
  sockets_from: Record<StaffSocket, Vec3>;
  sockets_to: Record<StaffSocket, Vec3>;
  hands?: {preset: StaffPreset; from: Record<string,RigidPose>; to: Record<string,RigidPose>};
}

// ---------------------------------------------------------------------------------------------------------------
// Pose solve

interface SmoothState {
  init: boolean;
  handL: Vec3 | null;
  handR: Vec3 | null;
  tf: number;
  ty: number;
  shiftY: number;
  neckYaw: number;
  neckPitch: number;
  elbowSwivelL: number;
  elbowSwivelR: number;
  /** Toe bend relative to the foot [rad] (positive lifts the toe), and its value at the last lift-off. */
  toe: {L: number; R: number};
  toeLift: {L: number; R: number};
  wasSwinging: {L: boolean; R: boolean};
  /** Each foot's pitch on the previous frame, and at the last lift-off. */
  footPitch: {L: number; R: number};
  liftPitch: {L: number; R: number};
  /** Pelvis height on the previous frame [m]. */
  pelvisZ: number | null;
  /** Per hand: whether it was on a task target last frame, and the current hand-over from `from` (cook-local). */
  handTask: {L: boolean; R: boolean};
  handFrom: {L: Vec3 | null; R: Vec3 | null};
  handT: {L: number; R: number};
  /** The socket each hand placed last frame, every socket's position last frame (kitchen), and the wrist angles. */
  handSocket: {L: StaffSocket; R: StaffSocket};
  /** What the hands were doing last frame: a gesture, `carry` or `free`. */
  handMode: string;
  prevSockets: Record<StaffSocket, Vec3> | null;
  wrist: {L: number; R: number};
  /** Where a tucked free left hand rests, cook-local, from last frame's posed chest; whether it was tucked. */
  tuck: Vec3 | null;
  handTucked: {L: boolean; R: boolean};
  /** The current hand-over tucks the hand (1), untucks it (-1), or neither (0). */
  tuckMove: {L: number; R: number};
  /** Current cook-local midpoint velocity of a coupled two-hand move [m/s], for smooth 3D acceleration ramping. */
  pairVel?: Vec3;
  /** Current cook-local angular velocity of a coupled two-hand handle pair [rad/s], for smooth rotational ramping. */
  pairAngVel?: Vec3;
}

interface SimState {
  root: StaffRoot;
  digits?: StaffDigitAngles;
  time: number;
  gait: GaitState;
  smooth: SmoothState;
  prevLocal: Quat[] | null;
  /** Posed ball and heel sole points of each foot on the previous frame. */
  prevAnkles: {left: [Vec3, Vec3]; right: [Vec3, Vec3]; stance: StanceFoot} | null;
  /** `StaffDispatch.keep_grip`: the hands' controlled sockets, cook-local, and wrist flex as accepted at dispatch. */
  kept?: KeptGrip | null;
}

interface KeptGrip {
  /** Forward moment arm of the held load in the cook frame at its last dispatched measurement. */
  loadAheadM?: number;
  L: {socket: StaffSocket; at: Vec3};
  R: {socket: StaffSocket; at: Vec3};
  wrist: {L: number; R: number};
}

interface Plan {
  to: StaffRoot;
  /** Path length left to the goal from `to` [m]. */
  remaining: number;
  speed: number;
  vel?: [number, number];
  yawRate?: number;
  moveDir: [number, number];
  arrived: boolean;
  aligned: boolean;
}

interface Targets {
  /** Commanded positions of the controlled sockets (kitchen frame), null for a free hand. */
  left: Vec3 | null;
  right: Vec3 | null;
  sockets: {L: StaffSocket; R: StaffSocket};
  /** Wrist flex the gesture asks for [rad]. */
  wrist: {L: number; R: number};
  /** Fixed points the torso hinge keeps in reach for the whole gesture (its farthest extent), kitchen frame. */
  reach: {L: Vec3 | null; R: Vec3 | null};
  gaze: Vec3;
  guard: boolean;
  gesture: StaffGesture | null;
  carry: {load: NonNullable<StaffDispatch['load']> | null; hand: StaffCarryHand} | null;
  carriedMass: number;
  /** Forward distance of the carried mass from the hips, for the balance model [m]. */
  carryAhead: number;
}

const GRIPS = {L: 'grip_L', R: 'grip_R'} as const;

function defaultWorkPoint(root: StaffRoot, p: Profile): Vec3 {
  return cookLocalToWorld(root, [0, 0.45 * p.scale, p.elbow - 0.1]);
}

function carryHold(d: StaffDispatch, p: Profile) {
  const load = d.load ?? null;
  const width = load ? load.size_m[0] : 0;
  const depth = load ? load.size_m[1] : 0;
  const halfSpan = load ? clamp(0.5 * width + 0.02, 0.1, 0.3) : 0.16 * p.scale;
  const carryY = Math.max(0.5 * p.chest + 0.2, load ? p.torsoRadius + 0.5 * depth + CARRY_CHEST_CLEARANCE_M : 0);
  const carryZ = p.elbow - 0.04;
  return {halfSpan, carryY, carryZ};
}

/** The one-handed carry's right pinch, cook-local: chest height, in front of the right chest. */
function chestCarryHold(p: Profile, height = p.elbow + STAFF_CHEST_CARRY_SHARE * (p.shoulder - p.elbow), ahead = 0): Vec3 {
  return [CHEST_CARRY_RIGHT_M * p.scale, Math.max(p.torsoRadius + CHEST_CARRY_AHEAD_M * p.scale, ahead), height];
}

function activityTargets(d: StaffDispatch, rig: StaffRig, st: SimState, plan: Plan, waypoint: {x: number; y: number}): Targets {
  const p = rig.profile;
  const root = st.root;
  // While walking the eyes lead to the next waypoint, except on a facing-held walk, where they stay ahead.
  const moving = plan.speed > 0.02 && d.walk_facing_rad === undefined;
  const ahead = moving
    ? ([waypoint.x, waypoint.y, p.eye - 0.15] as Vec3)
    : cookLocalToWorld(root, [0, 1.25, p.eye - 0.1]);
  const none = {wrist: {L: 0, R: 0}, guard: false, gesture: null, carry: null, carriedMass: 0, carryAhead: BOTH_CARRY_AHEAD_M};
  const keepWorkingGrip = d.activity === 'prep' && d.preserve_work_grip &&
    (!plan.arrived || !plan.aligned || (d.max_walk_accel_m_s2 !== undefined && plan.speed > 0.03) ||
      (!d.work_point && !d.gesture));
  if ((d.activity === 'carry' && d.keep_grip || keepWorkingGrip) && st.kept) {
    // The hands stay as accepted when this was dispatched, riding with the body; the load hangs from them.
    const k = st.kept;
    const left = cookLocalToWorld(root, k.L.at);
    const right = cookLocalToWorld(root, k.R.at);
    const hand = d.carry_hand ?? 'both';
    const depth = d.load ? d.load.size_m[1] : 0;
    return {
      ...none,
      left,
      right,
      sockets: {L: k.L.socket, R: k.R.socket},
      wrist: {...k.wrist},
      reach: {L: left, R: right},
      gaze: ahead,
      carry: {load: d.load ?? null, hand},
      carriedMass: d.load?.mass_kg ?? 0,
      carryAhead: hand === 'right' && d.load?.side_grip ? k.R.at[1] + d.load.side_grip.center_from_pinch_m :
        k.loadAheadM !== undefined ? k.loadAheadM :
        hand === 'right' ? k.R.at[1] + 0.5 * depth : 0.5 * (k.L.at[1] + k.R.at[1]),
    };
  }
  if (d.activity === 'carry' && d.carry_hand === 'right') {
    const hold = chestCarryHold(p, d.carry_pinch_height_m, d.load?.side_grip?.pinch_ahead_m);
    const right = cookLocalToWorld(root, hold);
    return {
      ...none,
      left: null,
      right,
      sockets: {L: 'grip_L', R: 'pinch_grip_R'},
      reach: {L: null, R: right},
      gaze: ahead,
      carry: {load: d.load ?? null, hand: 'right'},
      carriedMass: d.load?.mass_kg ?? 0,
      carryAhead: hold[1] + (d.load?.side_grip?.center_from_pinch_m ?? (d.load ? 0.5 * d.load.size_m[1] : 0)),
    };
  }
  if (d.activity === 'carry') {
    const {halfSpan, carryY, carryZ} = carryHold(d, p);
    const left = cookLocalToWorld(root, [-halfSpan, carryY, carryZ]);
    const right = cookLocalToWorld(root, [halfSpan, carryY, carryZ]);
    return {
      ...none,
      left,
      right,
      sockets: GRIPS,
      reach: {L: left, R: right},
      gaze: ahead,
      carry: {load: d.load ?? null, hand: 'both'},
      carriedMass: d.load?.mass_kg ?? 0,
    };
  }
  if (d.activity === 'prep' && plan.arrived && plan.aligned) {
    const w = d.work_point ? ([d.work_point.x, d.work_point.y, d.work_point.z] as Vec3) : defaultWorkPoint(root, p);
    const right: Vec3 = [Math.sin(root.yaw), -Math.cos(root.yaw), 0];
    const fwd: Vec3 = [Math.cos(root.yaw), Math.sin(root.yaw), 0];
    const up: Vec3 = [0, 0, 1];
    const at = (...terms: [Vec3, number][]) => terms.reduce((acc, [v, k]) => add(acc, scale(v, k)), w);
    const gesture = d.gesture ?? 'chop';
    const time = st.time;
    const task = {...none, gaze: w, gesture};
    if (gesture === 'touch') {
      const l = d.left_work_point;
      const left: Vec3 | null = l ? [l.x, l.y, l.z] : null;
      const midpoint = left ? scale(add(left, w), 0.5) : null;
      const leftSocket: StaffSocket = d.left_pinch ? 'pinch_grip_L' : 'grip_L';
      const wrist = d.grip_frame
        ? {L: d.grip_frame.L?.wrist_flex_rad ?? 0, R: d.grip_frame.R?.wrist_flex_rad ?? 0}
        : task.wrist;
      return {...task, wrist, left, right: w, sockets: {L: leftSocket, R: 'pinch_grip_R'}, reach: {L: left, R: w},
        carriedMass: midpoint ? d.load?.mass_kg ?? 0 : 0,
        carryAhead: midpoint ? Math.max(0, worldToCookLocal(root, d.load?.center_m ?? midpoint)[1]) : BOTH_CARRY_AHEAD_M};
    }
    if (gesture === 'stir') {
      const phi = 2 * Math.PI * STIR_HZ * time;
      return {
        ...task,
        left: null,
        right: at([right, STIR_RADIUS_M * Math.cos(phi)], [fwd, STIR_RADIUS_M * Math.sin(phi)]),
        sockets: {L: 'grip_L', R: 'pinch_grip_R'},
        reach: {L: null, R: at([fwd, STIR_RADIUS_M])},
      };
    }
    if (gesture === 'wash') {
      const s = Math.sin(2 * Math.PI * WASH_HZ * time);
      return {
        ...task,
        left: at([right, -WASH_HALF_SPAN_M], [fwd, -WASH_AMPLITUDE_M * s]),
        right: at([right, WASH_HALF_SPAN_M], [fwd, WASH_AMPLITUDE_M * s]),
        sockets: {L: 'grip_L', R: 'pinch_grip_R'},
        wrist: {L: -WASH_WRIST_RAD * s, R: WASH_WRIST_RAD * s},
        reach: {L: at([right, -WASH_HALF_SPAN_M], [fwd, WASH_AMPLITUDE_M]), R: at([right, WASH_HALF_SPAN_M], [fwd, WASH_AMPLITUDE_M])},
      };
    }
    if (gesture === 'ladle') {
      // A scoop: from the work point along a circle about a pivot LADLE_RADIUS_M above it, towards the body.
      const u = 0.5 * (1 - Math.cos(2 * Math.PI * LADLE_HZ * time));
      const beta = LADLE_SWEEP_RAD * u;
      return {
        ...task,
        left: null,
        right: at([up, LADLE_RADIUS_M * (1 - Math.cos(beta))], [fwd, -LADLE_RADIUS_M * Math.sin(beta)]),
        sockets: {L: 'grip_L', R: 'pinch_grip_R'},
        wrist: {L: 0, R: LADLE_WRIST_RAD * u},
        reach: {L: null, R: w},
      };
    }
    // chop: fs-mbd KnifePinchAndClaw with the palm grips 7 cm either side of the work point; the claw is guarded
    // >= 25 mm behind the blade plane through pinch_grip_R.
    // `free_hand: 'tuck'` leaves the claw out: the right hand works alone (taking a knife from a rack) and the left
    // tucks at the chest instead of reaching over the counter edge below the work point.
    const chop = CHOP_LIFT_M * 0.5 * (1 - Math.cos(2 * Math.PI * CHOP_HZ * time));
    const claw = d.free_hand !== 'tuck';
    const left = claw ? add(w, scale(right, -CHOP_SIDE_M)) : null;
    const knife = add(add(w, scale(right, CHOP_SIDE_M)), [0, 0, 0.02 + chop]);
    return {...task, left, right: knife, sockets: GRIPS, guard: claw, reach: {L: left, R: knife}};
  }
  return {...none, left: null, right: null, sockets: GRIPS, reach: {L: null, R: null}, gaze: ahead};
}

interface Solved {
  bones: Record<string, StaffBonePose>;
  handPoses: Record<string,RigidPose>;
  local: Quat[];
  sockets: Record<StaffSocket, Vec3>;
  volumes: StaffVolume[];
  carried: StaffCarriedVolume | null;
  gaze: Vec3;
  gesture: StaffGesture | null;
  handSockets: StaffFrame['hand_sockets'];
  handTargets: StaffFrame['hand_targets'];
  audit: StaffAudit;
  stance: StanceFoot;
  ankles: {left: [Vec3, Vec3]; right: [Vec3, Vec3]};
}

function solvePose(staffId: string, d: StaffDispatch, rig: StaffRig, st: SimState, plan: Plan, dt: number,
  waypoint: {x: number; y: number}, seatedRightPinch?: Vec3, bracedArm?: 'L' | 'R'): Solved {
  const p = rig.profile;
  const rom = rig.rom;
  st.time += Math.max(dt, 0);
  const previousRoot = st.root;
  st.root = plan.to;
  const root = st.root;
  stepGait(st.gait, root, plan.speed, plan.moveDir, plan.remaining, p, dt);
  const g = st.gait;
  const stance: StanceFoot = g.swing === null ? 'both' : g.swing === 'left' ? 'right' : 'left';
  const t = activityTargets(d, rig, st, plan, waypoint);
  const sm = st.smooth;
  const snap = !sm.init || dt <= 0;

  // Free hands hang with the elbow bent 25 degrees and swing opposite to the legs while walking (correction 3);
  // fs-mbd's lateral offset and swing amplitude.
  const shHalf = 0.415 * p.breadth;
  // A one-handed carry keeps the other arm still at the side, clear of what the person walks past.
  const still = t.carry?.hand === 'right';
  const swing = plan.speed > 0.05 && !still ? 0.16 * Math.sin(2 * Math.PI * g.phase) * p.scale : 0;
  const armL2 = p.forearm + 0.48 * p.hand;
  const hang = Math.sqrt(p.upperArm ** 2 + armL2 ** 2 + 2 * p.upperArm * armL2 * Math.cos(RELAXED_ELBOW_DEG * RAD));
  const freeHand = (sign: number, y: number): Vec3 => {
    const x = sign * (shHalf + 0.05 * p.scale);
    const drop = Math.sqrt(Math.max(hang * hang - (0.05 * p.scale) ** 2 - y * y, 0));
    return [x, y, p.shoulder - drop];
  };
  // The free hand follows the chest through a one-handed reach or carry, including turns beside cabinets.
  const tuckL = d.free_hand === 'tuck' && t.left === null && Boolean(t.gesture || t.carry?.hand === 'right') && sm.tuck !== null;
  const freeL = tuckL ? sm.tuck! : freeHand(-1, (still ? 0 : 0.04 * p.scale) + swing);
  const freeR = freeHand(1, 0.04 * p.scale - swing);
  // Reach down onto a staggered pair of level grips. Bring the far
  // shoulder forward and bend the wrist over the lip so the forearm
  // clears the steel without lifting the elbow past its range.
  let rimYaw: number | undefined;
  let wantSwivelL = 0;
  if (rig.preset === 'p05' && t.gesture === 'touch' && t.left && t.right && !d.left_pinch &&
      d.torso_yaw_rad === undefined && d.right_elbow_swivel_rad === undefined) {
    const l = worldToCookLocal(root, t.left), r = worldToCookLocal(root, t.right);
    if (l[1] > p.upperArm + p.forearm - p.hand / 4 && l[1] - r[1] > p.hand / 2 &&
        r[0] - l[0] > p.hand && Math.abs(l[2] - r[2]) < p.hand / 4) {
      rimYaw = Math.min(Math.PI / 6, Math.atan2(l[1] - r[1], r[0] - l[0]));
      wantSwivelL = l[1] < p.upperArm + p.forearm + p.hand / 2 ? 2.45 : 1.8;
      t.wrist.L = Math.PI / 5;
    }
  }
  // Correction 9: the arm solve places the controlled socket. Its rest offset from the elbow joint (forearm head),
  // through the wrist bent `wrist` about the rest axis normal to the forearm, is the arm's second link.
  for (const side of ['L', 'R'] as const) {
    if (side !== bracedArm) sm.wrist[side] = snap ? t.wrist[side] : approach(sm.wrist[side], t.wrist[side], WRIST_RATE_RAD_S * dt);
  }
  const leftPinchOffset = (): Vec3 => {
    const handR = rig.bones[bone(rig, 'hand_R')]!, pinchR = rig.bones[bone(rig, 'pinch_grip_R')]!;
    const offR = sub(pinchR.head, handR.head);
    // Map through the authored hand-mesh basis frames (basis.L is not a bare sagittal reflection of basis.R)
    // so pinch_grip_L sits at the exact mirrored thumb_03_L / index_03_L jaw across p05/p50/p95.
    const { L, R } = handModel(rig.preset).basis;
    const localR = qRotate(qConj(R), offR);
    return qRotate(L, [-localR[0], localR[1], localR[2]]);
  };
  const armGeometry = (side: 'L' | 'R', socket: StaffSocket, wrist: number) => {
    const upper = rig.bones[bone(rig, `upper_arm_${side}`)]!;
    const fore = rig.bones[bone(rig, `forearm_${side}`)]!;
    const hand = rig.bones[bone(rig, `hand_${side}`)]!;
    const along = unit(sub(hand.head, fore.head));
    const axis = unit(sub(AXIS_X, scale(along, dot(AXIS_X, along))));
    const wristQ = qAxis(axis, wrist);
    const socketOffset = socket === 'pinch_grip_L'
      ? leftPinchOffset()
      : sub(rig.bones[bone(rig, socket)]!.head, hand.head);
    const link = add(sub(hand.head, fore.head), qRotate(wristQ, socketOffset));
    return {l1: dist(upper.head, fore.head), link, l2: norm(link), wristQ, axis};
  };
  const arm = {L: armGeometry('L', t.sockets.L, sm.wrist.L), R: armGeometry('R', t.sockets.R, sm.wrist.R)};
  // Switching between a free hang and a task grip, to another gesture or to another socket, the controlled socket
  // moves along a smoothstep from where it was, starting and ending at the gesture's own pace.
  const prevMode = sm.handMode;
  const mode = t.gesture ?? (t.carry ? ((d.keep_grip || d.preserve_work_grip) && st.kept ? 'carry-kept' : `carry-${t.carry.hand}`) : 'free');
  const modeChanged = prevMode !== mode;
  sm.handMode = mode;
  const handOver = (side: 'L' | 'R', task: Vec3 | null, free: Vec3, tucked = false): Vec3 => {
    const want = task ? worldToCookLocal(root, task) : free;
    const socket = t.sockets[side];
    // Switching between a seated bilateral touch and carry-kept with the same sockets already
    // gripping the load must stay locked to the body from tick 1 (no lag/catch-up acceleration spike).
    const keepingBilateralGrip = Boolean(
      d.load && d.carry_hand === 'both' && d.max_walk_accel_m_s2 !== undefined &&
      (d.keep_grip || d.preserve_work_grip) &&
      task !== null && sm.handTask[side] && sm.handSocket[side] === socket &&
      ((prevMode === 'touch' && mode === 'carry-kept') || (prevMode === 'carry-kept' && mode === 'touch'))
    );
    const socketChanged = sm.handSocket[side] !== socket || (modeChanged && task !== null && !keepingBilateralGrip);
    let current = side === 'L' ? sm.handL : sm.handR;
    if (!snap && current && socketChanged && sm.prevSockets) {
      // The last step into the work stance can change the gesture while both
      // hands stay closed. The accepted sockets still belong to the previous root.
      const heldPair = d.load && d.preserve_work_grip && d.carry_hand === 'both' && d.left_work_point;
      const heldSocket = (heldPair || (d.load?.side_grip && side === 'R')) &&
        task && sm.handTask[side] && sm.handSocket[side] === socket;
      current = worldToCookLocal(heldSocket ? previousRoot : root, sm.prevSockets[socket]);
      if (side === 'L') sm.handL = current;
      else sm.handR = current;
    }
    const tuckChanged = !task && sm.handTucked[side] !== tucked;
    if (!snap && current && !(d.grip_frame?.held && task !== null && sm.handTask[side] && sm.handSocket[side] === socket) &&
        (sm.handTask[side] !== (task !== null) || socketChanged || tuckChanged)) {
      sm.handFrom[side] = current;
      sm.handT[side] = 0;
      sm.tuckMove[side] = tuckChanged ? (tucked ? 1 : -1) : 0;
    }
    sm.handTucked[side] = !task && tucked;
    sm.handSocket[side] = socket;
    sm.handTask[side] = task !== null;
    if (side === 'R' && seatedRightPinch) {
      // The hand already holds this vessel. Start its clearance stroke at the
      // measured pinch instead of continuing a handover begun before contact.
      sm.handR = worldToCookLocal(root, seatedRightPinch);
      sm.handFrom.R = null;
      sm.handT.R = HAND_TRANSITION_S;
    }
    const from = sm.handFrom[side];
    if (snap || !from || sm.handT[side] >= HAND_TRANSITION_S) return want;
    sm.handT[side] = Math.min(sm.handT[side] + dt, HAND_TRANSITION_S);
    const u = sm.handT[side] / HAND_TRANSITION_S;
    // Tucking, the hand's rise leads its forward travel a little (untucking, its return leads its drop), so it
    // passes higher over the edge of a counter in front. A longer lead folds the elbow past its range.
    const span = 1 - TUCK_RISE_LEAD;
    const early = smoothstep(clamp(u / span, 0, 1));
    const late = smoothstep(clamp((u - TUCK_RISE_LEAD) / span, 0, 1));
    const move = sm.tuckMove[side];
    const sH = move > 0 ? late : move < 0 ? early : smoothstep(u);
    const sV = move > 0 ? early : move < 0 ? late : smoothstep(u);
    return [from[0] + (want[0] - from[0]) * sH, from[1] + (want[1] - from[1]) * sH, from[2] + (want[2] - from[2]) * sV];
  };
  const wantL = handOver('L', t.left, freeL, tuckL);
  const wantR = handOver('R', t.right, freeR);
  if (!snap && !d.load && rimYaw !== undefined && sm.elbowSwivelL < wantSwivelL && sm.handL && sm.handR) {
    // Keep the loaded rim level while rotating the elbow up and in
    // before drawing it back past the filler post.
    if (sm.elbowSwivelL < 2.15) {
      wantL[1] = Math.max(wantL[1], sm.handL[1]);
      wantR[1] = Math.max(wantR[1], sm.handR[1]);
    }
    wantL[2] = Math.max(wantL[2], sm.handL[2]);
    wantR[2] = Math.max(wantR[2], sm.handR[2]);
  }
  const moveHand = (from: Vec3 | null, want: Vec3, work: Vec3 | null): Vec3 => {
    if (snap || !from) return want;
    // Brake for the destination. The smooth handover's moving waypoint has
    // its own acceleration profile and is not a new stop at every tick.
    const speed = t.gesture === 'touch' && work
      ? Math.min(HAND_TARGET_SPEED_M_S, Math.sqrt(2 * TOUCH_BRAKE_M_S2 * dist(from, worldToCookLocal(root, work))))
      : HAND_TARGET_SPEED_M_S;
    return approachVec(from, want, speed * dt);
  };
  const bilateralCarryPair = d.carry_hand === 'both' && d.max_hand_accel_m_s2 !== undefined &&
    sm.handTask.L && sm.handTask.R && sm.handL !== null && sm.handR !== null &&
    Math.abs(dist(sm.handL, sm.handR) - dist(wantL, wantR)) < 0.025;
  if (!snap && d.load && t.gesture === 'touch' && t.left && t.right && sm.handL && sm.handR &&
      (!d.left_pinch || Boolean(d.grip_frame?.held) || bilateralCarryPair)) {
    // Both wrists hold the same rigid vessel. Stepping independently tilts a level pan when
    // one flange has farther to travel. Move the midpoint and rotate the pair together.
    const half = scale(sub(sm.handL, sm.handR), 0.5), nextHalf = scale(sub(wantL, wantR), 0.5);
    const radius = norm(half), nextRadius = norm(nextHalf);
    const centre = scale(add(sm.handL, sm.handR), 0.5);
    const shift = sub(scale(add(wantL, wantR), 0.5), centre);
    const turn = qFromTo(unit(half), unit(nextHalf));
    const angle = qAngle(QUAT_IDENTITY, turn);
    const maxSpeed = d.grip_frame?.held ? 0.55 : HAND_TARGET_SPEED_M_S;
    const accelLimit = d.max_hand_accel_m_s2;
    if (accelLimit !== undefined && dt > 1e-9) {
      // Exact discrete-time 3D velocity-ramped midpoint motion: guarantees ||dv/dt|| <= accelLimit
      // on both final stopping ticks and 90-degree waypoint direction changes.
      const brakeAccel = Math.min(TOUCH_BRAKE_M_S2, accelLimit);
      const shiftLen = norm(shift);
      const prevVel: Vec3 = sm.pairVel ?? [0, 0, 0];
      let desVel: Vec3 = [0, 0, 0];
      if (shiftLen > 1e-9) {
        const discreteBrake = 0.5 * brakeAccel * dt * (Math.sqrt(1 + 8 * shiftLen / (brakeAccel * dt * dt)) - 1);
        const desSpeed = Math.min(maxSpeed, discreteBrake, shiftLen / dt);
        desVel = scale(shift, desSpeed / shiftLen);
      }
      const dv = sub(desVel, prevVel);
      const dvLen = norm(dv);
      const maxDv = accelLimit * dt;
      const nextVel: Vec3 = dvLen <= maxDv ? desVel : add(prevVel, scale(dv, maxDv / dvLen));
      const mid = add(centre, scale(nextVel, dt));
      sm.pairVel = norm(nextVel) < 1e-9 && shiftLen < 1e-9 ? [0, 0, 0] : nextVel;
      let offset: Vec3;
      if (radius < 1e-9 || nextRadius < 1e-9) {
        const u = shiftLen > 1e-9 ? Math.min(1, norm(nextVel) * dt / shiftLen) : 1;
        offset = add(half, scale(sub(nextHalf, half), u));
        sm.pairAngVel = [0, 0, 0];
      } else {
        const angAccel = d.max_yaw_accel_rad_s2 ?? (accelLimit / Math.max(radius, nextRadius, 0.05));
        const maxAngSpeed = d.max_yaw_rate_rad_s ?? (maxSpeed / Math.max(radius, nextRadius, 0.05));
        const prevAngVel: Vec3 = sm.pairAngVel ?? [0, 0, 0];
        let desAngVel: Vec3 = [0, 0, 0];
        if (angle > 1e-9) {
          const axis = unit([turn[0], turn[1], turn[2]]);
          const discreteAngBrake = 0.5 * angAccel * dt * (Math.sqrt(1 + 8 * angle / (angAccel * dt * dt)) - 1);
          const desAngSpeed = Math.min(maxAngSpeed, discreteAngBrake, angle / dt);
          desAngVel = scale(axis, desAngSpeed);
        }
        const dw = sub(desAngVel, prevAngVel);
        const dwLen = norm(dw);
        const maxDw = angAccel * dt;
        const nextAngVel: Vec3 = dwLen <= maxDw ? desAngVel : add(prevAngVel, scale(dw, maxDw / dwLen));
        const wLen = norm(nextAngVel);
        sm.pairAngVel = wLen < 1e-9 && angle < 1e-9 ? [0, 0, 0] : nextAngVel;
        const dr = nextRadius - radius;
        const radDist = Math.abs(dr);
        const radStep = radDist > 1e-9
          ? Math.min(radDist, Math.min(maxSpeed, 0.5 * brakeAccel * dt * (Math.sqrt(1 + 8 * radDist / (brakeAccel * dt * dt)) - 1)) * dt)
          : 0;
        const steppedRadius = radius + Math.sign(dr) * radStep;
        offset = wLen > 1e-9
          ? scale(qRotate(qAxis(scale(nextAngVel, 1 / wLen), wLen * dt), unit(half)), steppedRadius)
          : scale(unit(half), steppedRadius);
      }
      sm.handL = add(mid, offset);
      sm.handR = sub(mid, offset);
    } else {
      // Bound each wrist's path by translation, arc length and any measured change in span.
      const travel = norm(shift) + Math.max(radius, nextRadius) * angle + Math.abs(nextRadius - radius);
      const speed = Math.min(maxSpeed, Math.sqrt(2 * TOUCH_BRAKE_M_S2 * travel));
      const u = travel < 1e-9 ? 1 : Math.min(1, speed * dt / travel);
      sm.pairVel = [0, 0, 0];
      sm.pairAngVel = [0, 0, 0];
      if (u === 1 || radius < 1e-9 || nextRadius < 1e-9) {
        sm.handL = add(sm.handL, scale(sub(wantL, sm.handL), u));
        sm.handR = add(sm.handR, scale(sub(wantR, sm.handR), u));
      } else {
        const axis = unit([turn[0], turn[1], turn[2]]);
        const offset = scale(qRotate(qAxis(axis, angle * u), unit(half)), radius + u * (nextRadius - radius));
        const mid = add(centre, scale(shift, u));
        sm.handL = add(mid, offset);
        sm.handR = sub(mid, offset);
      }
    }
  } else {
    sm.pairVel = [0, 0, 0];
    sm.pairAngVel = [0, 0, 0];
    sm.handL = moveHand(sm.handL, wantL, t.left);
    sm.handR = moveHand(sm.handR, wantR, t.right);
  }

  // Knife guard on the (smoothed) claw target.
  let bladeNormal: Vec3 | null = null;
  if (t.guard) {
    const n: Vec3 = [-1, 0, 0]; // towards the left hand, in cook-local
    const signed = dot(sub(sm.handL, sm.handR), n);
    const safe = MIN_CLAW_BLADE_OFFSET_M + 0.005;
    if (signed < safe) sm.handL = add(sm.handL, scale(n, safe - signed));
    bladeNormal = n;
  }

  // Torso reach and twist from explicit hand targets (fs-mbd step 3; twist sign per correction 4).
  const explicit = [t.left ? sm.handL : null, t.right ? sm.handR : null].filter((h): h is Vec3 => h !== null);
  let maxForward = 0;
  let meanRight = 0;
  for (const h of explicit) {
    maxForward = Math.max(maxForward, h[1]);
    meanRight += h[0];
  }
  if (explicit.length) meanRight /= explicit.length;
  const comfort = 0.78 * (p.upperArm + p.forearm);
  let tfDeg = clamp(Math.atan2(Math.max(maxForward - comfort, 0), 0.45 * p.H) * DEG, rom.torso_flex[0], rom.torso_flex[1]);
  const tyDeg = clamp((d.torso_yaw_rad ?? rimYaw ?? Math.atan2(meanRight, 0.65) * 0.25) * DEG, rom.torso_yaw[0], rom.torso_yaw[1]);
  const spineLen = p.shoulder - p.hip;
  let forwardShift = 0;
  // Correction 8: the smallest further hinge that brings every task target within the arm's reach, with the
  // shoulders placed by the skeleton's own spine chain.
  {
    const armReach = (side: 'L' | 'R') => ARM_TASK_REACH * (arm[side].l1 + arm[side].l2);
    const tasks: ['L' | 'R', Vec3][] = [];
    if (t.reach.L) tasks.push(['L', worldToCookLocal(root, t.reach.L)]);
    if (t.reach.R) tasks.push(['R', worldToCookLocal(root, t.reach.R)]);
    const spineShare: Record<string, number> = {pelvis: 0.15, spine_01: 0.28, spine_02: 0.3, spine_03: 0.27};
    const shoulderAt = (side: 'L' | 'R', tfRad: number, tyRad: number): Vec3 => {
      const chain = ['pelvis', 'spine_01', 'spine_02', 'spine_03', `clavicle_${side}`, `upper_arm_${side}`].map(nm => rig.bones[bone(rig, nm)]!);
      const share = (nm: string) => qMul(qAxis(AXIS_Z, -(spineShare[nm] ?? 0) * tyRad), qAxis(AXIS_X, -(spineShare[nm] ?? 0) * tfRad));
      let q = share('pelvis');
      let at: Vec3 = [0, -0.2 * Math.sin(tfRad) * p.scale, sm.pelvisZ ?? p.hip];
      for (let k = 1; k < chain.length; k++) {
        at = add(at, qRotate(q, sub(chain[k]!.head, chain[k - 1]!.head)));
        q = qMul(q, share(chain[k]!.name));
      }
      return at;
    };
    const deficit = (deg: number) => {
      let worst = -Infinity;
      for (const [side, target] of tasks) worst = Math.max(worst, dist(shoulderAt(side, deg * RAD, tyDeg * RAD), target) - armReach(side));
      return worst;
    };
    if (tasks.length && deficit(tfDeg) > 0) {
      let best = tfDeg;
      let bestDeficit = deficit(tfDeg);
      for (let deg = Math.ceil(tfDeg); deg <= rom.torso_flex[1]; deg += 1) {
        const dd = deficit(deg);
        if (dd < bestDeficit) {
          best = deg;
          bestDeficit = dd;
        }
        if (dd <= 0) break;
      }
      tfDeg = best;
    }
    // With one elbow raised over the steel the short cook has to reach
    // both the high grip while tipping and the far grip on the level
    // return. Ease the counter-lean just enough to reach both wrists,
    // subject to the same foot support, speed and contact limits below.
    if (rig.preset === 'p05' && d.load && t.gesture === 'touch' && t.left && t.right &&
        d.right_elbow_swivel_rad !== undefined) {
      for (const [side, target] of tasks) {
        const [x, y, z] = sub(target, shoulderAt(side, tfDeg * RAD, tyDeg * RAD));
        const forward = Math.sqrt(Math.max(0, armReach(side) ** 2 - x * x - z * z));
        forwardShift = Math.max(forwardShift, y - forward);
      }
    }
  }
  let shiftY = -0.2 * Math.sin(tfDeg * RAD) * p.scale;
  if (forwardShift > 0) shiftY = Math.min(0, shiftY + forwardShift);
  const comXY = (tf: number, shift: number): [number, number] => {
    const localY = cookProjectedComLocalY(tf, shift, spineLen, p.mass, t.carriedMass, t.carryAhead);
    const w = cookLocalToWorld(root, [0, localY, 0]);
    return [w[0], w[1]];
  };
  const lf = g.left.pos;
  const rf = g.right.pos;
  for (let k = 0; k < 8 && !inForwardSupport(comXY(tfDeg, shiftY), lf, rf, root.yaw, p); k++) {
    shiftY = Math.max(shiftY - 0.022, -0.14 * p.scale);
    tfDeg *= 0.82;
  }
  if (!inForwardSupport(comXY(tfDeg, shiftY), lf, rf, root.yaw, p)) {
    const mid = worldToCookLocal(root, [0.5 * (lf[0] + rf[0]), 0.5 * (lf[1] + rf[1]), 0]);
    shiftY = clamp(mid[1], -0.12 * p.scale, 0.12 * p.scale);
    tfDeg = clamp(tfDeg, -10, 18);
  }
  sm.tf = snap ? tfDeg * RAD : approach(sm.tf, tfDeg * RAD, TORSO_RATE_RAD_S * dt);
  sm.ty = snap ? tyDeg * RAD : approach(sm.ty, tyDeg * RAD, TORSO_RATE_RAD_S * dt);
  sm.shiftY = snap ? shiftY : approach(sm.shiftY, shiftY, PELVIS_SHIFT_RATE_M_S * dt);
  const tf = sm.tf;
  const ty = sm.ty;
  const comInside = inSupportPolygon(comXY(tf * DEG, sm.shiftY), lf, rf, root.yaw, p);

  // Pelvis: upstream height, lowered just enough that both ankles are within reach (correction 2).
  const bones = rig.bones;
  const iPelvis = bone(rig, 'pelvis');
  const iThighL = bone(rig, 'thigh_L');
  const iThighR = bone(rig, 'thigh_R');
  const iShinL = bone(rig, 'shin_L');
  const iShinR = bone(rig, 'shin_R');
  const iFootL = bone(rig, 'foot_L');
  const iFootR = bone(rig, 'foot_R');
  const pelvisRest = bones[iPelvis]!.head;
  const thighLen = dist(bones[iThighL]!.head, bones[iShinL]!.head);
  const shinLen = dist(bones[iShinL]!.head, bones[iFootL]!.head);
  const qRoot = yawQuat(root.yaw);
  const spineQ = (f: number) => qMul(qAxis(AXIS_Z, -f * ty), qAxis(AXIS_X, -f * tf));
  const qPelvis = qMul(qRoot, spineQ(0.15));
  const pelvisXY = cookLocalToWorld(root, [0, sm.shiftY, 0]);
  const hipOffset = {
    L: qRotate(qPelvis, sub(bones[iThighL]!.head, pelvisRest)),
    R: qRotate(qPelvis, sub(bones[iThighR]!.head, pelvisRest)),
  };
  const reach = LEG_REACH_FRACTION * (thighLen + shinLen);
  const walking = plan.speed >= 0.03;

  // Legs. Every foot rests on a floor point (lifted while it swings) and may pivot on its ball (heel rise,
  // pitch < 0) or its heel (toe rise, pitch > 0): as far as the leg needs to reach it, and further if the ankle
  // would otherwise leave its range. A swinging foot starts from its lift-off pitch and rises to clear the floor.
  const sole = (side: 'L' | 'R') => {
    const footHead = bones[side === 'L' ? iFootL : iFootR]!.head;
    const capsule = rig.capsules.find(c => c.capsule_id === `foot_${side}`)!;
    const toe = bones[bone(rig, `toe_${side}`)]!;
    return {
      heel: [footHead[0], capsule.p0[1], 0] as Vec3,
      ball: [footHead[0], toe.head[1], 0] as Vec3,
      tip: [footHead[0], toe.tail[1], 0] as Vec3,
      toeHead: toe.head,
      ankle: footHead,
    };
  };
  const soles = {L: sole('L'), R: sole('R')};
  const gaitSide = (side: 'L' | 'R') => (side === 'L' ? 'left' : 'right') as 'left' | 'right';
  const footOf = (side: 'L' | 'R') => (side === 'L' ? g.left : g.right);
  const swingFade = 1 - smoothstep(clamp(g.u / TOE_RELAX_SWING, 0, 1));
  for (const side of ['L', 'R'] as const) {
    if (g.swing === gaitSide(side) && !sm.wasSwinging[side]) {
      // Lift-off: the swing starts from the pose the foot had on the floor (heel raised, toe bent).
      sm.liftPitch[side] = sm.footPitch[side];
      sm.toeLift[side] = sm.toe[side];
    }
  }
  const toeBend = (side: 'L' | 'R') => sm.toeLift[side] * swingFade;
  const pivotAnkle = (side: 'L' | 'R', floor: Vec3, flat: Quat, pitch: number): Vec3 => {
    const sl = soles[side];
    const pivotRest = pitch < 0 ? sl.ball : sl.heel;
    const pivot = add(floor, qRotate(flat, sub(pivotRest, [sl.ankle[0], sl.ankle[1], 0])));
    return add(pivot, qRotate(qMul(flat, qAxis(AXIS_X, pitch)), sub(sl.ankle, pivotRest)));
  };
  /** +1 for a foot ahead of its hip (it reaches by raising the toe), -1 behind (by raising the heel). */
  const pivotDirection = (floor: Vec3, hip: Vec3, flat: Quat) => (dot(sub(floor, hip), qRotate(flat, AXIS_Y)) >= 0 ? 1 : -1);
  const pivotLimit = (direction: number) => (direction > 0 ? MAX_TOE_RISE_RAD : -MAX_HEEL_RISE_RAD);

  // Pelvis: upstream height, lowered only as far as the feet need with their pivots used (correction 2). While a
  // foot swings, the height its touchdown will need is approached across the swing rather than at the end.
  const neutralZ = p.hip - 0.015 * Math.sin(Math.abs(tf));
  const zToReach = (side: 'L' | 'R', floor: Vec3, flat: Quat, pelvisAt: Vec3) => {
    const off = hipOffset[side];
    const hip = add(pelvisAt, off);
    const ankle = pivotAnkle(side, floor, flat, pivotLimit(pivotDirection(floor, hip, flat)));
    const h = Math.hypot(hip[0] - ankle[0], hip[1] - ankle[1]);
    return ankle[2] - off[2] + Math.sqrt(Math.max(reach * reach - h * h, 0));
  };
  let pelvisZ = neutralZ;
  for (const side of ['L', 'R'] as const) {
    const f = footOf(side);
    pelvisZ = Math.min(pelvisZ, zToReach(side, f.pos, yawQuat(f.yaw), [pelvisXY[0], pelvisXY[1], neutralZ]));
    if (g.swing === gaitSide(side)) {
      const ahead = swingAhead(g, walking);
      const later: Vec3 = [pelvisXY[0] + plan.moveDir[0] * ahead, pelvisXY[1] + plan.moveDir[1] * ahead, neutralZ];
      const touchdown = swingTarget(g, root, plan.moveDir, walking, p, gaitSide(side));
      const zTouchdown = Math.min(zToReach(side, touchdown, yawQuat(root.yaw), later), neutralZ);
      pelvisZ = Math.min(pelvisZ, neutralZ + (zTouchdown - neutralZ) * smoothstep(clamp(g.u, 0, 1)));
    }
  }
  const pelvisWorld: Vec3 = [pelvisXY[0], pelvisXY[1], pelvisZ];
  sm.pelvisZ = pelvisZ;

  const solveLegSide = (side: 'L' | 'R') => {
    const f = footOf(side);
    const sl = soles[side];
    const hip = add(pelvisWorld, hipOffset[side]);
    const pole = qRotate(qPelvis, AXIS_Y);
    const flat = yawQuat(f.yaw);
    const floor: Vec3 = [f.pos[0], f.pos[1], f.pos[2]];
    const swinging = g.swing === gaitSide(side);
    const limit = pivotLimit(pivotDirection(floor, hip, flat));
    const reaches = (pitch: number) => dist(pivotAnkle(side, floor, flat, pitch), hip) <= reach + 1e-9;
    let pitch = swinging ? sm.liftPitch[side] * swingFade : 0;
    if (swinging) {
      // A foot that will land behind the hip with its heel raised (a backward or turning step) raises the heel on
      // the way down, over the last half of the swing, instead of finding that pitch at touchdown.
      const ahead = swingAhead(g, walking);
      const tdFloor = swingTarget(g, root, plan.moveDir, walking, p, gaitSide(side));
      const tdFlat = yawQuat(root.yaw);
      const tdHip = add([pelvisXY[0] + plan.moveDir[0] * ahead, pelvisXY[1] + plan.moveDir[1] * ahead, pelvisZ], hipOffset[side]);
      const tdReaches = (q: number) => dist(pivotAnkle(side, tdFloor, tdFlat, q), tdHip) <= reach + 1e-9;
      if (!tdReaches(0) && pivotDirection(tdFloor, tdHip, tdFlat) < 0) {
        let lo = 0;
        let hi = -MAX_HEEL_RISE_RAD;
        for (let it = 0; it < 30; it++) {
          const mid = 0.5 * (lo + hi);
          if (tdReaches(mid)) hi = mid;
          else lo = mid;
        }
        pitch += hi * smoothstep(clamp((g.u - (1 - TOE_LAND_SWING)) / TOE_LAND_SWING, 0, 1));
      }
    }
    for (let k = 0; k < 6; k++) {
      if (!reaches(pitch)) {
        if (reaches(limit)) {
          let lo = pitch;
          let hi = limit;
          for (let it = 0; it < 40; it++) {
            const mid = 0.5 * (lo + hi);
            if (reaches(mid)) hi = mid;
            else lo = mid;
          }
          pitch = hi;
        } else pitch = limit;
      }
      const ankle = pivotAnkle(side, floor, flat, pitch);
      const knee = solveLeg(hip, ankle, thighLen, shinLen, pole);
      const d = qRotate(qConj(qMul(flat, qAxis(AXIS_X, pitch))), unit(sub(ankle, knee)));
      const ankleDeg = -Math.atan2(d[1], -d[2]) * DEG;
      const want = clamp(ankleDeg, rom.ankle_pitch[0] + 1, rom.ankle_pitch[1] - 1);
      if (Math.abs(want - ankleDeg) < 0.02) break;
      pitch += (want - ankleDeg) * RAD;
    }
    if (swinging && !snap) pitch = approach(sm.footPitch[side], pitch, SWING_FOOT_PITCH_RATE_RAD_S * dt);
    const footQ = qMul(flat, qAxis(AXIS_X, pitch));
    let ankle = pivotAnkle(side, floor, flat, pitch);
    if (swinging) {
      // The toe as the toe bone poses it: a heel-raised landing bends it flat, so its tip does not hold the foot up.
      const landing = smoothstep(clamp((g.u - (1 - TOE_LAND_SWING)) / TOE_LAND_SWING, 0, 1));
      const toeQ = qMul(footQ, qAxis(AXIS_X, toeBend(side) - Math.min(pitch, 0) * landing));
      const toeHead = add(ankle, qRotate(footQ, sub(sl.toeHead, sl.ankle)));
      const lowest = Math.min(
        ...[sl.heel, sl.ball].map(pt => ankle[2] + qRotate(footQ, sub(pt, sl.ankle))[2]),
        toeHead[2] + qRotate(toeQ, sub(sl.tip, sl.toeHead))[2],
      );
      ankle = [ankle[0], ankle[1], ankle[2] - Math.min(lowest, 0)];
    }
    return {knee: solveLeg(hip, ankle, thighLen, shinLen, pole), ankle, footQ, flat, pitch};
  };
  const legs = {L: solveLegSide('L'), R: solveLegSide('R')};

  // Forward kinematics and IK over the GLB skeleton, parents first.
  const n = bones.length;
  const Q: Quat[] = new Array<Quat>(n);
  const P: Vec3[] = new Array<Vec3>(n);
  const fk = (i: number): Vec3 => {
    const b = bones[i]!;
    return add(P[b.parent]!, qRotate(Q[b.parent]!, sub(b.head, bones[b.parent]!.head)));
  };
  const swingTo = (i: number, restVec: Vec3, want: Vec3): Quat => {
    const parentQ = Q[bones[i]!.parent]!;
    return qNormalize(qMul(qFromTo(unit(qRotate(parentQ, restVec)), unit(want)), parentQ));
  };
  const arms: Record<'L' | 'R', ArmSolution | null> = {L: null, R: null};
  let gazeYaw = sm.neckYaw;
  let gazePitch = sm.neckPitch;
  if (d.grip_frame?.L?.elbow_swivel_rad !== undefined) {
    wantSwivelL = clamp(d.grip_frame.L.elbow_swivel_rad, -MAX_RIGHT_ELBOW_SWIVEL_RAD, MAX_RIGHT_ELBOW_SWIVEL_RAD);
  }
  const heldFrame = d.grip_frame?.held;
  const droopHeldRight = Boolean(heldFrame && !heldFrame.pot && d.right_elbow_swivel_rad === undefined);
  const wantSwivelR = !droopHeldRight && d.grip_frame?.R?.elbow_swivel_rad !== undefined
    ? clamp(d.grip_frame.R.elbow_swivel_rad, -MAX_RIGHT_ELBOW_SWIVEL_RAD, MAX_RIGHT_ELBOW_SWIVEL_RAD)
    : clamp(d.right_elbow_swivel_rad ?? (rimYaw === undefined ? 0 : Math.PI / 3), 0, MAX_RIGHT_ELBOW_SWIVEL_RAD);
  const elbowSwivelL = snap ? wantSwivelL : approach(sm.elbowSwivelL, wantSwivelL, ELBOW_SWIVEL_RATE_RAD_S * dt);
  const elbowSwivelR = snap ? wantSwivelR : approach(sm.elbowSwivelR, wantSwivelR, ELBOW_SWIVEL_RATE_RAD_S * dt);
  let holdOrientation: {L: Quat; R: Quat} | undefined;
  let heldPotPose: RigidPose | undefined;
  let heldRoll = 0;
  if (heldFrame && t.left && t.right) {
    const workLeft = cookLocalToWorld(root, sm.handL);
    const workRight = cookLocalToWorld(root, sm.handR);
    const next = sub(workLeft, workRight);
    const prior = heldFrame.span;
    const tiltAxis: Vec3 = heldFrame.axis ? unit(heldFrame.axis) : AXIS_X;
    const pPerp = sub(prior, scale(tiltAxis, dot(prior, tiltAxis)));
    const nPerp = sub(next, scale(tiltAxis, dot(next, tiltAxis)));
    const roll = Math.atan2(dot(tiltAxis, cross(pPerp, nPerp)), dot(pPerp, nPerp));
    heldRoll = Math.abs(roll);
    const pitch = qAxis(tiltAxis, roll);
    holdOrientation = {
      L: qNormalize(qMul(pitch, heldFrame.hand_L_q)),
      R: qNormalize(qMul(pitch, heldFrame.hand_R_q)),
    };
    if (heldFrame.pot) {
      heldPotPose = {
        p: add(scale(add(workLeft, workRight), 0.5), qRotate(pitch, sub(heldFrame.pot.rest.p, heldFrame.pot.middle))),
        q: qNormalize(qMul(pitch, heldFrame.pot.rest.q)),
      };
    }
  }
  const HELD_WRIST_RATE_RAD_S = 6.0;
  for (let i = 0; i < n; i++) {
    const b = bones[i]!;
    const name = b.name;
    const side: 'L' | 'R' = name.endsWith('_L') ? 'L' : 'R';
    if (name === 'root') {
      Q[i] = qRoot;
      P[i] = [root.x, root.y, 0];
    } else if (name === 'pelvis') {
      Q[i] = qPelvis;
      P[i] = pelvisWorld;
    } else if (name === 'spine_01' || name === 'spine_02' || name === 'spine_03') {
      const f = name === 'spine_01' ? 0.28 : name === 'spine_02' ? 0.3 : 0.27;
      Q[i] = qMul(Q[b.parent]!, spineQ(f));
      P[i] = fk(i);
      if (name === 'spine_02') {
        // The tucked left hand's grip: at the lower chest, left of the midline, a hand's thickness off the torso.
        const rest: Vec3 = [-TUCK_RIGHT_FRACTION * p.torsoRadius, p.torsoRadius + TUCK_AHEAD_M * p.scale, p.elbow + TUCK_HEIGHT_SHARE * (p.shoulder - p.elbow)];
        sm.tuck = worldToCookLocal(root, add(P[i]!, qRotate(Q[i]!, sub(rest, b.head))));
      }
    } else if (name === 'neck') {
      P[i] = fk(i);
      // Gaze in the chest frame, from the eyes; neck takes 0.45 and head 0.55 of it (fs-mbd split).
      const chest = Q[b.parent]!;
      const eyeRest: Vec3 = [0, 0, p.eye];
      const eye = add(P[i]!, qRotate(chest, sub(eyeRest, b.head)));
      const look = qRotate(qConj(chest), sub(t.gaze, eye));
      const wantYaw = clamp(Math.atan2(look[0], Math.max(look[1], 0.05)), rom.neck_yaw[0] * RAD, rom.neck_yaw[1] * RAD);
      const wantPitch = clamp(Math.atan2(-look[2], Math.max(Math.hypot(look[0], look[1]), 0.05)), rom.neck_pitch[0] * RAD, rom.neck_pitch[1] * RAD);
      gazeYaw = snap ? wantYaw : approach(sm.neckYaw, wantYaw, NECK_RATE_RAD_S * dt);
      gazePitch = snap ? wantPitch : approach(sm.neckPitch, wantPitch, NECK_RATE_RAD_S * dt);
      Q[i] = qMul(chest, qMul(qAxis(AXIS_Z, -0.45 * gazeYaw), qAxis(AXIS_X, -0.45 * gazePitch)));
    } else if (name === 'head') {
      P[i] = fk(i);
      Q[i] = qMul(Q[b.parent]!, qMul(qAxis(AXIS_Z, -0.55 * gazeYaw), qAxis(AXIS_X, -0.55 * gazePitch)));
    } else if (bracedArm && side === bracedArm && st.prevLocal &&
        (name === `upper_arm_${side}` || name === `forearm_${side}` || name === `hand_${side}`)) {
      // Hold the three accepted arm bearings while the shoulder follows the stepping torso.
      // Hands, sleeves, and their collision shapes all descend from these same bones.
      P[i] = fk(i);
      Q[i] = qNormalize(qMul(Q[b.parent]!, st.prevLocal[i]!));
    } else if (name === 'upper_arm_L' || name === 'upper_arm_R') {
      P[i] = fk(i);
      const shoulderLocal = worldToCookLocal(root, P[i]!);
      let target = side === 'L' ? sm.handL : sm.handR;
      const fore = bones[bone(rig, `forearm_${side}`)]!;
      const hand = bones[bone(rig, `hand_${side}`)]!;
      const wristOrientation = holdOrientation?.[side];
      if (wristOrientation) {
        const socketOffset = t.sockets[side] === 'pinch_grip_L'
          ? leftPinchOffset()
          : sub(bones[bone(rig, t.sockets[side])]!.head, hand.head);
        const wristCentre = sub(cookLocalToWorld(root, target), qRotate(wristOrientation, socketOffset));
        target = worldToCookLocal(root, wristCentre);
      }
      const sol = solveArm2Link(shoulderLocal, target, side === 'L' ? -1 : 1, p, rom);
      // Correction 7: keep fs-mbd's elbow direction, place the controlled socket exactly (correction 9).
      const l1 = arm[side].l1;
      const l2 = wristOrientation ? dist(hand.head, fore.head) : arm[side].l2;
      // Soft reach limit: past (1 - ARM_SOFT_FRACTION) of full reach the socket approaches full extension
      // exponentially, so the elbow straightens smoothly instead of at an unbounded rate.
      const full = l1 + l2;
      const soft = ARM_SOFT_FRACTION * full;
      const toTarget = sub(target, shoulderLocal);
      const dTarget = norm(toTarget);
      const dSoft = full - soft;
      const reachTo = dTarget > dSoft ? add(shoulderLocal, scale(toTarget, (dSoft + soft * (1 - Math.exp(-(dTarget - dSoft) / soft))) / dTarget)) : target;
      let pole = sub(sol.elbow, shoulderLocal);
      let elbowLocal: Vec3;
      if (wristOrientation && !(side === 'R' && droopHeldRight)) {
        if (st.prevLocal) {
          const prevDir = qRotate(qMul(Q[b.parent]!, st.prevLocal[i]!), sub(fore.head, b.head));
          pole = sub(worldToCookLocal(root, add(prevDir, P[i]!)), shoulderLocal);
        }
        const baseElbow = solveLeg(shoulderLocal, reachTo, l1, l2, pole);
        elbowLocal = baseElbow;
        const axis = unit(sub(reachTo, shoulderLocal));
        const along = unit(sub(hand.head, fore.head));
        const flex = arm[side].axis;
        const deviation = unit(cross(along, flex));
        const wristWorld = cookLocalToWorld(root, reachTo);
        const chestQNow = Q[bone(rig, 'spine_03')]!;
        const restHandDir = unit(sub(hand.tail, hand.head));
        const signed = (df: Vec3, dh: Vec3, ax: Vec3) => Math.atan2(dot(cross(df, dh), ax), dot(df, dh));
        const restWrist = signed(along, restHandDir, flex);
        const foreRadius = rig.capsules.find(c => c.capsule_id === `forearm_${side}`)!.radius_m;
        const potCyl = heldFrame?.pot
          ? {kind: 'cylinder' as const, rTop: heldFrame.pot.radius_m, rBottom: heldFrame.pot.radius_m,
            halfHeight: heldFrame.pot.half_height_m, c: [0, 0, heldFrame.pot.half_height_m] as Vec3}
          : null;
        const score = (candidate: Vec3) => {
          const elbowWorld = cookLocalToWorld(root, candidate);
          const upperQ = swingTo(i, sub(fore.head, b.head), sub(elbowWorld, P[i]!));
          const foreQ0 = qNormalize(qMul(qFromTo(unit(qRotate(upperQ, along)), unit(sub(wristWorld, elbowWorld))), upperQ));
          const rel0 = qMul(qConj(foreQ0), wristOrientation);
          const twist = wrapAngle(2 * Math.atan2(dot([rel0[0], rel0[1], rel0[2]], along), rel0[3]));
          const twistClamped = clamp(twist, -1.55, 1.55);
          const foreQ = qNormalize(qMul(foreQ0, qAxis(along, twistClamped)));
          const wRel = qMul(qConj(foreQ), wristOrientation);
          const q = wRel[3] < 0 ? ([-wRel[0], -wRel[1], -wRel[2], -wRel[3]] as Quat) : wRel;
          const ang = 2 * Math.acos(clamp(q[3], -1, 1));
          const v = ang > 1e-8 ? scale(unit([q[0], q[1], q[2]]), ang) : ([0, 0, 0] as Vec3);
          const lateral = dot(v, deviation);
          const fDir = unit(sub(wristWorld, elbowWorld));
          const hDir = qRotate(wristOrientation, restHandDir);
          const measWrist = wrapAngle(signed(fDir, hDir, qRotate(foreQ, flex)) - restWrist);
          const uDir = unit(sub(elbowWorld, P[i]!));
          const dd = qRotate(qConj(chestQNow), uDir);
          const sign = side === 'L' ? -1 : 1;
          const shFlex = Math.atan2(dd[1], -dd[2]) * DEG;
          const shAbd = Math.atan2(Math.max(sign * dd[0], 0), Math.max(Math.hypot(dd[1], -dd[2]), 1e-4)) * DEG;
          const elFlex = Math.acos(clamp(dot(uDir, fDir), -1, 1)) * DEG;
          let pen = 0;
          if (shFlex < rom.shoulder_flex[0] + 4) pen += 5 * (rom.shoulder_flex[0] + 4 - shFlex) ** 2;
          if (shFlex < rom.shoulder_flex[0] + 1.5) pen += 1e4 * (rom.shoulder_flex[0] + 1.5 - shFlex) ** 2;
          if (shFlex > rom.shoulder_flex[1] - 4) pen += 5 * (shFlex - (rom.shoulder_flex[1] - 4)) ** 2;
          if (shFlex > rom.shoulder_flex[1] - 1.5) pen += 1e4 * (shFlex - (rom.shoulder_flex[1] - 1.5)) ** 2;
          if (shAbd > rom.shoulder_abd[1] - 4) pen += 5 * (shAbd - (rom.shoulder_abd[1] - 4)) ** 2;
          if (shAbd > rom.shoulder_abd[1] - 1.5) pen += 1e4 * (shAbd - (rom.shoulder_abd[1] - 1.5)) ** 2;
          if (elFlex > rom.elbow_flex[1] - 4) pen += 5 * (elFlex - (rom.elbow_flex[1] - 4)) ** 2;
          if (elFlex > rom.elbow_flex[1] - 1.5) pen += 1e4 * (elFlex - (rom.elbow_flex[1] - 1.5)) ** 2;
          const wLo = rom.wrist_flex[0] * RAD + 0.14;
          const wHi = rom.wrist_flex[1] * RAD - 0.14;
          const wHardLo = rom.wrist_flex[0] * RAD + 0.05;
          const wHardHi = rom.wrist_flex[1] * RAD - 0.05;
          if (measWrist < wLo) pen += 500 * (wLo - measWrist) ** 2;
          if (measWrist > wHi) pen += 500 * (measWrist - wHi) ** 2;
          if (measWrist < wHardLo) pen += 1e5 * (wHardLo - measWrist) ** 2;
          if (measWrist > wHardHi) pen += 1e5 * (measWrist - wHardHi) ** 2;
          pen += 40 * Math.max(0, Math.abs(lateral) - 0.45) ** 2 + 40 * Math.max(0, Math.abs(twist) - 1.38) ** 2;
          pen += 1e5 * Math.max(0, Math.abs(lateral) - 0.60) ** 2 + 1e5 * Math.max(0, Math.abs(twist) - 1.50) ** 2;
          pen += 0.25 * (measWrist ** 2 + lateral ** 2 + 0.3 * twist ** 2);
          if (rig.preset === 'p05' && side === 'R' && (d.right_elbow_swivel_rad ?? 0) > 0 && heldRoll > 0.12) {
            const wantZ = P[i]![2] + 0.16 * Math.min(1, d.right_elbow_swivel_rad! / 1.5);
            if (elbowWorld[2] < wantZ) pen += 2000 * (wantZ - elbowWorld[2]) ** 2;
          }
          if (heldPotPose && potCyl) {
            // Check the proximal 70% of the forearm so the wrist endpoint beside the handle does not mask elbow clearance.
            const midFore: Vec3 = [
              elbowWorld[0] + 0.7 * (wristWorld[0] - elbowWorld[0]),
              elbowWorld[1] + 0.7 * (wristWorld[1] - elbowWorld[1]),
              elbowWorld[2] + 0.7 * (wristWorld[2] - elbowWorld[2]),
            ];
            const gap = solidGap({kind: 'capsule', a: elbowWorld, b: midFore, r: foreRadius}, null, potCyl, heldPotPose).gap;
            const tiltBoost = Math.min(1, heldRoll);
            const softClear = 0.024 + 0.030 * tiltBoost;
            const hardClear = 0.014 + 0.012 * tiltBoost;
            if (gap < softClear) pen += (100 * (softClear - gap)) ** 2;
            if (gap < hardClear) pen += (1200 * (hardClear - gap)) ** 2;
          }
          return pen;
        };
        let best = score(baseElbow);
        const maxStep = Math.max(5.5 * Math.max(dt, 0), 0);
        if (maxStep > 1e-6) {
          for (const frac of [-1, -0.5, -0.25, 0.25, 0.5, 1]) {
            const candidate = add(shoulderLocal, qRotate(qAxis(axis, frac * maxStep), sub(baseElbow, shoulderLocal)));
            const cost = score(candidate);
            if (cost < best - 1e-7) {
              elbowLocal = candidate;
              best = cost;
            }
          }
        }
      } else {
        const dReach = norm(sub(reachTo, shoulderLocal));
        const swivel = side === 'R' ? elbowSwivelR : -elbowSwivelL;
        if (Math.abs(swivel) > 1e-6 && dReach > 1e-6) {
          const u = scale(sub(reachTo, shoulderLocal), 1 / dReach);
          const perp = sub(pole, scale(u, dot(pole, u)));
          if (norm(perp) > 1e-6) {
            const e1 = unit(perp);
            const e2 = unit(cross(e1, u));
            // Mirror the swivel about each shoulder-to-hand axis to raise both elbows outwards.
            pole = add(scale(e1, Math.cos(swivel)), scale(e2, Math.sin(swivel)));
          }
        }
        elbowLocal = solveLeg(shoulderLocal, reachTo, l1, l2, pole);
      }
      const handLocal = add(elbowLocal, scale(unit(sub(reachTo, elbowLocal)), l2));
      arms[side] = {elbow: cookLocalToWorld(root, elbowLocal), hand: cookLocalToWorld(root, handLocal)};
      Q[i] = swingTo(i, sub(fore.head, b.head), sub(arms[side]!.elbow, P[i]!));
    } else if (name === 'forearm_L' || name === 'forearm_R') {
      P[i] = fk(i);
      const wantQ = holdOrientation?.[side];
      const realFore = sub(bones[bone(rig, `hand_${side}`)]!.head, b.head);
      Q[i] = swingTo(i, wantQ ? realFore : arm[side].link, sub(arms[side]!.hand, P[i]!));
      if (wantQ) {
        const along = unit(realFore);
        const relative = qMul(qConj(Q[i]!), wantQ);
        const targetTwist = clamp(wrapAngle(2 * Math.atan2(dot([relative[0], relative[1], relative[2]], along), relative[3])), -1.55, 1.55);
        Q[i] = qNormalize(qMul(Q[i]!, qAxis(along, targetTwist)));
      }
    } else if (name === 'hand_L' || name === 'hand_R') {
      P[i] = fk(i);
      Q[i] = qNormalize(qMul(Q[b.parent]!, arm[side].wristQ));
      const wantQ = holdOrientation?.[side];
      if (wantQ) {
        const foreQ = Q[b.parent]!;
        const relative = qMul(qConj(foreQ), wantQ);
        const q = relative[3] < 0 ? ([-relative[0], -relative[1], -relative[2], -relative[3]] as Quat) : relative;
        const angle = 2 * Math.acos(clamp(q[3], -1, 1));
        const v = angle > 1e-8 ? scale(unit([q[0], q[1], q[2]]), angle) : ([0, 0, 0] as Vec3);
        const fore = bones[b.parent]!;
        const along = unit(sub(b.head, fore.head));
        const flex = arm[side].axis;
        const deviation = unit(cross(along, flex));
        const limited = add(
          add(
            scale(along, clamp(dot(v, along), -0.20, 0.20)),
            scale(flex, clamp(dot(v, flex), rom.wrist_flex[0] * RAD + 0.03, rom.wrist_flex[1] * RAD - 0.03)),
          ),
          scale(deviation, clamp(dot(v, deviation), -0.65, 0.65)),
        );
        const limNorm = norm(limited);
        const desired = limNorm > 1e-9 ? qAxis(scale(limited, 1 / limNorm), limNorm) : QUAT_IDENTITY;
        Q[i] = qNormalize(qMul(foreQ, desired));
      }
    } else if (name === 'thigh_L' || name === 'thigh_R') {
      P[i] = fk(i);
      const shin = bones[side === 'L' ? iShinL : iShinR]!;
      Q[i] = swingTo(i, sub(shin.head, b.head), sub(legs[side].knee, P[i]!));
    } else if (name === 'shin_L' || name === 'shin_R') {
      P[i] = fk(i);
      const foot = bones[side === 'L' ? iFootL : iFootR]!;
      Q[i] = swingTo(i, sub(foot.head, b.head), sub(legs[side].ankle, P[i]!));
    } else if (name === 'foot_L' || name === 'foot_R') {
      P[i] = fk(i);
      Q[i] = legs[side].footQ;
    } else if (name === 'toe_L' || name === 'toe_R') {
      // A planted toe stays flat on the floor while the heel rises; after lift-off it straightens over the first
      // half of the swing. A foot coming down heel raised (behind the hip: a backward or turning step) lands ball
      // first, its toe bending flat over the last half of the swing.
      P[i] = fk(i);
      const swinging = g.swing === (side === 'L' ? 'left' : 'right');
      const footPitch = legs[side].pitch;
      const landing = smoothstep(clamp((g.u - (1 - TOE_LAND_SWING)) / TOE_LAND_SWING, 0, 1));
      sm.toe[side] = swinging ? toeBend(side) - Math.min(footPitch, 0) * landing : -Math.min(footPitch, 0);
      sm.wasSwinging[side] = swinging;
      sm.footPitch[side] = footPitch;
      Q[i] = qMul(Q[b.parent]!, qAxis(AXIS_X, sm.toe[side]));
    } else {
      // Rigid children: clavicles, hands (straight wrist), sockets, toes.
      Q[i] = Q[b.parent]!;
      P[i] = fk(i);
    }
  }
  sm.neckYaw = gazeYaw;
  sm.neckPitch = gazePitch;
  sm.elbowSwivelL = elbowSwivelL;
  sm.elbowSwivelR = elbowSwivelR;
  sm.init = true;

  const posed = (i: number, rest: Vec3): Vec3 => add(P[i]!, qRotate(Q[i]!, sub(rest, bones[i]!.head)));
  const bonePoses: Record<string, StaffBonePose> = {};
  for (let i = 0; i < n; i++) {
    const b = bones[i]!;
    bonePoses[b.name] = {head: P[i]!, tail: posed(i, b.tail), q: Q[i]!};
  }
  const iHandL = bone(rig, 'hand_L');
  const pinchGripL = add(P[iHandL]!, qRotate(Q[iHandL]!, leftPinchOffset()));
  const sockets = {
    ...Object.fromEntries(SOCKET_NAMES.map(s => [s, P[bone(rig, s)]!])),
    pinch_grip_L: pinchGripL,
  } as Record<StaffSocket, Vec3>;
  // Each end rides its bone; a capsule spanning a bending joint is then held at its manifest length about its
  // midpoint, so every volume is a rigid capsule (the contact solver moves capsules as rigid links).
  const volumes: StaffVolume[] = rig.capsules.map(c => {
    const a = posed(c.b0, c.p0);
    const b = posed(c.b1, c.p1);
    const mid = scale(add(a, b), 0.5);
    const half = scale(unit(sub(b, a)), 0.5 * dist(c.p0, c.p1));
    return {
      id: `${staffId}/${c.capsule_id}`,
      staff_id: staffId,
      capsule_id: c.capsule_id,
      part: c.part,
      bone: c.bone,
      p0: sub(mid, half),
      p1: add(mid, half),
      radius_m: c.radius_m,
    };
  });

  // Carried vessel: between the posed grips, rim at grip height, squared to the body.
  let carried: StaffCarriedVolume | null = null;
  if (t.carry?.load && t.carry.hand === 'right') {
    // One-handed: level and squared to the body, its near edge (midpoint) in the right pinch, rim at the pinch.
    const load = t.carry.load;
    const pinch = sockets.pinch_grip_R;
    const forward: Vec3 = [Math.cos(root.yaw), Math.sin(root.yaw), 0];
    const across: Vec3 = [Math.sin(root.yaw), -Math.cos(root.yaw), 0];
    const yaw = Math.atan2(across[1], across[0]);
    carried = {
      id: `${staffId}/load/${load.id}`,
      staff_id: staffId,
      load_id: load.id,
      mass_kg: load.mass_kg,
      center: [pinch[0] + 0.5 * load.size_m[1] * forward[0], pinch[1] + 0.5 * load.size_m[1] * forward[1], pinch[2] - 0.5 * load.size_m[2]],
      axes: [across, forward, AXIS_Z],
      yaw,
      q: qAxis(AXIS_Z, yaw),
      half_m: [0.5 * load.size_m[0], 0.5 * load.size_m[1], 0.5 * load.size_m[2]],
      held_by: [`${staffId}/hand_R`],
    };
  } else if (t.carry?.load) {
    const load = t.carry.load;
    const gl = sockets[t.sockets.L];
    const gr = sockets[t.sockets.R];
    const across = unit([gr[0] - gl[0], gr[1] - gl[1], 0]);
    const fwd: Vec3 = [Math.cos(root.yaw), Math.sin(root.yaw), 0];
    const forward = unit(sub(fwd, scale(across, dot(fwd, across))));
    const rim = 0.5 * (gl[2] + gr[2]);
    carried = {
      id: `${staffId}/load/${load.id}`,
      staff_id: staffId,
      load_id: load.id,
      mass_kg: load.mass_kg,
      center: [0.5 * (gl[0] + gr[0]), 0.5 * (gl[1] + gr[1]), rim - 0.5 * load.size_m[2]],
      axes: [across, forward, AXIS_Z],
      yaw: Math.atan2(across[1], across[0]),
      q: qAxis(AXIS_Z, Math.atan2(across[1], across[0])),
      half_m: [0.5 * load.size_m[0], 0.5 * load.size_m[1], 0.5 * load.size_m[2]],
      held_by: [`${staffId}/hand_L`, `${staffId}/hand_R`],
    };
  }

  // Audits, all measured from the posed skeleton.
  const local = Q.map((q, i) => (bones[i]!.parent < 0 ? q : qNormalize(qMul(qConj(Q[bones[i]!.parent]!), q))));
  let maxOmega = 0;
  if (st.prevLocal && dt > 1e-9) {
    for (let i = 0; i < n; i++) maxOmega = Math.max(maxOmega, qAngle(st.prevLocal[i]!, local[i]!) / dt);
  }
  st.prevLocal = local;
  // Planted feet: the lowest sole point must be on the floor, and some sole contact (ball or heel, whichever the
  // foot pivots on) must not slide.
  const contacts = (side: 'L' | 'R'): [Vec3, Vec3] => {
    const i = side === 'L' ? iFootL : iFootR;
    return [posed(i, soles[side].ball), posed(i, soles[side].heel)];
  };
  const ankles = {left: contacts('L'), right: contacts('R')};
  let skate = 0;
  let zErr = 0;
  for (const s of ['left', 'right'] as const) {
    const planted = stance === 'both' || stance === s;
    if (!planted) continue;
    const [ball, heel] = ankles[s];
    zErr = Math.max(zErr, Math.abs(Math.min(ball[2], heel[2])));
    const prev = st.prevAnkles;
    if (prev && (prev.stance === 'both' || prev.stance === s)) {
      const slide = (a: Vec3, b: Vec3) => Math.hypot(a[0] - b[0], a[1] - b[1]);
      skate = Math.max(skate, Math.min(slide(ball, prev[s][0]), slide(heel, prev[s][1])));
    }
  }
  st.prevAnkles = {left: ankles.left, right: ankles.right, stance};

  const dirOf = (a: string, b: string) => unit(sub(P[bone(rig, b)]!, P[bone(rig, a)]!));
  const inFrame = (q: Quat, v: Vec3) => qRotate(qConj(q), v);
  const angleBetween = (a: Vec3, b: Vec3) => Math.acos(clamp(dot(a, b), -1, 1)) * DEG;
  const chestQ = Q[bone(rig, 'spine_03')]!;
  const shoulderAngles = (s: 'L' | 'R') => {
    const dd = inFrame(chestQ, dirOf(`upper_arm_${s}`, `forearm_${s}`));
    const sign = s === 'L' ? -1 : 1;
    return {
      flex: Math.atan2(dd[1], -dd[2]) * DEG,
      abd: Math.atan2(Math.max(sign * dd[0], 0), Math.max(Math.hypot(dd[1], -dd[2]), 1e-4)) * DEG,
    };
  };
  const legAngles = (s: 'L' | 'R') => {
    const thigh = inFrame(qPelvis, dirOf(`thigh_${s}`, `shin_${s}`));
    const shinWorld = dirOf(`shin_${s}`, `foot_${s}`);
    const shinFoot = inFrame(Q[bone(rig, `foot_${s}`)]!, shinWorld);
    return {
      hip: Math.atan2(thigh[1], -thigh[2]) * DEG,
      knee: angleBetween(dirOf(`thigh_${s}`, `shin_${s}`), shinWorld),
      ankle: -Math.atan2(shinFoot[1], -shinFoot[2]) * DEG,
    };
  };
  const elbow = (s: 'L' | 'R') => angleBetween(dirOf(`upper_arm_${s}`, `forearm_${s}`), dirOf(`forearm_${s}`, `hand_${s}`));
  // Wrist flex: the hand bone's turn against the forearm about the wrist axis, measured from the posed bones.
  const wristFlex = (s: 'L' | 'R') => {
    const fore = bonePoses[`forearm_${s}`]!;
    const hand = bonePoses[`hand_${s}`]!;
    const restFore = rig.bones[bone(rig, `forearm_${s}`)]!;
    const restHand = rig.bones[bone(rig, `hand_${s}`)]!;
    const signed = (df: Vec3, dh: Vec3, axis: Vec3) => Math.atan2(dot(cross(df, dh), axis), dot(df, dh));
    const axis = arm[s].axis;
    const now = signed(unit(sub(hand.head, fore.head)), unit(sub(hand.tail, hand.head)), qRotate(fore.q, axis));
    const rest = signed(unit(sub(restHand.head, restFore.head)), unit(sub(restHand.tail, restHand.head)), axis);
    return wrapAngle(now - rest) * DEG;
  };
  const shL = shoulderAngles('L');
  const shR = shoulderAngles('R');
  const legL = legAngles('L');
  const legR = legAngles('R');
  const angles: StaffJointAnglesDeg = {
    neck_pitch: gazePitch * DEG,
    neck_yaw: gazeYaw * DEG,
    torso_flex: tf * DEG,
    torso_yaw: ty * DEG,
    shoulder_flex_l: shL.flex,
    shoulder_abd_l: shL.abd,
    elbow_flex_l: elbow('L'),
    wrist_flex_l: wristFlex('L'),
    shoulder_flex_r: shR.flex,
    shoulder_abd_r: shR.abd,
    elbow_flex_r: elbow('R'),
    wrist_flex_r: wristFlex('R'),
    hip_flex_l: legL.hip,
    knee_flex_l: legL.knee,
    ankle_pitch_l: legL.ankle,
    hip_flex_r: legR.hip,
    knee_flex_r: legR.knee,
    ankle_pitch_r: legR.ankle,
  };
  const romOf: Record<keyof StaffJointAnglesDeg, RomKey> = {
    neck_pitch: 'neck_pitch', neck_yaw: 'neck_yaw', torso_flex: 'torso_flex', torso_yaw: 'torso_yaw',
    shoulder_flex_l: 'shoulder_flex', shoulder_abd_l: 'shoulder_abd', elbow_flex_l: 'elbow_flex', wrist_flex_l: 'wrist_flex',
    shoulder_flex_r: 'shoulder_flex', shoulder_abd_r: 'shoulder_abd', elbow_flex_r: 'elbow_flex', wrist_flex_r: 'wrist_flex',
    hip_flex_l: 'hip_flex', knee_flex_l: 'knee_flex', ankle_pitch_l: 'ankle_pitch',
    hip_flex_r: 'hip_flex', knee_flex_r: 'knee_flex', ankle_pitch_r: 'ankle_pitch',
  };
  const violations: string[] = [];
  for (const key of Object.keys(angles) as (keyof StaffJointAnglesDeg)[]) {
    const [lo, hi] = rom[romOf[key]];
    const v = angles[key];
    if (!Number.isFinite(v) || v < lo - 1e-6 || v > hi + 1e-6) violations.push(`${key}=${v.toFixed(2)} outside [${lo}, ${hi}]`);
  }
  const headQ = Q[bone(rig, 'head')]!;
  const eye = posed(bone(rig, 'head'), [0, 0, p.eye]);
  const gazeError = angleBetween(qRotate(headQ, AXIS_Y), unit(sub(t.gaze, eye)));
  const handErr = (s: 'L' | 'R', target: Vec3 | null) => (target ? dist(sockets[t.sockets[s]], target) : null);
  if (bracedArm) {
    // Resume the free swing from the actual wrist when the arm can move again.
    const heldTarget = worldToCookLocal(root, sockets[t.sockets[bracedArm]]);
    if (bracedArm === 'L') sm.handL = heldTarget;
    else sm.handR = heldTarget;
  }
  sm.prevSockets = sockets;
  let bladeClearance: number | null = null;
  if (bladeNormal) {
    const nWorld = sub(cookLocalToWorld(root, bladeNormal), cookLocalToWorld(root, [0, 0, 0]));
    bladeClearance = dot(sub(sockets.claw_grip_L, sockets.pinch_grip_R), unit(nWorld));
  }
  const handSockets = {left: t.left ? t.sockets.L : null, right: t.right ? t.sockets.R : null};
  const fingerFlex = d.grip_frame
    ? {
      ...(d.grip_frame.L?.finger_flex ? {L: d.grip_frame.L.finger_flex} : {}),
      ...(d.grip_frame.R?.finger_flex ? {R: d.grip_frame.R.finger_flex} : {}),
    }
    : undefined;
  return {
    bones: bonePoses,
    handPoses: handPoses(rig.preset, bonePoses, handSockets, t.gesture, st.digits ??= {}, dt, d.open_pinch, fingerFlex, d.open_left_pinch),
    local,
    sockets,
    volumes,
    carried,
    gaze: t.gaze,
    gesture: t.gesture,
    handSockets,
    handTargets: {left: t.left, right: t.right},
    stance,
    ankles,
    audit: {
      joint_angles_deg: angles,
      rom_violations: violations,
      stance,
      stance_skate_m: skate,
      stance_z_err_m: zErr,
      max_joint_omega_rad_s: maxOmega,
      hand_error_m: {
        left: handErr('L', t.left ? cookLocalToWorld(root, sm.handL) : null),
        right: handErr('R', t.right ? cookLocalToWorld(root, sm.handR) : null),
      },
      task_error_m: {left: handErr('L', t.left), right: handErr('R', t.right)},
      gaze_error_deg: gazeError,
      com_inside_support: comInside,
      blade_claw_clearance_m: bladeClearance,
    },
  };
}

// ---------------------------------------------------------------------------------------------------------------
// Crew

interface StaffStep {
  bracedArm?: 'L' | 'R';
  dispatch?: StaffDispatch;
  seatedRightPinch?: Vec3;
  state: SimState;
  solved: Solved;
  plan: Plan;
  dt: number;
  waypoints: {x: number; y: number}[];
}

interface Member {
  id: string;
  rig: StaffRig;
  dispatch: StaffDispatch;
  waypoints: {x: number; y: number}[];
  state: SimState;
  solved: Solved;
  plan: Plan;
  pending: StaffStep | null;
  clipped?: {proposal: StaffStep; fraction: number; step: StaffStep};
}

function copyPoseState(member: Member): SimState {
  const state = structuredClone(member.state);
  if (typeof state.gait.lead === 'number') state.gait.lead = strideLead(state.gait, member.plan.moveDir);
  return state;
}

function pathLength(waypoints: readonly {x: number; y: number}[], x: number, y: number) {
  let total = 0;
  for (const wp of waypoints) {
    total += Math.hypot(wp.x - x, wp.y - y);
    x = wp.x;
    y = wp.y;
  }
  return total;
}

function checkFinite(label: string, ...values: (number | undefined)[]) {
  for (const v of values) if (v !== undefined && !Number.isFinite(v)) throw new Error(`staff dispatch: ${label} is not finite`);
}

/**
 * The kitchen's staff. Pure TypeScript (no DOM, no three.js): dispatches in, posed frames and volumes out.
 *
 * Each tick: `propose(dt)` → (contacts accept or clamp each proposal) → `commit(id, accepted)`; any proposal not
 * committed is applied as proposed at the next `propose` or `frames()`. `step(dt)` does both with no contacts.
 */
export class KitchenStaffCrew {
  private readonly rigs = new Map<StaffPreset, StaffRig>();
  private readonly members = new Map<string, Member>();

  constructor(private readonly manifest: StaffRigManifest) {}

  rig(preset: StaffPreset): StaffRig {
    let rig = this.rigs.get(preset);
    if (!rig) {
      rig = prepareStaffRig(this.manifest, preset);
      this.rigs.set(preset, rig);
    }
    return rig;
  }

  ids(): string[] {
    return [...this.members.keys()];
  }

  /** Sequence number of the last accepted dispatch for `staffId` (0 if unknown). */
  dispatchSeq(staffId: string): number {
    return this.members.get(staffId)?.dispatch.seq ?? 0;
  }

  /** Where `staffId` was last sent and the points still ahead, the goal last (undefined if unknown). */
  walkAhead(staffId: string): {goal: {x: number; y: number}; ahead: readonly {x: number; y: number}[]} | undefined {
    const m = this.members.get(staffId);
    return m && {goal: m.dispatch.goal, ahead: m.waypoints};
  }

  /** Isolated single-member clone sharing prepared rigs, for non-mutating motion previews. */
  cloneMember(staffId: string): KitchenStaffCrew | null {
    const m = this.members.get(staffId);
    if (!m) return null;
    const copy = new KitchenStaffCrew(this.manifest);
    copy.rigs.set(m.rig.preset, m.rig);
    copy.members.set(staffId, {
      id: m.id,
      rig: m.rig,
      dispatch: structuredClone(m.dispatch),
      waypoints: m.waypoints.map(p => ({x: p.x, y: p.y})),
      state: copyPoseState(m),
      solved: structuredClone(m.solved),
      plan: structuredClone(m.plan),
      pending: null,
    });
    return copy;
  }

  /** Apply an accepted command; returns false for a stale or repeated seq. */
  dispatch(cmd: StaffDispatch): boolean {
    if (!cmd.staff_id) throw new Error('staff dispatch: staff_id is empty');
    checkFinite('seq', cmd.seq);
    checkFinite('goal', cmd.goal.x, cmd.goal.y, cmd.goal.yaw);
    for (const v of cmd.via ?? []) checkFinite('via', v.x, v.y);
    if (cmd.work_point) checkFinite('work_point', cmd.work_point.x, cmd.work_point.y, cmd.work_point.z);
    if (cmd.load) checkFinite('load', cmd.load.mass_kg, ...cmd.load.size_m);
    if (cmd.at) checkFinite('at', cmd.at.x, cmd.at.y, cmd.at.yaw);
    if (!['walk', 'carry', 'prep'].includes(cmd.activity)) throw new Error(`staff dispatch: activity ${String(cmd.activity)}`);
    if (cmd.gesture !== undefined && !STAFF_GESTURES.includes(cmd.gesture)) throw new Error(`staff dispatch: gesture ${String(cmd.gesture)}`);
    if (cmd.free_hand !== undefined && cmd.free_hand !== 'hang' && cmd.free_hand !== 'tuck') throw new Error(`staff dispatch: free_hand ${String(cmd.free_hand)}`);
    if (cmd.carry_hand !== undefined && cmd.carry_hand !== 'both' && cmd.carry_hand !== 'right') {
      throw new Error(`staff dispatch: carry_hand ${String(cmd.carry_hand)}`);
    }
    if (cmd.activity === 'carry' && cmd.carry_hand === 'right' && cmd.load && cmd.load.mass_kg >= HEAVY_DUAL_HAND_THRESHOLD_KG) {
      throw new Error(`staff dispatch: a one-handed carry holds less than ${HEAVY_DUAL_HAND_THRESHOLD_KG} kg, not ${cmd.load.mass_kg} kg`);
    }
    const existing = this.members.get(cmd.staff_id);
    if (existing && cmd.seq <= existing.dispatch.seq) return false;
    if (cmd.torso_yaw_rad !== undefined) {
      checkFinite('torso_yaw_rad', cmd.torso_yaw_rad);
      const [lo, hi] = (existing?.rig ?? this.rig(cmd.preset ?? 'p50')).rom.torso_yaw;
      if (cmd.torso_yaw_rad < lo * RAD || cmd.torso_yaw_rad > hi * RAD) {
        throw new Error('staff dispatch: torso_yaw_rad exceeds the rig’s spine range');
      }
    }
    if (cmd.carry_pinch_height_m !== undefined) {
      const height = cmd.carry_pinch_height_m;
      checkFinite('carry_pinch_height_m', height);
      if (cmd.activity !== 'carry' || cmd.carry_hand !== 'right' || !cmd.load || cmd.keep_grip || cmd.walk_facing_rad === undefined) {
        throw new Error('staff dispatch: carry_pinch_height_m needs a loaded right-hand facing hold');
      }
      const preset = existing?.rig.preset ?? cmd.preset ?? 'p50';
      if (!STAFF_PRESETS.includes(preset)) throw new Error(`staff dispatch: preset ${String(preset)}`);
      const p = (existing?.rig ?? this.rig(preset)).profile;
      // A shelf transfer keeps the handled vessel between the forearm and the face for this cook's stature.
      if (height < p.elbow - 0.35 * p.forearm || height > p.eye) {
        throw new Error('staff dispatch: carry_pinch_height_m is outside the rig’s shelf-carry range');
      }
    }
    if (cmd.left_work_point && (cmd.activity !== 'prep' || cmd.gesture !== 'touch' ||
      ![cmd.left_work_point.x, cmd.left_work_point.y, cmd.left_work_point.z].every(Number.isFinite))) {
      throw new Error('staff dispatch: a second handle needs a finite prep touch target');
    }
    if (cmd.load?.center_m && !cmd.load.center_m.every(Number.isFinite)) throw new Error('staff dispatch: invalid load center');
    if (cmd.load?.side_grip) {
      const {pinch_ahead_m, center_from_pinch_m} = cmd.load.side_grip;
      checkFinite('load.side_grip', pinch_ahead_m, center_from_pinch_m);
      if (pinch_ahead_m < 0) throw new Error('staff dispatch: the side-gripped vessel must clear the chest ahead');
    }
    if (cmd.preserve_work_grip && (cmd.activity !== 'prep' || !existing || cmd.keep_grip)) {
      throw new Error('staff dispatch: preserving a working grip requires an existing prep transfer');
    }
    if (cmd.keep_grip !== undefined && typeof cmd.keep_grip !== 'boolean') throw new Error(`staff dispatch: keep_grip ${String(cmd.keep_grip)}`);
    if (cmd.keep_grip) {
      if (cmd.activity !== 'carry' || cmd.walk_facing_rad === undefined) {
        throw new Error('staff dispatch: keep_grip holds the hands only on a carry along a facing-held walk (walk_facing_rad)');
      }
      if (!existing) throw new Error('staff dispatch: keep_grip needs someone already on the floor, holding something');
      const held = existing.state.smooth.handTask;
      const keeping = existing.dispatch.keep_grip && existing.state.kept;
      if (!keeping && !(cmd.carry_hand === 'right' ? held.R : held.L && held.R)) {
        throw new Error(`staff dispatch: keep_grip with carry_hand ${cmd.carry_hand ?? 'both'} needs ${cmd.carry_hand === 'right' ? 'the right hand' : 'both hands'} holding when dispatched`);
      }
    }
    if (cmd.right_elbow_swivel_rad !== undefined) {
      checkFinite('right_elbow_swivel_rad', cmd.right_elbow_swivel_rad);
      if (cmd.right_elbow_swivel_rad < 0 || cmd.right_elbow_swivel_rad > MAX_RIGHT_ELBOW_SWIVEL_RAD) {
        throw new Error(`staff dispatch: right_elbow_swivel_rad must be in [0, ${MAX_RIGHT_ELBOW_SWIVEL_RAD}]`);
      }
    }
    if (cmd.grip_frame) {
      const rigRom = (existing?.rig ?? this.rig(cmd.preset ?? 'p50')).rom;
      for (const side of ['L', 'R'] as const) {
        const gf = cmd.grip_frame[side];
        if (!gf) continue;
        if (gf.wrist_flex_rad !== undefined) {
          checkFinite(`grip_frame.${side}.wrist_flex_rad`, gf.wrist_flex_rad);
          if (gf.wrist_flex_rad < rigRom.wrist_flex[0] * RAD || gf.wrist_flex_rad > rigRom.wrist_flex[1] * RAD) {
            throw new Error(`staff dispatch: grip_frame.${side}.wrist_flex_rad exceeds wrist ROM`);
          }
        }
        if (gf.elbow_swivel_rad !== undefined) {
          checkFinite(`grip_frame.${side}.elbow_swivel_rad`, gf.elbow_swivel_rad);
          if (Math.abs(gf.elbow_swivel_rad) > MAX_RIGHT_ELBOW_SWIVEL_RAD) {
            throw new Error(`staff dispatch: grip_frame.${side}.elbow_swivel_rad must be in [-${MAX_RIGHT_ELBOW_SWIVEL_RAD}, ${MAX_RIGHT_ELBOW_SWIVEL_RAD}]`);
          }
        }
        if (gf.finger_flex !== undefined) {
          checkFinite(`grip_frame.${side}.finger_flex`, gf.finger_flex[0], gf.finger_flex[1]);
          if (gf.finger_flex[0] < 0 || gf.finger_flex[0] > 1 || gf.finger_flex[1] < 0 || gf.finger_flex[1] > 1) {
            throw new Error(`staff dispatch: grip_frame.${side}.finger_flex entries must be in [0, 1]`);
          }
        }
      }
      if (cmd.grip_frame.held) {
        const h = cmd.grip_frame.held;
        checkFinite('grip_frame.held', ...h.span, ...h.hand_L_q, ...h.hand_R_q);
        if (norm(h.span) < 1e-4) throw new Error('staff dispatch: grip_frame.held.span must be non-zero');
        if (h.axis !== undefined) {
          checkFinite('grip_frame.held.axis', ...h.axis);
          if (norm(h.axis) < 1e-4) throw new Error('staff dispatch: grip_frame.held.axis must be non-zero');
        }
      }
    }
    if (cmd.max_walk_speed_m_s !== undefined) {
      checkFinite('max_walk_speed_m_s', cmd.max_walk_speed_m_s);
      if (!(cmd.max_walk_speed_m_s > 0)) throw new Error('staff dispatch: max_walk_speed_m_s must be > 0');
    }
    if (cmd.max_walk_accel_m_s2 !== undefined) {
      checkFinite('max_walk_accel_m_s2', cmd.max_walk_accel_m_s2);
      if (!(cmd.max_walk_accel_m_s2 > 0)) throw new Error('staff dispatch: max_walk_accel_m_s2 must be > 0');
    }
    if (cmd.max_yaw_rate_rad_s !== undefined) {
      checkFinite('max_yaw_rate_rad_s', cmd.max_yaw_rate_rad_s);
      if (!(cmd.max_yaw_rate_rad_s > 0)) throw new Error('staff dispatch: max_yaw_rate_rad_s must be > 0');
    }
    if (cmd.max_yaw_accel_rad_s2 !== undefined) {
      checkFinite('max_yaw_accel_rad_s2', cmd.max_yaw_accel_rad_s2);
      if (!(cmd.max_yaw_accel_rad_s2 > 0)) throw new Error('staff dispatch: max_yaw_accel_rad_s2 must be > 0');
    }
    if (cmd.max_hand_accel_m_s2 !== undefined) {
      checkFinite('max_hand_accel_m_s2', cmd.max_hand_accel_m_s2);
      if (!(cmd.max_hand_accel_m_s2 > 0)) throw new Error('staff dispatch: max_hand_accel_m_s2 must be > 0');
    }
    if (cmd.walk_facing_rad !== undefined) {
      checkFinite('walk_facing_rad', cmd.walk_facing_rad);
      const from = existing?.state.root ?? cmd.at ?? cmd.goal;
      const length = pathLength([...(cmd.via ?? []), cmd.goal], from.x, from.y);
      if (length > STAFF_FACING_WALK_MAX_M + 1e-9) {
        throw new Error(`staff dispatch: a facing-held walk covers at most ${STAFF_FACING_WALK_MAX_M} m, not ${length.toFixed(3)} m`);
      }
    }
    if (existing) {
      existing.pending = null; // proposed under the previous command
      // keep_grip: the hands as accepted on the last committed frame (kept as they were across re-sent dispatches).
      if (!cmd.keep_grip && !cmd.preserve_work_grip) existing.state.kept = null;
      else if (cmd.preserve_work_grip || !existing.dispatch.keep_grip || !existing.state.kept) {
        const sm = existing.state.smooth;
        const root = existing.state.root;
        const at = (socket: StaffSocket) => worldToCookLocal(root, existing.solved.sockets[socket]);
        existing.state.kept = {
          L: {socket: sm.handSocket.L, at: at(sm.handSocket.L)},
          R: {socket: sm.handSocket.R, at: at(sm.handSocket.R)},
          wrist: {...sm.wrist},
        };
      }
      if (existing.state.kept) {
        existing.state.kept.loadAheadM = cmd.load?.center_m ? worldToCookLocal(existing.state.root, cmd.load.center_m)[1] : undefined;
      }
      existing.dispatch = cmd;
      existing.waypoints = [...(cmd.via ?? []), cmd.goal];
      return true;
    }
    const preset = cmd.preset ?? 'p50';
    if (!STAFF_PRESETS.includes(preset)) throw new Error(`staff dispatch: preset ${String(preset)}`);
    const rig = this.rig(preset);
    const at = cmd.at ?? cmd.goal;
    const root: StaffRoot = {x: at.x, y: at.y, yaw: at.yaw ?? cmd.goal.yaw ?? 0};
    const state: SimState = {
      root,
      time: 0,
      gait: newGait(root, rig.profile),
      smooth: {init: false, handL: null, handR: null, tf: 0, ty: 0, shiftY: 0, neckYaw: 0, neckPitch: 0, elbowSwivelL: 0, elbowSwivelR: 0, toe: {L: 0, R: 0}, toeLift: {L: 0, R: 0}, wasSwinging: {L: false, R: false}, footPitch: {L: 0, R: 0}, liftPitch: {L: 0, R: 0}, pelvisZ: null, handTask: {L: false, R: false}, handFrom: {L: null, R: null}, handT: {L: HAND_TRANSITION_S, R: HAND_TRANSITION_S}, handSocket: {L: 'grip_L', R: 'grip_R'}, handMode: 'free', prevSockets: null, wrist: {L: 0, R: 0}, tuck: null, handTucked: {L: false, R: false}, tuckMove: {L: 0, R: 0}},
      prevLocal: null,
      prevAnkles: null,
    };
    const plan: Plan = {to: root, remaining: 0, speed: 0, moveDir: [Math.cos(root.yaw), Math.sin(root.yaw)], arrived: false, aligned: false};
    const waypoints = [...(cmd.via ?? []), cmd.goal];
    const solved = solvePose(cmd.staff_id, cmd, rig, state, plan, 0, waypoints[0]!);
    this.members.set(cmd.staff_id, {id: cmd.staff_id, rig, dispatch: cmd, waypoints, state, solved, plan, pending: null});
    return true;
  }

  /** Remove a person from the scene. */
  release(staffId: string): boolean {
    return this.members.delete(staffId);
  }

  private targetYaw(m: Member): number {
    const d = m.dispatch;
    if (d.goal.yaw !== undefined) return d.goal.yaw;
    if (d.walk_facing_rad !== undefined) return d.walk_facing_rad;
    if (d.activity === 'prep' && d.work_point) return Math.atan2(d.work_point.y - m.state.root.y, d.work_point.x - m.state.root.x);
    return m.state.root.yaw;
  }

  /** fs-mbd WalkTo stepping toward the next accepted waypoint (obstacles are the contacts layer's job). */
  private locomote(m: Member, dt: number): {plan: Plan; waypoints: {x: number; y: number}[]} {
    const r = m.state.root;
    const waypoints = [...m.waypoints];
    const vmax = m.dispatch.max_walk_speed_m_s ?? scenarioWalkSpeedMps;
    const facing = m.dispatch.walk_facing_rad;
    const gaitSpeed = m.dispatch.activity === 'carry' ? Math.max(0.78 * vmax, 0.45) : vmax;
    const maxSpeed = facing === undefined ? gaitSpeed : Math.min(gaitSpeed, STAFF_FACING_WALK_MAX_SPEED_M_S);
    let x = r.x;
    let y = r.y;
    let yaw = r.yaw;
    let speed = 0;
    let moveDir: [number, number] = m.plan.moveDir;
    let vel: [number, number] = [0, 0];
    const smoothWalkAccel = m.dispatch.max_walk_accel_m_s2;
    if (smoothWalkAccel !== undefined) {
      const stepDt = Math.max(dt, 0);
      while (waypoints.length > 1 && Math.hypot(waypoints[0]!.x - x, waypoints[0]!.y - y) <= ARRIVE_RADIUS_M) {
        waypoints.shift();
      }
      const prevVel: [number, number] = m.plan.vel ?? [m.plan.speed * m.plan.moveDir[0], m.plan.speed * m.plan.moveDir[1]];
      const wp = waypoints[0];
      const final = waypoints.length <= 1;
      const dx = wp ? wp.x - x : 0;
      const dy = wp ? wp.y - y : 0;
      const d = Math.hypot(dx, dy);
      let desVel: [number, number] = [0, 0];
      let dir: [number, number] = moveDir;
      if (!m.dispatch.brake_to_stop && wp && (!final || d > STOP_RADIUS_M)) {
        dir = d > 1e-9 ? [dx / d, dy / d] : moveDir;
        const remaining = pathLength(waypoints, x, y);
        const brakeDist = Math.max(remaining - STOP_RADIUS_M, 0);
        // Exact discrete-time braking speed: reaches STOP_RADIUS_M without exceeding smoothWalkAccel on the final tick.
        const discreteBrake = stepDt > 1e-9
          ? 0.5 * smoothWalkAccel * stepDt * (Math.sqrt(1 + 8 * brakeDist / (smoothWalkAccel * stepDt * stepDt)) - 1)
          : Math.sqrt(2 * smoothWalkAccel * brakeDist);
        let targetSpeed = Math.min(maxSpeed, discreteBrake);
        if (waypoints.length > 1) {
          const next = waypoints[1]!;
          const nDx = next.x - wp.x, nDy = next.y - wp.y, nD = Math.hypot(nDx, nDy);
          if (nD > 1e-6) {
            const cosTurn = clamp((dir[0] * nDx + dir[1] * nDy) / nD, -1, 1);
            if (cosTurn < 0.96) {
              const vCorner = cosTurn < 0.5 ? 0.04 : 0.12 * cosTurn;
              const brakeCorner = Math.sqrt(vCorner * vCorner + 2 * smoothWalkAccel * Math.max(d - ARRIVE_RADIUS_M, 0));
              targetSpeed = Math.min(targetSpeed, brakeCorner);
            }
          }
        }
        if (targetSpeed < 0.02) targetSpeed = Math.min(maxSpeed, Math.max(targetSpeed, Math.min(0.05, smoothWalkAccel * Math.max(stepDt, 0.01))));
        desVel = [dir[0] * targetSpeed, dir[1] * targetSpeed];
      }
      const dvx = desVel[0] - prevVel[0], dvy = desVel[1] - prevVel[1];
      const dv = Math.hypot(dvx, dvy);
      const maxDv = smoothWalkAccel * stepDt;
      vel = dv <= maxDv || stepDt <= 1e-9
        ? desVel
        : [prevVel[0] + dvx * (maxDv / dv), prevVel[1] + dvy * (maxDv / dv)];
      let stepX = vel[0] * stepDt;
      let stepY = vel[1] * stepDt;
      if (!m.dispatch.brake_to_stop && wp && final && d > STOP_RADIUS_M && stepDt > 1e-9) {
        const along = stepX * dir[0] + stepY * dir[1];
        if (along > d) {
          const scaleBack = d / along;
          const candVx = (stepX * scaleBack) / stepDt;
          const candVy = (stepY * scaleBack) / stepDt;
          if (Math.hypot(candVx - prevVel[0], candVy - prevVel[1]) <= maxDv + 1e-9) {
            stepX *= scaleBack;
            stepY *= scaleBack;
            vel = [candVx, candVy];
          }
        }
      }
      x += stepX;
      y += stepY;
      if (m.dispatch.brake_to_stop) {
        waypoints.splice(0, waypoints.length, {x, y});
      } else {
        while (waypoints.length > 1 && Math.hypot(waypoints[0]!.x - x, waypoints[0]!.y - y) <= ARRIVE_RADIUS_M) {
          waypoints.shift();
        }
      }
      speed = Math.hypot(vel[0], vel[1]);
      if (speed > 1e-6) moveDir = [vel[0] / speed, vel[1] / speed];
    } else {
      // Correction 6: accelerate and brake at WALK_ACCEL_M_S2, stopping on the goal.
      const remaining = pathLength(waypoints, x, y);
      const brake = Math.sqrt(2 * WALK_ACCEL_M_S2 * Math.max(remaining - STOP_RADIUS_M, 0));
      const vNow = clamp(Math.min(maxSpeed, brake, m.plan.speed + WALK_ACCEL_M_S2 * Math.max(dt, 0)), 0, maxSpeed);
      let budget = Math.max(vNow, remaining > STOP_RADIUS_M ? 0.05 : 0) * Math.max(dt, 0);
      while (waypoints.length) {
        const wp = waypoints[0]!;
        const final = waypoints.length === 1;
        const dx = wp.x - x;
        const dy = wp.y - y;
        const d = Math.hypot(dx, dy);
        if (final ? d <= STOP_RADIUS_M : d <= ARRIVE_RADIUS_M) {
          if (final) break;
          waypoints.shift();
          continue;
        }
        const stepLen = Math.min(budget, d);
        if (stepLen <= 0) break;
        moveDir = [dx / d, dy / d];
        x += moveDir[0] * stepLen;
        y += moveDir[1] * stepLen;
        budget -= stepLen;
        if (budget <= 1e-12 || final) break;
      }
      const travelled = Math.hypot(x - r.x, y - r.y);
      speed = dt > 0 ? travelled / dt : 0;
      vel = dt > 0 ? [(x - r.x) / dt, (y - r.y) / dt] : [0, 0];
    }
    const yawAccel = m.dispatch.max_yaw_accel_rad_s2;
    const prevYawRate = m.plan.yawRate ?? 0;
    let nextYawRate = 0;
    const stepYaw = (delta: number, maxRate: number) => {
      if (yawAccel === undefined || dt <= 1e-9) {
        const dYaw = clamp(delta, -maxRate * dt, maxRate * dt);
        nextYawRate = dt > 1e-9 ? dYaw / dt : 0;
        return wrapAngle(yaw + dYaw);
      }
      const discreteBrake = 0.5 * yawAccel * dt * (Math.sqrt(1 + 8 * Math.abs(delta) / (yawAccel * dt * dt)) - 1);
      const brakeMag = Math.min(maxRate, discreteBrake);
      const targetRate = Math.abs(delta) < 1e-9 ? 0 : clamp(delta / dt, -brakeMag, brakeMag);
      const rampedRate = approach(prevYawRate, targetRate, yawAccel * dt);
      nextYawRate = Math.abs(rampedRate) < 1e-9 && Math.abs(delta) < 1e-9 ? 0 : rampedRate;
      return wrapAngle(yaw + nextYawRate * dt);
    };
    const maxArriveYaw = m.dispatch.max_yaw_rate_rad_s ?? ARRIVE_TURN_RATE_RAD_S;
    const maxWalkYaw = m.dispatch.max_yaw_rate_rad_s ?? WALK_TURN_RATE_RAD_S;
    const finalWp = waypoints.length <= 1 ? (waypoints[0] ?? m.dispatch.goal) : undefined;
    const alignFinalYaw = yawAccel !== undefined && facing === undefined && finalWp !== undefined &&
      m.dispatch.goal.yaw !== undefined && Math.hypot(finalWp.x - x, finalWp.y - y) <= 0.35;
    if (this.arrivedAt(m, waypoints, x, y) || alignFinalYaw) yaw = stepYaw(angleDelta(yaw, this.targetYaw(m)), maxArriveYaw);
    else if (speed > 0.02) {
      // A facing-held walk keeps (or turns to) its commanded facing; the gait steps along moveDir regardless.
      const heading = facing ?? Math.atan2(moveDir[1], moveDir[0]);
      yaw = stepYaw(angleDelta(yaw, heading), maxWalkYaw);
    } else if (yawAccel !== undefined && dt > 1e-9) {
      nextYawRate = approach(prevYawRate, 0, yawAccel * dt);
      yaw = wrapAngle(yaw + nextYawRate * dt);
    }
    const outPlan = this.planAt(m, waypoints, {x, y, yaw}, speed, moveDir);
    outPlan.vel = vel;
    outPlan.yawRate = nextYawRate;
    return {plan: outPlan, waypoints};
  }

  private arrivedAt(m: Member, waypoints: {x: number; y: number}[], x: number, y: number) {
    const last = waypoints[waypoints.length - 1] ?? m.dispatch.goal;
    return waypoints.length <= 1 && Math.hypot(last.x - x, last.y - y) <= ARRIVE_RADIUS_M;
  }

  private planAt(m: Member, waypoints: {x: number; y: number}[], to: StaffRoot, speed: number, moveDir: [number, number]): Plan {
    const arrived = this.arrivedAt(m, waypoints, to.x, to.y);
    const aligned = arrived && Math.abs(angleDelta(to.yaw, this.targetYaw(m))) < 0.05;
    const remaining = Math.max(pathLength(waypoints, to.x, to.y) - STOP_RADIUS_M, 0);
    return {to, remaining, speed, moveDir, arrived, aligned};
  }

  private apply(m: Member, p: StaffStep) {
    m.state = p.state;
    m.solved = p.solved;
    m.plan = p.plan;
    m.waypoints = p.waypoints;
    m.pending = null;
    m.clipped = undefined;
  }

  private proposal(m: Member, p: StaffStep): StaffMotionProposal {
    return {
      staff_id: m.id, dt_s: p.dt, from: {...m.state.root}, to: {...p.plan.to},
      volumes_from: m.solved.volumes, volumes_to: p.solved.volumes,
      carried_from: m.solved.carried, carried_to: p.solved.carried,
      sockets_from: m.solved.sockets, sockets_to: p.solved.sockets,
      hands: {preset: m.rig.preset, from: m.solved.handPoses, to: p.solved.handPoses},
    };
  }

  /** Keep the free arm's accepted joint angles during a short facing-held step. */
  steadyFreeArm(staffId: string, side: 'L' | 'R'): StaffMotionProposal {
    const m = this.members.get(staffId);
    if (!m?.pending) throw new Error(`no pending staff motion for ${staffId}`);
    if (m.dispatch.activity !== 'walk' || m.dispatch.walk_facing_rad === undefined || m.dispatch.load) return this.proposal(m, m.pending);
    const step = m.pending, state = copyPoseState(m);
    const solved = solvePose(staffId, m.dispatch, m.rig, state, step.plan, step.dt, step.waypoints[0] ?? m.dispatch.goal, undefined, side);
    m.pending = {...step, state, solved, bracedArm:side};
    m.clipped = undefined;
    return this.proposal(m, m.pending);
  }

  /** Advance the side-held load with the feet planted at their last accepted stance. */
  extendFromStance(staffId: string, pinchAheadM: number): StaffMotionProposal {
    const m = this.members.get(staffId);
    if (!m?.pending) throw new Error(`no pending staff motion for ${staffId}`);
    checkFinite('pinch ahead', pinchAheadM);
    const load = m.dispatch.load;
    if (!load?.side_grip) return this.proposal(m, m.pending);
    const plan = this.planAt(m, m.waypoints, {...m.state.root}, 0, [0, 0]);
    const state = copyPoseState(m);
    const dispatch: StaffDispatch = {
      ...m.dispatch, activity: 'carry', carry_hand: 'right', keep_grip: false, preserve_work_grip: false,
      carry_pinch_height_m: m.solved.sockets.pinch_grip_R[2],
      load: {...load, side_grip: {...load.side_grip, pinch_ahead_m: pinchAheadM}},
    };
    const seatedRightPinch = m.solved.sockets.pinch_grip_R;
    const solved = solvePose(staffId, dispatch, m.rig, state, plan, m.pending.dt, m.waypoints[0] ?? dispatch.goal, seatedRightPinch);
    m.pending = {...m.pending, dispatch, plan, state, solved, seatedRightPinch, waypoints: [...m.waypoints]};
    m.clipped = undefined;
    return this.proposal(m, m.pending);
  }

  /**
   * Propose every person's next step, posed at both ends. Nothing moves until `commit`: a proposal that is not
   * committed before the next `propose` or `dispatch` is dropped, and the person keeps the committed pose.
   */
  propose(dt: number): StaffMotionProposal[] {
    checkFinite('dt', dt);
    const out: StaffMotionProposal[] = [];
    for (const m of this.members.values()) {
      m.pending = null;
      m.clipped = undefined;
      const {plan, waypoints} = this.locomote(m, dt);
      const state = copyPoseState(m);
      const solved = solvePose(m.id, m.dispatch, m.rig, state, plan, dt, waypoints[0] ?? m.dispatch.goal);
      m.pending = {state, solved, plan, dt, waypoints};
      out.push(this.proposal(m, m.pending));
    }
    return out;
  }

  /**
   * Accept a proposal. `fraction` is the share of the step the contacts layer executed: the person is re-posed
   * `fraction * dt` into the step with the root at `accepted`. At fraction 0 nothing advances (no joint, no gait,
   * no clock) and the committed pose stays the proposal's `volumes_from`.
   */
  commit(staffId: string, accepted: StaffRoot, fraction = 1): void {
    const m = this.members.get(staffId);
    if (!m?.pending) return;
    checkFinite('accepted root', accepted.x, accepted.y, accepted.yaw);
    checkFinite('fraction', fraction);
    const p = m.pending;
    m.pending = null;
    const f = clamp(fraction, 0, 1);
    if (f <= 0) {
      if (p.dt > 0) {
        m.state.smooth.pairVel = [0, 0, 0];
        m.state.smooth.pairAngVel = [0, 0, 0];
      }
      return;
    }
    const same =
      f >= 1 - 1e-12 &&
      Math.hypot(accepted.x - p.plan.to.x, accepted.y - p.plan.to.y) < 1e-9 &&
      Math.abs(angleDelta(accepted.yaw, p.plan.to.yaw)) < 1e-9;
    if (same) {
      this.apply(m, p);
      return;
    }
    this.apply(m, this.shortStep(m, p, accepted, f));
  }

  private shortStep(m: Member, p: StaffStep, accepted: StaffRoot, fraction: number): StaffStep {
    const dt = p.dt * fraction;
    const from = m.state.root;
    const moved = Math.hypot(accepted.x - from.x, accepted.y - from.y);
    const moveDir: [number, number] = moved > 1e-9 ? [(accepted.x - from.x) / moved, (accepted.y - from.y) / moved] : p.plan.moveDir;
    // Only the vias the accepted root actually reached are consumed; braking to a stop drops remaining waypoints.
    const waypoints = [...m.waypoints];
    if (m.dispatch.max_walk_accel_m_s2 !== undefined && m.dispatch.brake_to_stop) {
      waypoints.splice(0, waypoints.length, {x: accepted.x, y: accepted.y});
    } else {
      while (waypoints.length > 1 && Math.hypot(waypoints[0]!.x - accepted.x, waypoints[0]!.y - accepted.y) <= ARRIVE_RADIUS_M) waypoints.shift();
    }
    const velDt = m.dispatch.max_walk_accel_m_s2 !== undefined ? p.dt : dt;
    const plan = this.planAt(m, waypoints, {x: accepted.x, y: accepted.y, yaw: wrapAngle(accepted.yaw)}, velDt > 0 ? moved / velDt : 0, moveDir);
    plan.vel = velDt > 0 ? [(accepted.x - from.x) / velDt, (accepted.y - from.y) / velDt] : [0, 0];
    plan.yawRate = velDt > 0 ? angleDelta(from.yaw, accepted.yaw) / velDt : 0;
    const state = copyPoseState(m);
    const dispatch = p.dispatch ?? m.dispatch;
    const solved = solvePose(m.id, dispatch, m.rig, state, plan, dt, waypoints[0] ?? dispatch.goal, p.seatedRightPinch, p.bracedArm);
    if (p.dt > 0 && fraction < 1) {
      // Scale retained coupled-hand velocities to the real full-tick average so a contact-clipped
      // stop does not carry phantom pre-impact hand momentum into the next tick.
      if (state.smooth.pairVel) state.smooth.pairVel = scale(state.smooth.pairVel, fraction);
      if (state.smooth.pairAngVel) state.smooth.pairAngVel = scale(state.smooth.pairAngVel, fraction);
    }
    return {state, solved, plan, dt, waypoints, dispatch: p.dispatch, seatedRightPinch: p.seatedRightPinch, bracedArm: p.bracedArm};
  }

  private fractionalStep(m: Member, p: StaffStep, f: number): StaffStep {
    if (f === 1) return p;
    if (f === 0) return {state: m.state, solved: m.solved, plan: m.plan, dt: 0, waypoints: m.waypoints};
    if (m.clipped?.proposal === p && m.clipped.fraction === f) return m.clipped.step;
    const a = m.state.root, b = p.plan.to;
    const at = {x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f, yaw: wrapAngle(a.yaw + angleDelta(a.yaw, b.yaw) * f)};
    const step = this.shortStep(m, p, at, f);
    m.clipped = {proposal: p, fraction: f, step};
    return step;
  }

  /** The same articulated state commitFraction publishes, including planted feet, hand sockets and elapsed gait time. */
  previewFraction(staffId: string, fraction: number): StaffMotionProposal {
    const m = this.members.get(staffId);
    if (!m?.pending) throw new Error(`no pending staff motion for ${staffId}`);
    checkFinite('fraction', fraction);
    return this.proposal(m, this.fractionalStep(m, m.pending, clamp(fraction, 0, 1)));
  }

  /** Accept `fraction` of the proposed step, with the root interpolated along it (contacts without sliding). */
  commitFraction(staffId: string, fraction: number): void {
    const m = this.members.get(staffId);
    if (!m?.pending) return;
    checkFinite('fraction', fraction);
    const f = clamp(fraction, 0, 1);
    const blockedDt = m.pending.dt;
    this.apply(m, this.fractionalStep(m, m.pending, f));
    if (f <= 0 && blockedDt > 0) {
      m.state.smooth.pairVel = [0, 0, 0];
      m.state.smooth.pairAngVel = [0, 0, 0];
    }
  }

  /** propose + commit as proposed (no contacts layer). */
  step(dt: number): StaffFrame[] {
    for (const proposal of this.propose(dt)) this.commit(proposal.staff_id, proposal.to);
    return this.frames();
  }

  /** Committed volumes of everyone. */
  volumes(): StaffVolume[] {
    return [...this.members.values()].flatMap(m => m.solved.volumes);
  }

  frames(): StaffFrame[] {
    const out: StaffFrame[] = [];
    for (const m of this.members.values()) {
      const s = m.solved;
      const plan = m.plan;
      const d = m.dispatch;
      const phase: StaffPhase =
        plan.speed > 0.02
          ? 'walking'
          : !plan.arrived || !plan.aligned
            ? plan.arrived ? 'turning' : 'standing'
            : m.state.gait.swing !== null
              ? 'settling'
              : d.activity === 'prep' ? 'working' : d.activity === 'carry' ? 'holding' : 'standing';
      out.push({
        staff_id: m.id,
        seq: d.seq,
        preset: m.rig.preset,
        label: m.rig.label,
        activity: d.activity,
        phase,
        time_s: m.state.time,
        root: {...m.state.root},
        speed_m_s: plan.speed,
        gait_phase: m.state.gait.phase,
        bones: s.bones,
        sockets: s.sockets,
        volumes: s.volumes,
        carried: s.carried,
        gaze_target: s.gaze,
        audit: s.audit,
        gesture: s.gesture,
        hand_sockets: s.handSockets,
        hand_targets: s.handTargets,
        digit_angles: m.state.digits,
      });
    }
    return out;
  }
}
