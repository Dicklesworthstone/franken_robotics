/**
 * Closed-loop SE(3) / SO(3) Lie-group multi-robot controller for `commissary_catering_3200`,
 * combining `frob-lie` geometric control with `frankensim` rigid-body, actuator & contact mechanics:
 *   - Left-invariant error g_e = g^-1 * g_des with four-chart logarithm covering (`FROB-REF-213`)
 *   - Desired-frame twist expressed in the current body by Ad_{g_e} xi_des
 *   - DC motor speed-torque curve & Coulomb friction circle (`frankensim_physics`)
 *   - Bounded Cayley integration (`CAYLEY_BOUND_SQUARED = 0.04`) with automatic 2^k subdivision (`FROB-REF-212`)
 */

import {
  ARCHETYPE_CATALOG,
  DRY_FLOOR_MU,
  solveFleetMulticontactPgs,
  stepRobotMechanics,
  surfaceFrictionAt,
  gaitGroundRate,
  type ActuatorTelemetry,
  type ArchetypePhysicsSpec,
  type ContactTelemetry,
  type MotionClass,
  type PlanarRigidBody,
} from "./frankensim_physics";
import { getKitchenWasmBindings, initKitchenWasm, isTrainedBadasSource, type KitchenWasmBindings } from "./badas_edge";
import { Euler, Vector3 } from "three";
import { makers, type Body } from "../figures/bodies";
import { MOBILE_ARM_DOF, mobileArmCommand, mobileArmGripLocal, resolveMobileArmAngles } from "../figures/mobile-arm";
import { quadArmCommand, quadArmGripLocal, quadArmLinkAngle, SPOT_ARM_SHOULDER } from "../figures/quad-arm";
import { advanceContactStance, advanceGaitBlend, appendOptimusFootprint, waistTurn, type ContactPose } from "./contact_footprints";
import { driveStance, nominalLegAngles, type LegAngles, type LegContactRelief, type LegSample } from "./stance_drive";
import { coldRoomWalls } from "./cold_room_walls";
import { spotBody } from "./spot_body";
import type { WorldPhysics, WorldRobotReading } from "./world_fleet";
import { hazardFloorBoxes } from "./floor_zones";
import { worldElapsed } from "./world_clock";
import { movingClearance, physicalFixtures, type FixtureMotion } from "./moving_fixtures";
import { dockedChassisFootprint } from "./meal_navigation";
import {floorRectGap, type FloorRect} from "./patrol_footprint";
import {SidestepRun, type SidestepIntent, type SweepScene} from "./sidestep";
import {PATROL_FAMILY, patrolRobot, type PatrolWorld} from "./patrol_world_family";
import {PatrolTraffic} from "./patrol_traffic";

export const CAYLEY_BOUND_SQUARED = 0.04;
/** The walking and turning a FrankenSim whole-body controller follows (`control.rs` `Controller::envelope`). */
const WORLD_WALK_MAX_MPS = 0.3;
const WORLD_TURN_MAX_RPS = 0.5;
/** Heading gain for a robot in the world: about a 0.8 s time constant, inside its steps' turning lag. */
const WORLD_YAW_GAIN = 1.2;
/** A docked robot in the world holds its heading to within this, rather than stepping round for less. */
const WORLD_YAW_DEADBAND_RAD = 0.03;
/** How near a route's point a robot in the world counts as there [m]: its feet land within a few centimetres. */
const WORLD_STATION_RADIUS_M = 0.12;
/** Below these on every axis the route commands a robot in the world nothing [m/s, rad/s]: a walking robot steps for
 * any command at all, and holds a station within its own repeatability instead. */
const WORLD_WALK_DEADBAND_MPS = 0.02;
const WORLD_TURN_DEADBAND_RAD_S = 0.04;
/** A clear stationary image can initiate motion at the same gentle speed as a walking stance correction. */
const CAMERA_START_CREEP_MPS = 0.04;
/** How near a precise dock, and how nearly facing it, the arm-dog in the world stops trotting and steps its feet onto
 * the dock instead [m, rad]; once stepping, it keeps to the dock within that reach whatever its heading. Its crawl swings
 * each foot straight to its own foothold, so a place handed to it 61° off its heading crossed its legs under the body.
 * Every dock is crawled onto, the 35 mm ones too: the trot, handed one, circled 13-21 cm off it for 20 s and never stood
 * docked. (A 35 mm clearing point is often left mid-crawl for the next task; the controller sets a foot in the air down
 * and comes to rest before it trots off.) */
const QUAD_STANCE_REACH_M = 0.3;
const QUAD_STANCE_YAW_RAD = 0.35;
/** How fast the world arm-dog turns on the spot to a dock it stands too far turned from to crawl onto [rad/s] (within its
 * 0.5 rad/s envelope, a load in hand). */
const QUAD_TURN_TO_DOCK_RAD_S = 0.3;

/**
 * The world arm-dog on its dock's final leg, not yet given the dock: the yaw rate [rad/s] to turn on the spot toward the
 * dock's heading, or null to follow its route. It turns when it is within reach of the dock (`away` [m]), too far
 * turned from it to crawl onto it (`yawErr` = dock heading - its heading [rad]), and its route has nothing more for it
 * (`route` = the route's [vx, vy, wz], each below the route's own deadband in the world: while the route still turns
 * it, even slowly, the route's turn stands). Without room to pivot, the route slides a
 * legged robot to its dock keeping its heading and turns it only once it holds the dock (within tolerance): the trot
 * stops a couple of centimetres short of a 12 mm dock, so it never held it, was never turned, and was never given the
 * dock to crawl onto (it stood 23 mm off its dock and 33° turned from it with the dry macaroni for the rest of the shift).
 */
export function quadTurnToDock(away: number, yawErr: number, route: readonly [number, number, number]): number | null {
  const routeDone = Math.abs(route[0]) < WORLD_WALK_DEADBAND_MPS && Math.abs(route[1]) < WORLD_WALK_DEADBAND_MPS &&
    Math.abs(route[2]) < WORLD_TURN_DEADBAND_RAD_S;
  if (away >= QUAD_STANCE_REACH_M || Math.abs(yawErr) < QUAD_STANCE_YAW_RAD || !routeDone) return null;
  return Math.sign(yawErr) * QUAD_TURN_TO_DOCK_RAD_S;
}
/** How long an empty-handed arm-dog in the world has stopped travelling before its arm leaves its stowed fold to follow
 * the task layer's work arm [s] (see `stepWorld`). */
const QUAD_ARM_STOW_STILL_S = 1;
/** How near its dock an empty arm-dog crawling onto it in the world lets its arm leave the fold to work [m]. */
const QUAD_ARM_DOCK_REACH_M = 0.05;
/** How near its fold (each joint) an empty arm-dog's arm is before it sets off in the world [rad], and how long it stands
 * folding it at most [s]: past that it sets off anyway, still folding (see `stepWorld`). */
const QUAD_ARM_FOLDED_RAD = 0.15;
const QUAD_ARM_FOLD_MAX_S = 3;
const QUAD_ARM_FOLD: Readonly<Record<string, number>> = (() => {
  const c = quadArmCommand(0), out: Record<string, number> = {};
  for (const n of ["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.wrist.pitch"]) {
    const a = quadArmLinkAngle(n, c.angles, c.opening);
    if (a !== undefined) out[n] = a;
  }
  return out;
})();

/** Whether the arm-dog's arm, at these joint angles (by figure link), is folded over its body as it is drawn at rest. */
export function quadArmFolded(angles: Readonly<Record<string, number>> | undefined): boolean {
  if (!angles) return true;
  return Object.entries(QUAD_ARM_FOLD).every(([n, a]) => angles[n] === undefined || Math.abs(angles[n]! - a) <= QUAD_ARM_FOLDED_RAD);
}

/** Keep the free fingers off the thigh at a loaded dock. At a long
 * one-handed reach, use the rear of the walking arc for balance before
 * the hand takes a load. Never override a two-handed command. */
export function optimusDockPosture(work: Record<string, number> | null, loadKg: number, counterbalance: boolean | "reach" = false) {
  if (!work || !(loadKg > 0 || counterbalance === "reach")) return work;
  const left = work["left.shoulder.roll"] !== undefined, right = work["right.shoulder.roll"] !== undefined;
  if (left === right) return work;
  const free = left ? "right" : "left";
  if (Object.keys(work).some(name => name.startsWith(free + "."))) return work;
  // At a long reach the forward catch step can drive the free thumb into
  // the table. Swing back to the rear limit of the normal walking arc.
  return {...work, [free + ".shoulder.roll"]: left ? -.09 : .09,
    ...(counterbalance && {[free + ".shoulder.pitch"]: -.24})};
}

/** How near a precise dock, and how nearly facing it, a humanoid in the world stops walking and steps each foot onto its
 * own foothold beside the dock instead [m, rad]; once stepping, it keeps to the dock within the larger reach. */
const BIPED_STANCE_REACH_M = 0.15;
const BIPED_STANCE_KEEP_M = 0.25;
const LOADED_PRECISION_FRESH_M = 0.65;
const BIPED_STANCE_YAW_RAD = 0.3;
export const BIPED_PLACEMENT_RESOLUTION_M = .006;
const BIPED_PLACEMENT_YAW_RAD = .03;
const TASK_DOCK_YAW_RAD = .035;
export const STANDARD_GRAVITY_MPS2 = 9.80665;
const LOG_CUT_MARGIN_RAD = 1e-4;
const TASK_WAYPOINT_RADIUS_M = 0.24;
/** How near its apron a walker must stop to turn to the dock and walk in [m, rad]. */
const APRON_RADIUS_M = 0.035;
const APRON_YAW_RAD = 0.045;
/** The speed asked of a walker shrinks with the way left, and below some speed its gait only marks time: under a load
 * Optimus can stay 5 cm short of its apron for good. Turned to the dock, this near the apron [m] and no further than
 * the apron's own radius beside the line from there to the dock, it walks in after this long [s]. */
const APRON_STALL_REACH_M = 0.10;
const APRON_STALL_S = 3;

/** Hold the dock heading for the final approach, from the apron, or through every leg of a sidestep. */
type DockFacing = boolean | "at-apron" | "throughout";

export type Quat = [x: number, y: number, z: number, w: number];
export type Vec3 = [number, number, number];

export interface StanceRetry {
  stillS: number;
  attempts: number;
  stance?: Vec3;
  centredS?: number;
  returns?: number;
}

const centredForReach = (retry: StanceRetry) => (retry.centredS ?? 0) >= 1;

function supportedStop(r: WorldRobotReading) {
  const feet = r.controller.feet;
  return !r.fallen && r.controller.standing && feet.length === 2 && feet.every(f => f.stance && f.fz > 0) &&
    Math.hypot(r.vxBody, r.vyBody) < .025 && Math.abs(r.yawRate) < .055;
}

export interface LoadedHeading { stillS: number; aim?: Vec3 }
export interface LoadedStanceReset { stillS: number; resets: number; steps?: number; docked?: boolean }

/** A reaching biped can exhaust its six placements with its feet inside the
 * station but its pelvis just outside the hand's heading tolerance. After a
 * full second of support, request one new placement. Correct only the part
 * beyond the foot controller's resolution. Keep that aim through release
 * so the feet cannot chase the turning chest. The task still uses its goal. */
export function retryLoadedHeading(state: LoadedHeading, goal: Vec3, toleranceM: number,
    r: WorldRobotReading | null, dt: number): Vec3 {
  if (state.aim) return state.aim;
  const [x, y, yaw] = goal;
  const delta = yaw - (r?.yaw ?? yaw);
  const error = Math.atan2(Math.sin(delta), Math.cos(delta));
  const miss = Math.abs(error) - BIPED_PLACEMENT_YAW_RAD;
  const recoverable = Math.abs(error) >= TASK_DOCK_YAW_RAD && miss <= BIPED_PLACEMENT_YAW_RAD;
  if (!r || !recoverable || !supportedStop(r) || !(Math.hypot(x - r.station[0], y - r.station[1]) <= toleranceM)) {
    state.stillS = 0;
    return goal;
  }
  state.stillS += dt;
  if (state.stillS + 1e-9 < 1) return goal;
  state.aim = [x, y, yaw + Math.sign(error) * miss];
  return state.aim;
}

/** While an arm works on a wet floor, turning the loaded chest can slide or twist
 * planted soles outside the task dock while remaining inside control.rs's widened
 * arm-on hold band (20 mm, 0.15 rad) or after exhausting its 6-step placement cap,
 * or leave `standing` false if `yaw_left >= 0.006`. After a quiet, fully supported
 * stop outside the task dock, pulse a single-tick stance reset so control.rs clears
 * `dock_reached` and `dock_steps` and steps the feet directly back onto the unmodified
 * task goal at strict (6 mm, 0.03 rad) resolution. Once a tight loaded dock (e.g. 8 mm
 * board) has been entered, preserve the 20 mm arm-on lowering band (`boardDockHeld`)
 * unless yaw or standing fails. Bounded to 3 resets per stance; never moves the goal. */
export function shouldResetLoadedStance(state: LoadedStanceReset, goal: Vec3, toleranceM: number,
    r: WorldRobotReading | null, dt: number, waitS = 1): boolean {
  if (!r || state.resets >= 3 || r.fallen) {
    state.stillS = 0;
    state.steps = undefined;
    return false;
  }
  const { feet, standing, stepsTaken } = r.controller;
  const planted = feet.length === 2 && feet.every(f => f.stance && f.fz > 0 && f.plan === null) &&
    Math.hypot(r.vxBody, r.vyBody) < .025 && Math.abs(r.yawRate) < .055;
  const [x, y, yaw] = goal;
  const dist = Math.hypot(x - r.station[0], y - r.station[1]);
  const yawErr = Math.abs(wrapAngle(yaw - r.yaw));
  if (standing && dist <= toleranceM && yawErr < TASK_DOCK_YAW_RAD) state.docked = true;
  const allowedDistM = state.docked ? Math.max(toleranceM, 0.020) : toleranceM;
  const outside = dist > allowedDistM || yawErr >= TASK_DOCK_YAW_RAD || !standing;
  const recoverable = planted && outside && dist <= BIPED_STANCE_KEEP_M && yawErr <= 0.25;
  if (!recoverable || (state.steps !== undefined && state.steps !== stepsTaken)) {
    state.stillS = 0;
    state.steps = planted ? stepsTaken : undefined;
    return false;
  }
  state.steps = stepsTaken;
  // When `standing` is false, wait at least 1.5 s (> control.rs's 0.4 s sink time) so an
  // active docking step waiting to sink is never interrupted before it begins.
  const requiredS = standing ? waitS : Math.max(waitS, 1.5);
  state.stillS += dt;
  if (state.stillS + 1e-9 < requiredS) return false;
  state.stillS = 0;
  state.resets++;
  return true;
}

/** A placement can end with both feet planted short of the dock on a wet floor.
 * Correct from the measured station only after a quiet, fully supported stop.
 * Keep the aim fixed between attempts and never move the task's actual goal. */
export function correctMissedStance(retry: StanceRetry, goal: Vec3, toleranceM: number,
    reading: WorldRobotReading | null, dt: number): Vec3 {
  const [x, y, yaw] = goal;
  const dx = x - (reading?.station[0] ?? x), dy = y - (reading?.station[1] ?? y);
  const error = Math.hypot(dx, dy);
  const still = reading && supportedStop(reading);
  // Start a long reach with room for the standing drift. Once inside the
  // inner half, use the full task tolerance until the hand has to withdraw.
  const acquired = centredForReach(retry);
  // After the last placement the biped cannot resolve another sub-6 mm
  // offset. Still require a full second of support inside the real dock.
  const entry = retry.attempts < 3 ? toleranceM / 2 :
    Math.min(toleranceM, Math.max(toleranceM / 2, BIPED_PLACEMENT_RESOLUTION_M));
  if (!acquired) retry.centredS = still && error <= entry ? (retry.centredS ?? 0) + dt : 0;
  retry.stillS = still && error > (acquired ? toleranceM : entry) ? retry.stillS + dt : 0;
  // A foot can slip again during the long rinse. Once a correction actually
  // worked, its offset describes the old approach. Start from the centre on
  // the next supported miss instead of accumulating that offset into a reach.
  if (acquired && retry.stance && retry.stillS >= 2 && (retry.returns ?? 0) < 3) {
    retry.returns = (retry.returns ?? 0) + 1;
    retry.centredS = 0;
    retry.stance = undefined;
    retry.stillS = 0;
    retry.attempts = 0;
  }
  // With an arm engaged the world treats targets within 6 mm of
  // the reached stance as the same place. A tight dock can need
  // a larger final offset to start a step. Once settled short of
  // entry, return to centre without renewing the retry budget.
  const tight = toleranceM > BIPED_PLACEMENT_RESOLUTION_M && toleranceM / 2 < BIPED_PLACEMENT_RESOLUTION_M;
  if (tight && !acquired && retry.attempts === 3 && retry.stance && retry.stillS >= 2 &&
      Math.hypot(retry.stance[0] - x, retry.stance[1] - y) > BIPED_PLACEMENT_RESOLUTION_M) {
    retry.stance = undefined;
    retry.stillS = 0;
  }
  if (retry.attempts < 3 && retry.stillS >= 2 && error > 0) {
    // Alternate a measured correction with the original centre. Aiming
    // at the very edge of the dock leaves no room for the next foot slip.
    const distinct = tight && retry.attempts === 2 && error > BIPED_PLACEMENT_RESOLUTION_M;
    const step = .5 * (toleranceM + (distinct ? BIPED_PLACEMENT_RESOLUTION_M : 0)) / error;
    retry.stance = retry.stance ? undefined : [x + dx * step, y + dy * step, yaw];
    retry.centredS = 0;
    retry.attempts++;
    retry.stillS = 0;
  }
  return retry.stance ?? goal;
}

export interface Se3Pose {
  q: Quat;
  t: Vec3;
}

export interface Twist {
  angular: Vec3;
  linear: Vec3;
}

interface BodyForceTelemetry {
  name: string;
  force_n: number;
  max_force_n: number;
  velocity_mps: number;
  power_w: number;
}

export interface Wrench {
  torque: Vec3;
  force: Vec3;
}

export interface WmStepInput {
  collision_risk: number;
  steering_rad: number;
  accel_mps2: number;
  /** Forward control reference. For trained BADAS this is the speed after applying the selected acceleration. */
  speed_mps: number;
  /** Measured at the last exposure, before integrating the selected acceleration. */
  sensor_speed_mps?: number;
  selected_mode_probability?: number;
  source: string;
  frame_seq: number;
  latency_ms: number;
}

export interface HazardState {
  speedrack_aisle: boolean;
  combi_door: boolean;
  walkin_door: boolean;
  wet_floor: boolean;
}

export type HazardKey = keyof HazardState;

export interface KitchenAabb {
  id: string;
  min_m: Vec3;
  max_m: Vec3;
}

export interface KitchenWaypoint {
  node: string;
  pos_m: Vec3;
}

export interface CommissaryManifest {
  scene_id: string;
  room_width_m: number;
  room_depth_m: number;
  waypoints: KitchenWaypoint[];
  static_aabbs: KitchenAabb[];
  service_static_aabbs?: KitchenAabb[];
  combi_door_aabb: [Vec3, Vec3];
  walkin_door_aabb: [Vec3, Vec3];
}

export interface RobotPacket {
  id: string;
  archetype_id: string;
  kind: string;
  label: string;
  drive: string;
  short: string;
  color: string;
  dof: number;
  motion_class: MotionClass;
  mass_kg: number;
  inertia_zz_kgm2: number;
  payload?: { mass_kg: number; offset_body_m: Vec3 };
  pose_blender_m: {
    x: number;
    y: number;
    z: number;
    roll: number;
    pitch: number;
    yaw: number;
    quat_xyzw: Quat;
  };
  se3_matrix_row_major: number[];
  velocity: { linear_mps: Vec3; angular_rps: Vec3; speed_mps: number };
  goal_waypoint: string;
  goal_pos_m: Vec3;
  goal_pose_blender_m: {
    x: number;
    y: number;
    z: number;
    roll: number;
    pitch: number;
    yaw: number;
    quat_xyzw: Quat;
  };
  desired_pose_blender_m: {
    x: number;
    y: number;
    z: number;
    yaw: number;
  };
  raw_subgoal_blender_m?: {
    x: number;
    y: number;
    z: number;
    yaw: number;
  };
  contact_point_world_m?: [number, number] | null;
  planned_path_m: Vec3[];
  mission_leg: string;
  joints: {
    steer_rad: number;
    wheel_spin_rad: number;
    left_wheel_rad: number;
    right_wheel_rad: number;
    /** Lateral wheel travel in radians. Other holonomic bases expose this with odometry enabled. */
    mecanum_side_rad?: number;
    /** Waist compensation already swept on the Optimus yaw axis. */
    waist_yaw_rad?: number;
    mech_clock_s: number;
    gait_phase: number;
    gait_blend?: number;
    impact_brace?: number;
    leg_angles_rad?: LegAngles;
    mast_yaw_rad: number;
    mast_pitch_rad: number;
    /** A hand task, rather than the unloaded gait, is driving the six dog arm motors. */
    arm_control?: "work";
    /** The robot stands in FrankenSim's world: its base pose and every angle in `leg_angles_rad` (legs, arms, head)
     * are the world's, from its whole-body controller; nothing is animated. */
    physics?: "frankensim-world";
    /** For a robot in the world: its base link's offset from its station (the middle of its feet), in the kitchen's
     * x and y, and the base link's height [m]. The packet's pose is the station; the drawn body hangs from this. */
    world_root?: [number, number, number];
    /** For a robot in the world: standing on its feet with no step to take (none in progress, pending, or in a crawl
     * onto its place), done turning to its heading, and (the arm-dog) its feet still half a second. A dock is held only
     * so: between two crawl steps every foot is down and the body still. */
    world_settled?: boolean;
    /** Active arm-dog body variant when non-default (`"spot"`). */
    arm_dog_body?: "authored" | "spot";
    arm_joints_rad: number[];
    gripper_open: number;
    ee_pos_blender_m: Vec3;
  };
  lie_control: {
    log_error_norm: number;
    pos_error_m: number;
    rot_error_rad: number;
    xi_error_6d: [number, number, number, number, number, number];
    cayley_omega_h: number;
    cayley_substeps: number;
    cayley_admitted: boolean;
    power_w: number;
    chart: string;
  };
  mechanics: {
    actuators: Array<ActuatorTelemetry | BodyForceTelemetry>;
    contact: Omit<ContactTelemetry, "friction_heat_w"> & { friction_heat_w?: number };
  };
  wm_fusion: {
    used_wm: boolean;
    source: string;
    frame_seq: number;
    proposal?: Pick<WmStepInput, "steering_rad" | "speed_mps">;
    /** Dynamic occupancy outside the camera observations is unknown to the trained navigation policy. */
    navigation_basis: "camera-and-fixed-map" | "fixed-map" | "simulator-state";
    /** The independent safety supervisor can see the physical scene, including occluded solids. */
    shield_basis: "simulator-state";
    /** Present when the simulator's lookahead imposes a stricter scale than navigation requested. */
    shield_speed_cap?: number;
    /** Non-accelerating selected speed while the checkpoint forecasts high collision risk [m/s]. */
    visual_braking_limit_mps?: number;
    /** Effective forward limit on the route servo, before short-range repulsion [m/s]. */
    selected_forward_limit_mps?: number;
    /** How much of a slower camera speed the walking controller takes, in [0, 1]. */
    walk_speed_weight?: number;
    startup_creep_limit_mps?: number;
    collision_risk: number;
    speed_scale: number;
    evasion_offset_m: number;
    station_frame_held?: boolean;
    min_clearance_m: number;
    /** Parked or moving peer that supplies the nearest floor clearance while the shield opposes the current leg. */
    shield_peer?: string;
    shield_active: boolean;
  };
}

export interface FleetPacket {
  patrol_world?: PatrolWorld;
  ok: true;
  tick: number;
  sim_time_s: number;
  scene_id: string;
  focal_robot: string;
  engine_backend?: "rust-wasm-delassus-frob-lie" | "ts-delassus-se3-fallback";
  hazards: HazardState;
  waypoints: KitchenWaypoint[];
  /** Conservative route-planning boxes. A scene patrol supplies the physical movers separately. */
  obstacles_active: KitchenAabb[];
  moving_fixtures?: FixtureMotion[];
  robots: RobotPacket[];
}

const SPEEDRACK_HAZARD_MIN: Vec3 = [6.95, 7.2, 0.0];
const SPEEDRACK_HAZARD_MAX: Vec3 = [7.65, 7.9, 1.8];
const DEFAULT_COMBI_DOOR_MIN: Vec3 = [13.709, 9.951, 0.08];
const DEFAULT_COMBI_DOOR_MAX: Vec3 = [14.463, 10.68, 1.772];
const DEFAULT_WALKIN_DOOR_MIN: Vec3 = [4.802, 2.1, 0.102];
const DEFAULT_WALKIN_DOOR_MAX: Vec3 = [5.944, 3.167, 2.083];

const KA266_MAX_STEER_RAD = 0.52;

const STATIC_AABBS_BUILTIN: KitchenAabb[] = [
  { id: "walkin-cooler-14x16", min_m: [0.0, 0.5, 0.0], max_m: [4.877, 4.767, 2.438] },
  { id: "walkin-freezer-10x14", min_m: [0.0, 5.2, 0.0], max_m: [4.267, 8.248, 2.438] },
  { id: "blast-chiller-15pan", min_m: [4.6, 8.6, 0.0], max_m: [5.48, 9.44, 1.85] },
  { id: "icemachine-comm-1", min_m: [4.6, 9.65, 0.0], max_m: [5.464, 10.412, 1.778] },
  { id: "preptable-prep-1", min_m: [1.2, 11.6, 0.0], max_m: [3.638, 12.362, 0.914] },
  { id: "preptable-prep-2", min_m: [4.162, 11.6, 0.0], max_m: [6.6, 12.362, 0.914] },
  { id: "preptable-prep-3", min_m: [1.2, 13.734, 0.0], max_m: [3.638, 14.496, 0.914] },
  { id: "preptable-prep-4", min_m: [4.162, 13.734, 0.0], max_m: [6.6, 14.496, 0.914] },
  { id: "preptable-prep-5", min_m: [1.2, 15.868, 0.0], max_m: [3.638, 16.63, 0.914] },
  { id: "preptable-prep-6", min_m: [4.162, 15.868, 0.0], max_m: [6.6, 16.63, 0.914] },
  { id: "holding-cab-1", min_m: [12.467, 9.94, 0.0], max_m: [13.28, 10.6, 1.778] },
  { id: "holding-cab-2", min_m: [12.467, 10.84, 0.0], max_m: [13.28, 11.5, 1.778] },
  { id: "combi-rollin-1", min_m: [14.129, 9.935, 0.0], max_m: [15.04, 11.005, 1.88] },
  { id: "combi-rollin-2", min_m: [14.129, 11.305, 0.0], max_m: [15.04, 12.375, 1.88] },
  { id: "kettle-steam-40gal-1", min_m: [13.5, 14.2, 0.0], max_m: [14.62, 15.32, 1.07] },
  { id: "kettle-steam-40gal-2", min_m: [13.5, 15.8, 0.0], max_m: [14.62, 16.92, 1.07] },
  { id: "table-packout-1", min_m: [8.85, 9.2, 0.0], max_m: [11.29, 9.96, 0.914] },
  { id: "table-packout-2", min_m: [8.85, 11.2, 0.0], max_m: [11.29, 11.96, 0.914] },
  { id: "dish-3comp-sink", min_m: [8.4, 18.2, 0.0], max_m: [10.8, 19.2, 1.02] },
  { id: "rack-dry-1", min_m: [11.6, 18.2, 0.0], max_m: [13.4, 19.0, 1.85] },
];

export const BUILTIN_COMMISSARY: CommissaryManifest = {
  scene_id: "commissary_catering_3200",
  room_width_m: 15.24,
  room_depth_m: 19.507,
  waypoints: [
    { node: "receiving_dock_entry", pos_m: [7.362, 0.4, 0.0] },
    { node: "walkin_cooler_apron", pos_m: [5.75, 2.633, 0.0] },
    { node: "walkin_freezer_apron", pos_m: [5.75, 6.724, 0.0] },
    { node: "blast_chiller_dock", pos_m: [6.1, 9.02, 0.0] },
    { node: "spine_mid_junction", pos_m: [7.362, 10.6, 0.0] },
    { node: "combi_staging_north_entry", pos_m: [13.839, 13.5, 0.0] },
    { node: "combi_rollin_1_dock", pos_m: [13.839, 10.24, 0.0] },
    { node: "combi_staging_south_exit", pos_m: [13.839, 9.1, 0.0] },
    { node: "carrier_packout_apron", pos_m: [9.55, 8.2, 0.0] },
    { node: "dish_pit_return", pos_m: [10.0, 17.4, 0.0] },
  ],
  static_aabbs: STATIC_AABBS_BUILTIN,
  combi_door_aabb: [DEFAULT_COMBI_DOOR_MIN, DEFAULT_COMBI_DOOR_MAX],
  walkin_door_aabb: [DEFAULT_WALKIN_DOOR_MIN, DEFAULT_WALKIN_DOOR_MAX],
};

export function manifestFromKitchenFiles(siteMetadata: any, scene3d: any): CommissaryManifest {
  const waypoints: KitchenWaypoint[] = Array.isArray(siteMetadata?.speed_rack_corridor_proof?.waypoints_m)
    ? siteMetadata.speed_rack_corridor_proof.waypoints_m
        .filter((w: any) => typeof w?.node === "string" && Array.isArray(w?.pos_m) && w.pos_m.length >= 2)
        .map((w: any) => ({
          node: w.node,
          pos_m: [Number(w.pos_m[0]), Number(w.pos_m[1]), Number(w.pos_m[2] ?? 0)],
        }))
    : BUILTIN_COMMISSARY.waypoints;

  const static_aabbs: KitchenAabb[] = Array.isArray(scene3d?.fixtures)
    ? scene3d.fixtures
        .filter((f: any) => typeof f?.fixture_id === "string" && f?.world_aabb_m?.min_m && f?.world_aabb_m?.max_m)
        .map((f: any) => ({
          id: f.fixture_id,
          min_m: [Number(f.world_aabb_m.min_m[0]), Number(f.world_aabb_m.min_m[1]), Number(f.world_aabb_m.min_m[2] ?? 0)],
          max_m: [Number(f.world_aabb_m.max_m[0]), Number(f.world_aabb_m.max_m[1]), Number(f.world_aabb_m.max_m[2] ?? 0)],
        }))
    : BUILTIN_COMMISSARY.static_aabbs;

  const shells = new Map<string, KitchenAabb[]>();
  for (const fixture of Array.isArray(scene3d?.fixtures) ? scene3d.fixtures : []) {
    if (typeof fixture?.fixture_id !== "string") continue;
    const panels = coldRoomWalls(fixture);
    if (panels) shells.set(fixture.fixture_id, panels);
  }

  return {
    scene_id: typeof siteMetadata?.scene_id === "string" ? siteMetadata.scene_id : BUILTIN_COMMISSARY.scene_id,
    room_width_m: Number(scene3d?.room_shell?.width_m) || BUILTIN_COMMISSARY.room_width_m,
    room_depth_m: Number(scene3d?.room_shell?.depth_m) || BUILTIN_COMMISSARY.room_depth_m,
    waypoints: waypoints.length ? waypoints : BUILTIN_COMMISSARY.waypoints,
    static_aabbs: static_aabbs.length ? static_aabbs : BUILTIN_COMMISSARY.static_aabbs,
    ...(shells.size ? { service_static_aabbs: static_aabbs.flatMap(box => shells.get(box.id) ?? [box]) } : {}),
    combi_door_aabb: [DEFAULT_COMBI_DOOR_MIN, DEFAULT_COMBI_DOOR_MAX],
    walkin_door_aabb: [DEFAULT_WALKIN_DOOR_MIN, DEFAULT_WALKIN_DOOR_MAX],
  };
}

function wrapAngle(a: number): number {
  const twoPi = 2 * Math.PI;
  const x = (((a + Math.PI) % twoPi) + twoPi) % twoPi;
  return x - Math.PI;
}

function cross3(a: Vec3, b: Vec3): Vec3 {
  return [
    a[1] * b[2] - a[2] * b[1],
    a[2] * b[0] - a[0] * b[2],
    a[0] * b[1] - a[1] * b[0],
  ];
}

function dot3(a: Vec3, b: Vec3): number {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}

function quatNormalize(q: Quat): Quat {
  const n = Math.hypot(q[0], q[1], q[2], q[3]) || 1;
  return [q[0] / n, q[1] / n, q[2] / n, q[3] / n];
}

function quatMul(a: Quat, b: Quat): Quat {
  return [
    a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
    a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
    a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
    a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
  ];
}

function quatConj(q: Quat): Quat {
  return [-q[0], -q[1], -q[2], q[3]];
}

function rotateVec(q: Quat, v: Vec3): Vec3 {
  const u: Vec3 = [q[0], q[1], q[2]];
  const s = q[3];
  const uDotV = dot3(u, v);
  const uDotU = dot3(u, u);
  const c = cross3(u, v);
  return [
    2 * uDotV * u[0] + (s * s - uDotU) * v[0] + 2 * s * c[0],
    2 * uDotV * u[1] + (s * s - uDotU) * v[1] + 2 * s * c[1],
    2 * uDotV * u[2] + (s * s - uDotU) * v[2] + 2 * s * c[2],
  ];
}

export function quatFromRpy(roll: number, pitch: number, yaw: number): Quat {
  const sr = Math.sin(roll * 0.5);
  const cr = Math.cos(roll * 0.5);
  const sp = Math.sin(pitch * 0.5);
  const cp = Math.cos(pitch * 0.5);
  const sy = Math.sin(yaw * 0.5);
  const cy = Math.cos(yaw * 0.5);
  return quatNormalize([
    sr * cp * cy - cr * sp * sy,
    cr * sp * cy + sr * cp * sy,
    cr * cp * sy - sr * sp * cy,
    cr * cp * cy + sr * sp * sy,
  ]);
}

function quatToRpy(q: Quat): [roll: number, pitch: number, yaw: number] {
  const sinr = 2 * (q[3] * q[0] + q[1] * q[2]);
  const cosr = 1 - 2 * (q[0] * q[0] + q[1] * q[1]);
  const roll = Math.atan2(sinr, cosr);
  const sinp = Math.max(-1, Math.min(1, 2 * (q[3] * q[1] - q[2] * q[0])));
  const pitch = Math.asin(sinp);
  const siny = 2 * (q[3] * q[2] + q[0] * q[1]);
  const cosy = 1 - 2 * (q[1] * q[1] + q[2] * q[2]);
  const yaw = Math.atan2(siny, cosy);
  return [roll, pitch, yaw];
}

export function se3Compose(a: Se3Pose, b: Se3Pose): Se3Pose {
  const rt = rotateVec(a.q, b.t);
  return {
    q: quatNormalize(quatMul(a.q, b.q)),
    t: [a.t[0] + rt[0], a.t[1] + rt[1], a.t[2] + rt[2]],
  };
}

export function se3Inverse(g: Se3Pose): Se3Pose {
  const qi = quatConj(g.q);
  const rt = rotateVec(qi, g.t);
  return { q: qi, t: [-rt[0], -rt[1], -rt[2]] };
}

function so3LogExact(qIn: Quat): Vec3 {
  let q = quatNormalize(qIn);
  if (q[3] < 0) q = [-q[0], -q[1], -q[2], -q[3]];
  const vNorm = Math.hypot(q[0], q[1], q[2]);
  if (vNorm < 1e-12) return [2 * q[0], 2 * q[1], 2 * q[2]];
  const theta = 2 * Math.atan2(vNorm, q[3]);
  const scale = theta / vNorm;
  return [q[0] * scale, q[1] * scale, q[2] * scale];
}

export type TranslationLaw = "log" | "body" | "half-angle";

/** Optional replay samples of the TypeScript planar solver, after contact resolution. */
export interface PlanarSubstep {
  robotId: string;
  index: number;
  x: number;
  y: number;
  yaw: number;
  vxBody: number;
  requestedVx?: number;
  requestedYawRate: number;
  yawRate: number;
  steering: number;
  contacts: number;
  forceN: number;
  point: [number, number] | null;
  slip: number;
}

/** Compare position feedback at fixed angular control. Keep the actual SE(3)
 * log for telemetry even when the experiment uses a cheaper planar command. */
export function trackingError(g: Se3Pose, law: TranslationLaw = "log"): { twist: Twist; chart: string; position: Vec3 } {
  const omega = so3LogExact(g.q);
  const theta = Math.hypot(omega[0], omega[1], omega[2]);
  let chart = "Identity";
  if (Math.PI - theta <= LOG_CUT_MARGIN_RAD) {
    // Rotate onto covering chart (PiZ preferred for planar Z-up heading inversion).
    chart = "PiZ";
  }
  let v: Vec3;
  if (theta < 1e-8) {
    v = [...g.t];
  } else {
    const a = (0.5 * theta) / Math.tan(0.5 * theta);
    const coeff = (1 - a) / (theta * theta);
    const c = cross3(omega, g.t);
    // V^-1(omega) t = t - (omega × t)/2 + coeff (omega × (omega × t)).
    const wxwxt = cross3(omega, c);
    v = [
      g.t[0] - 0.5 * c[0] + coeff * wxwxt[0],
      g.t[1] - 0.5 * c[1] + coeff * wxwxt[1],
      g.t[2] - 0.5 * c[2] + coeff * wxwxt[2],
    ];
  }
  let position = v;
  if (law === "body") position = g.t;
  if (law === "half-angle") {
    // Drop the planar log's scale correction. Use the same angular error
    // component as yaw control, including when suspension tilts the body.
    const c = Math.cos(omega[2] / 2), s = Math.sin(omega[2] / 2);
    const [x, y, z] = g.t;
    position = [c * x + s * y, c * y - s * x, z];
  }
  return { twist: { angular: omega, linear: v }, chart, position };
}

function adjointTwist(g: Se3Pose, xi: Twist): Twist {
  const rw = rotateVec(g.q, xi.angular);
  const rv = rotateVec(g.q, xi.linear);
  const pxrw = cross3(g.t, rw);
  return {
    angular: rw,
    linear: [rv[0] + pxrw[0], rv[1] + pxrw[1], rv[2] + pxrw[2]],
  };
}

function so3Cay(w: Vec3): Quat {
  const half: Vec3 = [0.5 * w[0], 0.5 * w[1], 0.5 * w[2]];
  const norm = Math.sqrt(1 + dot3(half, half));
  return [half[0] / norm, half[1] / norm, half[2] / norm, 1 / norm];
}

function se3Cay(xi: Twist): Se3Pose {
  const r = so3Cay(xi.angular);
  const w = xi.angular;
  const v = xi.linear;
  const halfW: Vec3 = [0.5 * w[0], 0.5 * w[1], 0.5 * w[2]];
  const denom = 1 + dot3(halfW, halfW);
  // Bare Cayley translation: p = (I + 0.5*hat(w))^-1 v = (v - 0.5*(w x v) + 0.25*(w.v)*w) / (1 + |w|^2/4)
  // Using right/body Cayley consistent with Se3::cay:
  const wxv = cross3(w, v);
  const wDotV = dot3(w, v);
  const t: Vec3 = [
    (v[0] + 0.5 * wxv[0] + 0.25 * wDotV * w[0]) / denom,
    (v[1] + 0.5 * wxv[1] + 0.25 * wDotV * w[1]) / denom,
    (v[2] + 0.5 * wxv[2] + 0.25 * wDotV * w[2]) / denom,
  ];
  return { q: r, t };
}

export function integrateCayleyBounded(
  pose: Se3Pose,
  twist: Twist,
  dtS: number,
): { next: Se3Pose; substeps: number; omegaH: number; admitted: boolean } {
  const w2 = dot3(twist.angular, twist.angular);
  const totalSq = w2 * dtS * dtS;
  const omegaH = Math.sqrt(totalSq);
  if (dtS === 0) return { next: pose, substeps: 1, omegaH: 0, admitted: true };
  if (totalSq <= CAYLEY_BOUND_SQUARED) {
    const inc = se3Cay({
      angular: [twist.angular[0] * dtS, twist.angular[1] * dtS, twist.angular[2] * dtS],
      linear: [twist.linear[0] * dtS, twist.linear[1] * dtS, twist.linear[2] * dtS],
    });
    return { next: se3Compose(pose, inc), substeps: 1, omegaH, admitted: true };
  }
  const boundRad = Math.sqrt(CAYLEY_BOUND_SQUARED);
  const substeps = Math.max(2, Math.min(256, Math.ceil((omegaH / boundRad) * 1.05)));
  const h = dtS / substeps;
  let cur = pose;
  const stepTwist: Twist = {
    angular: [twist.angular[0] * h, twist.angular[1] * h, twist.angular[2] * h],
    linear: [twist.linear[0] * h, twist.linear[1] * h, twist.linear[2] * h],
  };
  for (let i = 0; i < substeps; i++) {
    cur = se3Compose(cur, se3Cay(stepTwist));
  }
  return { next: cur, substeps, omegaH, admitted: true };
}

function se3RowMajor(q: Quat, t: Vec3): number[] {
  const [x, y, z, w] = q;
  const xx = x * x, yy = y * y, zz = z * z;
  const xy = x * y, xz = x * z, yz = y * z;
  const wx = w * x, wy = w * y, wz = w * z;
  return [
    1 - 2 * (yy + zz), 2 * (xy - wz), 2 * (xz + wy), t[0],
    2 * (xy + wz), 1 - 2 * (xx + zz), 2 * (yz - wx), t[1],
    2 * (xz - wy), 2 * (yz + wx), 1 - 2 * (xx + yy), t[2],
    0, 0, 0, 1,
  ];
}

function planCorridorRoute(start: Vec3, goal: Vec3): Vec3[] {
  const spineX = 7.362;
  const dx = Math.abs(start[0] - goal[0]);
  const dy = Math.abs(start[1] - goal[1]);
  if (dx < 0.75 || dy < 0.75) return [[goal[0], goal[1], 0]];
  const path: Vec3[] = [];
  if (Math.abs(start[0] - spineX) > 0.85 && Math.abs(goal[0] - spineX) > 0.85) {
    path.push([spineX, start[1], 0], [spineX, goal[1], 0]);
  } else if (Math.abs(start[0] - spineX) <= 0.85) {
    path.push([spineX, goal[1], 0]);
  } else {
    path.push([spineX, start[1], 0]);
  }
  path.push([goal[0], goal[1], 0]);
  return path;
}

function chassisRect(pos: Vec3, yaw: number, spec: ArchetypePhysicsSpec): FloorRect {
  return {x: pos[0], y: pos[1], c: Math.cos(yaw), s: Math.sin(yaw),
    length: Math.max(.16, spec.hull_half_len_m, .48 * spec.wheelbase_m),
    width: Math.max(.14, spec.hull_half_wid_m, .52 * spec.track_width_m)};
}

function clearancePeers(robots: InternalRobot[], articulatedGuard = false) {
  return robots.map(robot => {
    const spec = ARCHETYPE_CATALOG[robot.archetype_id] ?? ARCHETYPE_CATALOG["ackermann"]!;
    return { id: robot.id, pos: [...robot.pose.t] as Vec3, r: spec.collision_radius_m,
      rect: chassisRect(robot.pose.t, robot.yaw_rad, driveSpec(spec, articulatedGuard)) };
  });
}

function computeClearanceAndRepulsion(
  pos: Vec3,
  yaw: number,
  spec: ArchetypePhysicsSpec,
  selfId: string,
  obstacles: KitchenAabb[],
  peers: ReturnType<typeof clearancePeers>,
  room: CommissaryManifest,
  patrol = false,
) {
  const radius = Math.max(spec.collision_radius_m, spec.hull_half_wid_m);
  const rect = patrol ? chassisRect(pos, yaw, spec) : undefined;
  const turnRadius = rect ? Math.hypot(rect.length, rect.width) :
    Math.hypot(Math.max(spec.hull_half_len_m, spec.wheelbase_m * 0.48),
      Math.max(spec.hull_half_wid_m, spec.track_width_m * 0.52));
  const fx = Math.cos(yaw);
  const fy = Math.sin(yaw);
  // The native solver contacts the inner face of each 40 mm perimeter wall.
  const extentX = rect ? Math.abs(fx) * rect.length + Math.abs(fy) * rect.width : radius;
  const extentY = rect ? Math.abs(fy) * rect.length + Math.abs(fx) * rect.width : radius;
  const west = pos[0] - 0.04 - extentX, east = room.room_width_m - 0.04 - pos[0] - extentX;
  const south = pos[1] - 0.04 - extentY, north = room.room_depth_m - 0.04 - pos[1] - extentY;
  let minClear = Math.min(10, west, east, south, north);
  let left = west + extentX, right = east + extentX, back = south + extentY, front = north + extentY;
  const weight = (clear: number) => Math.max(0, 1 - clear / 0.75);
  let plusX = weight(west), minusX = weight(east), plusY = weight(south), minusY = weight(north);
  let dynAhead = fx < -1e-6 && west < 0.75 || fx > 1e-6 && east < 0.75 ||
    fy < -1e-6 && south < 0.75 || fy > 1e-6 && north < 0.75;

  for (const obs of obstacles) {
    if (obs.min_m[2] > spec.height_m + 0.04) continue;
    const cx = Math.max(obs.min_m[0], Math.min(obs.max_m[0], pos[0]));
    const cy = Math.max(obs.min_m[1], Math.min(obs.max_m[1], pos[1]));
    const dx = pos[0] - cx;
    const dy = pos[1] - cy;
    const dist = Math.hypot(dx, dy);
    // A fixture end still constrains the turning circle until the trailing corner clears it.
    if (Math.abs(dy) < turnRadius) {
      if (dx > 0) left = Math.min(left, dx);
      if (dx < 0) right = Math.min(right, -dx);
    }
    if (Math.abs(dx) < turnRadius) {
      if (dy > 0) back = Math.min(back, dy);
      if (dy < 0) front = Math.min(front, -dy);
    }
    if (rect && dist - turnRadius > Math.max(.75, minClear)) continue;
    const fitted = rect && floorRectGap(rect, {x: (obs.min_m[0]+obs.max_m[0])/2, y: (obs.min_m[1]+obs.max_m[1])/2,
      c: 1, s: 0, length: (obs.max_m[0]-obs.min_m[0])/2, width: (obs.max_m[1]-obs.min_m[1])/2});
    const clear = fitted?.gap ?? dist - radius;
    if (clear < minClear) minClear = clear;
    if (clear < 0.75 && (fitted || dist > 1e-6)) {
      // A board bolted to a table does not make their shared side twice as imposing.
      const strength = weight(clear);
      const scale = dist > 0 ? strength / dist : 0;
      const x = fitted ? fitted.nx * strength : dx * scale;
      const y = fitted ? fitted.ny * strength : dy * scale;
      plusX = Math.max(plusX, x);
      minusX = Math.max(minusX, -x);
      plusY = Math.max(plusY, y);
      minusY = Math.max(minusY, -y);
      const ahead = (cx - pos[0]) * fx + (cy - pos[1]) * fy;
      if (ahead > 0 && dist < 1.8) dynAhead = true;
    }
  }

  let rx = plusX - minusX, ry = plusY - minusY;
  let nearestPeer: (typeof peers)[number] | undefined;
  for (const peer of peers) {
    if (peer.id === selfId) continue;
    const dx = pos[0] - peer.pos[0];
    const dy = pos[1] - peer.pos[1];
    const dist = Math.hypot(dx, dy);
    const fitted = rect && floorRectGap(rect, peer.rect);
    const clear = fitted?.gap ?? dist - (radius + peer.r);
    if (clear < minClear) {
      minClear = clear;
      nearestPeer = peer;
    }
    if (clear < 0.65 && (fitted || dist > 1e-6)) {
      const weight = (0.65 - clear) / 0.65;
      rx += (fitted?.nx ?? dx / dist) * weight;
      ry += (fitted?.ny ?? dy / dist) * weight;
      const ahead = (peer.pos[0] - pos[0]) * fx + (peer.pos[1] - pos[1]) * fy;
      if (ahead > 0 && dist < 1.6) dynAhead = true;
    }
  }
  const tightAisle = Math.min(left + right, back + front) < 2 * turnRadius + 0.04;
  return { minClear, rx, ry, dynAhead, nearestPeer, roomToTurn: !tightAisle || minClear + radius >= turnRadius + 0.04 };
}

function pushOutOfAabbs(pos: Vec3, margin: number, obstacles: KitchenAabb[]) {
  for (const obs of obstacles) {
    const cx = Math.max(obs.min_m[0], Math.min(obs.max_m[0], pos[0]));
    const cy = Math.max(obs.min_m[1], Math.min(obs.max_m[1], pos[1]));
    const dx = pos[0] - cx;
    const dy = pos[1] - cy;
    const d2 = dx * dx + dy * dy;
    if (d2 < margin * margin) {
      const d = Math.sqrt(d2);
      if (d > 1e-6) {
        pos[0] = cx + (dx / d) * margin;
        pos[1] = cy + (dy / d) * margin;
      } else {
        const left = Math.abs(pos[0] - obs.min_m[0]);
        const right = Math.abs(obs.max_m[0] - pos[0]);
        const bot = Math.abs(pos[1] - obs.min_m[1]);
        const top = Math.abs(obs.max_m[1] - pos[1]);
        const m = Math.min(left, right, bot, top);
        if (Math.abs(m - left) < 1e-9) pos[0] = obs.min_m[0] - margin;
        else if (Math.abs(m - right) < 1e-9) pos[0] = obs.max_m[0] + margin;
        else if (Math.abs(m - bot) < 1e-9) pos[1] = obs.min_m[1] - margin;
        else pos[1] = obs.max_m[1] + margin;
      }
    }
  }
}

interface InternalRobot {
  nativeBodyId?: number;
  id: string;
  archetype_id: string;
  kind: string;
  label: string;
  drive: string;
  short: string;
  color: string;
  pose: Se3Pose;
  roll_rad: number;
  pitch_rad: number;
  pitch_rate_rps: number;
  roll_rate_rps: number;
  yaw_rad: number;
  linear_vel_mps: Vec3;
  angular_vel_rps: Vec3;
  desired_pose_blender_m: { x: number; y: number; z: number; yaw: number };
  raw_subgoal_blender_m: { x: number; y: number; z: number; yaw: number };
  contact_point_world_m: [number, number] | null;
  goal_waypoint: string;
  goal_pos_m: Vec3;
  goal_yaw_rad: number;
  patrol_route: string[];
  patrolStartDelayS?: number;
  route_cursor: number;
  active_path: Vec3[];
  active_path_idx: number;
  task: { dockYaw: number; toleranceM: number; precision: boolean; holding: boolean; faceDockOnApproach: DockFacing; reverseWaypoint?: number;
    sidestep?: SidestepRun;
    brakeBeforeRoute?: boolean;
    retry?: StanceRetry;
    balanceReach?: boolean;
    /** A docked robot in FrankenSim's world is stepping back toward the centre of its station. */
    recentring?: boolean;
    /** How long a walker in FrankenSim's world has marked time just short of its apron [s]. */
    apronStallS?: number } | null;
  workArm: { angles: number[]; opening: number } | undefined;
  legContactRelief: LegContactRelief | undefined;
  /** Body-frame [vx, vy] unwind when a world robot coasted past its contact-accepted pose and is commanded to retreat. */
  worldCoastUnwind: readonly [number, number] | undefined;
  payload: { mass_kg: number; offset_body_m: Vec3; counterbalance?: boolean } | undefined;
  mission_leg: string;
  joints: RobotPacket["joints"];
  lie_control: RobotPacket["lie_control"];
  mechanics: RobotPacket["mechanics"];
  wm_fusion: RobotPacket["wm_fusion"];
}

let armDogBody: Body | undefined;
let spotArmDogBody: Body | undefined;
let mobileArmBody: Body | undefined;

function contactPose(r: InternalRobot): ContactPose {
  return {
    time: r.joints.mech_clock_s, phase: r.joints.gait_phase,
    speed: Math.hypot(r.linear_vel_mps[0], r.linear_vel_mps[1]), yawRate: r.angular_vel_rps[2],
    roll: r.roll_rad, pitch: r.pitch_rad, gazeYaw: r.joints.mast_yaw_rad, gazePitch: r.joints.mast_pitch_rad,
    bumperForce: r.mechanics.contact.bumper_force_n, gaitBlend: r.joints.gait_blend, impactBrace: r.joints.impact_brace,
    legAngles: r.joints.leg_angles_rad, waistYaw: r.joints.waist_yaw_rad,
  };
}

function legSample(r: InternalRobot): LegSample | undefined {
  if (r.archetype_id !== "g1" && r.archetype_id !== "optimus" && r.archetype_id !== "quad-arm") return;
  return {x: r.pose.t[0], y: r.pose.t[1], z: r.pose.t[2], yaw: r.yaw_rad, roll: r.roll_rad, pitch: r.pitch_rad,
    time: r.joints.mech_clock_s, blend: r.joints.gait_blend ?? Math.min(1, Math.hypot(...r.linear_vel_mps) / 0.14),
    brace: r.joints.impact_brace ?? Math.min(0.28, r.mechanics.contact.bumper_force_n / 650), angles: r.joints.leg_angles_rad};
}

function driveSpec(spec: ArchetypePhysicsSpec, articulatedGuard: boolean): ArchetypePhysicsSpec {
  const chassis = articulatedGuard && spec.chassisHull;
  return chassis ? {...spec, height_m: chassis.height, hull_half_len_m: chassis.halfLen, hull_half_wid_m: chassis.halfWid} : spec;
}

function loadedSpec(robot: InternalRobot, articulatedGuard = false): ArchetypePhysicsSpec {
  const base = driveSpec(ARCHETYPE_CATALOG[robot.archetype_id] ?? ARCHETYPE_CATALOG.ackermann!, articulatedGuard);
  const load = robot.payload;
  if (!load) return base;
  const [x, y, z] = load.offset_body_m;
  const total = base.mass_kg + load.mass_kg;
  // The planar solver's rotation and force reference is the chassis origin.
  return { ...base, mass_kg: total, inertia_zz_kgm2: base.inertia_zz_kgm2 + load.mass_kg * (x * x + y * y),
    com_height_m: (base.mass_kg * base.com_height_m + load.mass_kg * z) / total };
}

type WorkArm = NonNullable<InternalRobot["workArm"]>;

function armDogJoints(joints: RobotPacket["joints"], stance: LegSample, work?: WorkArm): RobotPacket["joints"] {
  const isSpot = joints.arm_dog_body === "spot";
  const body = isSpot ? (spotArmDogBody ??= spotBody(false)) : (armDogBody ??= makers["quad-arm"]!(false));
  const command = work ?? quadArmCommand(stance.time);
  const rest = body.base?.(0) ?? {};
  const gait = body.base?.(stance.time) ?? {};
  const offset = (key: "x" | "y" | "z" | "roll" | "yaw" | "pitch") => (rest[key] ?? 0) + ((gait[key] ?? 0) - (rest[key] ?? 0)) * stance.blend;
  const grip = new Vector3(...quadArmGripLocal(command.angles, command.opening, isSpot ? SPOT_ARM_SHOULDER : undefined))
    .applyEuler(new Euler(offset("roll") + stance.roll, offset("yaw"), offset("pitch") + stance.pitch + stance.brace * 0.22));
  grip.x += offset("x");
  grip.y += body.height + offset("y");
  grip.z += offset("z");
  const c = Math.cos(stance.yaw), s = Math.sin(stance.yaw);
  return {...joints, arm_control: work ? "work" : undefined, arm_joints_rad: command.angles, gripper_open: command.opening,
    ee_pos_blender_m: [stance.x + c * grip.x + s * grip.z, stance.y + s * grip.x - c * grip.z, stance.z + grip.y]};
}

function syncArmDog(robot: InternalRobot) {
  if (robot.archetype_id === "quad-arm") robot.joints = armDogJoints(robot.joints, legSample(robot)!, robot.workArm);
}

function mobileArmStance(r: InternalRobot) {
  return {
    x: r.pose.t[0], y: r.pose.t[1], z: r.pose.t[2],
    yaw: r.yaw_rad, roll: r.roll_rad, pitch: r.pitch_rad,
    time: r.joints.mech_clock_s,
    brace: r.joints.impact_brace ?? Math.min(0.28, r.mechanics.contact.bumper_force_n / 650),
  };
}

function mobileArmGripWorld(
  stance: Pick<LegSample, "x" | "y" | "z" | "yaw" | "roll" | "pitch" | "brace">,
  angles: readonly number[],
  opening: number,
): Vec3 {
  const body = mobileArmBody ??= makers["mobile-manipulator"]!(false);
  const grip = new Vector3(...mobileArmGripLocal(angles, opening))
    .applyEuler(new Euler(stance.roll, 0, stance.pitch + stance.brace * 0.22));
  grip.y += body.height;
  const c = Math.cos(stance.yaw), s = Math.sin(stance.yaw);
  return [stance.x + c * grip.x + s * grip.z, stance.y + s * grip.x - c * grip.z, stance.z + grip.y];
}

function mobileArmJoints(
  joints: RobotPacket["joints"],
  stance: Pick<LegSample, "x" | "y" | "z" | "yaw" | "roll" | "pitch" | "time" | "brace">,
  work?: WorkArm,
): RobotPacket["joints"] {
  const command = work ?? mobileArmCommand(stance.time);
  const angles = [...command.angles];
  const opening = Math.max(0, Math.min(1, command.opening));
  return {
    ...joints,
    arm_control: work ? "work" : undefined,
    arm_joints_rad: angles,
    gripper_open: opening,
    ee_pos_blender_m: mobileArmGripWorld(stance, angles, opening),
  };
}

function syncMobileArm(robot: InternalRobot) {
  if (robot.archetype_id === "mobile-manipulator") {
    robot.joints = mobileArmJoints(robot.joints, mobileArmStance(robot), robot.workArm);
  }
}

function packetStance(r: RobotPacket): LegSample {
  return {...r.pose_blender_m, time: r.joints.mech_clock_s, angles: r.joints.leg_angles_rad,
    blend: r.joints.gait_blend ?? Math.min(1, r.velocity.speed_mps / 0.14),
    brace: r.joints.impact_brace ?? Math.min(0.28, r.mechanics.contact.bumper_force_n / 650)};
}

/** Project the same clipped motor configuration the controller will publish. An optional arm command
 * is the dog's already admitted six-axis work grip; null releases it to its phase-driven unloaded posture. */
export function projectRobotMotion(from: RobotPacket, to: RobotPacket, fraction: number, workArm?: WorkArm | null): RobotPacket {
  if (from.id !== to.id || from.archetype_id !== to.archetype_id) throw new Error("Motion projection requires the same robot and rig");
  const t = Number.isFinite(fraction) ? Math.min(1, Math.max(0, fraction)) : 0;
  let result = to;
  if (t < 1) {
    const a = from.pose_blender_m, b = to.pose_blender_m;
    const lerp = (x: number, y: number) => x + (y - x) * t;
    const angle = (x: number, y: number) => t === 0 ? x : wrapAngle(x + wrapAngle(y - x) * t);
    const x = lerp(a.x, b.x), y = lerp(a.y, b.y), z = lerp(a.z, b.z);
    const roll = angle(a.roll, b.roll), pitch = angle(a.pitch, b.pitch), yaw = angle(a.yaw, b.yaw);
    const q = quatFromRpy(roll, pitch, yaw);
    const previous = packetStance(from), next = packetStance(to);
    const joints = {...to.joints};
    for (const key of ["steer_rad", "wheel_spin_rad", "left_wheel_rad", "right_wheel_rad", "mech_clock_s",
      "gait_phase", "mast_yaw_rad", "mast_pitch_rad", "gripper_open"] as const) {
      joints[key] = lerp(from.joints[key], to.joints[key]);
    }
    if (joints.leg_angles_rad) {
      let nominal: LegAngles | undefined;
      joints.leg_angles_rad = Object.fromEntries(Object.entries(joints.leg_angles_rad).map(([key, value]) => {
        const start = previous.angles?.[key] ?? (nominal ??= nominalLegAngles(from.archetype_id, previous))[key]!;
        return [key, lerp(start, value)];
      }));
    }
    if (joints.mecanum_side_rad !== undefined) joints.mecanum_side_rad = lerp(from.joints.mecanum_side_rad ?? 0, joints.mecanum_side_rad);
    if (joints.waist_yaw_rad !== undefined) {
      joints.waist_yaw_rad = lerp(from.joints.waist_yaw_rad ?? waistTurn(from.velocity.angular_rps[2]), joints.waist_yaw_rad);
    }
    if (to.motion_class === "legged") joints.gait_blend = lerp(previous.blend, next.blend);
    joints.impact_brace = lerp(previous.brace, next.brace);
    joints.arm_joints_rad = t === 0
      ? [...from.joints.arm_joints_rad]
      : to.joints.arm_joints_rad.map((value, i) => lerp(from.joints.arm_joints_rad[i] ?? value, value));
    joints.ee_pos_blender_m = to.joints.ee_pos_blender_m.map((value, i) => lerp(from.joints.ee_pos_blender_m[i]!, value)) as Vec3;
    result = {...to, joints, pose_blender_m: {x, y, z, roll, pitch, yaw, quat_xyzw: q}, se3_matrix_row_major: se3RowMajor(q, [x, y, z]),
      velocity: {linear_mps: [0, 0, 0], angular_rps: [0, 0, 0], speed_mps: 0}, lie_control: {...to.lie_control, power_w: 0},
      mechanics: {...to.mechanics, actuators: to.mechanics.actuators.map(a => "omega_rps" in a
        ? {...a, power_w: 0, omega_rps: 0} : {...a, power_w: 0, velocity_mps: 0})},
      wm_fusion: {...to.wm_fusion, shield_active: true}};
  }
  if (result.archetype_id === "quad-arm" && (t < 1 || workArm !== undefined)) {
    const j = result.joints;
    const work = workArm === undefined && j.arm_control === "work" ? {angles: j.arm_joints_rad, opening: j.gripper_open} : workArm;
    result = {...result, joints: armDogJoints(j, packetStance(result), work ?? undefined)};
  }
  if (result.archetype_id === "mobile-manipulator" && (t < 1 || workArm !== undefined)) {
    const j = result.joints;
    const stance = packetStance(result);
    if (t === 1 && workArm) {
      result = {...result, joints: mobileArmJoints(j, stance, workArm)};
    } else if (t === 0) {
      const retainedAngles = [...from.joints.arm_joints_rad];
      const retainedOpen = from.joints.gripper_open;
      const resolved = resolveMobileArmAngles(retainedAngles);
      result = {
        ...result,
        joints: {
          ...j,
          arm_control: from.joints.arm_control,
          arm_joints_rad: retainedAngles,
          gripper_open: retainedOpen,
          ee_pos_blender_m: resolved
            ? mobileArmGripWorld(stance, resolved, retainedOpen)
            : [...from.joints.ee_pos_blender_m] as Vec3,
        },
      };
    } else if (t < 1) {
      const a0 = resolveMobileArmAngles(from.joints.arm_joints_rad);
      const a1 = resolveMobileArmAngles(to.joints.arm_joints_rad);
      const angles = a0 && a1 ? a0.map((v, i) => v + (a1[i]! - v) * t) : j.arm_joints_rad;
      const resolved = resolveMobileArmAngles(angles);
      result = {
        ...result,
        joints: {
          ...j,
          arm_control: j.arm_control ?? from.joints.arm_control,
          arm_joints_rad: angles,
          ee_pos_blender_m: resolved ? mobileArmGripWorld(stance, resolved, j.gripper_open) : j.ee_pos_blender_m,
        },
      };
    } else {
      result = {...result, joints: mobileArmJoints(j, stance, undefined)};
    }
  }
  return result;
}

/** A CCD trial changes only the robots with a specified fraction. Full-step peer endpoints remain in the sweep. */
export function projectFleetMotion(from: FleetPacket, to: FleetPacket, fractions: ReadonlyMap<string, number>): FleetPacket {
  return {...to, robots: to.robots.map(robot => {
    const f = fractions.get(robot.id);
    if (f === undefined) return robot;
    const previous = from.robots.find(r => r.id === robot.id);
    return previous ? projectRobotMotion(previous, robot, f) : robot;
  })};
}

/** Seed the same four planar material samples as the Rust contact plant, oriented with the chassis. */
function floorContact(spec: ArchetypePhysicsSpec, position: Vec3, yaw: number, wet: boolean, previous?: RobotPacket["mechanics"]["contact"], spillCenter?: [number, number]) {
  const x = Math.max(0.24, spec.wheelbase_m) / 2, y = Math.max(0.22, spec.track_width_m) / 2;
  const c = Math.cos(yaw), s = Math.sin(yaw);
  const mu = (forward: number, left: number) =>
    surfaceFrictionAt(position[0] + c * forward - s * left, position[1] + s * forward + c * left, wet, spillCenter);
  const fl = mu(x, y), fr = mu(x, -y), rl = mu(-x, y), rr = mu(-x, -y);
  const load = previous?.normal_load_total_n ?? spec.mass_kg * STANDARD_GRAVITY_MPS2;
  const quarter = 0.25 * load;
  const fzFl = previous?.fl_load_n ?? quarter, fzFr = previous?.fr_load_n ?? quarter;
  const fzRl = previous?.rl_load_n ?? quarter, fzRr = previous?.rr_load_n ?? quarter;
  const muFloor = fl === fr && fl === rl && fl === rr ? fl :
    (fl * fzFl + fr * fzFr + rl * fzRl + rr * fzRr) / (fzFl + fzFr + fzRl + fzRr);
  const cone = muFloor * load;
  return {fl_mu: fl, fr_mu: fr, rl_mu: rl, rr_mu: rr, mu_floor: muFloor,
    friction_cone_limit_n: cone, friction_utilization: (previous?.traction_force_n ?? 0) / cone};
}

function initialMechanics(spec: ArchetypePhysicsSpec, position: Vec3, yaw: number, wet: boolean, spillCenter?: [number, number]): RobotPacket["mechanics"] {
  const fn = spec.mass_kg * STANDARD_GRAVITY_MPS2;
  return {
    actuators: spec.actuator_names.map((name) => ({
      name,
      torque_nm: 0,
      max_torque_nm: spec.stall_torque_nm,
      omega_rps: 0,
      power_w: 0,
    })),
    contact: {
      ...floorContact(spec, position, yaw, wet, undefined, spillCenter),
      normal_load_total_n: fn,
      front_load_n: 0.5 * fn,
      rear_load_n: 0.5 * fn,
      left_load_n: 0.5 * fn,
      right_load_n: 0.5 * fn,
      traction_force_n: 0,
      traction_fx_n: 0,
      traction_fy_n: 0,
      slip_ratio: 0,
      bumper_force_n: 0,
      friction_heat_w: 0,
    },
  };
}

function shortCodeFor(archetypeId: string): string {
  const map: Record<string, string> = {
    ackermann: "ACK",
    mecanum: "MEC",
    "quad-mammal": "DOG",
    "mobile-manipulator": "ARM",
    humanoid: "HUM",
    optimus: "OPT",
    "swerve-4": "SWV",
    "tracked-flipper": "TRK",
    "wheel-leg": "WLG",
    "balancer-2w": "BAL",
    "snake-crawler": "SNK",
    "hexapod-radial": "HEX",
    octopod: "OCT",
    "biped-point": "BIP",
    "quad-sprawl": "SPW",
    "diff-drive": "DIF",
    "omni-3": "OMN",
    "tri-wheel-stair": "TRI",
    "rocker-bogie": "RVR",
  };
  return map[archetypeId] ?? archetypeId.slice(0, 3).toUpperCase();
}

const ROSTER_COLORS = ["#e89b3c", "#47d4a8", "#59a9f8", "#e86694", "#a78bfa", "#34d399", "#fbbf24", "#38bdf8"];

function initialBodyControl(pos: Vec3, yaw: number): Pick<InternalRobot,
  "desired_pose_blender_m" | "raw_subgoal_blender_m" | "contact_point_world_m" | "lie_control" | "wm_fusion"> {
  const reference = { x: pos[0], y: pos[1], z: pos[2], yaw };
  return {
    desired_pose_blender_m: reference,
    raw_subgoal_blender_m: { ...reference },
    contact_point_world_m: null,
    lie_control: {
      log_error_norm: 0,
      pos_error_m: 0,
      rot_error_rad: 0,
      xi_error_6d: [0, 0, 0, 0, 0, 0],
      cayley_omega_h: 0,
      cayley_substeps: 1,
      cayley_admitted: true,
      power_w: 0,
      chart: "Identity",
    },
    wm_fusion: {
      used_wm: false,
      source: "baseline",
      frame_seq: 0,
      navigation_basis: "simulator-state",
      shield_basis: "simulator-state",
      collision_risk: 0,
      speed_scale: 1,
      evasion_offset_m: 0,
      min_clearance_m: 2,
      shield_active: false,
    },
  };
}

function buildRobot(
  id: string,
  archetypeId: string,
  color: string,
  startPos: Vec3,
  startYaw: number,
  patrol_route: string[],
  wps: KitchenWaypoint[],
  wetFloor = false,
  spillCenter?: [number, number],
): InternalRobot {
  const spec = ARCHETYPE_CATALOG[archetypeId] ?? ARCHETYPE_CATALOG["ackermann"]!;
  const goal_waypoint = patrol_route[0] ?? "receiving_dock_entry";
  const goal_pos_m: Vec3 = wps.find((w) => w.node === goal_waypoint)?.pos_m ?? [...startPos];
  const goal_yaw_rad = Math.atan2(goal_pos_m[1] - startPos[1], goal_pos_m[0] - startPos[0]);
  const robot: InternalRobot = {
    id,
    archetype_id: spec.id,
    kind: spec.id,
    label: spec.name,
    drive: `${spec.dof} DoF · ${spec.motionClass}`,
    short: shortCodeFor(spec.id),
    color,
    pose: { q: quatFromRpy(0, 0, startYaw), t: [...startPos] },
    roll_rad: 0,
    pitch_rad: 0,
    pitch_rate_rps: 0,
    roll_rate_rps: 0,
    yaw_rad: startYaw,
    linear_vel_mps: [0, 0, 0],
    angular_vel_rps: [0, 0, 0],
    ...initialBodyControl(startPos, startYaw),
    goal_waypoint,
    goal_pos_m: [...goal_pos_m],
    goal_yaw_rad,
    patrol_route,
    route_cursor: 0,
    active_path: planCorridorRoute(startPos, goal_pos_m),
    active_path_idx: 0,
    task: null,
    workArm: undefined,
    legContactRelief: undefined,
    worldCoastUnwind: undefined,
    payload: undefined,
    mission_leg: `patrol -> ${goal_waypoint}`,
    joints: {
      steer_rad: 0,
      wheel_spin_rad: 0,
      left_wheel_rad: 0,
      right_wheel_rad: 0,
      mech_clock_s: 0,
      gait_phase: 0,
      mast_yaw_rad: 0,
      mast_pitch_rad: 0,
      arm_joints_rad: [],
      gripper_open: 0.5,
      ee_pos_blender_m: [startPos[0] + 0.45, startPos[1], 0.95],
    },
    mechanics: initialMechanics(spec, startPos, startYaw, wetFloor, spillCenter),
  };
  syncArmDog(robot);
  syncMobileArm(robot);
  return robot;
}

function buildFleet(wps: KitchenWaypoint[], preset: "patrol" | "service"): InternalRobot[] {
  if (preset === "service") {
    return [
      buildRobot("optimus-01", "optimus", ROSTER_COLORS[0]!, [6.20, 3.55, 0], Math.atan2(3.077 - 3.55, 4.872 - 6.20), ["walkin_cooler_apron"], wps),
      buildRobot("g1-01", "g1", ROSTER_COLORS[1]!, [12.30, 9.20, 0], 0, ["combi_staging_north_entry"], wps),
      buildRobot("quad-arm-01", "quad-arm", ROSTER_COLORS[2]!, [6.95, 1.55, 0], 0, ["carrier_packout_apron"], wps),
    ];
  }
  return [
    buildRobot(
      "ackermann-tug-01",
      "ackermann",
      "#e89b3c",
      [7.362, 1.5, 0],
      Math.PI / 2,
      ["spine_mid_junction", "combi_staging_north_entry", "carrier_packout_apron", "receiving_dock_entry"],
      wps,
    ),
    buildRobot(
      "omni-courier-01",
      "mecanum",
      "#47d4a8",
      [7.362, 11.4, 0],
      -Math.PI / 2,
      ["walkin_cooler_apron", "combi_staging_north_entry", "dish_pit_return", "spine_mid_junction"],
      wps,
    ),
    buildRobot(
      "quadruped-spot-01",
      "quad-mammal",
      "#59a9f8",
      [7.4, 15.8, 0],
      -Math.PI / 2,
      ["spine_mid_junction", "walkin_freezer_apron", "carrier_packout_apron", "dish_pit_return"],
      wps,
    ),
    buildRobot(
      "mobile-manip-01",
      "mobile-manipulator",
      "#e86694",
      // Start between prep tables 2 and 4. The south combi exit is beyond the
      // sealed carriers, whose gaps are narrower than this robot's chassis.
      [4.60, 13.048, 0],
      0,
      ["combi_staging_north_entry", "dish_pit_return", "spine_mid_junction"],
      wps,
    ),
  ];
}

type RosterBounds = Pick<KitchenAabb, "min_m" | "max_m"> & {
  /** The box turned about the vertical (centre, half extents, heading); `min_m`/`max_m` then only bound it. */
  oriented?: { center_m: Vec3; half_m: Vec3; yaw_rad: number };
};

function rosterBounds(spec: ArchetypePhysicsSpec, position: Vec3, yaw: number, tilt = 0): RosterBounds {
  const {halfX, halfY} = dockedChassisFootprint(yaw, spec);
  // The root starts at the floor. A tilted tall chassis can reach beyond its level footprint.
  const lean = Math.min(1, tilt);
  const reach = spec.height_m * lean;
  const [x, y, z] = position;
  return {
    min_m: [x - halfX - reach, y - halfY - reach, z],
    max_m: [x + halfX + reach, y + halfY + reach, z + spec.height_m + Math.hypot(halfX, halfY) * lean + 0.04],
  };
}

export class CommissaryFleetController {
  private readonly enclosedMap: CommissaryManifest;
  private readonly serviceMap: CommissaryManifest;
  private sceneHandlesColdDoors = false;
  private sceneSweepsArticulatedRobots = false;
  private sceneSweepsFixtures = false;
  tick = 0;
  sim_time_s = 0;
  focal_robot = "ackermann-tug-01";
  hazards: HazardState = { speedrack_aisle: false, combi_door: false, walkin_door: false, wet_floor: false };
  robots: InternalRobot[];
  private nextSpawnSeq = 1;
  // Native contact keys reserve one and two million for walls and fixtures.
  private nextNativeBodyId = 3_000_000;
  private shiftMode: "hybrid" | "human" | null = null;
  private wasmPhysics: InstanceType<KitchenWasmBindings["WasmKitchenPhysics"]> | null = null;
  private nativeSpillCenter?: [number, number];
  private lastObsKey = "";
  private motionAcceptance: ((start: FleetPacket, proposed: FleetPacket) => ReadonlyMap<string, number>) | null = null;
  private activeBackend: "rust-wasm-delassus-frob-lie" | "ts-delassus-se3-fallback" = "ts-delassus-se3-fallback";
  private armDogVariant: "authored" | "spot" = "authored";
  private worldFleet: WorldPhysics | null = null;
  movingFixtures?: FixtureMotion[];
  fixtureStepS = 0;
  /** Nominal place before a loaded heading retry, in world metres and radians. */
  private worldDocking = new Map<string, Vec3>();
  private loadedHeading = new Map<string, LoadedHeading>();
  private loadedStanceReset = new Map<string, LoadedStanceReset>();
  /** How long each empty arm-dog has stood folding its arm before setting off [s] (0 when not). */
  private worldFolding = new Map<string, number>();
  /** The arm angles a task holds on a humanoid (figure link names), from the posed work grip; null when no task
   * holds its arms. Set by the page, which owns the posed figures. */
  armPosture: ((robotId: string) => Record<string, number> | null) | null = null;

  /**
   * Stand the legged robots (G1, Optimus, quad-arm) in FrankenSim's world: from the next step their base and every
   * joint come from their whole-body controllers acting in it, and the planar step only predicts the motion the scene
   * accepts. `null` returns them to the planar mechanics.
   */
  useWorldPhysics(fleet: WorldPhysics | null) {
    if (this.worldFleet && this.worldFleet !== fleet) this.worldFleet.dispose();
    if (this.worldFleet !== fleet) {
      // A new world (or none) starts the robots' travel afresh: kept, a world attached again later read the jump from
      // where its robots last stood as travel. So does who it holds on a place to stand.
      this.clearWorldHistory();
      for (const robot of this.robots) {
        this.clearWorldPose(robot);
        robot.worldCoastUnwind = undefined;
        if (fleet && robot.archetype_id === "optimus") robot.legContactRelief = undefined;
      }
    }
    this.worldFleet = fleet;
  }

  get worldPhysics(): WorldPhysics | null {
    return this.worldFleet;
  }

  /** Select the physical arm-dog body variant so packet grip telemetry (`ee_pos_blender_m`) matches the active figure. */
  setArmDogBody(variant: "authored" | "spot") {
    this.armDogVariant = variant;
    for (const robot of this.robots) this.applyArmDogVariant(robot);
  }

  /** Whether a robot turning at the last waypoint before its dock may walk in: turned to the dock and on the apron, or
   * a walker in FrankenSim's world that has marked time just short of it, on a line to the dock as good as the apron's. */
  private atApron(robot: InternalRobot, apron: Vec3, away: number, dt: number): boolean {
    const task = robot.task!, turned = Math.abs(wrapAngle(task.dockYaw - robot.yaw_rad)) < APRON_YAW_RAD;
    if (turned && away < APRON_RADIUS_M) return true;
    const [x, y] = robot.pose.t, [gx, gy] = robot.goal_pos_m;
    const dx = gx - apron[0], dy = gy - apron[1], length = Math.hypot(dx, dy);
    const beside = length > 0 ? Math.abs((x - apron[0]) * dy - (y - apron[1]) * dx) / length : Infinity;
    const near = turned && away < APRON_STALL_REACH_M && beside < APRON_RADIUS_M &&
      ARCHETYPE_CATALOG[robot.archetype_id]?.motionClass === "legged" && !!this.worldFleet?.has(robot.id);
    task.apronStallS = near ? (task.apronStallS ?? 0) + dt : 0;
    return task.apronStallS >= APRON_STALL_S;
  }

  private applyArmDogVariant(robot: InternalRobot) {
    if (robot.archetype_id !== "quad-arm") {
      delete robot.joints.arm_dog_body;
      return;
    }
    if (this.armDogVariant === "spot") robot.joints.arm_dog_body = "spot";
    else delete robot.joints.arm_dog_body;
    syncArmDog(robot);
  }

  /** Give the patrol timed routes around each other. For the visitor's patrol only: recorded studies, seeded worlds and
   * replays keep the corridor routes they were made with. */
  private traffic: PatrolTraffic | undefined;
  routePatrolTraffic() {
    if (this.preset === "patrol" && !this.patrolWorld) this.traffic = new PatrolTraffic();
  }

  /** Plan for the robots the planar patrol drives. A service shift has its own traffic. */
  private planPatrolTraffic(obstacles: KitchenAabb[]) {
    if (!this.traffic || this.shiftMode) return;
    this.traffic.update(this.sim_time_s, {
      width: this.map.room_width_m, depth: this.map.room_depth_m, boxes: obstacles,
      key: obstacles.map(o => `${o.id}:${o.min_m[0].toFixed(3)},${o.min_m[1].toFixed(3)}`).join(";"),
    }, this.robots.filter(r => !r.task).map(r => {
      // The whole robot, even where the scene checks its links one by one: a base alone could turn where its arm cannot.
      const spec = loadedSpec(r), rect = chassisRect(r.pose.t, r.yaw_rad, spec);
      return {id: r.id, x: r.pose.t[0], y: r.pose.t[1], yaw: r.yaw_rad, height: spec.height_m,
        // An arm reaches past the base that the floor contact knows about.
        length: Math.max(rect.length, spec.hull_half_len_m), width: Math.max(rect.width, spec.hull_half_wid_m),
        speed: spec.max_speed_mps, motion: spec.motionClass, goal: [r.goal_pos_m[0], r.goal_pos_m[1]] as const};
    }));
  }

  constructor(
    map: CommissaryManifest = BUILTIN_COMMISSARY,
    readonly preset: "patrol" | "service" = "patrol",
    private readonly scenePlacementClear?: (bounds: RosterBounds, replacedId?: string) => boolean,
    private readonly useWasm = true,
    private readonly navigationMap: "fixed-map" | "scene" = "scene",
    readonly patrolWorld?: PatrolWorld,
    private readonly recordLateralEncoders = false,
  ) {
    this.enclosedMap = map;
    this.serviceMap = map.service_static_aabbs ? { ...map, static_aabbs: map.service_static_aabbs } : map;
    this.shiftMode = preset === "service" ? "hybrid" : null;
    this.robots = [];
    this.reset();
    if (this.useWasm) void initKitchenWasm();
  }

  get map(): CommissaryManifest {
    return this.shiftMode && this.sceneHandlesColdDoors ? this.serviceMap : this.enclosedMap;
  }

  /** Bind the native solver before the first exposure so its availability is known at tick zero. */
  initializeNativeMechanics(): boolean {
    if (this.wasmPhysics) return true;
    const native = this.useWasm ? getKitchenWasmBindings()?.WasmKitchenPhysics : undefined;
    if (!native || typeof native.prototype.last_drive_effort !== "function" ||
        typeof native.prototype.save_suspensions !== "function" || typeof native.prototype.restore_suspensions !== "function" ||
        typeof native.prototype.accept_stopped_suspension !== "function") return false;
    try {
      this.wasmPhysics = new native();
      this.activeBackend = "rust-wasm-delassus-frob-lie";
      return true;
    } catch {
      return false;
    }
  }

  private clearWorldPose(robot: InternalRobot) {
    if (!robot.joints.physics) return;
    robot.joints.physics = undefined;
    robot.joints.world_root = undefined;
    robot.joints.world_settled = undefined;
    robot.joints.leg_angles_rad = undefined;
  }

  private worldHistoryMaps() {
    return [this.worldStill, this.worldTravel, this.worldTravelAt, this.worldTravelVel,
      this.worldDocking, this.loadedHeading, this.loadedStanceReset, this.worldFolding, this.worldAngles, this.worldPoses];
  }

  private clearWorldHistory(id?: string) {
    for (const map of this.worldHistoryMaps()) {
      if (id === undefined) map.clear();
      else map.delete(id);
    }
    if (id === undefined) {
      this.worldTrail.length = 0;
      this.worldFall = null;
    } else this.worldFleet?.retire(id);
  }

  reset() {
    this.worldFleet?.reset();
    this.traffic?.reset();
    this.movingFixtures = undefined;
    this.clearWorldHistory();
    this.tick = 0;
    this.sim_time_s = 0;
    this.hazards = { speedrack_aisle: false, combi_door: false, walkin_door: false, wet_floor: false };
    this.robots = this.shiftMode === "human" ? [] : buildFleet(this.map.waypoints, this.shiftMode ? "service" : this.preset);
    for (const robot of this.robots) this.applyArmDogVariant(robot);
    if (this.patrolWorld && !this.shiftMode) {
      this.robots = this.robots.map(r => this.seedPatrolRobot(r));
      this.checkPatrolStart();
    }
    this.focal_robot = this.robots[0]?.id ?? "";
    this.nextSpawnSeq = 1;
    this.nextNativeBodyId = 3_000_000;
    if (this.shiftMode === "hybrid") {
      for (const robot of this.robots) this.setTaskPath(robot.id, [robot.pose.t], "Service staging");
    }
    this.wasmPhysics?.clear_state();
    this.lastObsKey = "";
    this.refreshPatrolClearances();
  }

  /** Cameras can expose a frame immediately after a roster change, before the first control tick. */
  private refreshPatrolClearances() {
    if (this.shiftMode) return;
    const obstacles = this.activeObstacles(), peers = clearancePeers(this.robots, this.sceneSweepsArticulatedRobots);
    for (const robot of this.robots) {
      const spec = loadedSpec(robot, this.sceneSweepsArticulatedRobots);
      robot.wm_fusion.min_clearance_m = computeClearanceAndRepulsion(
        robot.pose.t, robot.yaw_rad, spec, robot.id, obstacles, peers, this.map, this.usesPatrolFootprint(robot),
      ).minClear;
    }
  }

  private usesPatrolFootprint(robot: InternalRobot, inWorld = this.worldFleet?.has(robot.id) ?? false): boolean {
    return !this.shiftMode && !robot.task && !inWorld;
  }

  /** Ground truth for the current accepted planar pose, after drive and contact have both advanced. */
  patrolCameraClearance(robotId: string): number | undefined {
    const robot = this.robots.find(r => r.id === robotId);
    if (!robot || !this.usesPatrolFootprint(robot)) return undefined;
    const spec = loadedSpec(robot, this.sceneSweepsArticulatedRobots);
    const stationary = physicalFixtures(this.activeObstacles(), this.movingFixtures !== undefined);
    const gap = computeClearanceAndRepulsion(robot.pose.t, robot.yaw_rad, spec, robotId, stationary,
      clearancePeers(this.robots, this.sceneSweepsArticulatedRobots), this.map, true).minClear;
    return movingClearance(chassisRect(robot.pose.t, robot.yaw_rad, spec), spec.height_m + .04, this.movingFixtures, gap);
  }

  get serviceMode(): "hybrid" | "human" | null {
    return this.shiftMode;
  }

  startServiceShift(mode: "hybrid" | "human"): void {
    this.shiftMode = mode;
    this.reset();
  }

  selectFocal(robotId: string) {
    if (!this.robots.some((r) => r.id === robotId)) throw new Error(`unknown robot ${robotId}`);
    this.focal_robot = robotId;
  }

  private seedPatrolRobot(body: InternalRobot) {
    const member = patrolRobot(this.patrolWorld!.seed, body.id, body.pose.t, body.yaw_rad, body.patrol_route);
    const robot = buildRobot(body.id, body.archetype_id, body.color, member.position, member.yaw,
      member.route, this.map.waypoints, this.hazards.wet_floor, this.patrolWorld!.wetCenterM);
    robot.patrolStartDelayS = member.delayS;
    return robot;
  }

  checkPatrolStart() {
    if (!this.patrolWorld || this.shiftMode || this.tick !== 0) return;
    for (const r of this.robots) {
      if (!this.seededStartClear(r)) {
        throw new Error(`Excluded patrol seed ${this.patrolWorld.seed}: ${r.id} obstructed at tick zero`);
      }
    }
  }

  /**
   * The patrol family's exclusion rule (`PATROL_FAMILY.exclusion`): a seeded start is refused when its chassis overlaps
   * a physical obstacle, wall or peer. The chassis is its turned rectangle (`chassisRect`, with the docked footprint's
   * 8 mm placement margin), tested against the room, each active obstacle and each peer's rectangle, and against the
   * scene's solids through a turned probe. The axis-aligned bounds of a turned chassis refused 16 of seeds 0-60 whose
   * chassis touched nothing (all mobile-manip-01, between prep tables 2 and 4).
   */
  private seededStartClear(robot: InternalRobot): boolean {
    const spec = ARCHETYPE_CATALOG[robot.archetype_id]!, margin = 0.008;
    const chassis = chassisRect(robot.pose.t, robot.yaw_rad, spec);
    const rect = { ...chassis, length: chassis.length + margin, width: chassis.width + margin };
    const z0 = robot.pose.t[2], z1 = z0 + spec.height_m + 0.04;
    const extentX = rect.length * Math.abs(rect.c) + rect.width * Math.abs(rect.s);
    const extentY = rect.length * Math.abs(rect.s) + rect.width * Math.abs(rect.c);
    for (const sx of [-1, 1]) for (const sy of [-1, 1]) {
      const x = rect.x + sx * rect.length * rect.c - sy * rect.width * rect.s;
      const y = rect.y + sx * rect.length * rect.s + sy * rect.width * rect.c;
      if (!(x >= 0 && y >= 0 && x <= this.map.room_width_m && y <= this.map.room_depth_m)) return false;
    }
    const boxRect = (b: KitchenAabb): FloorRect => ({ x: (b.min_m[0] + b.max_m[0]) / 2, y: (b.min_m[1] + b.max_m[1]) / 2,
      c: 1, s: 0, length: (b.max_m[0] - b.min_m[0]) / 2, width: (b.max_m[1] - b.min_m[1]) / 2 });
    if (this.activeObstacles().some(b => z0 < b.max_m[2] && z1 >= b.min_m[2] && floorRectGap(rect, boxRect(b)).gap <= 0)) {
      return false;
    }
    for (const peer of this.robots) {
      if (peer.id === robot.id) continue;
      const other = chassisRect(peer.pose.t, peer.yaw_rad, ARCHETYPE_CATALOG[peer.archetype_id]!);
      if (floorRectGap(rect, { ...other, length: other.length + margin, width: other.width + margin }).gap <= 0) return false;
    }
    const center: Vec3 = [rect.x, rect.y, (z0 + z1) / 2];
    return this.scenePlacementClear?.({ min_m: [rect.x - extentX, rect.y - extentY, z0], max_m: [rect.x + extentX, rect.y + extentY, z1],
      oriented: { center_m: center, half_m: [rect.length, rect.width, (z1 - z0) / 2], yaw_rad: robot.yaw_rad } }, robot.id) ?? true;
  }

  private placementClear(bounds: RosterBounds, replacedId?: string): boolean {
    const lo = bounds.min_m, hi = bounds.max_m;
    if (!(lo[0] >= 0 && lo[1] >= 0 && hi[0] <= this.map.room_width_m && hi[1] <= this.map.room_depth_m)) return false;
    const intersects = (other: RosterBounds) =>
      lo[0] <= other.max_m[0] && hi[0] >= other.min_m[0] && lo[1] <= other.max_m[1] && hi[1] >= other.min_m[1] &&
      lo[2] < other.max_m[2] && hi[2] >= other.min_m[2];
    if (this.activeObstacles().some(intersects)) return false;
    for (const peer of this.robots) {
      if (peer.id === replacedId) continue;
      const spec = ARCHETYPE_CATALOG[peer.archetype_id]!;
      if (intersects(rosterBounds(spec, peer.pose.t, peer.yaw_rad, Math.hypot(peer.roll_rad, peer.pitch_rad)))) return false;
    }
    return this.scenePlacementClear?.(bounds, replacedId) ?? true;
  }

  /** Replace an active body with one of the landing-page models. */
  setRobotArchetype(robotId: string, archetypeId: string) {
    const spec = ARCHETYPE_CATALOG[archetypeId];
    if (!spec) throw new Error(`unknown archetype ${archetypeId}`);
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) throw new Error(`unknown robot ${robotId}`);
    if (robot.archetype_id === spec.id) {
      // Selecting the body already on screen preserves its accepted motor state and payload.
      Object.assign(robot.mechanics.contact, floorContact(loadedSpec(robot), robot.pose.t, robot.yaw_rad, this.hazards.wet_floor, robot.mechanics.contact,
        this.shiftMode ? undefined : this.patrolWorld?.wetCenterM));
      return;
    }
    const bounds = rosterBounds(spec, robot.pose.t, robot.yaw_rad, Math.hypot(robot.roll_rad, robot.pitch_rad));
    if (!this.placementClear(bounds, robotId)) throw new Error(`No room for ${spec.name} at ${robotId}'s current pose`);
    this.traffic?.forget(robotId);
    this.clearWorldHistory(robotId);
    this.clearWorldPose(robot);
    robot.nativeBodyId = undefined;
    robot.archetype_id = spec.id;
    robot.kind = spec.id;
    robot.label = spec.name;
    robot.drive = `${spec.dof} DoF · ${spec.motionClass}`;
    robot.short = shortCodeFor(spec.id);
    Object.assign(robot, initialBodyControl(robot.pose.t, robot.yaw_rad));
    if (this.shiftMode) {
      robot.wm_fusion.min_clearance_m = computeClearanceAndRepulsion(
        robot.pose.t, robot.yaw_rad, spec, robotId, this.activeObstacles(), clearancePeers(this.robots), this.map,
        this.usesPatrolFootprint(robot),
      ).minClear;
    } else {
      this.refreshPatrolClearances();
    }
    robot.mechanics = initialMechanics(spec, robot.pose.t, robot.yaw_rad, this.hazards.wet_floor,
      this.shiftMode ? undefined : this.patrolWorld?.wetCenterM);
    robot.joints.gait_blend = undefined;
    robot.joints.impact_brace = undefined;
    robot.joints.waist_yaw_rad = undefined;
    robot.joints.mecanum_side_rad = undefined;
    robot.joints.arm_control = undefined;
    robot.joints.leg_angles_rad = undefined;
    robot.joints.arm_joints_rad = [];
    robot.workArm = undefined;
    robot.legContactRelief = undefined;
    robot.worldCoastUnwind = undefined;
    robot.payload = undefined;
    if (robot.task) {
      const canFace = spec.motionClass === "legged" || spec.motionClass === "holonomic";
      const canReverse = spec.motionClass === "ackermann" || spec.motionClass === "diff";
      const humanoid = spec.id === "g1" || spec.id === "optimus";
      robot.task = {
        dockYaw: robot.task.dockYaw,
        toleranceM: robot.task.toleranceM,
        precision: robot.task.precision,
        holding: false,
        faceDockOnApproach: canFace ? robot.task.faceDockOnApproach : false,
        ...(canReverse && robot.task.reverseWaypoint !== undefined ? { reverseWaypoint: robot.task.reverseWaypoint } : {}),
        ...(humanoid && robot.task.balanceReach ? { balanceReach: true } : {}),
      };
    }
    this.applyArmDogVariant(robot);
    syncMobileArm(robot);
  }

  /** Spawn an additional landing-page archetype into a clear corridor cell (up to 8 active). */
  addRobot(archetypeId: string, idOverride?: string, staging?: {position: Vec3; yaw: number}): string {
    if (this.shiftMode === "human") throw new Error("Start a mixed crew to add a robot");
    const spec = ARCHETYPE_CATALOG[archetypeId];
    if (!spec) throw new Error(`unknown archetype ${archetypeId}`);
    if (this.robots.length >= 8) throw new Error("Maximum 8 concurrent kitchen robots reached");
    let idx = this.nextSpawnSeq;
    let id = idOverride ?? `${archetypeId}-${String(idx).padStart(2, "0")}`;
    while (this.robots.some((r) => r.id === id)) {
      if (idOverride !== undefined) throw new Error(`duplicate robot ${id}`);
      id = `${archetypeId}-${String(++idx).padStart(2, "0")}`;
    }
    const spawnSpots: Vec3[] = [
      [7.362, 4.2, 0],
      [9.6, 7.2, 0],
      [7.362, 13.0, 0],
      [3.9, 15.18, 0],
      [13.8, 12.6, 0],
      [9.6, 17.0, 0],
      ...this.map.waypoints.map(wp => wp.pos_m),
    ];
    const atStaging = staging && this.placementClear(rosterBounds(spec, staging.position, staging.yaw));
    const yaw = atStaging ? staging.yaw : Math.PI / 2;
    const spot = atStaging ? staging.position : spawnSpots.find(pos => this.placementClear(rosterBounds(spec, pos, yaw)));
    if (!spot) throw new Error(`No clear corridor placement for ${spec.name}`);
    const routes = [
      ["blast_chiller_dock", "carrier_packout_apron", "walkin_cooler_apron", "spine_mid_junction"],
      ["spine_mid_junction", "combi_staging_north_entry", "dish_pit_return", "walkin_freezer_apron"],
      ["carrier_packout_apron", "combi_rollin_1_dock", "receiving_dock_entry", "spine_mid_junction"],
    ];
    const route = routes[idx % routes.length]!;
    const color = ROSTER_COLORS[this.robots.length % ROSTER_COLORS.length]!;
    const robot = buildRobot(id, archetypeId, color, spot, yaw, route, this.map.waypoints, this.hazards.wet_floor,
      this.shiftMode ? undefined : this.patrolWorld?.wetCenterM);
    const added = this.patrolWorld && !this.shiftMode && !staging && this.tick === 0 ? this.seedPatrolRobot(robot) : robot;
    if (added !== robot && !this.seededStartClear(added)) {
      throw new Error(`Excluded patrol seed ${this.patrolWorld!.seed}: ${id} obstructed at tick zero`);
    }
    this.applyArmDogVariant(added);
    this.robots.push(added);
    this.nextSpawnSeq = idx + 1;
    this.focal_robot = id;
    this.refreshPatrolClearances();
    return id;
  }

  removeRobot(robotId: string) {
    if (this.robots.length <= 1) throw new Error("Keep at least one robot in the kitchen");
    const idx = this.robots.findIndex((r) => r.id === robotId);
    if (idx < 0) throw new Error(`unknown robot ${robotId}`);
    this.robots.splice(idx, 1);
    this.traffic?.forget(robotId);
    this.clearWorldHistory(robotId);
    this.refreshPatrolClearances();
    if (this.focal_robot === robotId) this.focal_robot = this.robots[0]!.id;
  }

  toggleHazard(hazard: HazardKey, active: boolean) {
    if (!(hazard in this.hazards)) throw new Error(`unknown hazard ${hazard}`);
    if (this.hazards[hazard] === active) return;
    this.hazards[hazard] = active;
    if (this.tick === 0 && hazard === "wet_floor") {
      for (const robot of this.robots) {
        Object.assign(robot.mechanics.contact, floorContact(loadedSpec(robot), robot.pose.t, robot.yaw_rad, active,
          robot.mechanics.contact, this.shiftMode ? undefined : this.patrolWorld?.wetCenterM));
      }
    }
    this.refreshPatrolClearances();
  }

  /** Apply choreographed traffic, friction, or obstacle test scenarios cleanly. */
  setScenario(scenario: "shift" | "squeeze" | "wet_skid" | "blocked_aisle") {
    if (scenario === "shift") {
      this.hazards = { speedrack_aisle: false, combi_door: false, walkin_door: false, wet_floor: false };
      const defaults = ["spine_mid_junction", "walkin_cooler_apron", "combi_staging_north_entry", "carrier_packout_apron"];
      this.robots.forEach((r, idx) => this.setGoalWaypoint(r.id, defaults[idx % defaults.length]!));
      this.refreshPatrolClearances();
      return;
    }
    if (scenario === "squeeze") {
      this.hazards = { speedrack_aisle: true, combi_door: false, walkin_door: false, wet_floor: false };
      const tightNodes = ["spine_mid_junction", "combi_staging_north_entry", "spine_mid_junction", "combi_staging_north_entry"];
      this.robots.forEach((r, idx) => {
        const target = tightNodes[idx % tightNodes.length]!;
        this.setGoalWaypoint(r.id, target);
      });
      this.refreshPatrolClearances();
      return;
    }
    if (scenario === "wet_skid") {
      this.hazards = { speedrack_aisle: false, combi_door: false, walkin_door: false, wet_floor: true };
      const obs = this.activeObstacles();
      this.worldFleet?.reset();
      this.traffic?.reset();
      this.clearWorldHistory();
      this.robots.forEach((r, idx) => {
        const fromSouth = idx % 2 === 0;
        const laneX = 7.18 + (idx % 2) * 0.36;
        const startY = fromSouth ? 6.2 - Math.floor(idx / 2) * 1.15 : 11.4 + Math.floor(idx / 2) * 1.15;
        const pos: Vec3 = [laneX, startY, 0];
        const spec = ARCHETYPE_CATALOG[r.archetype_id] ?? ARCHETYPE_CATALOG.ackermann!;
        pushOutOfAabbs(pos, spec.collision_radius_m + 0.08, obs);
        const yaw = fromSouth ? Math.PI / 2 : -Math.PI / 2;
        this.clearWorldPose(r);
        r.nativeBodyId = undefined;
        r.pose = { q: quatFromRpy(0, 0, yaw), t: pos };
        r.yaw_rad = yaw;
        r.roll_rad = 0;
        r.pitch_rad = 0;
        r.roll_rate_rps = 0;
        r.pitch_rate_rps = 0;
        r.linear_vel_mps = [0, 0, 0];
        r.angular_vel_rps = [0, 0, 0];
        Object.assign(r, initialBodyControl(pos, yaw));
        r.mechanics = initialMechanics(spec, pos, yaw, true, this.shiftMode ? undefined : this.patrolWorld?.wetCenterM);
        r.legContactRelief = undefined;
        r.worldCoastUnwind = undefined;
        r.workArm = undefined;
        r.joints.gait_blend = undefined;
        r.joints.impact_brace = undefined;
        r.joints.waist_yaw_rad = undefined;
        r.joints.mecanum_side_rad = undefined;
        r.joints.arm_control = undefined;
        r.joints.leg_angles_rad = undefined;
        r.joints.arm_joints_rad = [];
        this.applyArmDogVariant(r);
        syncMobileArm(r);
        this.setGoalPosition(r.id, [laneX, fromSouth ? 11.4 : 6.1, 0]);
      });
      this.wasmPhysics?.clear_state();
      this.lastObsKey = "";
      this.refreshPatrolClearances();
      return;
    }
    if (scenario === "blocked_aisle") {
      this.hazards = { speedrack_aisle: true, combi_door: true, walkin_door: true, wet_floor: true };
      const nodes = ["combi_rollin_1_dock", "walkin_cooler_apron", "blast_chiller_dock", "spine_mid_junction"];
      this.robots.forEach((r, idx) => this.setGoalWaypoint(r.id, nodes[idx % nodes.length]!));
      this.refreshPatrolClearances();
    }
  }

  setGoalWaypoint(robotId: string, waypoint: string) {
    const wp = this.map.waypoints.find((w) => w.node === waypoint);
    if (!wp) throw new Error(`unknown waypoint ${waypoint}`);
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) throw new Error(`unknown robot ${robotId}`);
    robot.task = null;
    robot.active_path = planCorridorRoute([robot.pose.t[0], robot.pose.t[1], 0], wp.pos_m);
    robot.active_path_idx = 0;
    robot.goal_waypoint = waypoint;
    robot.goal_pos_m = [...wp.pos_m];
    robot.mission_leg = `direct -> ${waypoint}`;
  }

  setGoalPosition(robotId: string, pos: Vec3) {
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) throw new Error(`unknown robot ${robotId}`);
    robot.task = null;
    const clamped: Vec3 = [
      Math.max(0.45, Math.min(this.map.room_width_m - 0.45, pos[0])),
      Math.max(0.45, Math.min(this.map.room_depth_m - 0.45, pos[1])),
      0,
    ];
    robot.active_path = planCorridorRoute([robot.pose.t[0], robot.pose.t[1], 0], clamped);
    robot.active_path_idx = 0;
    robot.goal_waypoint = "custom_pose";
    robot.goal_pos_m = clamped;
    robot.mission_leg = `custom (${clamped[0].toFixed(2)}, ${clamped[1].toFixed(2)})`;
  }

  /** Follow the floor route. Differential and Ackermann drives can explicitly
   * back along the final segment, keeping the front toward the bay. */
  setTaskPath(robotId: string, waypoints: Vec3[], label: string, docking?: {
    yaw?: number; toleranceM: number; faceDockOnApproach?: DockFacing; reverseApproach?: boolean;
    /** An explicit single-goal wheel maneuver. Ordinary reverse approaches never select it. */
    sidestep?: SidestepIntent;
    retryEmptyStance?: boolean;
    /** Counter the forward moment of a single extended arm at a work surface. */
    balanceReach?: boolean;
  }): void {
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) throw new Error(`unknown robot ${robotId}`);
    if (docking && ((docking.yaw !== undefined && !Number.isFinite(docking.yaw)) ||
      !Number.isFinite(docking.toleranceM) || docking.toleranceM <= 0)) {
      throw new Error("station docking requires a finite yaw and positive distance tolerance");
    }
    const path = waypoints.map(([x, y]): Vec3 => {
      if (!Number.isFinite(x) || !Number.isFinite(y)) throw new Error("task waypoint must be finite");
      return [Math.max(0.45, Math.min(this.map.room_width_m - 0.45, x)), Math.max(0.45, Math.min(this.map.room_depth_m - 0.45, y)), 0];
    });
    if (!path.length) path.push([robot.pose.t[0], robot.pose.t[1], 0]);
    const goal = path[path.length - 1]!;
    const motion = ARCHETYPE_CATALOG[robot.archetype_id]?.motionClass;
    const backOut = docking?.reverseApproach === true;
    if (backOut && motion !== "ackermann" && motion !== "diff") {
      throw new Error("reverse approach requires an Ackermann or differential drive");
    }
    const intent = docking?.sidestep;
    if (intent && (backOut || waypoints.length !== 1 || docking.yaw === undefined ||
        (robot.archetype_id !== "ackermann" && robot.archetype_id !== "diff-drive"))) {
      throw new Error("sidestep requires a single oriented dock, supported wheel chassis and distinct maneuver intent");
    }
    let dockYaw = robot.yaw_rad;
    for (let i = path.length - 2; i >= -1; i--) {
      const from = i < 0 ? robot.pose.t : path[i]!;
      if (Math.hypot(goal[0] - from[0], goal[1] - from[1]) > 1e-6) {
        dockYaw = Math.atan2(goal[1] - from[1], goal[0] - from[0]);
        if (backOut) dockYaw = wrapAngle(dockYaw + Math.PI);
        break;
      }
    }
    // Returning a retracted wrist to its first waypoint reissues the floor
    // route. It must not give a stalled approach another set of foot placements.
    const sameDock = docking?.retryEmptyStance && robot.task?.retry && robot.goal_waypoint === label &&
      robot.task.dockYaw === (docking.yaw ?? dockYaw) && robot.task.toleranceM === docking.toleranceM &&
      robot.goal_pos_m[0] === goal[0] && robot.goal_pos_m[1] === goal[1];
    const retry = sameDock ? robot.task?.retry : undefined;
    const interrupted = robot.task?.sidestep && !robot.task.sidestep.status().complete;
    const brakeBeforeRoute = interrupted || robot.task?.brakeBeforeRoute;
    robot.active_path = path;
    robot.active_path_idx = 0;
    robot.goal_pos_m = [...goal];
    robot.goal_waypoint = label;
    robot.mission_leg = label;
    robot.task = { dockYaw: docking?.yaw ?? dockYaw, toleranceM: docking?.toleranceM ?? TASK_WAYPOINT_RADIUS_M,
      precision: !!docking, holding: false,
      ...(intent ? {sidestep: new SidestepRun(intent, {x: robot.pose.t[0], y: robot.pose.t[1],
        yawRad: robot.yaw_rad}, this.sim_time_s)} : brakeBeforeRoute ? {brakeBeforeRoute: true} : {}),
      ...(docking?.balanceReach && { balanceReach: true }),
      ...(docking?.retryEmptyStance && { retry: {attempts: retry?.attempts ?? 0, returns: retry?.returns ?? 0, stillS: 0, centredS: 0} }),
      ...(backOut ? {reverseWaypoint: path.length - 1} : {}),
      faceDockOnApproach: (motion === "legged" || motion === "holonomic") && (docking?.faceDockOnApproach ?? false) };
  }

  sidestepStatus(robotId: string) {
    return this.robots.find(r => r.id === robotId)?.task?.sidestep?.status();
  }

  /** Last body twist dispatched to the actuator loop, in m/s and rad/s. */
  lastDriveRequest(robotId: string) {
    const pending = (this.robots.find(r => r.id === robotId) as (InternalRobot & {
      _pendingCmd?: {cmdVx: number; cmdVy: number; cmdWz: number};
    }) | undefined)?._pendingCmd;
    return pending && {vx: pending.cmdVx, vy: pending.cmdVy, omega: pending.cmdWz};
  }

  stopSidestep(robotId: string) {
    this.robots.find(r => r.id === robotId)?.task?.sidestep?.interrupt("interrupted", this.tick);
  }

  isTaskDocked(robotId: string): boolean {
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) throw new Error(`unknown robot ${robotId}`);
    const task = robot.task;
    const retryActive = Boolean(
      task?.retry && this.worldFleet?.has(robot.id) &&
      (robot.archetype_id === "g1" || robot.archetype_id === "optimus") &&
      !(robot.payload?.mass_kg ?? 0),
    );
    return !!task && (task.sidestep ? task.sidestep.status().complete : task.holding) &&
      robot.joints.world_settled !== false && (!retryActive || centredForReach(task.retry!))
      && Math.hypot(robot.pose.t[0] - robot.goal_pos_m[0], robot.pose.t[1] - robot.goal_pos_m[1]) <= task.toleranceM
      && ((!task.sidestep && ARCHETYPE_CATALOG[robot.archetype_id]?.motionClass === "ackermann") ||
        Math.abs(wrapAngle(task.dockYaw - robot.yaw_rad)) < TASK_DOCK_YAW_RAD)
      && Math.hypot(...robot.linear_vel_mps) < 0.025 && Math.abs(robot.angular_vel_rps[2]) < 0.055;
  }

  /** Keep an accepted arm grasp (6-axis arm-dog or 7-axis mobile arm) until released or replaced. */
  setWorkArmCommand(robotId: string, command: { angles: number[]; opening: number } | undefined): void {
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot || (robot.archetype_id !== "quad-arm" && robot.archetype_id !== "mobile-manipulator")) {
      throw new Error(`no work arm on ${robotId}`);
    }
    const expectedDof = robot.archetype_id === "mobile-manipulator" ? MOBILE_ARM_DOF : 6;
    // A jaw read from FrankenSim's world can sit a hair past its stop (a servo's rounding): within 1e-3 it is the stop.
    if (command && (command.angles.length !== expectedDof || !command.angles.every(Number.isFinite)
        || !Number.isFinite(command.opening) || command.opening < -1e-3 || command.opening > 1 + 1e-3)) {
      throw new Error(`work arm requires ${expectedDof} finite joint angles and a normalized jaw opening`);
    }
    robot.workArm = command ? { angles: [...command.angles], opening: Math.max(0, Math.min(1, command.opening)) } : undefined;
    syncArmDog(robot);
    // While the scene owns acceptance, retain the start of the sweep. The next
    // mechanics step proposes the new arm and jaw positions against the actual solids.
    if (!this.motionAcceptance) syncMobileArm(robot);
  }

  /** Unload one blocked leg along its measured 3D contact normal during a separation step. */
  setLegContactRelief(robotId: string, contact: LegContactRelief | undefined): void {
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) return;
    robot.legContactRelief = contact && (robot.archetype_id === "quad-arm" ||
      (robot.archetype_id === "optimus" && !robot.payload && !this.worldFleet?.has(robotId)))
      ? { leg: contact.leg, normal: [contact.normal[0], contact.normal[1], contact.normal[2]] }
      : undefined;
  }

  /** Allow a world robot that coasted past its accepted contact pose to translate back toward it along a separating command. */
  setWorldCoastUnwind(robotId: string, velocityBody: readonly [number, number] | undefined): void {
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) return;
    robot.worldCoastUnwind = velocityBody && this.worldFleet?.has(robotId) &&
      Number.isFinite(velocityBody[0]) && Number.isFinite(velocityBody[1])
      ? [velocityBody[0], velocityBody[1]]
      : undefined;
  }

  /** Attach a point load at measured chassis-local forward, left and height coordinates, in metres. */
  setPayload(robotId: string, kg: number, bodyOffset: Vec3 = [0, 0, 0], counterbalance = false): void {
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) throw new Error(`unknown robot ${robotId}`);
    if (!Number.isFinite(kg) || kg < 0 || bodyOffset.length !== 3 || !bodyOffset.every(Number.isFinite)) {
      throw new Error("payload requires a nonnegative mass and three finite body coordinates");
    }
    robot.payload = kg > 0 ? { mass_kg: kg, offset_body_m: [...bodyOffset], ...(counterbalance && {counterbalance}) } : undefined;
    if (kg > 0 && robot.archetype_id === "optimus") robot.legContactRelief = undefined;
  }

  /** The scene may limit each proposed body motion to its continuous, collision-free fraction. */
  setMotionAcceptance(
    acceptance: ((start: FleetPacket, proposed: FleetPacket) => ReadonlyMap<string, number>) | null,
    scene?: { coldRoomDoors: boolean; articulatedRobots?: boolean; movingFixtures?: boolean },
  ): void {
    this.motionAcceptance = acceptance;
    this.movingFixtures = undefined;
    this.sceneHandlesColdDoors = Boolean(acceptance && scene?.coldRoomDoors);
    this.sceneSweepsFixtures = Boolean(acceptance && scene?.movingFixtures);
    const articulatedGuard = Boolean(acceptance && scene?.articulatedRobots);
    if (articulatedGuard !== this.sceneSweepsArticulatedRobots) {
      this.sceneSweepsArticulatedRobots = articulatedGuard;
      this.refreshPatrolClearances();
    }
  }

  activeObstacles(): KitchenAabb[] {
    const out = [...this.map.static_aabbs];
    if (this.hazards.speedrack_aisle) {
      const rack = !this.shiftMode && this.patrolWorld?.rackCenterM, [w,d,h] = PATROL_FAMILY.rack.sizeM;
      out.push({ id: "hazard-speedrack-aisle",
        min_m: rack ? [rack[0]-w/2, rack[1]-d/2, 0] : SPEEDRACK_HAZARD_MIN,
        max_m: rack ? [rack[0]+w/2, rack[1]+d/2, h] : SPEEDRACK_HAZARD_MAX });
    }
    if (this.hazards.combi_door) {
      out.push({ id: "hazard-combi-door", min_m: this.map.combi_door_aabb[0], max_m: this.map.combi_door_aabb[1] });
    }
    if (this.hazards.walkin_door && !(this.shiftMode && this.sceneHandlesColdDoors)) {
      out.push({ id: "hazard-walkin-door", min_m: this.map.walkin_door_aabb[0], max_m: this.map.walkin_door_aabb[1] });
    }
    return out;
  }

  /** A camera entry controls its named robot. Only the focal robot inherits the default when absent.
   * If supplied, planarTrace collects TS or native substeps in execution order. */
  step(dtS: number, focalDefault: WmStepInput, perRobot?: ReadonlyMap<string, WmStepInput>,
    translationLaw: TranslationLaw = "log", planarTrace?: PlanarSubstep[]): FleetPacket {
    // Check terminal worker failures before changing any pose or clock. A world
    // that failed to load must not silently continue on the planar mechanics.
    // Hold the whole tick while waiting for fresh support or space for the next fixture sweep.
    if (this.worldFleet?.room() === 0) return this.snapshot();
    const dt = Math.max(1e-4, Math.min(0.1, Number.isFinite(dtS) ? dtS : 1 / 30));
    const obstacles = this.activeObstacles();
    // Route avoidance below still uses the conservative envelope. Only the scene contact
    // resolver may replace a planning box in the drive, including the first tick after a toggle.
    const driveBoxes = physicalFixtures(obstacles, this.sceneSweepsFixtures);
    const start = this.motionAcceptance ? this.snapshot(obstacles) : null;
    const oldLegs = this.robots.map(legSample);
    const lostTraction = new Set<string>();
    const peers = clearancePeers(this.robots, !this.shiftMode && this.sceneSweepsArticulatedRobots);
    if (this.robots.some(r => r.task?.sidestep)) this.initializeNativeMechanics();
    const nextTime = this.sim_time_s + dt;
    this.planPatrolTraffic(obstacles);
    for (const robot of this.robots) {
      const spec = loadedSpec(robot, this.sceneSweepsArticulatedRobots);
      const curPos = robot.pose.t;
      const subgoal = robot.active_path[robot.active_path_idx] ?? robot.goal_pos_m;
      const distSub = Math.hypot(subgoal[0] - curPos[0], subgoal[1] - curPos[1]);
      const lastWaypoint = robot.active_path_idx + 1 === robot.active_path.length;
      const approachApron = robot.task?.faceDockOnApproach && robot.active_path_idx + 2 === robot.active_path.length;
      if (robot.task && lastWaypoint) {
        robot.task.holding = (!robot.task.sidestep || robot.task.sidestep.status().complete) && distSub <= robot.task.toleranceM;
      } else if (!lastWaypoint && (approachApron ? this.atApron(robot, subgoal, distSub, dt)
        : distSub < (robot.task ? TASK_WAYPOINT_RADIUS_M : 0.42))) {
        robot.active_path_idx++;
      } else if (!robot.task) {
        const distGoal = Math.hypot(robot.goal_pos_m[0] - curPos[0], robot.goal_pos_m[1] - curPos[1]);
        if (distGoal < 0.48 || !this.shiftMode && this.traffic?.besideGoal({id: robot.id, x: curPos[0], y: curPos[1],
          goal: [robot.goal_pos_m[0], robot.goal_pos_m[1]]})) {
          robot.route_cursor = (robot.route_cursor + 1) % robot.patrol_route.length;
          const nextName = robot.patrol_route[robot.route_cursor]!;
          const nextPos = this.map.waypoints.find((w) => w.node === nextName)?.pos_m ?? robot.goal_pos_m;
          robot.active_path = planCorridorRoute([curPos[0], curPos[1], 0], nextPos);
          robot.active_path_idx = 0;
          robot.goal_waypoint = nextName;
          robot.goal_pos_m = [...nextPos];
          robot.mission_leg = `patrol -> ${nextName}`;
        }
      }

      const steered = this.shiftMode || robot.task ? undefined
        : this.traffic?.steer({id: robot.id, x: curPos[0], y: curPos[1], yaw: robot.yaw_rad}, nextTime);
      const activeSub: Vec3 = steered ? [steered.x, steered.y, 0] : robot.active_path[robot.active_path_idx] ?? robot.goal_pos_m;
      const dx = activeSub[0] - curPos[0];
      const dy = activeSub[1] - curPos[1];
      const subDist = Math.hypot(dx, dy);
      const canSidestep = spec.motionClass === "legged" || spec.motionClass === "holonomic";
      // Extended loads can need their final heading throughout the approach. An empty pickup
      // can walk forward to the apron and pivot there before reaching toward a fixture.
      const remaining = robot.active_path.length - robot.active_path_idx;
      const facing = robot.task?.faceDockOnApproach;
      const faceFromM = facing === "at-apron" ? TASK_WAYPOINT_RADIUS_M : 1.5;
      const faceOnApproach = facing === "throughout" ||
        facing && (remaining === 1 || remaining === 2 && subDist <= faceFromM);
      const precisionDock = robot.task?.precision && ((lastWaypoint && subDist <= 0.9) || faceOnApproach);
      const directedDock = robot.task && (robot.task.holding || (precisionDock && canSidestep));
      const inWorld = this.worldFleet?.has(robot.id) ?? false;
      const input = perRobot?.get(robot.id) ?? (robot.id === this.focal_robot ? focalDefault : undefined);
      const wm = input?.source === "idle" ? undefined : input;
      const trained = isTrainedBadasSource(wm?.source);
      const fixedMap = this.navigationMap === "fixed-map" || trained;
      const patrol = this.usesPatrolFootprint(robot, inWorld);
      const physical = computeClearanceAndRepulsion(
        curPos, robot.yaw_rad, spec, robot.id, obstacles, peers, this.map, patrol,
      );
      const { minClear, rx, ry, dynAhead, nearestPeer } = physical;
      // Only surveyed fixtures inform the trained route. Movable doors, temporary racks and peers
      // remain available to the independent simulator shield and the native contact solver.
      const route = fixedMap ? computeClearanceAndRepulsion(curPos, robot.yaw_rad, spec, robot.id,
        this.map.static_aabbs, [], this.map, patrol) : physical;
      const { roomToTurn } = route;
      // A robot in FrankenSim's world stops within a few centimetres of a point, not on it: inside its station radius
      // it keeps the heading it had, rather than turning after the bearing to a point it is standing over.
      const hasBearing = subDist > (inWorld ? WORLD_STATION_RADIUS_M : 0.05);
      const bearing = hasBearing ? Math.atan2(dy, dx) : robot.goal_yaw_rad;
      if (robot.task && !directedDock && spec.motionClass === "legged" &&
        Math.cos(bearing - robot.yaw_rad) < -0.25 && !roomToTurn) {
        // A legged carrier can back out of an aisle too narrow for its corners to pivot.
        robot.task.reverseWaypoint = robot.active_path_idx;
      }
      const reverse = !directedDock && (robot.task ? robot.task.reverseWaypoint === robot.active_path_idx : steered?.back ?? false);
      // Near the goal, the retained heading is already the chassis heading.
      const backingDrive = reverse && (spec.motionClass === "ackermann" || spec.motionClass === "diff");
      // Slide past the fixture end before swinging toward the dock when a full pivot would jam.
      const holdYaw = precisionDock && !faceOnApproach && spec.motionClass === "legged" && !robot.task!.holding &&
        !roomToTurn && Math.cos(robot.task!.dockYaw - robot.yaw_rad) < 0.9;
      const desYaw = holdYaw ? robot.yaw_rad : directedDock ? robot.task!.dockYaw :
        reverse && (!backingDrive || hasBearing) ? wrapAngle(bearing + Math.PI) : bearing;
      robot.goal_yaw_rad = desYaw;

      const wmRisk = Math.max(0, Math.min(1, wm?.collision_risk || 0));
      const wmSteer = Math.max(-0.6, Math.min(0.6, wm?.steering_rad || 0));
      const wmSpeed = Math.max(0, Math.min(2.5, wm?.speed_mps || 0));
      // The paired study's negative control (`negativeControlCommand`) ignores every risk, the camera's and the
      // supervision of a peer ahead, so it drives at the maximum allowed speed. The shield and the contact solver still act.
      const ignoreRisk = wm?.source === "negative-control";
      const supervisedRisk = ignoreRisk ? 0 : wm
        ? Math.max(wmRisk, dynAhead ? 0.48 : 0)
        : dynAhead
          ? 0.45
          : 0;
      const navigationRisk = ignoreRisk ? 0 : fixedMap ? wmRisk : supervisedRisk;
      const speedFromRisk = (risk: number) => Math.max(0.22,
        (risk > 0.65 ? 0.28 : risk > 0.35 ? 1 - (risk - 0.35) * 1.45 : 1) *
        (wm && wm.accel_mps2 < -0.5 ? 0.8 : 1));
      const navigationScale = speedFromRisk(navigationRisk);
      const speedScale = speedFromRisk(supervisedRisk);
      const visualBrake = wm && trained && wmRisk > 0.65 && wm.accel_mps2 <= 0 && !robot.task?.holding
        ? wmSpeed : undefined;
      const followSpeed = trained && !precisionDock && !robot.task?.holding;
      // BADAS forecasts a vehicle. On a moving walker even a clear aisle can
      // integrate to a standstill well before the next camera window. Take
      // the selected mode's share of a slowdown, rising to full authority
      // at the existing caution threshold. Never infer motion from video.
      const probability = wm?.selected_mode_probability;
      const walking = inWorld && spec.motionClass === "legged" && followSpeed &&
        Number.isFinite(wm?.sensor_speed_mps) && (wm?.sensor_speed_mps ?? 0) >= CAMERA_START_CREEP_MPS;
      const walkWeight = walking && wm && wmRisk < .35 && wm.accel_mps2 > -.5 &&
        probability !== undefined && probability > 0 && probability <= 1
        ? probability + (1 - probability) * (wmRisk / .35) : undefined;
      const startCreep = followSpeed && !walking && wmSpeed === 0 && wmRisk < .35;

      const evasionLat = Math.max(-0.38, Math.min(0.38, wmSteer * 0.55));
      const nxLat = -Math.sin(robot.yaw_rad);
      const nyLat = Math.cos(robot.yaw_rad);
      // A route cleared for this task still has to make forward progress toward a nearby waypoint.
      const repulsionScale = robot.task || steered ? Math.min(0.65, 0.45 * subDist / Math.max(1e-9, Math.hypot(route.rx, route.ry))) : 0.65;
      const holdStation = Boolean(precisionDock || robot.task?.holding);
      const roomLimit = (v: number, extent: number) => Math.max(0.45, Math.min(extent - 0.45, v));
      const width = this.map.room_width_m, depth = this.map.room_depth_m;
      const safeX = activeSub[0] + route.rx * repulsionScale, safeY = activeSub[1] + route.ry * repulsionScale;
      const shiftedX = holdStation ? activeSub[0] : roomLimit(safeX + nxLat * evasionLat, width);
      const shiftedY = holdStation ? activeSub[1] : roomLimit(safeY + nyLat * evasionLat, depth);
      // Compare against the same clearance correction and room limits with the camera neutral.
      const appliedLateral = holdStation ? 0 :
        (shiftedX - roomLimit(safeX, width)) * nxLat + (shiftedY - roomLimit(safeY, depth)) * nyLat;
      const desSteeredYaw = wrapAngle(desYaw + (holdStation ? 0 : wmSteer * 0.42));
      robot.raw_subgoal_blender_m = { x: activeSub[0], y: activeSub[1], z: 0, yaw: desYaw };
      robot.desired_pose_blender_m = { x: shiftedX, y: shiftedY, z: 0, yaw: desSteeredYaw };
      const gDes: Se3Pose = { q: quatFromRpy(0, 0, desSteeredYaw), t: [shiftedX, shiftedY, 0] };

      const gInv = se3Inverse(robot.pose);
      const gE = se3Compose(gInv, gDes);
      const { twist: xiE, chart, position: linE } = trackingError(gE, translationLaw);

      const ffBase = spec.max_speed_mps * speedScale * Math.max(0.25, Math.min(1, subDist / 0.8));
      // A stationary forecast removes forward feedforward. Position feedback still tracks the route.
      const ffSpeed = wm ? Math.min(ffBase, trained ? wmSpeed : wmSpeed * 1.15) : ffBase;
      // gE maps the desired axes into the current body. A forward reference
      // along a goal turned left therefore contributes positive body y.
      const xiFf = adjointTwist(gE, { angular: [0, 0, 0], linear: [reverse ? -ffSpeed : ffSpeed, 0, 0] });

      const angE = xiE.angular;
      const posErr = Math.hypot(...xiE.linear);
      const rotErr = Math.hypot(angE[0], angE[1], angE[2]);
      const logErrNorm = Math.hypot(posErr, rotErr);

      // Desired body-frame twist from left-invariant SE(3) Lie control law. A robot standing in FrankenSim's world is
      // steered within what its whole-body controller follows (`control.rs` `Controller::envelope`), and its heading
      // more gently, since its body turns over its steps rather than at once.
      const walkMax = inWorld ? Math.min(spec.max_speed_mps, WORLD_WALK_MAX_MPS) : spec.max_speed_mps;
      const turnMax = inWorld ? Math.min(spec.max_omega_rps, WORLD_TURN_MAX_RPS) : spec.max_omega_rps;
      let cmdVx = 0, cmdVy = 0, cmdWz = 0;
      // The travel frame for backing is a half-turn about body z. Angular
      // error is unchanged, both planar components change sign. The steering
      // law produces curvature per metre travelled, including in reverse.
      const travelSign = backingDrive ? -1 : 1;
      if (spec.motionClass === "ackermann") {
        const bearingErr = wrapAngle(Math.atan2(travelSign * linE[1], Math.max(0.15, travelSign * linE[0])));
        const yawBlend = wrapAngle(0.65 * angE[2] + 0.85 * bearingErr);
        cmdVx = Math.max(-0.25, Math.min(spec.max_speed_mps * speedScale, xiFf.linear[0] * 0.45 + 1.35 * linE[0]));
        const vAbs = Math.max(0.25, Math.abs(cmdVx));
        const kappaMax = Math.tan(KA266_MAX_STEER_RAD) / Math.max(0.3, spec.wheelbase_m);
        const clampedKappa = Math.max(-kappaMax, Math.min(kappaMax, (yawBlend / 0.45) / vAbs));
        cmdWz = Math.max(-spec.max_omega_rps, Math.min(spec.max_omega_rps, travelSign * cmdVx * clampedKappa));
      } else if (spec.motionClass === "holonomic") {
        cmdVx = Math.max(-spec.max_speed_mps * speedScale, Math.min(spec.max_speed_mps * speedScale, xiFf.linear[0] * 0.35 + 1.8 * linE[0]));
        cmdVy = Math.max(-0.65 * spec.max_speed_mps, Math.min(0.65 * spec.max_speed_mps, xiFf.linear[1] * 0.25 + 1.8 * linE[1]));
        cmdWz = Math.max(-spec.max_omega_rps, Math.min(spec.max_omega_rps, 2.4 * angE[2]));
      } else if (spec.motionClass === "legged" || spec.motionClass === "snake") {
        // Align heading toward target corridor vector before walking forward so humanoid/quadruped never crabwalks into doorways
        const headingFactor = Math.max(0.2, Math.cos(Math.min(Math.PI / 2, Math.abs(angE[2]))));
        cmdVx = Math.max(-0.22 * walkMax, Math.min(walkMax * speedScale * headingFactor, xiFf.linear[0] * 0.4 + 1.65 * linE[0]));
        cmdVy = spec.motionClass === "legged" && Math.abs(angE[2]) < 0.35 ? Math.max(-0.14, Math.min(0.14, 0.55 * linE[1])) : 0;
        cmdWz = Math.max(-turnMax, Math.min(turnMax, (inWorld ? WORLD_YAW_GAIN : 2.8) * angE[2]));
      } else {
        // diff / tracked / balancer: turn cleanly toward desired direction, forward drive along aligned arc
        const headingAlign = Math.max(0.15, Math.cos(Math.min(Math.PI / 2, Math.abs(angE[2]))));
        cmdVx = Math.max(-0.25 * spec.max_speed_mps, Math.min(spec.max_speed_mps * speedScale * headingAlign, xiFf.linear[0] * 0.35 + 1.55 * linE[0]));
        cmdWz = Math.max(-spec.max_omega_rps, Math.min(spec.max_omega_rps, 2.3 * angE[2] + 0.5 * travelSign * linE[1]));
      }

      // The vehicle head specifies a forward speed. Reverse travel, sideways motion and precision
      // docking still use the robot's own policy. A clear stationary clip permits departure.
      // Only reduce the already bounded route command. Never add speed to
      // a turn, accelerate in reverse, or undo the simulator's speed cap.
      const forwardLimit = followSpeed && !startCreep
        ? wmSpeed + (1 - (walkWeight ?? 1)) * Math.max(0, cmdVx - wmSpeed) : undefined;
      if (forwardLimit !== undefined) cmdVx = Math.min(cmdVx, forwardLimit);
      if (startCreep) cmdVx = Math.min(cmdVx, CAMERA_START_CREEP_MPS);
      // At high visual risk the selected braking speed bounds the route servo as well as feedforward.
      // The native drive removes momentum; the physical shield below can still command an escape.
      const routeSpeed = Math.hypot(cmdVx, cmdVy);
      if (visualBrake !== undefined && routeSpeed > visualBrake) {
        cmdVx *= visualBrake / routeSpeed;
        cmdVy *= visualBrake / routeSpeed;
      }
      // Count the simulator's speed cap and the repulsion applied below.
      // An enabled hazard or a nearby body alone can leave the command unchanged.
      let shieldActive = speedScale < navigationScale;
      let shieldPeer: string | undefined;
      if (minClear < 0.22) {
        if (nearestPeer && !holdStation &&
            dx * (nearestPeer.pos[0] - curPos[0]) + dy * (nearestPeer.pos[1] - curPos[1]) > 0) {
          shieldPeer = nearestPeer.id;
        }
        const damp = Math.max(0.25, Math.min(1, (minClear - 0.05) / 0.17));
        cmdVx *= damp;
        cmdVy *= damp;
        const normR = Math.max(1e-6, Math.hypot(rx, ry));
        const c = Math.cos(robot.yaw_rad);
        const s = Math.sin(robot.yaw_rad);
        const repBx = c * rx + s * ry;
        const repBy = -s * rx + c * ry;
        const push = (repBx / normR) * 0.24;
        // A timed route already keeps its distance. The push may slow a robot on its way, not hold it where the two cancel out.
        cmdVx += steered && !steered.wait && minClear >= 0.12 && push * cmdVx < 0 ? push * Math.min(1, 0.6 * Math.abs(cmdVx / push)) : push;
        if (spec.motionClass === "holonomic" || spec.motionClass === "legged") cmdVy += (repBy / normR) * 0.22;
        cmdWz += (repBy / normR) * 0.55;
        shieldActive = true;
      }

      if (precisionDock && spec.chassisHull && this.sceneSweepsArticulatedRobots && !nearestPeer && wmRisk < .35 && minClear > .025 &&
          !robot.task!.holding && subDist < .60) {
        // Creep toward the checked floor waypoint on the actual drive wheels.
        // Keep the working side toward the valve while backing out of the range.
        const backwards = gE.t[0] < 0, direction = backwards ? -1 : 1;
        const bearing = Math.atan2(direction*gE.t[1], direction*gE.t[0]);
        cmdVx = direction * Math.min(.13, 1.4*subDist) * Math.max(0, Math.cos(bearing));
        cmdVy = 0;
        cmdWz = Math.max(-turnMax, Math.min(turnMax, 2.5*bearing));
      }
      if (precisionDock && canSidestep && !robot.task!.holding) {
        // gE.t is the station displacement in the actual body frame. In the final
        // approach, the authored hand/fixture stance is the control target.
        const maxSpeed = Math.min(Math.min(0.55, walkMax) * speedScale, visualBrake ?? Infinity);
        // A walking robot comes to rest a step after its command does: it closes on the dock at half the gain, so
        // that last step lands it inside the tolerance.
        const gain = Math.min(inWorld ? 0.9 : 1.8, maxSpeed / Math.max(subDist, 1e-6));
        cmdVx = gE.t[0] * gain;
        const lateralLimit = spec.motionClass === "legged" ? (inWorld ? 0.1 : 0.18) : maxSpeed;
        cmdVy = Math.max(-lateralLimit, Math.min(lateralLimit, gE.t[1] * gain));
        cmdWz = Math.max(-turnMax, Math.min(turnMax, (inWorld ? WORLD_YAW_GAIN : 2.4) * wrapAngle(desYaw - robot.yaw_rad)));
      }
      if (robot.task?.holding) {
        cmdVx = 0;
        cmdVy = 0;
        if (inWorld) {
          // Station keeping on its feet: past 80 % of the tolerance it re-centres until it is within half of it, so it
          // neither leaves the dock nor shuffles inside it. It steps back at 4 to 6 cm/s: slower, a walking robot
          // marks time without getting anywhere.
          // Not while the world holds it on its place to stand (`stepWorld`): its feet are stepped back onto the place
          // there when they leave it, and a re-centring asked for besides is never walked (the world is commanded to
          // stand). Asked anyway, it was proposed to the scene tick after tick: the arm-dog stood 9.6 mm off a 12 mm
          // dock at the soup (past 80 %, short of the 10 mm at which its feet are re-seated) and the meal held the stock
          // base in its carry for the rest of the shift.
          const task = robot.task;
          if (this.worldDocking.has(robot.id)) task.recentring = false;
          else if (subDist > 0.8 * task.toleranceM) task.recentring = true;
          else if (subDist < 0.5 * task.toleranceM) task.recentring = false;
          const e = Math.hypot(gE.t[0], gE.t[1]);
          if (task.recentring && e > 1e-6) {
            const speed = Math.max(0.04, Math.min(0.06, e));
            cmdVx = gE.t[0] / e * speed;
            cmdVy = gE.t[1] / e * Math.min(speed, 0.05);
          }
        }
        const yawError = wrapAngle(robot.task.dockYaw - robot.yaw_rad);
        cmdWz = spec.motionClass === "ackermann" || Math.abs(yawError) < (inWorld ? WORLD_YAW_DEADBAND_RAD : 0.01)
          ? 0 : Math.max(-turnMax, Math.min(turnMax, (inWorld ? WORLD_YAW_GAIN : 2.4) * yawError));
      }
      if (!this.shiftMode && this.sim_time_s < (robot.patrolStartDelayS ?? 0)) {
        cmdVx = cmdVy = cmdWz = 0;
      }
      // Its route has it wait for somebody. The shield above may still move it out of the way.
      if (steered?.wait && minClear >= 0.12) cmdVx = cmdVy = cmdWz = 0;
      if (inWorld) {
        // A walking robot steps for any command at all: below these it stands where it is, as a real one holds a
        // station within its own repeatability rather than shuffling on the spot.
        if (Math.abs(cmdVx) < WORLD_WALK_DEADBAND_MPS && Math.abs(cmdVy) < WORLD_WALK_DEADBAND_MPS &&
          Math.abs(cmdWz) < WORLD_TURN_DEADBAND_RAD_S) cmdVx = cmdVy = cmdWz = 0;
        // At the end of a plain route (no task's dock), inside the station radius it holds where it stands.
        if (!robot.task && remaining <= 1 && subDist < WORLD_STATION_RADIUS_M) cmdVx = cmdVy = 0;
      }

      // A measured maneuver owns the desired twist only while the normal
      // supervisor, task, timing and observed scene all admit it.
      let sweepScene: SweepScene | undefined;
      const task = robot.task;
      if (task?.sidestep) {
        sweepScene = {
          width: this.map.room_width_m, depth: this.map.room_depth_m,
          solids: [
            ...obstacles.map(({min_m: a, max_m: b}) => ({
              x: (a[0] + b[0]) / 2, y: (a[1] + b[1]) / 2, c: 1, s: 0,
              length: (b[0] - a[0]) / 2, width: (b[1] - a[1]) / 2,
            })),
            ...peers.flatMap((peer, i) => {
              if (peer.id === robot.id) return [];
              const other = this.robots[i]!, rect = peer.rect;
              const radius = this.wasmPhysics ? 0 : Math.max(peer.r, 0.16);
              const length = Math.max(rect.length, radius), width = Math.max(rect.width, radius);
              // Rechecked every tick. A moving peer can approach throughout
              // the braking interval, including the swing of its far corner.
              const travel = 0.5 * (Math.hypot(...other.linear_vel_mps) +
                Math.abs(other.angular_vel_rps[2]) * Math.hypot(length, width));
              return [{...rect, length: length + travel, width: width + travel}];
            }),
          ],
        };
        const contact = robot.mechanics.contact;
        const cmd = task.sidestep.next({
          tick: this.tick, timeS: this.sim_time_s, dt: dtS,
          x: curPos[0], y: curPos[1], yawRad: robot.yaw_rad, body: robot.archetype_id,
          backend: this.wasmPhysics ? "wasm" : "ts", goal: {x: activeSub[0], y: activeSub[1], yawRad: task.dockYaw},
          eligibleTask: lastWaypoint && robot.active_path.length === 1 && task.precision && task.toleranceM <= 0.05 &&
            activeSub[0] === robot.goal_pos_m[0] && activeSub[1] === robot.goal_pos_m[1] &&
            !this.movingFixtures?.length && !inWorld && (!this.useWasm || !!this.wasmPhysics),
          blocked: shieldActive || minClear < 0.22 || speedScale < 1 || !!wm ||
            (!this.shiftMode && this.sim_time_s < (robot.patrolStartDelayS ?? 0)),
          // A payload supplies mass and offset but no certified extent.
          // A loaded peer's envelope is therefore also unknown.
          wet: this.hazards.wet_floor, loaded: this.robots.some(r => !!r.payload),
          vx: robot.linear_vel_mps[0], vy: robot.linear_vel_mps[1], omega: robot.angular_vel_rps[2],
          roll: robot.roll_rad, pitch: robot.pitch_rad, heave: robot.pose.t[2],
          rollRate: robot.roll_rate_rps, pitchRate: robot.pitch_rate_rps,
          steer: this.wasmPhysics ? null : robot.joints.steer_rad, grip: contact.mu_floor,
          slip: Math.max(Math.abs(contact.step_peak_slip_ratio ?? 0), Math.abs(contact.slip_ratio)),
          bumper: contact.bumper_force_n, scene: sweepScene,
        });
        cmdVx = cmd.vx;
        cmdVy = 0;
        cmdWz = cmd.omega;
      } else if (task?.brakeBeforeRoute) {
        cmdVx = cmdVy = cmdWz = 0;
        if (Math.hypot(...robot.linear_vel_mps, robot.angular_vel_rps[2]) < 1e-8) task.brakeBeforeRoute = false;
      }
      // Record per-robot Lie control commands; dynamics & MuJoCo PGS collisions execute in coupled substeps below
      (robot as any)._pendingCmd = {
        spec, sweepScene,
        // A settled whole-body stance can be clear while the coarser planar hull overlaps a wall.
        // Keep its last measured station, twist and bumper for the scene's stationary chassis sweep.
        restingDock: inWorld && this.worldDocking.has(robot.id) && robot.joints.world_settled
          && cmdVx === 0 && cmdVy === 0 && cmdWz === 0 && this.isTaskDocked(robot.id) ? {
            pose: robot.pose, linear: robot.linear_vel_mps, angular: robot.angular_vel_rps,
            rollRate: robot.roll_rate_rps, pitchRate: robot.pitch_rate_rps,
            point: robot.contact_point_world_m, force: robot.mechanics.contact.bumper_force_n, shieldActive,
          } : undefined,
        fusion: {
          used_wm: wm !== undefined,
          source: wm?.source ?? "baseline",
          frame_seq: wm?.frame_seq ?? 0,
          ...(wm && {proposal: {steering_rad: wm.steering_rad, speed_mps: wm.speed_mps}}),
          navigation_basis: trained ? "camera-and-fixed-map" : fixedMap ? "fixed-map" : "simulator-state",
          shield_basis: "simulator-state",
          ...(speedScale < navigationScale && {shield_speed_cap: speedScale}),
          ...(visualBrake !== undefined && {visual_braking_limit_mps: visualBrake}),
          ...(forwardLimit !== undefined && {selected_forward_limit_mps: forwardLimit}),
          ...(walkWeight !== undefined && {walk_speed_weight: walkWeight}),
          ...(startCreep && {startup_creep_limit_mps: CAMERA_START_CREEP_MPS}),
          collision_risk: navigationRisk,
          speed_scale: navigationScale,
          evasion_offset_m: appliedLateral,
          station_frame_held: holdStation,
          min_clearance_m: minClear,
          ...(shieldPeer && {shield_peer: shieldPeer}),
          shield_active: shieldActive,
        } satisfies RobotPacket["wm_fusion"],
        cmdVx,
        cmdVy,
        cmdWz,
        desYaw,
        logErrNorm,
        posErr,
        rotErr,
        angE,
        linE: xiE.linear,
        omegaH: 0,
        substeps: 1,
        admitted: true,
        chart,
      };
    }

    if (!this.wasmPhysics) this.initializeNativeMechanics();
    if (this.wasmPhysics) {
      if (this.hazards.wet_floor) {
        const center = this.shiftMode ? undefined : this.patrolWorld?.wetCenterM;
        if (this.nativeSpillCenter !== center) {
          const [x, y] = PATROL_FAMILY.wet.centerM;
          this.wasmPhysics.set_spill_offset(center ? center[0] - x : 0, center ? center[1] - y : 0);
          this.nativeSpillCenter = center;
        }
      }
      if (start) this.wasmPhysics.save_suspensions();
      const bodyHeights = this.robots.map(
        (robot) => loadedSpec(robot, this.sceneSweepsArticulatedRobots).height_m,
      );
      const rosterKey = this.robots.map((r, i) => `${r.id}:${r.archetype_id}:${bodyHeights[i]}`).join("|");
      const obsKey = rosterKey + "|" + driveBoxes.map(
        (o) => `${o.id}:${o.min_m.join(",")},${o.max_m.join(",")}`,
      ).join("|");
      if (obsKey !== this.lastObsKey) {
        const obsArr = new Float64Array(driveBoxes.length * 6);
        const obstacleBases = new Float64Array(driveBoxes.length);
        for (let i = 0; i < driveBoxes.length; i++) {
          const o = driveBoxes[i]!;
          obstacleBases[i] = o.min_m[2];
          obsArr[i * 6 + 0] = i + 1;
          obsArr[i * 6 + 1] = o.min_m[0];
          obsArr[i * 6 + 2] = o.min_m[1];
          obsArr[i * 6 + 3] = o.max_m[0];
          obsArr[i * 6 + 4] = o.max_m[1];
          obsArr[i * 6 + 5] = DRY_FLOOR_MU;
        }
        this.wasmPhysics.set_obstacles(obsArr);
        this.wasmPhysics.set_contact_heights(Float64Array.from(bodyHeights), obstacleBases);
        this.lastObsKey = obsKey;
      }

      const IN_STRIDE = 21;
      const OUT_STRIDE = 30;
      const NUM_SUBSTEPS = 2;
      const subDt = dt / NUM_SUBSTEPS;
      const bodyIn = new Float64Array(this.robots.length * IN_STRIDE);
      const articulatedBodies = new Map<number, ContactPose>();
      for (let i = 0; i < this.robots.length; i++) {
        const r = this.robots[i]!;
        const ctx = (r as any)._pendingCmd;
        const spec = ctx.spec;
        const base = i * IN_STRIDE;
        // Suspension and contact impulses belong to this physical body throughout
        // its lifetime, independently of its current row in a compact fleet batch.
        bodyIn[base + 0] = r.nativeBodyId ??= this.nextNativeBodyId++;
        bodyIn[base + 1] = r.pose.t[0];
        bodyIn[base + 2] = r.pose.t[1];
        bodyIn[base + 3] = r.yaw_rad;
        bodyIn[base + 4] = r.linear_vel_mps[0];
        bodyIn[base + 5] = r.linear_vel_mps[1];
        bodyIn[base + 6] = r.angular_vel_rps[2];
        bodyIn[base + 7] = Math.max(spec.hull_half_len_m, spec.wheelbase_m * 0.48);
        bodyIn[base + 8] = Math.max(spec.hull_half_wid_m, spec.track_width_m * 0.52);
        bodyIn[base + 9] = spec.mass_kg;
        bodyIn[base + 10] = spec.inertia_zz_kgm2;
        bodyIn[base + 11] = spec.wheelbase_m;
        bodyIn[base + 12] = spec.track_width_m;
        bodyIn[base + 13] = spec.com_height_m;
        bodyIn[base + 14] = r.desired_pose_blender_m.x;
        bodyIn[base + 15] = r.desired_pose_blender_m.y;
        bodyIn[base + 16] = r.desired_pose_blender_m.yaw;
        bodyIn[base + 17] = ctx.cmdVx;
        bodyIn[base + 18] = ctx.cmdVy;
        bodyIn[base + 19] = ctx.cmdWz;
        bodyIn[base + 20] = Math.max(0, spec.stall_torque_nm) / Math.max(1e-6, spec.wheel_radius_m * spec.mass_kg);
        // The articulated polygon is used only for peer manifolds. Expand the native
        // circumscribed broad phase by both bodies' possible travel over this tick.
        if (r.archetype_id === "optimus" && this.wasmPhysics.set_peer_footprints && this.robots.some(peer => {
          if (r === peer) return false;
          const other = ARCHETYPE_CATALOG[peer.archetype_id] ?? ARCHETYPE_CATALOG.ackermann!;
          const radius = Math.hypot(bodyIn[base + 7]!, bodyIn[base + 8]!)
            + Math.hypot(Math.max(other.hull_half_len_m, other.wheelbase_m * 0.48),
              Math.max(other.hull_half_wid_m, other.track_width_m * 0.52));
          const travel = dt * (Math.max(spec.max_speed_mps, Math.hypot(...r.linear_vel_mps))
            + Math.max(other.max_speed_mps, Math.hypot(...peer.linear_vel_mps)));
          return Math.hypot(r.pose.t[0] - peer.pose.t[0], r.pose.t[1] - peer.pose.t[1]) <= radius + travel + 0.04;
        })) {
          articulatedBodies.set(i, contactPose(r));
        }
      }

      let out!: Float64Array;
      const peakContacts = this.robots.map(() => ({ force: 0, x: 0, y: 0 }));
      const peakSlip = this.robots.map(() => 0);
      for (let sub = 0; sub < NUM_SUBSTEPS; sub++) {
        // The G1's stance servo takes one velocity command per control frame.
        // The native drive divides each requested velocity change by subDt to
        // obtain its force. Give it only the change due in this substep so an
        // attainable frame command cannot spuriously release the planted shoes.
        const remaining = NUM_SUBSTEPS - sub;
        for (const [i, robot] of this.robots.entries()) {
          if (robot.task?.brakeBeforeRoute || robot.task?.sidestep?.status().failure) {
            // Zero twist remains the stop request. The native servo divides
            // the velocity change by subDt, so limit its braking effort to
            // leave a quarter of available grip for lateral load transfer.
            const bi = i * IN_STRIDE;
            const floor = floorContact((robot as any)._pendingCmd.spec,
              [bodyIn[bi + 1]!, bodyIn[bi + 2]!, 0], bodyIn[bi + 3]!, this.hazards.wet_floor,
              undefined, this.shiftMode ? undefined : this.patrolWorld?.wetCenterM);
            const mu = Math.min(floor.fl_mu, floor.fr_mu, floor.rl_mu, floor.rr_mu);
            bodyIn[bi + 20] = Math.min(bodyIn[bi + 20]!, 0.75 * mu * STANDARD_GRAVITY_MPS2);
          }
          if (robot.archetype_id !== "g1") continue;
          const bi = i * IN_STRIDE, cmd = (robot as any)._pendingCmd;
          bodyIn[bi + 17] = bodyIn[bi + 4]! + (cmd.cmdVx - bodyIn[bi + 4]!) / remaining;
          bodyIn[bi + 18] = bodyIn[bi + 5]! + (cmd.cmdVy - bodyIn[bi + 5]!) / remaining;
          bodyIn[bi + 19] = bodyIn[bi + 6]! + (cmd.cmdWz - bodyIn[bi + 6]!) / remaining;
        }
        const outlines: number[] = [];
        for (const [i, previous] of articulatedBodies) {
          const r = this.robots[i]!;
          const spec = (r as any)._pendingCmd.spec;
          const bi = i * IN_STRIDE, bo = i * OUT_STRIDE;
          const speed = Math.hypot(bodyIn[bi + 4]!, bodyIn[bi + 5]!);
          const yawRate = bodyIn[bi + 6]!;
          const sideSpeed = bodyIn[bi + 5]!;
          const groundRate = gaitGroundRate(spec, speed, yawRate, sideSpeed);
          const clockStep = groundRate > 0.015 ? subDt * groundRate / Math.max(0.15, spec.nominal_speed_mps) : 0;
          // Read the actual preceding substep, including the change of stance after a body impulse.
          const sensed = {
            time: previous.time + clockStep, phase: previous.phase + 2 * Math.PI * clockStep,
            speed: gaitGroundRate(spec, speed, yawRate), yawRate, roll: sub ? out[bo + 8]! : r.roll_rad, pitch: sub ? out[bo + 7]! : r.pitch_rad,
            gazeYaw: r.joints.mast_yaw_rad, gazePitch: r.joints.mast_pitch_rad,
            bumperForce: sub ? out[bo + 21]! : r.mechanics.contact.bumper_force_n,
            legAngles: previous.legAngles,
          };
          let pose: ContactPose;
          let current = previous;
          if (previous.gaitBlend === undefined) {
            // In free gait the drive can brake over this half-step. Sweep the current
            // stance and its corresponding stopped or slowed endpoint.
            current = { ...sensed, waistYaw: previous.waistYaw, time: r.joints.mech_clock_s + sub * clockStep,
              phase: r.joints.gait_phase + sub * 2 * Math.PI * clockStep };
            const braking = Math.min(bodyIn[bi + 20]!, r.mechanics.contact.mu_floor * STANDARD_GRAVITY_MPS2);
            const brakedSpeed = Math.max(0, speed - braking * subDt);
            pose = { ...current, waistYaw: waistTurn(yawRate), time: current.time + clockStep, phase: current.phase + 2 * Math.PI * clockStep,
              speed: gaitGroundRate(spec, brakedSpeed, yawRate) };
            // The free native substep can cross walking speed in a single solve.
            // Start its swept CAD at the accepted engagement, including when braking.
            current.gaitBlend = Math.min(1, previous.speed / 0.14);
            const blend = advanceGaitBlend(current.gaitBlend, pose.speed, subDt, spec.gait_period_s);
            if (blend !== Math.min(1, pose.speed / 0.14)) pose.gaitBlend = blend;
          } else {
            pose = advanceContactStance(previous, sensed, subDt);
          }
          // Stage the motor sweep before asking the native peer solver about this half-step.
          // The scene CCD below also checks all the actual resulting link motions after the solve.
          const sample = (p: ContactPose): LegSample => ({
            x: 0, y: 0, z: r.pose.t[2], yaw: 0, roll: p.roll, pitch: p.pitch, time: p.time,
            blend: p.gaitBlend ?? Math.min(1, p.speed / 0.14), brace: p.impactBrace ?? Math.min(0.28, p.bumperForce / 650), angles: p.legAngles,
          });
          const forecast = sample(pose), da = yawRate * subDt, c = Math.cos(da / 2), s = Math.sin(da / 2);
          forecast.x = subDt * (c * bodyIn[bi + 4]! - s * bodyIn[bi + 5]!);
          forecast.y = subDt * (s * bodyIn[bi + 4]! + c * bodyIn[bi + 5]!);
          forecast.yaw = da;
          pose.legAngles = driveStance(r.archetype_id, sample(current), forecast, subDt,
            (sub ? out[bo + 9]! : r.mechanics.contact.slip_ratio) > 1e-6 || sensed.bumperForce > 0);
          appendOptimusFootprint(outlines, bodyIn[bi]!, current, pose);
          articulatedBodies.set(i, pose);
        }
        if (outlines.length || sub === 0) this.wasmPhysics.set_peer_footprints?.(Float64Array.from(outlines));
        out = this.wasmPhysics.step_fleet(
          this.map.room_width_m,
          this.map.room_depth_m,
          subDt,
          this.hazards.wet_floor,
          bodyIn,
        );
        for (let i = 0; i < this.robots.length; i++) {
          const bo = i * OUT_STRIDE, force = out[bo + 21]!;
          const robot = this.robots[i]!, shift = robot.task?.sidestep;
          if (shift || planarTrace) {
            const base = i * IN_STRIDE;
            const p = {x: out[bo]!, y: out[bo + 1]!, yawRad: out[bo + 2]!,
              vx: out[bo + 3]!, vy: out[bo + 4]!, omega: out[bo + 5]!,
              heave: out[bo + 6]!, pitch: out[bo + 7]!, roll: out[bo + 8]!, steer: null};
            shift?.observe(this.tick, p, out[bo + 10]!, out[bo + 9]!,
              Math.max(force, out[bo + 20]!), (robot as any)._pendingCmd.sweepScene);
            planarTrace?.push({robotId: robot.id, index: sub, x: p.x, y: p.y, yaw: p.yawRad,
              vxBody: p.vx, requestedVx: bodyIn[base + 17]!, requestedYawRate: bodyIn[base + 19]!,
              yawRate: p.omega, steering: robot.joints.steer_rad, contacts: out[bo + 20]!, forceN: force,
              point: out[bo + 22]! > 0.5 ? [out[bo + 23]!, out[bo + 24]!] : null, slip: out[bo + 9]!});
            if (shift?.status().failure) {
              bodyIn[base + 17] = bodyIn[base + 19] = 0;
              const ctx = (robot as any)._pendingCmd;
              ctx.cmdVx = ctx.cmdWz = 0;
            }
          }
          peakSlip[i] = Math.max(peakSlip[i]!, out[bo + 9]!);
          if (oldLegs[i] && (out[bo + 9]! > 1e-6 || force > 0)) lostTraction.add(this.robots[i]!.id);
          if (out[bo + 22]! > 0.5 && force > peakContacts[i]!.force) {
            peakContacts[i] = { force, x: out[bo + 23]!, y: out[bo + 24]! };
          }
          const struck = articulatedBodies.get(i);
          if (struck && struck.gaitBlend === undefined && force > 1) {
            // An impact may stop the torso instantly. The legs and shoulders retain
            // their actuated stance until the command for the following substep.
            struck.gaitBlend = Math.min(1, struck.speed / 0.14);
            struck.impactBrace = Math.min(0.28, struck.bumperForce / 650);
          }
        }
        if (sub + 1 < NUM_SUBSTEPS) {
          for (let i = 0; i < this.robots.length; i++) {
            const bi = i * IN_STRIDE;
            const bo = i * OUT_STRIDE;
            bodyIn[bi + 1] = out[bo + 0]!;
            bodyIn[bi + 2] = out[bo + 1]!;
            bodyIn[bi + 3] = out[bo + 2]!;
            bodyIn[bi + 4] = out[bo + 3]!;
            bodyIn[bi + 5] = out[bo + 4]!;
            bodyIn[bi + 6] = out[bo + 5]!;
          }
        }
      }

      const driveEfforts = this.wasmPhysics.last_drive_effort();
      const CHART_NAMES = ["Identity", "HalfTurnX", "HalfTurnY", "HalfTurnZ"];
      for (let i = 0; i < this.robots.length; i++) {
        const robot = this.robots[i]!;
        const ctx = (robot as any)._pendingCmd;
        const spec = ctx.spec;
        const o = i * OUT_STRIDE;
        const nx = out[o + 0]!;
        const ny = out[o + 1]!;
        const nyaw = out[o + 2]!;
        const vx = out[o + 3]!;
        const vy = out[o + 4]!;
        const wz = out[o + 5]!;
        const heave = out[o + 6]!;
        const pitch = out[o + 7]!;
        const roll = out[o + 8]!;
        const slipRatio = out[o + 9]!;
        const fzFl = out[o + 11]!;
        const fzFr = out[o + 12]!;
        const fzRl = out[o + 13]!;
        const fzRr = out[o + 14]!;
        const muFl = out[o + 15]!;
        const muFr = out[o + 16]!;
        const muRl = out[o + 17]!;
        const muRr = out[o + 18]!;
        const muEff = muFl === muFr && muFl === muRl && muFl === muRr ? muFl : out[o + 10]!;
        const splitMuYaw = out[o + 19]!;
        const { force: maxForceN, x: cpX, y: cpY } = peakContacts[i]!;
        const logNormWasm = out[o + 26]!;
        const powerW = out[o + 27]!;
        const substepsWasm = Math.max(1, Math.round(out[o + 28]!));
        const chartName = CHART_NAMES[Math.round(out[o + 29]!) % 4] ?? ctx.chart;

        robot.pose = { q: quatFromRpy(roll, pitch, nyaw), t: [nx, ny, heave] };
        robot.yaw_rad = nyaw;
        robot.pitch_rad = pitch;
        robot.roll_rad = roll;
        robot.linear_vel_mps = [vx, vy, 0];
        robot.angular_vel_rps = [0, 0, wz];
        robot.contact_point_world_m = maxForceN > 1.0 ? [cpX, cpY] : null;
        if (maxForceN > 1.0) ctx.fusion.shield_active = true;

        const speed = Math.hypot(vx, vy);
        const halfTrack = 0.5 * spec.track_width_m;
        const slipFactor = 1.0 + 0.35 * slipRatio;
        const rW = Math.max(0.05, spec.wheel_radius_m);
        const leftDelta = (((vx - halfTrack * wz) * dt) / rW) * slipFactor;
        const rightDelta = (((vx + halfTrack * wz) * dt) / rW) * slipFactor;
        const effGroundRate = gaitGroundRate(spec, speed, wz, vy);
        const gaitScale = spec.motionClass === "legged" ? 1.0 : spec.motionClass === "snake" ? 1.15 : 1.0;
        const mechClockDelta =
          effGroundRate > 0.015 ? (effGroundRate * gaitScale * dt) / Math.max(0.15, spec.nominal_speed_mps) : 0;

        if (spec.motionClass === "ackermann") {
          const steerSign = vx < 0 ? -1 : 1;
          const targetSteer = Math.max(
            -0.58,
            Math.min(0.58, Math.atan2(steerSign * wz * spec.wheelbase_m, Math.max(0.25, Math.abs(vx)))),
          );
          robot.joints.steer_rad += Math.max(-2.2 * dt, Math.min(2.2 * dt, targetSteer - robot.joints.steer_rad));
        } else if (spec.motionClass === "holonomic") {
          robot.joints.steer_rad = Math.atan2(vy, Math.max(0.05, speed));
        }
        robot.joints.wheel_spin_rad += 0.5 * (leftDelta + rightDelta);
        robot.joints.left_wheel_rad += leftDelta;
        robot.joints.right_wheel_rad += rightDelta;
        if (spec.id === "mecanum" || (this.recordLateralEncoders && spec.motionClass === "holonomic")) {
          robot.joints.mecanum_side_rad = (robot.joints.mecanum_side_rad ?? 0) + vy * dt * slipFactor / rW;
        }
        const posed = articulatedBodies.get(i);
        const stance = posed?.gaitBlend === undefined ? undefined : posed;
        robot.joints.mech_clock_s = stance?.time ?? robot.joints.mech_clock_s + mechClockDelta;
        robot.joints.gait_phase = stance?.phase ?? robot.joints.gait_phase + mechClockDelta * Math.PI * 2;
        if (stance) {
          robot.joints.gait_blend = stance.gaitBlend;
          robot.joints.impact_brace = stance.impactBrace;
        }
        const gazeYaw = Math.max(-1.4, Math.min(1.4, wrapAngle(ctx.desYaw - nyaw)));
        robot.joints.mast_yaw_rad += (gazeYaw - robot.joints.mast_yaw_rad) * Math.min(1, 8 * dt);
        robot.joints.mast_pitch_rad = Math.max(-0.35, Math.min(0.35, -0.08 + 0.12 * ctx.fusion.collision_risk));

        const totalFz = fzFl + fzFr + fzRl + fzRr;
        const driveOffset = i * 5;
        const fx = driveEfforts[driveOffset]!;
        const fy = driveEfforts[driveOffset + 1]!;
        const yawMoment = driveEfforts[driveOffset + 2]!;
        const forceLimit = driveEfforts[driveOffset + 3]!;
        const yawLimit = driveEfforts[driveOffset + 4]!;
        const traction = Math.hypot(fx, fy);
        const coneLimit = muEff * totalFz;
        robot.lie_control = {
          log_error_norm: logNormWasm || ctx.logErrNorm,
          pos_error_m: ctx.posErr,
          rot_error_rad: ctx.rotErr,
          xi_error_6d: [ctx.angE[0], ctx.angE[1], ctx.angE[2], ctx.linE[0], ctx.linE[1], ctx.linE[2]],
          cayley_omega_h: Math.abs(wz) * subDt,
          cayley_substeps: substepsWasm,
          cayley_admitted: true,
          power_w: powerW,
          chart: chartName,
        };
        robot.mechanics = {
          actuators: [
            { name: "Forward drive", force_n: fx, max_force_n: forceLimit, velocity_mps: vx, power_w: fx * vx },
            { name: "Lateral drive", force_n: fy, max_force_n: forceLimit, velocity_mps: vy, power_w: fy * vy },
            { name: "Yaw drive", torque_nm: yawMoment, max_torque_nm: yawLimit, omega_rps: wz, power_w: yawMoment * wz },
          ],
          contact: {
            mu_floor: muEff,
            normal_load_total_n: totalFz,
            front_load_n: fzFl + fzFr,
            rear_load_n: fzRl + fzRr,
            left_load_n: fzFl + fzRl,
            right_load_n: fzFr + fzRr,
            fl_load_n: fzFl,
            fr_load_n: fzFr,
            rl_load_n: fzRl,
            rr_load_n: fzRr,
            fl_mu: muFl,
            fr_mu: muFr,
            rl_mu: muRl,
            rr_mu: muRr,
            split_mu_yaw_nm: splitMuYaw,
            traction_force_n: traction,
            traction_fx_n: fx,
            traction_fy_n: fy,
            friction_cone_limit_n: coneLimit,
            friction_utilization: traction / coneLimit,
            slip_ratio: slipRatio,
            step_peak_slip_ratio: peakSlip[i],
            bumper_force_n: maxForceN,
          },
        };
        robot.wm_fusion = ctx.fusion;
      }
      return this.finishStep(start, obstacles, nextTime, oldLegs, lostTraction, articulatedBodies);
    }

    this.activeBackend = "ts-delassus-se3-fallback";

    // Coupled 4-substep multi-body integration + MuJoCo PGS multi-contact & Coulomb friction solver
    const NUM_SUBSTEPS = 4;
    const subDt = dt / NUM_SUBSTEPS;
    const lastMech: Array<ReturnType<typeof stepRobotMechanics>> = [];
    // A contact may resolve before the last integration step. Keep the
    // largest force with its own point, as in the native planar solver.
    const peaks = this.robots.map(() => ({ slip: 0, force: 0, point: null as [number, number] | null }));

    for (let sub = 0; sub < NUM_SUBSTEPS; sub++) {
      const rigidBodies: PlanarRigidBody[] = [];

      for (const [idx, robot] of this.robots.entries()) {
        const ctx = (robot as any)._pendingCmd;
        const spec = ctx.spec;
        const muLocal = surfaceFrictionAt(robot.pose.t[0], robot.pose.t[1], this.hazards.wet_floor,
          this.shiftMode ? undefined : this.patrolWorld?.wetCenterM);

        const mech = stepRobotMechanics({
          spec,
          dt_s: subDt,
          yaw_rad: robot.yaw_rad,
          vx_body_mps: robot.linear_vel_mps[0],
          vy_body_mps: robot.linear_vel_mps[1],
          omega_z_rps: robot.angular_vel_rps[2],
          pitch_rad: robot.pitch_rad,
          pitch_rate_rps: robot.pitch_rate_rps,
          roll_rad: robot.roll_rad,
          roll_rate_rps: robot.roll_rate_rps,
          steer_rad: robot.joints.steer_rad,
          cmd_vx_mps: ctx.cmdVx,
          cmd_vy_mps: ctx.cmdVy,
          cmd_omega_rps: ctx.cmdWz,
          contact_fx_world_n: 0,
          contact_fy_world_n: 0,
          mu_floor: muLocal,
        });
        lastMech[idx] = mech;
        peaks[idx]!.slip = Math.max(peaks[idx]!.slip, mech.contact.slip_ratio);
        if (mech.contact.slip_ratio > 1e-6) lostTraction.add(robot.id);

        const twistCmd: Twist = {
          angular: [0, 0, mech.next_omega_z_rps],
          linear: [mech.next_vx_body_mps, mech.next_vy_body_mps, 0],
        };
        const cay = integrateCayleyBounded(robot.pose, twistCmd, subDt);
        const [, , nextYaw] = quatToRpy(cay.next.q);
        const c = Math.cos(nextYaw);
        const s = Math.sin(nextYaw);

        robot.roll_rad = mech.next_roll_rad;
        robot.pitch_rad = mech.next_pitch_rad;
        robot.roll_rate_rps = mech.next_roll_rate_rps;
        robot.pitch_rate_rps = mech.next_pitch_rate_rps;
        robot.joints.steer_rad = mech.next_steer_rad;
        robot.joints.wheel_spin_rad += mech.wheel_spin_delta_rad;
        robot.joints.left_wheel_rad += mech.left_wheel_delta_rad;
        robot.joints.right_wheel_rad += mech.right_wheel_delta_rad;
        if (spec.id === "mecanum" || (this.recordLateralEncoders && spec.motionClass === "holonomic")) {
          const slip = 1 + 0.35 * mech.contact.slip_ratio;
          robot.joints.mecanum_side_rad = (robot.joints.mecanum_side_rad ?? 0) +
            mech.next_vy_body_mps * subDt * slip / Math.max(0.05, spec.wheel_radius_m);
        }
        robot.joints.mech_clock_s += mech.mech_clock_delta_s;
        robot.joints.gait_phase += mech.mech_clock_delta_s * Math.PI * 2;
        ctx.omegaH = Math.max(ctx.omegaH, cay.omegaH);
        ctx.substeps = Math.max(ctx.substeps, cay.substeps);
        ctx.admitted = ctx.admitted && cay.admitted;

        rigidBodies.push({
          id: robot.id,
          x: cay.next.t[0],
          y: cay.next.t[1],
          yaw: nextYaw,
          vxWorld: c * mech.next_vx_body_mps - s * mech.next_vy_body_mps,
          vyWorld: s * mech.next_vx_body_mps + c * mech.next_vy_body_mps,
          omegaZ: mech.next_omega_z_rps,
          mass: spec.mass_kg,
          inertiaZ: spec.inertia_zz_kgm2,
          halfLen: Math.max(spec.hull_half_len_m, spec.wheelbase_m * 0.48),
          radius: Math.max(spec.hull_half_wid_m, spec.collision_radius_m),
          heightM: spec.height_m,
        });
      }

      // Resolve coupled robot<->robot and robot<->fixture PGS impulses + non-penetration projection
      const pgs = solveFleetMulticontactPgs(
        rigidBodies,
        driveBoxes,
        this.map.room_width_m,
        this.map.room_depth_m,
        subDt,
      );

      for (let idx = 0; idx < this.robots.length; idx++) {
        const robot = this.robots[idx]!;
        const rb = rigidBodies[idx]!;
        const peak = peaks[idx]!;
        const force = pgs.maxContactForce[idx] ?? 0;
        if (force > 0) lostTraction.add(robot.id);
        if (force > peak.force) {
          peak.force = force;
          peak.point = pgs.contactPoints[idx] ?? null;
        }
        const c = Math.cos(rb.yaw);
        const s = Math.sin(rb.yaw);
        const vxBody = c * rb.vxWorld + s * rb.vyWorld;
        const vyBody = -s * rb.vxWorld + c * rb.vyWorld;

        robot.pose = { q: quatFromRpy(0, 0, rb.yaw), t: [rb.x, rb.y, 0] };
        robot.yaw_rad = rb.yaw;
        robot.linear_vel_mps = [vxBody, vyBody, 0];
        robot.angular_vel_rps = [robot.roll_rate_rps, robot.pitch_rate_rps, rb.omegaZ];

        const mech = lastMech[idx]!;
        const ctx = (robot as any)._pendingCmd;
        const shift = robot.task?.sidestep;
        shift?.observe(this.tick, {x: rb.x, y: rb.y, yawRad: rb.yaw, vx: vxBody, vy: vyBody, omega: rb.omegaZ,
          roll: robot.roll_rad, pitch: robot.pitch_rad, heave: robot.pose.t[2], steer: robot.joints.steer_rad},
          mech.contact.mu_floor, mech.contact.slip_ratio, Math.max(force, pgs.impulseCounts[idx]!), ctx.sweepScene);
        if (planarTrace) {
          const point = pgs.contactPoints[idx];
          planarTrace.push({
            robotId: robot.id, index: sub, x: rb.x, y: rb.y, yaw: rb.yaw, vxBody,
            ...(shift && {requestedVx: ctx.cmdVx}),
            requestedYawRate: ctx.cmdWz, yawRate: rb.omegaZ, steering: robot.joints.steer_rad,
            contacts: pgs.impulseCounts[idx]!, forceN: force, point: point ? [...point] : null,
            slip: mech.contact.slip_ratio,
          });
        }
        if (shift?.status().failure) ctx.cmdVx = ctx.cmdWz = 0;
        if (sub === NUM_SUBSTEPS - 1) {
          mech.contact.step_peak_slip_ratio = peak.slip;
          mech.contact.bumper_force_n = peak.force;
          robot.contact_point_world_m = peak.force > 1.0 ? peak.point : null;
          if (peak.force > 1.0) ctx.fusion.shield_active = true;

          const gazeYaw = Math.max(-1.4, Math.min(1.4, wrapAngle(ctx.desYaw - rb.yaw)));
          robot.joints.mast_yaw_rad += (gazeYaw - robot.joints.mast_yaw_rad) * Math.min(1, 8 * dt);
          robot.joints.mast_pitch_rad = Math.max(-0.35, Math.min(0.35, -0.08 + 0.12 * ctx.fusion.collision_risk));

          robot.lie_control = {
            log_error_norm: ctx.logErrNorm,
            pos_error_m: ctx.posErr,
            rot_error_rad: ctx.rotErr,
            xi_error_6d: [ctx.angE[0], ctx.angE[1], ctx.angE[2], ctx.linE[0], ctx.linE[1], ctx.linE[2]],
            cayley_omega_h: ctx.omegaH,
            cayley_substeps: ctx.substeps,
            cayley_admitted: ctx.admitted,
            power_w: mech.mechanical_power_w,
            chart: ctx.chart,
          };
          robot.mechanics = {
            actuators: mech.actuators,
            contact: mech.contact,
          };
          robot.wm_fusion = ctx.fusion;
        }
      }
    }

    return this.finishStep(start, obstacles, nextTime, oldLegs, lostTraction);
  }

  private finishStep(start: FleetPacket | null, obstacles: KitchenAabb[], nextTime: number, oldLegs: (LegSample | undefined)[],
    lostTraction: ReadonlySet<string>, articulated?: ReadonlyMap<number, ContactPose>): FleetPacket {
    const stepDt = nextTime - this.sim_time_s;
    for (const [i, robot] of this.robots.entries()) {
      const spec = ARCHETYPE_CATALOG[robot.archetype_id]!;
      const dock = (robot as any)._pendingCmd.restingDock;
      if (dock) {
        robot.pose = dock.pose;
        robot.linear_vel_mps = dock.linear;
        robot.angular_vel_rps = dock.angular;
        robot.roll_rate_rps = dock.rollRate;
        robot.pitch_rate_rps = dock.pitchRate;
        robot.contact_point_world_m = dock.point;
        robot.mechanics.contact.bumper_force_n = dock.force;
        robot.wm_fusion.shield_active = dock.shieldActive || dock.force > 1;
      }
      if (spec.id === "optimus") robot.joints.waist_yaw_rad = waistTurn(robot.angular_vel_rps[2]);
      if (spec.id === "swerve-4") {
        const [vx, vy] = robot.linear_vel_mps;
        robot.joints.steer_rad = Math.atan2(vy, Math.max(0.15, Math.abs(vx)));
      }
      if (spec.motionClass !== "legged") robot.joints.impact_brace = undefined;
      if (robot.joints.gait_blend !== undefined && articulated?.get(i)?.gaitBlend === undefined) {
        // Rejoin free gait continuously after a scene contact releases, on either backend.
        const measured = contactPose(robot);
        const next = advanceContactStance(measured, measured, nextTime - this.sim_time_s, ARCHETYPE_CATALOG[robot.archetype_id]?.gait_period_s);
        const atTarget = next.gaitBlend === Math.min(1, measured.speed / 0.14) && next.impactBrace === Math.min(0.28, measured.bumperForce / 650);
        robot.joints.gait_blend = atTarget ? undefined : next.gaitBlend;
        robot.joints.impact_brace = atTarget ? undefined : next.impactBrace;
      }
      const held = this.worldAngles.get(robot.id), posed = this.worldPoses.get(robot.id);
      const inWorld = held && posed && robot.joints.physics;
      const oldLeg = oldLegs[i];
      if (oldLeg) {
        const dt = nextTime - this.sim_time_s;
        const speed = Math.hypot(...robot.linear_vel_mps);
        // A loaded start can saturate traction and reach walking speed in one tick.
        // Engage the gait from its accepted amplitude before applying any open-loop motor increment.
        // Optimus takes shorter, more frequent lateral steps. At a slow dock, increasing
        // their frequency must not throw its pelvis and the carried pan into full sway.
        const blendSide = spec.id === "optimus" ? 0 : robot.linear_vel_mps[1];
        const blend = advanceGaitBlend(oldLeg.blend, gaitGroundRate(spec, speed, robot.angular_vel_rps[2], blendSide), dt, spec.gait_period_s!);
        robot.joints.gait_blend = blend === Math.min(1, speed / 0.14) && robot.joints.impact_brace === undefined ? undefined : blend;
        // The world's own leg angles replace these below. Working them out for a robot on the floor, its legs pressed
        // together, took three quarters of the kitchen's time.
        if (!inWorld) robot.joints.leg_angles_rad = driveStance(robot.archetype_id, oldLeg, legSample(robot)!, dt, lostTraction.has(robot.id), robot.legContactRelief);
      }
      syncArmDog(robot);
      syncMobileArm(robot);
      // A robot in the world proposes its predicted travel as a pure translation of the body the world has (every
      // joint, and the pelvis's roll, pitch and heading, as they are): the scene checks that straight sweep, and any
      // arm a task moves. The planar gait's animated legs are not its legs, and sweeping the difference between the
      // two, or the pelvis's sway turning every link, through the full CAD each tick cost most of a frame.
      if (inWorld) {
        robot.joints.leg_angles_rad = { ...held };
        robot.pose = { q: posed.q, t: [robot.pose.t[0], robot.pose.t[1], 0] };
        robot.yaw_rad = posed.yaw;
        robot.roll_rad = posed.roll;
        robot.pitch_rad = posed.pitch;
      }
    }
    this.tick++;
    this.sim_time_s = nextTime;
    const proposed = this.snapshot(obstacles);
    if (!start || !this.motionAcceptance) {
      return this.worldFleet && this.stepWorld(stepDt, obstacles, null).size ? this.snapshot(obstacles) : proposed;
    }
    const previousArms = this.robots.map(robot => robot.workArm);
    let fractions: ReadonlyMap<string, number>;
    let failed: { cause: unknown } | undefined;
    try {
      // The resolver fills in only the new, accepted fixture poses, after clipping their sweeps.
      delete proposed.moving_fixtures;
      fractions = this.motionAcceptance(start, proposed);
      this.movingFixtures = proposed.moving_fixtures;
    } catch (cause) {
      failed = { cause };
      this.wasmPhysics?.restore_suspensions();
      this.robots.forEach((robot, i) => { robot.workArm = previousArms[i]; });
      fractions = new Map(start.robots.map((r) => [r.id, 0]));
    }
    // The world moves the robots that stand in it; the scene's acceptance of their predicted motion scales the command.
    const inWorld = !failed && this.worldFleet ? this.stepWorld(stepDt, obstacles, fractions) : new Set<string>();
    let clipped = false;
    for (const previous of start.robots) {
      if (inWorld.has(previous.id)) continue;
      const fraction = fractions.get(previous.id);
      if (fraction === undefined || (Number.isFinite(fraction) && fraction >= 1)) continue;
      const robot = this.robots.find((r) => r.id === previous.id);
      if (!robot) continue;
      robot.task?.sidestep?.interrupt("shield", start.tick);
      const end = proposed.robots.find(r => r.id === previous.id)!;
      const result = failed ? structuredClone(previous) : projectRobotMotion(previous, end, fraction, robot.workArm ?? null);
      const p = result.pose_blender_m;
      robot.pose = {t: [p.x, p.y, p.z], q: p.quat_xyzw};
      robot.roll_rad = p.roll;
      robot.pitch_rad = p.pitch;
      robot.yaw_rad = p.yaw;
      robot.joints = result.joints;
      robot.linear_vel_mps = result.velocity.linear_mps;
      robot.angular_vel_rps = result.velocity.angular_rps;
      robot.roll_rate_rps = result.velocity.angular_rps[0];
      robot.pitch_rate_rps = result.velocity.angular_rps[1];
      if (!failed && this.wasmPhysics && robot.nativeBodyId !== undefined) {
        this.wasmPhysics.accept_stopped_suspension(robot.nativeBodyId, p.z, p.pitch, p.roll);
      }
      robot.mechanics = result.mechanics;
      robot.lie_control = result.lie_control;
      robot.wm_fusion = result.wm_fusion;
      robot.contact_point_world_m = result.contact_point_world_m ?? null;
      clipped = true;
    }
    // The next native step rebuilds contact warmstarts against the accepted poses.
    if (clipped) this.lastObsKey = "";
    if (failed) {
      this.tick = start.tick;
      this.sim_time_s = start.sim_time_s;
      throw failed.cause;
    }
    // The scene can accept a new hand pose even if the chassis took its entire step.
    return clipped || inWorld.size || this.robots.some((robot, i) => robot.workArm !== previousArms[i])
      ? this.snapshot(obstacles) : proposed;
  }

  /** The first robot the world reported fallen: when, which, what it was doing and commanded, and the readings of
   * the ticks before (for diagnosis). */
  worldFall: { tick: number; id: string; leg: string; before: unknown[] } | null = null;
  private worldTrail: unknown[] = [];

  /** The last joint angles the world gave each robot standing in it (figure link names), and its base attitude. */
  private worldAngles = new Map<string, Record<string, number>>();
  /** Seconds since each world robot last travelled (the arm-dog's arm stows while it walks empty-handed), its travel
   * speed over the floor, and the filtered station and heading, and their filtered rates, that speed is taken from. */
  private worldStill = new Map<string, number>();
  private worldTravel = new Map<string, number>();
  private worldTravelAt = new Map<string, [number, number, number]>();
  private worldTravelVel = new Map<string, [number, number, number]>();
  private worldPoses = new Map<string, { q: Quat; yaw: number; roll: number; pitch: number }>();

  /**
   * Advance the robots that stand in FrankenSim's world by `dt`: each gets its commanded twist, scaled by the fraction
   * of its predicted motion the scene accepted, and the arm angles its task holds; then the world steps and its
   * readings become the robots' state. Returns the ids it moved.
   */
  private stepWorld(dt: number, obstacles: KitchenAabb[], fractions: ReadonlyMap<string, number> | null): Set<string> {
    const fleet = this.worldFleet!;
    // The room's walls stand in the world too (the planar mechanics keep robots inside the room by its bounds).
    const w = this.map.room_width_m, d = this.map.room_depth_m, t = 0.2, h = 2.4;
    const walls: KitchenAabb[] = [
      { id: "wall-south", min_m: [-t, -t, 0], max_m: [w + t, 0, h] },
      { id: "wall-north", min_m: [-t, d, 0], max_m: [w + t, d + t, h] },
      { id: "wall-west", min_m: [-t, 0, 0], max_m: [0, d, h] },
      { id: "wall-east", min_m: [w, 0, 0], max_m: [w + t, d, h] },
    ];
    const moving = fleet.movingBoxSupport ? this.movingFixtures : undefined;
    this.fixtureStepS = worldElapsed(this.sim_time_s - dt, this.sim_time_s);
    const boxes = [...physicalFixtures(obstacles, moving !== undefined), ...walls];
    if (this.hazards.wet_floor) {
      const floor = (!this.shiftMode && this.patrolWorld?.wetCenterM) || PATROL_FAMILY.wet.centerM;
      const [width, depth] = PATROL_FAMILY.wet.sizeM;
      boxes.push({id: "hazard-spill-material", min_m: [floor[0]-width/2, floor[1]-depth/2, 0],
        max_m: [floor[0]+width/2, floor[1]+depth/2, 0]});
      // The cited wet zones of a working kitchen's floor are part of the hazard in the world (`hazardFloorBoxes`).
      boxes.push(...hazardFloorBoxes());
    }
    fleet.sync(this.robots.map((r) => ({ id: r.id, archetype: r.archetype_id, x: r.pose.t[0], y: r.pose.t[1], yaw: r.yaw_rad })), boxes);
    for (const robot of this.robots) {
      if (!fleet.has(robot.id)) continue;
      const cmd = (robot as any)._pendingCmd as { cmdVx: number; cmdVy: number; cmdWz: number } | undefined;
      const accepted = fractions?.get(robot.id) ?? 1;
      const f = Number.isFinite(accepted) ? Math.max(0, Math.min(1, accepted)) : 0;
      // Walking cannot steer to a meal dock's few millimetres (a humanoid stops wherever its last step lands, 1-2 cm
      // off; the arm-dog's trot is coarser still): within reach of a precise dock the robot is given the place to
      // stand, and steps its feet onto it.
      const finalLeg = !!robot.task?.precision && robot.active_path_idx >= robot.active_path.length - 1;
      // The planar sweep holds the arm-dog's whole hull clear of a worktop its body reaches over, up to 0.34 m from its
      // feet at the sink. Judged by that pose, it never got its dock there and marked time with the vegetable tray for
      // the rest of the shift; and backing out, it was sent the whole 0.46 m in one crawl and fell off a 41 cm step.
      // How near a dock it is, its feet tell.
      const at = finalLeg && robot.archetype_id === "quad-arm" && fleet.read(robot.id)?.station || robot.pose.t;
      const away = Math.hypot(robot.goal_pos_m[0] - at[0]!, robot.goal_pos_m[1] - at[1]!);
      const humanoid = robot.archetype_id === "g1" || robot.archetype_id === "optimus";
      const priorStance = this.worldDocking.get(robot.id);
      const wasDocking = priorStance !== undefined;
      // The first reverse trot pair can shift the hind thigh sideways
      // into a cabinet. If the exit lacks a step of side clearance,
      // fold first and crawl toward the midpoint until the dock is in reach.
      const backing = robot.archetype_id === "quad-arm" && finalLeg && wasDocking && f === 1 &&
        !(robot.payload?.mass_kg ?? 0) &&
        away >= QUAD_STANCE_REACH_M && away < 2 * QUAD_STANCE_REACH_M &&
        (cmd?.cmdVx ?? 0) < -Math.abs(cmd?.cmdVy ?? 0) &&
        Math.abs(wrapAngle(robot.task!.dockYaw - robot.yaw_rad)) < QUAD_STANCE_YAW_RAD &&
        computeClearanceAndRepulsion(robot.goal_pos_m, robot.task!.dockYaw, ARCHETYPE_CATALOG["quad-arm"]!,
          robot.id, obstacles, [], this.map).minClear < QUAD_STANCE_REACH_M;
      // The planar sweep can put G1 inside docking reach while its
      // feet are still a full step away. Check the last reported station
      // before switching from walking to final foot placement.
      let inReach = away < BIPED_STANCE_REACH_M;
      if (finalLeg && !wasDocking && robot.archetype_id === "g1" && inReach) {
        const station = fleet.read(robot.id)?.station;
        inReach = !!station &&
          Math.hypot(robot.goal_pos_m[0] - station[0], robot.goal_pos_m[1] - station[1]) < BIPED_STANCE_REACH_M;
      }
      const dock = finalLeg && (robot.archetype_id === "quad-arm"
        ? (backing || away < QUAD_STANCE_REACH_M) &&
          (wasDocking || Math.abs(wrapAngle(robot.task!.dockYaw - robot.yaw_rad)) < QUAD_STANCE_YAW_RAD)
        : humanoid && (wasDocking ? away < BIPED_STANCE_KEEP_M
          : inReach && Math.abs(wrapAngle(robot.task!.dockYaw - robot.yaw_rad)) < BIPED_STANCE_YAW_RAD));
      let stance: Vec3 | null = null;
      let stanceReset = false;
      if (dock) {
        const [x, y] = robot.goal_pos_m, {dockYaw, toleranceM, retry} = robot.task!;
        // A lift starts at the measured station, a few mm from the commanded pickup pose.
        // Sending that noise as a new target resets the biped's foot placement sequence
        // under load. Keep the original reference within the controller's 6 mm / 0.03 rad
        // resolution. The task still checks the actual pose against its own tolerance.
        stance = priorStance && humanoid && (robot.payload?.mass_kg ?? 0) > 0 &&
          Math.hypot(x - priorStance[0], y - priorStance[1]) <= Math.min(toleranceM, BIPED_PLACEMENT_RESOLUTION_M) &&
          Math.abs(wrapAngle(dockYaw - priorStance[2])) <= BIPED_PLACEMENT_YAW_RAD
          ? priorStance : [x, y, dockYaw];
        if (backing) stance = [(x + at[0]!) / 2, (y + at[1]!) / 2, dockYaw];
        // The planar proposal already contains the next walking command.
        // Only the world's reading tells us whether the feet have stopped.
        if (retry && humanoid && !robot.payload?.mass_kg) {
          stance = correctMissedStance(retry, stance, toleranceM, wasDocking && f === 1 ? fleet.read(robot.id) : null, dt);
        }
        this.worldDocking.set(robot.id, stance);
      } else this.worldDocking.delete(robot.id);
      if (!stance || !priorStance || stance.some((v, i) => v !== priorStance[i])) {
        this.loadedHeading.delete(robot.id);
        this.loadedStanceReset.delete(robot.id);
      } else if (humanoid && robot.task) {
        const nominalStance = stance;
        const reading = f === 1 ? fleet.read(robot.id) : null;
        const prior = this.loadedHeading.get(robot.id);
        if (prior?.aim) stance = prior.aim;
        else if (robot.payload?.mass_kg) {
          const state = prior ?? { stillS: 0 };
          stance = retryLoadedHeading(state, nominalStance, robot.task.toleranceM, reading, dt);
          this.loadedHeading.set(robot.id, state);
        } else this.loadedHeading.delete(robot.id);
        if (robot.payload?.mass_kg) {
          const resetState = this.loadedStanceReset.get(robot.id) ?? { stillS: 0, resets: 0 };
          const waitS = this.loadedHeading.get(robot.id)?.aim || (
            reading && Math.hypot(nominalStance[0] - reading.station[0], nominalStance[1] - reading.station[1]) <= robot.task.toleranceM &&
            Math.abs(wrapAngle(nominalStance[2] - reading.yaw)) <= 2 * BIPED_PLACEMENT_YAW_RAD
          ) ? 1.5 : 1;
          if (shouldResetLoadedStance(resetState, nominalStance, robot.task.toleranceM, reading, dt, waitS)) {
            this.loadedHeading.delete(robot.id);
            stance = null;
            stanceReset = true;
          }
          this.loadedStanceReset.set(robot.id, resetState);
        } else this.loadedStanceReset.delete(robot.id);
      }
      const turnToDock = robot.archetype_id === "quad-arm" && finalLeg && !dock
        ? quadTurnToDock(away, wrapAngle(robot.task!.dockYaw - robot.yaw_rad), [cmd?.cmdVx ?? 0, cmd?.cmdVy ?? 0, cmd?.cmdWz ?? 0])
        : null;
      // An empty arm-dog sets off with its arm folded over its body: asked to walk with it out (just released its load,
      // the task layer moving the arm on to its next work), it stands and folds it first (at most 3 s). Trotting off
      // with it out and folding it on the way, backing from the work surface, its body lurched 5 to 8 cm at a time and
      // it fell.
      const setOff = !dock && (turnToDock !== null || Math.abs(cmd?.cmdVx ?? 0) >= WORLD_WALK_DEADBAND_MPS ||
        Math.abs(cmd?.cmdVy ?? 0) >= WORLD_WALK_DEADBAND_MPS || Math.abs(cmd?.cmdWz ?? 0) >= WORLD_TURN_DEADBAND_RAD_S);
      const folding = (setOff || backing) && robot.archetype_id === "quad-arm" && !(robot.payload?.mass_kg ?? 0) &&
        !quadArmFolded(this.worldAngles.get(robot.id)) ? (this.worldFolding.get(robot.id) ?? 0) + dt : 0;
      this.worldFolding.set(robot.id, folding);
      const foldingInPlace = folding > 0 && folding <= QUAD_ARM_FOLD_MAX_S;
      const armPosture = this.worldArmPosture(robot, fleet, dock, setOff);
      let holdFeetForArm = false;
      if (robot.archetype_id === "quad-arm" && dock && !backing && !robot.payload?.mass_kg &&
          armPosture !== null && (this.worldStill.get(robot.id) ?? 0) >= 0.5) {
        // The scene can change the grasp on every accepted sweep. Dropping its
        // stance during the pantry approach starts a new crawl on each reach.
        if (this.sceneSweepsArticulatedRobots) {
          holdFeetForArm = !quadArmFolded(this.worldAngles.get(robot.id)) && this.isTaskDocked(robot.id);
        } else if (wasDocking) {
          // With a fixed arm target, rolling feet can trigger another crawl
          // before the body settles. Keep all four planted once the measured
          // station is in the dock. Work still requires a full stop.
          const r = fleet.read(robot.id);
          holdFeetForArm = !!r && r.controller.feet.length === 4 &&
            r.controller.feet.every(foot => foot.stance && foot.fz > 0) &&
            Math.hypot(r.station[0] - robot.goal_pos_m[0], r.station[1] - robot.goal_pos_m[1]) <= robot.task!.toleranceM &&
            Math.abs(wrapAngle(r.yaw - robot.task!.dockYaw)) < TASK_DOCK_YAW_RAD;
        }
      }
      const unwind = f < 0.02 && !dock && !foldingInPlace ? robot.worldCoastUnwind : undefined;
      const holdFresh = stanceReset ||
        (humanoid && finalLeg && (robot.payload?.mass_kg ?? 0) > 0 && away < LOADED_PRECISION_FRESH_M);
      fleet.stance(robot.id, foldingInPlace || holdFeetForArm ? null : stance, holdFresh);
      if (dock || foldingInPlace) fleet.command(robot.id, 0, 0, 0);
      else if (unwind) fleet.command(robot.id, unwind[0], unwind[1], 0);
      // Scaled, as the route's command is, by the share of its motion the scene accepted: refused (a held load already
      // against a fixture), it does not swing its arm round either.
      else if (turnToDock !== null) fleet.command(robot.id, 0, 0, turnToDock * f);
      else fleet.command(robot.id, (cmd?.cmdVx ?? 0) * f, (cmd?.cmdVy ?? 0) * f, (cmd?.cmdWz ?? 0) * f);
      // Travelling, as the world has been moving its station over the floor (the small commands that hold a robot at its
      // goal step it in place, its body swaying over its feet, and its arm is then free to work).
      const travelling = (this.worldTravel.get(robot.id) ?? 0) > 0.05;
      this.worldStill.set(robot.id, travelling ? 0 : (this.worldStill.get(robot.id) ?? Infinity) + dt);
      fleet.posture(robot.id, armPosture);
      fleet.payload(robot.id, robot.payload?.mass_kg ?? 0, robot.payload?.offset_body_m[1] ?? 0);
    }
    // Send the same whole control periods to the page and worker. Rounding
    // each camera tick in isolation gained 24 ms per second at 32 Hz.
    fleet.step(this.fixtureStepS, moving);
    const moved = new Set<string>();
    for (const robot of this.robots) {
      const r = fleet.read(robot.id);
      if (!r) continue;
      // The robot is where it stands (the middle of its feet), heading where its pelvis faces; the pelvis itself,
      // swaying over the feet, is drawn from its offset.
      if (dt > 0) {
        // Its travel: its station and heading filtered over 0.5 s, and the velocity of that filtered over 0.5 s more,
        // signed, before its size is taken. Each foot that lands moves the station a few centimetres, to and fro when
        // stepping in place: the size of each step's motion, taken first, read 3 cm of to and fro as 0.06 m/s of travel.
        // A turn on the spot is travel too, the trot under it as for a walk: 0.5 m/s of travel for each rad/s.
        const k = Math.min(1, dt / 0.5), at = this.worldTravelAt.get(robot.id) ?? [r.station[0], r.station[1], r.yaw];
        const next: [number, number, number] =
          [at[0] + k * (r.station[0] - at[0]), at[1] + k * (r.station[1] - at[1]), at[2] + k * wrapAngle(r.yaw - at[2])];
        const was = this.worldTravelVel.get(robot.id) ?? [0, 0, 0];
        const step = [next[0] - at[0], next[1] - at[1], next[2] - at[2]];
        const vel: [number, number, number] = [0, 1, 2].map((i) => was[i]! + k * (step[i]! / dt - was[i]!)) as [number, number, number];
        this.worldTravelAt.set(robot.id, next);
        this.worldTravelVel.set(robot.id, vel);
        this.worldTravel.set(robot.id, Math.hypot(vel[0], vel[1]) + 0.5 * Math.abs(vel[2]));
      }
      robot.pose = { q: quatFromRpy(r.roll, r.pitch, r.yaw), t: [r.station[0], r.station[1], 0] };
      robot.joints.world_root = [r.t[0] - r.station[0], r.t[1] - r.station[1], r.t[2]];
      robot.joints.world_settled = r.controller.standing && r.controller.feet.every((f) => f.stance);
      robot.yaw_rad = r.yaw;
      robot.roll_rad = r.roll;
      robot.pitch_rad = r.pitch;
      robot.linear_vel_mps = [r.vxBody, r.vyBody, 0];
      robot.angular_vel_rps = [0, 0, r.yawRate];
      robot.roll_rate_rps = r.rollRate;
      robot.pitch_rate_rps = r.pitchRate;
      robot.joints.leg_angles_rad = r.angles;
      robot.joints.physics = "frankensim-world";
      robot.joints.gait_blend = undefined;
      robot.joints.impact_brace = undefined;
      robot.contact_point_world_m = r.bumper.forceN > 1 ? r.bumper.point : null;
      robot.mechanics.contact.bumper_force_n = r.bumper.forceN;
      this.worldAngles.set(robot.id, r.angles);
      if (r.fallen && !this.worldFall) {
        this.worldFall = { tick: this.tick, id: robot.id, leg: robot.mission_leg, before: [...this.worldTrail] };
      }
      this.worldPoses.set(robot.id, { q: robot.pose.q, yaw: r.yaw, roll: r.roll, pitch: r.pitch });
      moved.add(robot.id);
    }
    // The last 2 s of each robot's state, kept for a fall's record.
    this.worldTrail.push({ tick: this.tick, robots: this.robots.filter((r) => fleet.has(r.id)).map((r) => {
      const cmd = (r as any)._pendingCmd, w = fleet.read(r.id);
      return { id: r.id, leg: r.mission_leg, xy: [+r.pose.t[0].toFixed(3), +r.pose.t[1].toFixed(3)], yaw: +r.yaw_rad.toFixed(3),
        z: w ? +w.t[2].toFixed(3) : null, roll: w ? +w.roll.toFixed(3) : null, pitch: w ? +w.pitch.toFixed(3) : null,
        cmd: cmd ? [+cmd.cmdVx.toFixed(3), +cmd.cmdVy.toFixed(3), +cmd.cmdWz.toFixed(3)] : null,
        bumper: w ? [+w.bumper.forceN.toFixed(0), w.bumper.link] : null, arm: r.joints.arm_control ?? null,
        armAngles: r.joints.arm_joints_rad?.map((a) => +a.toFixed(3)) ?? null,
        pairs: w && w.bumper.forceN > 5 ? (fleet as { diagnostics?: () => { pairs?: [string, number][] } }).diagnostics?.().pairs : undefined,
        payload: r.payload?.mass_kg ?? 0 };
    }) });
    if (this.worldTrail.length > 60) this.worldTrail.shift();
    for (const map of this.worldHistoryMaps()) {
      for (const id of [...map.keys()]) if (!fleet.has(id)) map.delete(id);
    }
    return moved;
  }

  /** The arm angles a task holds: a humanoid's posed work grip, or the arm-dog's six work motors and jaw. */
  private worldArmPosture(robot: InternalRobot, fleet: WorldPhysics, docking: boolean, setOff: boolean): Record<string, number> | null {
    if (robot.archetype_id === "quad-arm") {
      const arm = robot.joints.arm_joints_rad;
      if (robot.joints.arm_control !== "work" || arm?.length !== 6) return null;
      // Walking empty-handed, or setting off to (and until it has stood still a moment, or is stepping onto a dock), its
      // arm stays folded over its body, its stowed rest: the task layer lowers it along the back on the way to its next
      // pickup, and trotting so, the arm's 8 kg 10 cm back and low on the body, it ran away sideways or slid to a stop
      // and fell (in the shift, after the stock base). With a load it follows the task layer's carry.
      // Crawling onto a dock from further than QUAD_ARM_DOCK_REACH_M, empty-handed, it keeps the arm folded too: handed
      // its 12 mm dock 25 cm off (the stance reach is 30 cm) with the arm following the task layer's work over the
      // counter, it crawled there one foot at a time, its hind feet came within 3 cm of each other, and it fell sideways,
      // its hind legs meeting ("Clear the work surface", the page reading the world 2 ticks late). Nearer, it works it.
      const away = Math.hypot(robot.goal_pos_m[0] - robot.pose.t[0], robot.goal_pos_m[1] - robot.pose.t[1]);
      if (!(robot.payload?.mass_kg ?? 0) && (docking ? away > QUAD_ARM_DOCK_REACH_M
          : setOff || (this.worldStill.get(robot.id) ?? Infinity) < QUAD_ARM_STOW_STILL_S)) {
        return null;
      }
      const out: Record<string, number> = {};
      for (const name of fleet.figureJoints(robot.id)) {
        const angle = quadArmLinkAngle(name, arm, robot.joints.gripper_open);
        if (angle !== undefined) out[name] = angle;
      }
      return out;
    }
    const work = this.armPosture?.(robot.id) ?? null;
    if (robot.archetype_id !== "optimus" || !docking) return work;
    // Standing with the washed tray in one hand, Optimus has its centre of mass at its toes: the free arm hangs back
    // wherever it stands, at the sink, at a stop on its way and at the board, where its thumb could meet the table. Let
    // forward at a stop, that arm took the balance over the toes, and the robot had to catch itself, ran after its load
    // and could fall. A delayed reading from outside the dock must not start the swing at the rinse supply.
    const station = robot.payload?.counterbalance && fleet.read(robot.id)?.station;
    const atReach = station && Math.hypot(station[0] - robot.goal_pos_m[0], station[1] - robot.goal_pos_m[1]) < BIPED_STANCE_KEEP_M;
    const balance = !robot.payload && robot.task?.balanceReach ? "reach"
      : atReach || fleet.synchronousReadback === true && robot.payload?.counterbalance;
    return optimusDockPosture(work, robot.payload?.mass_kg ?? 0, balance);
  }

  snapshot(obstacles = this.activeObstacles()): FleetPacket {
    return {
      ok: true,
      tick: this.tick,
      sim_time_s: this.sim_time_s,
      scene_id: this.map.scene_id,
      focal_robot: this.focal_robot,
      engine_backend: this.activeBackend,
      hazards: { ...this.hazards },
      ...(!this.shiftMode && this.patrolWorld && {patrol_world: this.patrolWorld}),
      waypoints: this.map.waypoints,
      obstacles_active: obstacles,
      ...(this.movingFixtures && { moving_fixtures: this.movingFixtures }),
      robots: this.robots.map((r) => {
        const spec = loadedSpec(r);
        const gq = quatFromRpy(0, 0, r.goal_yaw_rad);
        const bodyQuat = quatFromRpy(r.roll_rad, r.pitch_rad, r.yaw_rad);
        return {
          id: r.id,
          archetype_id: r.archetype_id,
          kind: r.kind,
          label: r.label,
          drive: r.drive,
          short: r.short,
          color: r.color,
          dof: spec.dof,
          motion_class: spec.motionClass,
          mass_kg: spec.mass_kg,
          inertia_zz_kgm2: spec.inertia_zz_kgm2,
          ...(r.payload ? { payload: { mass_kg: r.payload.mass_kg, offset_body_m: [...r.payload.offset_body_m] as Vec3 } } : {}),
          pose_blender_m: {
            x: r.pose.t[0],
            y: r.pose.t[1],
            z: r.pose.t[2],
            roll: r.roll_rad,
            pitch: r.pitch_rad,
            yaw: r.yaw_rad,
            quat_xyzw: bodyQuat,
          },
          se3_matrix_row_major: se3RowMajor(bodyQuat, r.pose.t),
          velocity: {
            linear_mps: [...r.linear_vel_mps] as Vec3,
            angular_rps: [...r.angular_vel_rps] as Vec3,
            speed_mps: Math.hypot(r.linear_vel_mps[0], r.linear_vel_mps[1]),
          },
          goal_waypoint: r.goal_waypoint,
          goal_pos_m: [...r.goal_pos_m] as Vec3,
          goal_pose_blender_m: {
            x: r.goal_pos_m[0],
            y: r.goal_pos_m[1],
            z: r.goal_pos_m[2],
            roll: 0,
            pitch: 0,
            yaw: r.goal_yaw_rad,
            quat_xyzw: gq,
          },
          desired_pose_blender_m: { ...r.desired_pose_blender_m },
          raw_subgoal_blender_m: { ...r.raw_subgoal_blender_m },
          contact_point_world_m: r.contact_point_world_m ? ([...r.contact_point_world_m] as [number, number]) : null,
          planned_path_m: this.traffic && !this.shiftMode && !r.task ? this.traffic.route(r.id, this.sim_time_s)
            : r.active_path.slice(r.active_path_idx).map((p) => [...p] as Vec3),
          mission_leg: r.mission_leg,
          joints: {
            ...r.joints,
            ...(r.joints.leg_angles_rad ? {leg_angles_rad: {...r.joints.leg_angles_rad}} : {}),
            arm_joints_rad: [...r.joints.arm_joints_rad],
            ee_pos_blender_m: [...r.joints.ee_pos_blender_m] as Vec3,
          },
          lie_control: { ...r.lie_control, xi_error_6d: [...r.lie_control.xi_error_6d] as [number, number, number, number, number, number] },
          mechanics: {
            actuators: r.mechanics.actuators.map((a) => ({ ...a })),
            contact: { ...r.mechanics.contact },
          },
          wm_fusion: { ...r.wm_fusion },
        };
      }),
    };
  }
}
