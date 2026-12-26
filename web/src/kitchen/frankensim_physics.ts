/**
 * Authentic multi-body, DC actuator, and Coulomb tangential-contact mechanics
 * derived from `frankensim` (`fs-mbd::planar_drive`, `fs-mbd::roomba`,
 * `fs-mbd::articulated`, `fs-contact::tangential`) and `frob-worldmodel`
 * (`physics_audit.rs`, `KA-266`), covering all 18 landing-page archetypes.
 */

import * as THREE from 'three';
import type { Archetype } from '../figures/archetypes';
import * as figArchetypes from '../figures/archetypes';
import { makers, TROT, type Body } from '../figures/bodies';
import { envelope, frames, ownPlace, placed } from '../figures/envelope';
import { G1_GAIT, g1Card, g1Legs } from '../figures/g1';
import { G1_LINKS } from '../figures/g1_model';
import { OPTIMUS_GAIT, OPTIMUS_LATERAL_STANCE_M, optimusCard } from '../figures/optimus';
import { QUAD_ARM } from '../figures/quad-arm';
import { solid } from '../figures/three-kit';

export const STANDARD_GRAVITY_MPS2 = 9.80665;
// Floor friction provenance. The values below are unchanged; the field data they can be read against:
// - Chang WR, Li KW, Huang YH, Filiaggi A, Courtney TK. Assessing floor slipperiness in fast-food restaurants in
//   Taiwan using objective and subjective measures. Applied Ergonomics 35 (2004) 401-408,
//   https://stacks.cdc.gov/view/cdc/217035. Two Brungraber Mark II slipmeters with Neolite pads, on the quarry tile of
//   seven areas in 10 fast-food kitchens. Mean COF by area: dry areas (beverage, walk-through, front counter)
//   0.91/0.90/0.90; greasy areas measured as found (fryer, oven, back vat) 0.79/0.72/0.71; the sink 0.28 (SD 0.21),
//   measured wet with water added.
// - Verma SK, Chang WR, Courtney TK, et al. A prospective study of floor surface, shoes, floor cleaning and slipping in
//   US limited-service restaurant workers. Occup Environ Med 68 (2011) 279-285, doi:10.1136/oem.2010.056218. The rate
//   of slipping fell 21% (95% CI 5-34%) for each 0.1 increase in a restaurant's mean kitchen COF.
// A slipmeter COF is a standardized reading with a Neolite test pad. It is not the friction of a robot's sole (or a
// tire) on this floor, so these numbers bound the floor and do not calibrate the contact.
/** Quarry tile under shoes. 0.78 lies in Chang 2004's greasy-area range (0.71-0.79), below its dry-area means. */
export const DRY_FLOOR_MU = 0.78;
/** The grease-spill core. 0.14 is below every greasy-area mean in Chang 2004 (lowest 0.71); the data support it
 * only as a sink or water-wet value (sink 0.28, SD 0.21). */
export const WET_FLOOR_MU = 0.14;
const FLOOR_COULOMB_V_REG_MPS = 0.015;
const BUMPER_STIFFNESS_N_M = 2800.0;
const BUMPER_DAMPING_NS_M = 180.0;

const g1HalfTrack = g1Legs.stance(g1Legs.WALK).out;
const g1Shoe = G1_LINKS.left_ankle_roll_link!.meshes[0]!;
const g1ToeReach = G1_GAIT.stride / 2 + g1Shoe.centre[0] + g1Shoe.size[0] / 2;

/** Advance the stepping clock when turning as well as translating. */
export function gaitGroundRate(spec: ArchetypePhysicsSpec, speed: number, yawRate: number, sideSpeed = 0) {
  if (spec.id === 'g1') {
    // The OEM stance is narrower than the forward stride. Exchange support
    // before sideways pelvis travel and the planted toe's turning arc consume
    // the distance from the neutral ankle track to the body's centreline.
    const crossSpeed = Math.abs(sideSpeed) + g1ToeReach * Math.abs(yawRate);
    return Math.max(speed, crossSpeed * G1_GAIT.stride / g1HalfTrack);
  }
  const gait = spec.id === 'optimus' ? OPTIMUS_GAIT : spec.id === 'quad-arm' ? TROT : undefined;
  // A 45-degree planted turn folds the Optimus knee bearings into each other.
  // Exchange support within 30 degrees on this rig, including when turning nearly in place.
  const stanceAngle = spec.id === 'optimus' ? Math.PI / 6 : Math.PI / 4;
  const turningArm = gait ? spec.nominal_speed_mps * gait.duty * gait.period / stanceAngle
    : Math.max(0.24, spec.track_width_m / 2) * 0.78;
  // Turning and sidestepping together consume the planted leg's lateral travel.
  // As the gait engages, the pelvis sway and the extra sidestep cadence grow together.
  const sideRate = spec.id === 'optimus' ? Math.abs(sideSpeed) * OPTIMUS_GAIT.stride / OPTIMUS_LATERAL_STANCE_M : 0;
  const gaitBlend = Math.min(1, speed / 0.14);
  return Math.max(speed, Math.abs(yawRate) * turningArm + sideRate * gaitBlend);
}

function aabbSignedDist2D(x: number, y: number, minX: number, minY: number, maxX: number, maxY: number): number {
  const dx = Math.max(0, minX - x, x - maxX);
  const dy = Math.max(0, minY - y, y - maxY);
  if (dx > 0 || dy > 0) return Math.hypot(dx, dy);
  return -Math.min(x - minX, maxX - x, y - minY, maxY - y);
}

/** Match `apps/kitchen_wasm/src/vehicle_dyn.rs` surface_friction_at(x, y, wet_floor). Provenance is at DRY_FLOOR_MU:
 * the dish-pit apron's 0.24 is within one SD of Chang 2004's wet sink mean (0.28, SD 0.21); the freezer-frost 0.32
 * has no field measurement behind it and is assumed. */
export function surfaceFrictionAt(x: number, y: number, wetFloor: boolean, spillCenter?: readonly [number, number]): number {
  let mu = DRY_FLOOR_MU;
  const dFrost = aabbSignedDist2D(x, y, 4.1, 5.2, 4.75, 8.2);
  if (dFrost < 0.3) {
    const t = clamp((0.3 - dFrost) / 0.45, 0, 1);
    mu = Math.min(mu, DRY_FLOOR_MU + (0.32 - DRY_FLOOR_MU) * t);
  }
  if (wetFloor) {
    const dDish = aabbSignedDist2D(x, y, 8.6, 15.2, 11.2, 18.4);
    if (dDish < 0.35) {
      const t = clamp((0.35 - dDish) / 0.55, 0, 1);
      mu = Math.min(mu, DRY_FLOOR_MU + (0.24 - DRY_FLOOR_MU) * t);
    }
    const gx = spillCenter ? x - (spillCenter[0] - 7.35) : x, gy = spillCenter ? y - (spillCenter[1] - 8.70) : y;
    const dGrease = aabbSignedDist2D(gx, gy, 6.55, 7.2, 8.15, 10.2);
    if (dGrease < 0.45) {
      const t = clamp((0.45 - dGrease) / 0.7, 0, 1);
      const s = t * t * (3 - 2 * t);
      mu = Math.min(mu, DRY_FLOOR_MU + (WET_FLOOR_MU - DRY_FLOOR_MU) * s);
    }
  }
  return mu;
}

export type MotionClass =
  | 'ackermann'
  | 'diff'
  | 'tracked'
  | 'holonomic'
  | 'legged'
  | 'balancer'
  | 'snake';

export interface EyeMount {
  linkName: string;
  /** Offset in the `bodies.ts` link frame (+X forward, +Y up, +Z right), placed just outside glass lens. */
  localPos: [number, number, number];
  pitchRad: number;
}

export interface ArchetypePhysicsSpec {
  id: string;
  name: string;
  dof: number;
  symmetry: string;
  motionClass: MotionClass;
  mass_kg: number;
  inertia_zz_kgm2: number;
  com_height_m: number;
  wheelbase_m: number;
  track_width_m: number;
  wheel_radius_m: number;
  height_m: number;
  hull_half_len_m: number;
  hull_half_wid_m: number;
  /** Actual low chassis and wheels when a separate articulated 3-D sweep checks the moving arm. */
  chassisHull?: {height: number; halfLen: number; halfWid: number};
  nominal_speed_mps: number;
  gait_period_s?: number;
  max_speed_mps: number;
  max_omega_rps: number;
  collision_radius_m: number;
  stall_torque_nm: number;
  no_load_rad_s: number;
  gear_ratio: number;
  actuator_names: string[];
  eyeMount: EyeMount;
}

export interface ActuatorTelemetry {
  name: string;
  torque_nm: number;
  max_torque_nm: number;
  omega_rps: number;
  power_w: number;
}

export interface ContactTelemetry {
  mu_floor: number;
  normal_load_total_n: number;
  front_load_n: number;
  rear_load_n: number;
  left_load_n: number;
  right_load_n: number;
  traction_force_n: number;
  traction_fx_n: number;
  traction_fy_n: number;
  friction_cone_limit_n: number;
  friction_utilization: number;
  slip_ratio: number;
  /** Largest solver slip ratio across the planar substeps in this control frame. */
  step_peak_slip_ratio?: number;
  bumper_force_n: number;
  friction_heat_w: number;
  fl_load_n?: number;
  fr_load_n?: number;
  rl_load_n?: number;
  rr_load_n?: number;
  fl_mu?: number;
  fr_mu?: number;
  rl_mu?: number;
  rr_mu?: number;
  split_mu_yaw_nm?: number;
}

export interface MechanicsStepInput {
  spec: ArchetypePhysicsSpec;
  dt_s: number;
  yaw_rad: number;
  vx_body_mps: number;
  vy_body_mps: number;
  omega_z_rps: number;
  pitch_rad: number;
  pitch_rate_rps: number;
  roll_rad: number;
  roll_rate_rps: number;
  steer_rad: number;
  /** Desired body-frame twist from SE(3) Lie controller (already includes WM residual). */
  cmd_vx_mps: number;
  cmd_vy_mps: number;
  cmd_omega_rps: number;
  /** World-frame unilateral contact force from obstacle/wall/peer overlaps. */
  contact_fx_world_n: number;
  contact_fy_world_n: number;
  mu_floor: number;
  /** Nonholonomic / speed-torque gains */
  kp_vel?: number;
  kp_yaw?: number;
}

export interface MechanicsStepOutput {
  next_vx_body_mps: number;
  next_vy_body_mps: number;
  next_omega_z_rps: number;
  next_pitch_rad: number;
  next_pitch_rate_rps: number;
  next_roll_rad: number;
  next_roll_rate_rps: number;
  next_steer_rad: number;
  ax_body_mps2: number;
  ay_body_mps2: number;
  alpha_z_rps2: number;
  mechanical_power_w: number;
  ground_speed_mps: number;
  wheel_spin_delta_rad: number;
  left_wheel_delta_rad: number;
  right_wheel_delta_rad: number;
  mech_clock_delta_s: number;
  actuators: ActuatorTelemetry[];
  contact: ContactTelemetry;
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, v));
}

function inferMotionClass(id: string): MotionClass {
  switch (id) {
    case 'ackermann':
      return 'ackermann';
    case 'mecanum':
    case 'omni-3':
    case 'swerve-4':
      return 'holonomic';
    case 'tracked-flipper':
      return 'tracked';
    case 'balancer-2w':
      return 'balancer';
    case 'snake-crawler':
      return 'snake';
    case 'quad-mammal':
    case 'quad-sprawl':
    case 'hexapod-radial':
    case 'octopod':
    case 'biped-point':
    case 'humanoid':
    case 'wheel-leg':
      return 'legged';
    default:
      return 'diff';
  }
}

function actuatorNamesFor(id: string, motionClass: MotionClass): string[] {
  switch (id) {
    case 'ackermann':
      return ['Rear L Drive', 'Rear R Drive', 'Rack Steer Servo', 'Diff Pinion'];
    case 'mecanum':
      return ['FL Roller Drive', 'FR Roller Drive', 'RL Roller Drive', 'RR Roller Drive'];
    case 'omni-3':
      return ['0° Omni Motor', '120° Omni Motor', '240° Omni Motor'];
    case 'swerve-4':
      return ['FL Drive+Steer', 'FR Drive+Steer', 'RL Drive+Steer', 'RR Drive+Steer'];
    case 'tracked-flipper':
      return ['Left Sprocket', 'Right Sprocket', 'Front Flippers', 'Rear Flippers'];
    case 'quad-mammal':
    case 'quad-sprawl':
      return ['Fore Hip/Thigh', 'Fore Knee', 'Hind Hip/Thigh', 'Hind Knee'];
    case 'wheel-leg':
      return ['Hip/Knee Stance', 'Fore Wheel Motors', 'Hind Wheel Motors', 'Active Abduction'];
    case 'hexapod-radial':
      return ['Tripod A Coxa', 'Tripod A Femur', 'Tripod B Coxa', 'Tripod B Femur'];
    case 'octopod':
      return ['Tetrapod A Drive', 'Tetrapod B Drive', 'Femur Lift', 'Hub Stabilizer'];
    case 'biped-point':
      return ['Left Hip Pitch', 'Left Knee', 'Right Hip Pitch', 'Right Knee'];
    case 'optimus':
      return ['Waist Yaw/Pitch', 'Hip Pitch/Roll', 'Knee Roller-Screw', 'Ankle Planetary'];
    case 'humanoid':
      return ['Waist Yaw/Roll', 'Hip Pitch/Roll', 'Knee Motors', 'Ankle Torque'];
    case 'mobile-manipulator':
      return ['Left Drive', 'Right Drive', 'Shoulder/Elbow', 'Wrist/Gripper'];
    case 'balancer-2w':
      return ['Left Hub Motor', 'Right Hub Motor', 'IMU Pitch Loop', 'Yaw Differential'];
    case 'snake-crawler':
      return ['Neck Undulation', 'Mid Body Wave', 'Tail Thrust', 'Lateral Blade'];
    case 'rocker-bogie':
      return ['Left 3x Hub', 'Right 3x Hub', 'Diff Linkage', 'Bogie Load Share'];
    case 'tri-wheel-stair':
      return ['Left Cluster', 'Right Cluster', 'Left Hub Drive', 'Right Hub Drive'];
    default:
      if (motionClass === 'diff') return ['Left Wheel', 'Right Wheel'];
      return ['Primary Drive', 'Steering / Balance'];
  }
}

const solidBBoxCache = new Map<string, THREE.Box3>();

function solidLocalBox(part: { s: string; d: number[] }): THREE.Box3 {
  const key = `${part.s}:${part.d.join(',')}`;
  let b = solidBBoxCache.get(key);
  if (!b) {
    const geo = solid(part.s as any, part.d as any);
    if (!geo.boundingBox) geo.computeBoundingBox();
    b = (geo.boundingBox ?? new THREE.Box3()).clone();
    solidBBoxCache.set(key, b);
  }
  return b;
}

/** Sweep all articulated links across one motion cycle using actual Solid bounding boxes to extract true OBB extents. */
function measureSweptCadHull(body: Body, motionClass: MotionClass): { height: number; halfLen: number; halfWid: number } {
  const { pose } = frames(body);
  const root = new THREE.Matrix4();
  const partMat = new THREE.Matrix4();
  const worldMat = new THREE.Matrix4();
  const vec = new THREE.Vector3();
  const partsByLink = body.links.map((l) =>
    l.parts
      .filter((p) => !p.coarse)
      .map((p) => ({ part: p, local: ownPlace(p), bbox: solidLocalBox(p) })),
  );
  const span = Math.max(2, body.cycle ?? 2);
  let maxAbsX = 0;
  let maxAbsZ = 0;
  let maxY = body.height;
  for (let s = 0; s < 12; s++) {
    const t = (s / 12) * span;
    const linkMats = pose(t, root);
    for (let li = 0; li < partsByLink.length; li++) {
      const lm = linkMats[li]!;
      for (const { part, local, bbox } of partsByLink[li]!) {
        const len = placed(part, local, t, partMat);
        worldMat.multiplyMatrices(lm, partMat);
        if (part.span && part.d[1]) {
          worldMat.scale(vec.set(1, len / part.d[1], 1));
        }
        const xs = [bbox.min.x, bbox.max.x];
        const ys = [bbox.min.y, bbox.max.y];
        const zs = [bbox.min.z, bbox.max.z];
        for (const x of xs) {
          for (const y of ys) {
            for (const z of zs) {
              vec.set(x, y, z).applyMatrix4(worldMat);
              maxAbsX = Math.max(maxAbsX, Math.abs(vec.x));
              maxAbsZ = Math.max(maxAbsZ, Math.abs(vec.z));
              if (vec.y > maxY) maxY = vec.y;
            }
          }
        }
      }
    }
  }
  const pad = motionClass === 'snake' ? 0.005 : 0.025;
  const halfLen = maxAbsX > 0.05 ? Math.max(0.22, maxAbsX + pad) : 0.35;
  const halfWid = maxAbsZ > 0.05 ? Math.max(0.18, maxAbsZ + pad) : 0.25;
  return { height: Math.max(0.18, maxY), halfLen, halfWid };
}

function buildSpec(a: Archetype & { of?: string }): ArchetypePhysicsSpec {
  const archClass = a.of ?? a.id;
  const body = (makers[a.id] ?? makers[archClass] ?? makers.ackermann)!(false);
  const env = envelope(body);
  const motionClass = inferMotionClass(archClass);
  const cadHull = measureSweptCadHull(body, motionClass);
  const chassisHull = a.id === 'mobile-manipulator' ? measureSweptCadHull({
    ...body, links: body.links.filter(link => ["base", "left.wheel", "right.wheel", "caster"].includes(link.name)),
  }, motionClass) : undefined;

  // Extract optical eye/lens mount directly from the landing-page Body definition.
  let eyeLinkName = body.links[0]?.name ?? 'base';
  let eyeLocal: [number, number, number] = [0.22, Math.max(0.18, body.height * 0.6), 0];
  let pitchRad = -0.075;
  for (const link of body.links) {
    const lenses = link.parts.filter((p) => p.m === 'lens');
    if (lenses.length > 0) {
      // BADAS takes one RGB exposure. Use the left physical lens of a stereo pair.
      const sorted = [...lenses].sort((p, q) => q.p[0] - p.p[0] || q.p[1] - p.p[1]);
      const primary = sorted[0]!;
      const paired = sorted.find(
        (p) => p.p[2] * primary.p[2] < 0 && Math.abs(p.p[0] - primary.p[0]) < 0.015 &&
          Math.abs(p.p[1] - primary.p[1]) < 0.015 && Math.abs(p.p[2] + primary.p[2]) < 0.015 && Math.abs(p.p[2]) > 0.005,
      );
      const lens = paired && paired.p[2] < primary.p[2] ? paired : primary;
      const clearanceX = paired ? 0.0 : archClass === 'hexapod-radial' || archClass === 'octopod' || archClass === 'omni-3' ? 0.14 : 0.045;
      eyeLinkName = link.name;
      eyeLocal = [lens.p[0] + clearanceX, lens.p[1] + (paired ? 0.0 : archClass === 'snake-crawler' ? 0.035 : 0.015), lens.p[2]];
      pitchRad = archClass === 'humanoid' ? -0.32 : archClass === 'biped-point' ? -0.24 : archClass === 'snake-crawler' ? -0.04 : -0.1;
      break;
    }
  }
  if (a.id === 'swerve-4') {
    eyeLinkName = 'base';
    eyeLocal = [0.26, 0.245, 0];
    pitchRad = -0.09;
  }

  const trackW = clamp(env.width * 0.78, 0.28, 0.75);
  const wheelB = clamp(env.circle * 0.62, 0.35, 0.86);
  const massMap: Record<string, number> = {
    optimus: 63.0,
    humanoid: 42.0,
    'mobile-manipulator': 54.0,
    'tracked-flipper': 48.0,
    ackermann: 36.0,
    'rocker-bogie': 34.0,
    'quad-arm': QUAD_ARM.massKg,
    'quad-mammal': 24.0,
    'wheel-leg': 28.0,
    'swerve-4': 26.0,
    mecanum: 25.0,
    'tri-wheel-stair': 22.0,
    'quad-sprawl': 18.0,
    'biped-point': 21.0,
    'balancer-2w': 19.0,
    octopod: 17.0,
    'hexapod-radial': 15.0,
    'omni-3': 14.0,
    'diff-drive': 16.0,
    'snake-crawler': 12.5,
  };
  const mass = a.id === 'optimus' ? optimusCard.massKg : a.id === 'g1' ? g1Card.massKg : (massMap[a.id] ?? massMap[archClass] ?? 22.0);
  const izz =
    a.id === 'optimus'
      ? optimusCard.inertiaYaw
      : a.id === 'g1'
        ? g1Card.inertiaYaw
        : Math.max(0.45, 0.24 * mass * (wheelB * wheelB + trackW * trackW));
  const nominal =
    a.id === 'optimus'
      ? optimusCard.nominalSpeed
      : a.id === 'g1'
        ? g1Card.nominalSpeed
        : body.speed > 0.05
          ? body.speed
          : 0.65;
  const maxSpeed =
    a.id === 'optimus'
      ? optimusCard.maxSpeed
      : a.id === 'g1'
        ? g1Card.maxSpeed
        : motionClass === 'ackermann'
          ? 1.15
          : motionClass === 'holonomic'
            ? 1.05
            : archClass === 'humanoid' || archClass === 'quad-mammal' || archClass === 'wheel-leg'
              ? 1.05
              : archClass === 'snake-crawler'
                ? 0.72
                : 0.92;
  const maxOmega =
    motionClass === 'ackermann'
      ? 1.45
      : motionClass === 'holonomic'
        ? 2.1
        : motionClass === 'tracked'
          ? 1.6
          : 1.95;
  const wheelR =
    motionClass === 'ackermann'
      ? 0.1
      : motionClass === 'diff' || motionClass === 'holonomic' || motionClass === 'balancer'
        ? 0.09
        : motionClass === 'tracked'
          ? 0.075
          : 0.095;
  const g1PeakTorque = Math.max(40, ...Object.values(g1Card.joints).map((j) => j.effort));
  const stallTorque =
    a.id === 'optimus'
      ? optimusCard.actuators['rotary-110']!.rated
      : a.id === 'g1'
        ? g1PeakTorque
        : clamp(mass * 0.72, 10, 42);
  const comHeight =
    a.id === 'optimus'
      ? optimusCard.centreOfMassM[1]
      : a.id === 'g1'
        ? g1Card.centreOfMassM[1]
        : clamp(env.height * 0.46, 0.08, 0.78);

  return {
    id: a.id,
    name: a.name,
    dof: a.dof,
    symmetry: a.symmetry,
    motionClass,
    mass_kg: mass,
    inertia_zz_kgm2: izz,
    com_height_m: comHeight,
    wheelbase_m: a.id === 'optimus' ? 0.34 : a.id === 'g1' ? 0.28 : wheelB,
    track_width_m: a.id === 'optimus' ? 0.32 : a.id === 'g1' ? 0.24 : trackW,
    wheel_radius_m: wheelR,
    height_m: a.id === 'optimus' ? optimusCard.heightM : a.id === 'g1' ? g1Card.heightM : cadHull.height,
    hull_half_len_m: cadHull.halfLen,
    chassisHull,
    hull_half_wid_m: cadHull.halfWid,
    nominal_speed_mps: nominal,
    gait_period_s: a.id === 'quad-arm' ? TROT.period : body.cycle,
    max_speed_mps: maxSpeed,
    max_omega_rps: maxOmega,
    collision_radius_m: a.id === 'optimus' ? 0.28 : a.id === 'g1' ? 0.24 : Math.max(0.24, Math.min(cadHull.halfWid + 0.04, 0.42)),
    stall_torque_nm: stallTorque,
    no_load_rad_s: (maxSpeed * 1.45) / wheelR,
    gear_ratio: motionClass === 'legged' ? 12.0 : 8.5,
    actuator_names: actuatorNamesFor(a.id === 'optimus' ? 'optimus' : archClass, motionClass),
    eyeMount: { linkName: eyeLinkName, localPos: eyeLocal, pitchRad },
  };
}

const ALL_ARCHETYPES: Array<Archetype & { of?: string }> =
  (figArchetypes as unknown as { roster?: Array<Archetype & { of?: string }> }).roster ?? figArchetypes.archetypes;

export const ARCHETYPE_CATALOG: Record<string, ArchetypePhysicsSpec> = Object.fromEntries(
  ALL_ARCHETYPES.map((a) => [a.id, buildSpec(a)]),
);

export const ARCHETYPE_LIST: ArchetypePhysicsSpec[] = ALL_ARCHETYPES.map((a) => ARCHETYPE_CATALOG[a.id]!);

/**
 * Resolve unilateral obstacle/wall/peer contact force acting on a circular chassis footprint.
 * Uses `fs-roomba-wasm::BumperWallContactComponent` viscoelastic Kelvin-Voigt contact law.
 */
export function computeUnilateralContactForce(
  posX: number,
  posY: number,
  velWorldX: number,
  velWorldY: number,
  radius: number,
  roomW: number,
  roomD: number,
  obstacles: Array<{ min_m: [number, number, number]; max_m: [number, number, number] }>,
  peers: Array<{ id: string; x: number; y: number; r: number }>,
  selfId: string,
): { fx: number; fy: number; maxPenetration: number } {
  let fx = 0;
  let fy = 0;
  let maxPen = 0;

  const addNormalContact = (nx: number, ny: number, pen: number) => {
    if (pen <= 0) return;
    if (pen > maxPen) maxPen = pen;
    const vn = velWorldX * nx + velWorldY * ny;
    const fn = Math.max(0, BUMPER_STIFFNESS_N_M * pen - BUMPER_DAMPING_NS_M * vn);
    fx += nx * fn;
    fy += ny * fn;
  };

  // Room walls
  if (posX - radius < 0.08) addNormalContact(1, 0, radius + 0.08 - posX);
  if (posX + radius > roomW - 0.08) addNormalContact(-1, 0, posX + radius - (roomW - 0.08));
  if (posY - radius < 0.08) addNormalContact(0, 1, radius + 0.08 - posY);
  if (posY + radius > roomD - 0.08) addNormalContact(0, -1, posY + radius - (roomD - 0.08));

  // Kitchen fixture AABBs + dynamic doors + speed rack
  for (const obs of obstacles) {
    const cx = clamp(posX, obs.min_m[0], obs.max_m[0]);
    const cy = clamp(posY, obs.min_m[1], obs.max_m[1]);
    const dx = posX - cx;
    const dy = posY - cy;
    const d = Math.hypot(dx, dy);
    if (d < radius && d > 1e-7) {
      addNormalContact(dx / d, dy / d, radius - d);
    }
  }

  // Inter-robot elastic bumper contacts
  for (const p of peers) {
    if (p.id === selfId) continue;
    const dx = posX - p.x;
    const dy = posY - p.y;
    const d = Math.hypot(dx, dy);
    const minDist = radius + p.r;
    if (d < minDist && d > 1e-7) {
      addNormalContact(dx / d, dy / d, minDist - d);
    }
  }

  return { fx, fy, maxPenetration: maxPen };
}

/**
 * Step rigid-body multi-actuator dynamics for one robot morphology using:
 * - Morphology-specific wrench allocation -> per-actuator DC speed-torque saturation
 * - Normal load transfer & `fs-contact` Coulomb friction circle traction bound
 * - Regularized floor rolling resistance & yaw scrub dissipation (`fs-roomba-wasm`)
 * - Semi-implicit Euler twist advance + inverted-pendulum / suspension pitch-roll dynamics
 */
export function stepRobotMechanics(inp: MechanicsStepInput): MechanicsStepOutput {
  const { spec, dt_s } = inp;
  const mu = clamp(inp.mu_floor, 0.08, 1.2);
  const kpV = inp.kp_vel ?? 4.8;
  const kpW = inp.kp_yaw ?? 5.4;

  // 1. Desired spatial wrench in robot body frame (+X forward, +Y left, +Z up yaw).
  let fxDes = spec.mass_kg * kpV * (inp.cmd_vx_mps - inp.vx_body_mps);
  let fyDes =
    spec.motionClass === 'holonomic' || spec.motionClass === 'legged'
      ? spec.mass_kg * kpV * (inp.cmd_vy_mps - inp.vy_body_mps)
      : -spec.mass_kg * 12.0 * inp.vy_body_mps; // Nonholonomic tire lateral stiff damping
  let tzDes = spec.inertia_zz_kgm2 * kpW * (inp.cmd_omega_rps - inp.omega_z_rps);

  // For Ackermann, relate steering angle to yaw curvature rate
  let nextSteer = inp.steer_rad;
  if (spec.motionClass === 'ackermann') {
    // At low speed pre-steer for the requested gear. With no drive request
    // retain the coasting direction until the chassis comes to rest.
    const vRef = Math.abs(inp.vx_body_mps) > 0.12
      ? inp.vx_body_mps
      : 0.35 * Math.sign(inp.cmd_vx_mps || inp.vx_body_mps || 1);
    // Yaw rate is signed in the body frame. In reverse the same yaw
    // requires opposite steering because omega = vx * tan(delta) / L.
    const targetSteer = clamp(Math.atan2(Math.sign(vRef) * inp.cmd_omega_rps * spec.wheelbase_m, Math.max(0.25, Math.abs(vRef))), -0.58, 0.58);
    const maxRate = 2.2;
    nextSteer = inp.steer_rad + clamp(targetSteer - inp.steer_rad, -maxRate * dt_s, maxRate * dt_s);
    // Lateral cornering force arises from non-zero steering & forward speed: F_y = m v^2 tan(delta) / L
    const kappa = Math.tan(nextSteer) / spec.wheelbase_m;
    const reqYaw = inp.vx_body_mps * kappa;
    tzDes = spec.inertia_zz_kgm2 * (7.5 * (reqYaw - inp.omega_z_rps) + (inp.cmd_omega_rps - inp.omega_z_rps) * 2.2);
  } else if (spec.motionClass === 'holonomic') {
    nextSteer = Math.atan2(inp.cmd_vy_mps, Math.max(0.05, Math.hypot(inp.cmd_vx_mps, inp.cmd_vy_mps)));
  }

  // 2. Actuator Jacobian inverse allocation + DC motor torque-speed saturation
  const rW = spec.wheel_radius_m;
  const halfTrack = 0.5 * spec.track_width_m;
  const omegaLeftEst = (inp.vx_body_mps - halfTrack * inp.omega_z_rps) / rW;
  const omegaRightEst = (inp.vx_body_mps + halfTrack * inp.omega_z_rps) / rW;
  const saturateMotor = (tCmd: number, omegaShaft: number) => {
    const droop = Math.max(0.15, 1.0 - Math.min(0.85, Math.abs(omegaShaft) / Math.max(1e-3, spec.no_load_rad_s)));
    const tLim = spec.stall_torque_nm * droop;
    return clamp(tCmd, -tLim, tLim);
  };

  let tauL = 0;
  let tauR = 0;
  let fxMotor = fxDes;
  let fyMotor = fyDes;
  let tzMotor = tzDes;

  if (spec.motionClass === 'diff' || spec.motionClass === 'tracked' || spec.motionClass === 'balancer') {
    const tauLDes = 0.5 * (fxDes - tzDes / halfTrack) * rW;
    const tauRDes = 0.5 * (fxDes + tzDes / halfTrack) * rW;
    tauL = saturateMotor(tauLDes, omegaLeftEst);
    tauR = saturateMotor(tauRDes, omegaRightEst);
    fxMotor = (tauL + tauR) / rW;
    tzMotor = ((tauR - tauL) * halfTrack) / rW;
    fyMotor = -spec.mass_kg * 11.5 * inp.vy_body_mps;
  } else if (spec.motionClass === 'ackermann') {
    const tauRearL = saturateMotor(0.5 * fxDes * rW, omegaLeftEst);
    const tauRearR = saturateMotor(0.5 * fxDes * rW, omegaRightEst);
    tauL = tauRearL;
    tauR = tauRearR;
    fxMotor = (tauRearL + tauRearR) / rW;
    const maxSteerTorque = spec.stall_torque_nm * 0.75;
    tzMotor = clamp(tzDes, -maxSteerTorque * 2.4, maxSteerTorque * 2.4);
  } else {
    // Holonomic / legged / snake generalized drive saturation
    const maxF = (2.0 * spec.stall_torque_nm) / rW;
    const mag = Math.hypot(fxDes, fyDes);
    const scale = mag > maxF ? maxF / mag : 1.0;
    fxMotor = fxDes * scale;
    fyMotor = fyDes * scale;
    const maxTz = maxF * halfTrack;
    tzMotor = clamp(tzDes, -maxTz, maxTz);
    tauL = saturateMotor(0.5 * (fxMotor - tzMotor / halfTrack) * rW, omegaLeftEst);
    tauR = saturateMotor(0.5 * (fxMotor + tzMotor / halfTrack) * rW, omegaRightEst);
  }

  // 3. Regularized floor Coulomb + viscous rolling resistance & tracked yaw scrub
  const spd = Math.hypot(inp.vx_body_mps, inp.vy_body_mps);
  const cRoll = spec.motionClass === 'tracked' ? 0.045 : 0.024;
  const fNormalTotal = spec.mass_kg * STANDARD_GRAVITY_MPS2;
  const fRollMag = cRoll * fNormalTotal * Math.tanh(spd / FLOOR_COULOMB_V_REG_MPS) + 3.2 * spd;
  const fRollX = spd > 1e-5 ? (-inp.vx_body_mps / spd) * fRollMag : 0;
  const fRollY = spd > 1e-5 ? (-inp.vy_body_mps / spd) * fRollMag : 0;
  const scrubCoeff = spec.motionClass === 'tracked' ? 2.6 : 0.85;
  const tzScrub = -scrubCoeff * fNormalTotal * halfTrack * 0.04 * Math.tanh(inp.omega_z_rps / 0.03) - 1.4 * inp.omega_z_rps;

  // 4. `fs-contact` Coulomb friction circle clamp ||f_traction|| <= mu * F_n
  const fFrictionLimit = mu * fNormalTotal;
  const tractionMag = Math.hypot(fxMotor, fyMotor);
  const frictionUtil = Math.min(1.8, tractionMag / Math.max(1e-3, fFrictionLimit));
  let fxTraction = fxMotor;
  let fyTraction = fyMotor;
  let slipRatio = 0;
  if (tractionMag > fFrictionLimit) {
    const s = fFrictionLimit / tractionMag;
    fxTraction *= s;
    fyTraction *= s;
    slipRatio = clamp((tractionMag - fFrictionLimit) / Math.max(1.0, tractionMag), 0, 0.85);
  }
  const tzMax = fFrictionLimit * Math.max(halfTrack, 0.25 * spec.wheelbase_m);
  const tzTraction = clamp(tzMotor, -tzMax, tzMax);

  // Transform external contact forces (bumper vs walls/obstacles/peers) into body frame
  const cy = Math.cos(inp.yaw_rad);
  const sy = Math.sin(inp.yaw_rad);
  const contactFxBody = cy * inp.contact_fx_world_n + sy * inp.contact_fy_world_n;
  const contactFyBody = -sy * inp.contact_fx_world_n + cy * inp.contact_fy_world_n;
  const bumperForceMag = Math.hypot(inp.contact_fx_world_n, inp.contact_fy_world_n);

  // 5. Net body-frame accelerations + semi-implicit Euler advance
  const ax = (fxTraction + fRollX + contactFxBody) / spec.mass_kg;
  const ay = (fyTraction + fRollY + contactFyBody) / spec.mass_kg;
  const alphaZ = (tzTraction + tzScrub) / spec.inertia_zz_kgm2;

  // Under low-mu wet-spill slipping, lateral grip falls off so robots skid tangentially before catching traction!
  const latDecay = spec.motionClass === 'holonomic' || spec.motionClass === 'legged' ? 0 : Math.max(1.2, 10.5 * (1.0 - 0.85 * slipRatio));
  let nextVx = clamp(inp.vx_body_mps + ax * dt_s, -spec.max_speed_mps * 1.25, spec.max_speed_mps * 1.25);
  let nextVy =
    latDecay === 0
      ? clamp(inp.vy_body_mps + ay * dt_s, -spec.max_speed_mps * 0.95, spec.max_speed_mps * 0.95)
      : clamp((inp.vy_body_mps + ay * dt_s) * Math.exp(-latDecay * dt_s), -spec.max_speed_mps * 0.9, spec.max_speed_mps * 0.9);
  let nextW = clamp(inp.omega_z_rps + alphaZ * dt_s, -spec.max_omega_rps * 1.25, spec.max_omega_rps * 1.25);

  // Near-zero deadband stop so robots settle crisply without numerical creep
  if (Math.abs(inp.cmd_vx_mps) < 1e-3 && Math.abs(nextVx) < 0.012 && Math.abs(contactFxBody) < 1.0) nextVx = 0;
  if (Math.abs(inp.cmd_vy_mps) < 1e-3 && Math.abs(nextVy) < 0.012 && Math.abs(contactFyBody) < 1.0) nextVy = 0;
  if (Math.abs(inp.cmd_omega_rps) < 1e-3 && Math.abs(nextW) < 0.015) nextW = 0;

  // 6. Normal load transfer (fore-aft + lateral) from realized acceleration & CoM height
  const dFzLong = (spec.mass_kg * spec.com_height_m * ax) / Math.max(0.25, spec.wheelbase_m);
  const dFzLat = (spec.mass_kg * spec.com_height_m * ay) / Math.max(0.25, spec.track_width_m);
  const frontLoad = clamp(0.5 * fNormalTotal - dFzLong, 0.05 * fNormalTotal, 0.95 * fNormalTotal);
  const rearLoad = fNormalTotal - frontLoad;
  const leftLoad = clamp(0.5 * fNormalTotal - dFzLat, 0.05 * fNormalTotal, 0.95 * fNormalTotal);
  const rightLoad = fNormalTotal - leftLoad;

  // 7. Suspension pitch/roll & inverted-pendulum balance dynamics
  let nextPitch = inp.pitch_rad;
  let nextPitchRate = inp.pitch_rate_rps;
  let nextRoll = inp.roll_rad;
  let nextRollRate = inp.roll_rate_rps;
  if (spec.motionClass === 'balancer') {
    const targetLean = clamp(Math.atan2(ax, STANDARD_GRAVITY_MPS2) * 1.65 + 0.09 * nextVx, -0.34, 0.34);
    const omegaN = 8.5;
    const zeta = 0.72;
    const pitchAcc = omegaN * omegaN * (targetLean - inp.pitch_rad) - 2 * zeta * omegaN * inp.pitch_rate_rps;
    nextPitchRate = clamp(inp.pitch_rate_rps + pitchAcc * dt_s, -3.0, 3.0);
    nextPitch = clamp(inp.pitch_rad + nextPitchRate * dt_s, -0.38, 0.38);
  } else {
    const pitchEq = clamp(-(ax / STANDARD_GRAVITY_MPS2) * 0.14, -0.1, 0.1);
    const rollEq = clamp((ay / STANDARD_GRAVITY_MPS2) * 0.12, -0.1, 0.1);
    nextPitchRate += (38.0 * (pitchEq - inp.pitch_rad) - 9.2 * inp.pitch_rate_rps) * dt_s;
    nextPitch = clamp(inp.pitch_rad + nextPitchRate * dt_s, -0.14, 0.14);
    nextRollRate += (40.0 * (rollEq - inp.roll_rad) - 9.5 * inp.roll_rate_rps) * dt_s;
    nextRoll = clamp(inp.roll_rad + nextRollRate * dt_s, -0.14, 0.14);
  }

  // 8. No-slip arc-length integration for `bodies.ts` joint kinematics & wheel spin
  const nextSpeed = Math.hypot(nextVx, nextVy);
  const vLeftWheel = nextVx - halfTrack * nextW;
  const vRightWheel = nextVx + halfTrack * nextW;
  const slipFactor = 1.0 + 0.35 * slipRatio;
  const leftDelta = ((vLeftWheel * dt_s) / rW) * slipFactor;
  const rightDelta = ((vRightWheel * dt_s) / rW) * slipFactor;
  const centerWheelDelta = 0.5 * (leftDelta + rightDelta);

  // Advance `bodies.ts` phase clock so grounded feet & belts match true ground stride speed (1.0x for legged)
  const effGroundRate = gaitGroundRate(spec, nextSpeed, nextW, nextVy);
  const gaitScale = spec.motionClass === 'legged' ? 1.0 : spec.motionClass === 'snake' ? 1.15 : 1.0;
  const mechClockDelta = effGroundRate > 0.015 ? (effGroundRate * gaitScale * dt_s) / Math.max(0.15, spec.nominal_speed_mps) : 0;

  // Per-actuator telemetry breakdown matching morphology
  const mechPowerW = Math.abs(tauL * omegaLeftEst) + Math.abs(tauR * omegaRightEst) + Math.abs(tzTraction * nextW);
  const names = spec.actuator_names;
  const actuators: ActuatorTelemetry[] = names.map((name, idx) => {
    let t = idx % 2 === 0 ? tauL : tauR;
    let w = idx % 2 === 0 ? omegaLeftEst : omegaRightEst;
    if (spec.motionClass === 'ackermann' && idx === 2) {
      t = tzTraction * 0.45;
      w = (nextSteer - inp.steer_rad) / dt_s;
    } else if (spec.motionClass === 'legged') {
      const hipMod = Math.cos(idx * 1.1 + nextSpeed * 2.0);
      t = clamp((tauL + tauR) * 0.52 * (0.75 + 0.35 * hipMod), -spec.stall_torque_nm, spec.stall_torque_nm);
      w = (effGroundRate / Math.max(0.12, spec.wheel_radius_m * 1.8)) * (0.85 + 0.25 * hipMod);
    } else if (spec.motionClass === 'holonomic' && idx >= 2) {
      t = clamp(0.5 * (fyTraction / 2) * rW + (idx % 2 === 0 ? -0.5 : 0.5) * tauL, -spec.stall_torque_nm, spec.stall_torque_nm);
      w = (nextVx + (idx % 2 === 0 ? -nextVy : nextVy)) / rW;
    }
    return {
      name,
      torque_nm: t,
      max_torque_nm: spec.stall_torque_nm,
      omega_rps: w,
      power_w: Math.abs(t * w),
    };
  });

  const frictionHeatW =
    Math.abs(fRollX * nextVx + fRollY * nextVy) +
    Math.abs(tzScrub * nextW) +
    slipRatio * tractionMag * Math.max(0.05, nextSpeed);

  return {
    next_vx_body_mps: nextVx,
    next_vy_body_mps: nextVy,
    next_omega_z_rps: nextW,
    next_pitch_rad: nextPitch,
    next_pitch_rate_rps: nextPitchRate,
    next_roll_rad: nextRoll,
    next_roll_rate_rps: nextRollRate,
    next_steer_rad: nextSteer,
    ax_body_mps2: ax,
    ay_body_mps2: ay,
    alpha_z_rps2: alphaZ,
    mechanical_power_w: mechPowerW,
    ground_speed_mps: nextSpeed,
    wheel_spin_delta_rad: centerWheelDelta,
    left_wheel_delta_rad: leftDelta,
    right_wheel_delta_rad: rightDelta,
    mech_clock_delta_s: mechClockDelta,
    actuators,
    contact: {
      mu_floor: mu,
      normal_load_total_n: fNormalTotal,
      front_load_n: frontLoad,
      rear_load_n: rearLoad,
      left_load_n: leftLoad,
      right_load_n: rightLoad,
      traction_force_n: Math.hypot(fxTraction, fyTraction),
      traction_fx_n: fxTraction,
      traction_fy_n: fyTraction,
      friction_cone_limit_n: fFrictionLimit,
      friction_utilization: frictionUtil,
      slip_ratio: slipRatio,
      bumper_force_n: bumperForceMag,
      friction_heat_w: frictionHeatW,
      fl_load_n: clamp(0.25 * fNormalTotal - 0.5 * dFzLong - 0.5 * dFzLat, 0.025 * fNormalTotal, 0.9 * fNormalTotal),
      fr_load_n: clamp(0.25 * fNormalTotal - 0.5 * dFzLong + 0.5 * dFzLat, 0.025 * fNormalTotal, 0.9 * fNormalTotal),
      rl_load_n: clamp(0.25 * fNormalTotal + 0.5 * dFzLong - 0.5 * dFzLat, 0.025 * fNormalTotal, 0.9 * fNormalTotal),
      rr_load_n: clamp(0.25 * fNormalTotal + 0.5 * dFzLong + 0.5 * dFzLat, 0.025 * fNormalTotal, 0.9 * fNormalTotal),
      fl_mu: mu,
      fr_mu: mu,
      rl_mu: mu,
      rr_mu: mu,
      split_mu_yaw_nm: 0,
    },
  };
}

/* ---------- MuJoCo-inspired PGS Multi-Contact + Solimp/Solref Friction Solver ---------- */

export interface PlanarRigidBody {
  id: string;
  x: number;
  y: number;
  yaw: number;
  /** World-frame velocity [m/s]. */
  vxWorld: number;
  vyWorld: number;
  omegaZ: number;
  mass: number;
  inertiaZ: number;
  /** Hull half-length (fore/aft half-extent along local +X), half-width / circle radius [m], and standing height [m]. */
  halfLen: number;
  radius: number;
  heightM?: number;
}

interface ContactManifold {
  idxA: number;
  idxB: number; // -1 for static obstacle / room wall
  cx: number;
  cy: number;
  nx: number;
  ny: number;
  penetration: number;
  armAx: number;
  armAy: number;
  armBx: number;
  armBy: number;
  invMassN: number;
  invMassT: number;
  biasVel: number;
  mu: number;
  lambdaN: number;
  lambdaT: number;
}

/** Sample overlapping bounding circles across the full longitudinal span [-halfLen, +halfLen] at full lateral radius. */
function hullCircles(b: PlanarRigidBody): Array<[number, number, number]> {
  const c = Math.cos(b.yaw);
  const s = Math.sin(b.yaw);
  const r = Math.max(0.16, b.radius);
  const span = Math.max(0, b.halfLen - r);
  if (span < 0.03) return [[b.x, b.y, r]];
  const stepMax = Math.max(0.12, r * 0.75);
  const nSeg = Math.max(1, Math.ceil((2 * span) / stepMax));
  const out: Array<[number, number, number]> = [];
  for (let i = 0; i <= nSeg; i++) {
    const off = -span + (2 * span * i) / nSeg;
    out.push([b.x + c * off, b.y + s * off, r]);
  }
  return out;
}

/** MuJoCo `solimp` smooth impedance sigmoid d(delta) in [0.85, 0.99]. */
function mujocoSolimp(pen: number): number {
  const w = 0.04;
  const x = clamp(pen / w, 0, 1);
  const s = x * x * (3 - 2 * x);
  return 0.86 + 0.13 * s;
}

/**
 * Projected Gauss-Seidel (PGS) multi-contact impulse & Coulomb friction solver
 * across all dynamic robot-robot pairs and static kitchen fixtures/walls.
 */
export function solveFleetMulticontactPgs(
  bodies: PlanarRigidBody[],
  obstacles: Array<{ min_m: [number, number, number]; max_m: [number, number, number] }>,
  roomW: number,
  roomD: number,
  dtS: number,
): { impulseCounts: number[]; maxContactForce: number[]; contactPoints: Array<[number, number] | null> } {
  const contacts: ContactManifold[] = [];
  const restitution = 0.22;
  const tauSolref = Math.max(dtS * 1.25, 0.018);

  const pushContact = (
    idxA: number,
    idxB: number,
    cx: number,
    cy: number,
    nx: number,
    ny: number,
    pen: number,
    mu: number,
  ) => {
    if (pen <= 0) return;
    const A = bodies[idxA]!;
    const B = idxB >= 0 ? bodies[idxB]! : null;
    const armAx = cx - A.x;
    const armAy = cy - A.y;
    const armBx = B ? cx - B.x : 0;
    const armBy = B ? cy - B.y : 0;
    const tx = -ny;
    const ty = nx;
    const rnA = armAx * ny - armAy * nx;
    const rtA = armAx * ty - armAy * tx;
    const rnB = B ? armBx * ny - armBy * nx : 0;
    const rtB = B ? armBx * ty - armBy * tx : 0;

    const invMA = 1 / A.mass;
    const invIA = 1 / A.inertiaZ;
    const invMB = B ? 1 / B.mass : 0;
    const invIB = B ? 1 / B.inertiaZ : 0;
    const imp = mujocoSolimp(pen);
    const invMassN = (invMA + rnA * rnA * invIA + invMB + rnB * rnB * invIB) / imp;
    const invMassT = (invMA + rtA * rtA * invIA + invMB + rtB * rtB * invIB) / imp;

    // Pre-impact normal velocity for MuJoCo solref + restitution bias
    const vAx = A.vxWorld - A.omegaZ * armAy;
    const vAy = A.vyWorld + A.omegaZ * armAx;
    const vBx = B ? B.vxWorld - B.omegaZ * armBy : 0;
    const vBy = B ? B.vyWorld + B.omegaZ * armBx : 0;
    const vn0 = (vAx - vBx) * nx + (vAy - vBy) * ny;
    const bounce = vn0 < -0.18 ? -restitution * (vn0 + 0.18) : 0;
    const penBias = (Math.max(0, pen - 0.0005) / tauSolref) * 0.9;

    contacts.push({
      idxA,
      idxB,
      cx,
      cy,
      nx,
      ny,
      penetration: pen,
      armAx,
      armAy,
      armBx,
      armBy,
      invMassN,
      invMassT,
      biasVel: Math.max(penBias, bounce),
      mu,
      lambdaN: 0,
      lambdaT: 0,
    });
  };

  const hulls = bodies.map(hullCircles);

  // 1. Dynamic robot <-> robot contacts
  for (let i = 0; i < bodies.length; i++) {
    for (let j = i + 1; j < bodies.length; j++) {
      for (const [ax, ay, ar] of hulls[i]!) {
        for (const [bx, by, br] of hulls[j]!) {
          const dx = ax - bx;
          const dy = ay - by;
          const dist = Math.hypot(dx, dy);
          const sumR = ar + br;
          if (dist < sumR) {
            const nx = dist > 1e-6 ? dx / dist : 1;
            const ny = dist > 1e-6 ? dy / dist : 0;
            const pen = sumR - dist;
            const cx = bx + nx * (br - 0.5 * pen);
            const cy = by + ny * (br - 0.5 * pen);
            pushContact(i, j, cx, cy, nx, ny, pen, 0.44);
          }
        }
      }
    }
  }

  // 2. Dynamic robot <-> static fixtures, dynamic doors, speed rack & walls
  for (let i = 0; i < bodies.length; i++) {
    const bodyHeight = bodies[i]!.heightM ?? 1.85;
    for (const [ax, ay, ar] of hulls[i]!) {
      if (ax - ar < 0.05) pushContact(i, -1, 0.05, ay, 1, 0, ar + 0.05 - ax, 0.34);
      if (ax + ar > roomW - 0.05) pushContact(i, -1, roomW - 0.05, ay, -1, 0, ax + ar - (roomW - 0.05), 0.34);
      if (ay - ar < 0.05) pushContact(i, -1, ax, 0.05, 0, 1, ar + 0.05 - ay, 0.34);
      if (ay + ar > roomD - 0.05) pushContact(i, -1, ax, roomD - 0.05, 0, -1, ay + ar - (roomD - 0.05), 0.34);

      for (const obs of obstacles) {
        if (obs.min_m[2] > bodyHeight + 0.04) continue;
        const cx = clamp(ax, obs.min_m[0], obs.max_m[0]);
        const cy = clamp(ay, obs.min_m[1], obs.max_m[1]);
        const dx = ax - cx;
        const dy = ay - cy;
        const dist = Math.hypot(dx, dy);
        if (dist < ar) {
          let nx = 1;
          let ny = 0;
          if (dist > 1e-6) {
            nx = dx / dist;
            ny = dy / dist;
          } else {
            const l = Math.abs(ax - obs.min_m[0]);
            const r = Math.abs(obs.max_m[0] - ax);
            const b = Math.abs(ay - obs.min_m[1]);
            const t = Math.abs(obs.max_m[1] - ay);
            const m = Math.min(l, r, b, t);
            if (m === l) { nx = -1; ny = 0; }
            else if (m === r) { nx = 1; ny = 0; }
            else if (m === b) { nx = 0; ny = -1; }
            else { nx = 0; ny = 1; }
          }
          pushContact(i, -1, cx, cy, nx, ny, ar - dist, 0.34);
        }
      }
    }
  }

  // 3. 10 PGS iterations solving coupled normal complementarity + elliptic Coulomb friction cone
  for (let iter = 0; iter < 10; iter++) {
    for (const c of contacts) {
      const A = bodies[c.idxA]!;
      const B = c.idxB >= 0 ? bodies[c.idxB]! : null;

      // Normal impulse update
      const vAx = A.vxWorld - A.omegaZ * c.armAy;
      const vAy = A.vyWorld + A.omegaZ * c.armAx;
      const vBx = B ? B.vxWorld - B.omegaZ * c.armBy : 0;
      const vBy = B ? B.vyWorld + B.omegaZ * c.armBx : 0;
      const vn = (vAx - vBx) * c.nx + (vAy - vBy) * c.ny;
      const dLambdaN = -(vn - c.biasVel) / c.invMassN;
      const nextLambdaN = Math.max(0, c.lambdaN + dLambdaN);
      const actN = nextLambdaN - c.lambdaN;
      c.lambdaN = nextLambdaN;

      if (actN !== 0) {
        const jnx = c.nx * actN;
        const jny = c.ny * actN;
        A.vxWorld += jnx / A.mass;
        A.vyWorld += jny / A.mass;
        A.omegaZ += (c.armAx * jny - c.armAy * jnx) / A.inertiaZ;
        if (B) {
          B.vxWorld -= jnx / B.mass;
          B.vyWorld -= jny / B.mass;
          B.omegaZ -= (c.armBx * jny - c.armBy * jnx) / B.inertiaZ;
        }
      }

      // Tangential friction impulse clamped to Coulomb cone |lambda_t| <= mu * lambda_n
      const tx = -c.ny;
      const ty = c.nx;
      const vAx2 = A.vxWorld - A.omegaZ * c.armAy;
      const vAy2 = A.vyWorld + A.omegaZ * c.armAx;
      const vBx2 = B ? B.vxWorld - B.omegaZ * c.armBy : 0;
      const vBy2 = B ? B.vyWorld + B.omegaZ * c.armBx : 0;
      const vt = (vAx2 - vBx2) * tx + (vAy2 - vBy2) * ty;
      const maxT = c.mu * c.lambdaN;
      const nextLambdaT = clamp(c.lambdaT - vt / c.invMassT, -maxT, maxT);
      const actT = nextLambdaT - c.lambdaT;
      c.lambdaT = nextLambdaT;

      if (actT !== 0) {
        const jtx = tx * actT;
        const jty = ty * actT;
        A.vxWorld += jtx / A.mass;
        A.vyWorld += jty / A.mass;
        A.omegaZ += (c.armAx * jty - c.armAy * jtx) / A.inertiaZ;
        if (B) {
          B.vxWorld -= jtx / B.mass;
          B.vyWorld -= jty / B.mass;
          B.omegaZ -= (c.armBx * jty - c.armBy * jtx) / B.inertiaZ;
        }
      }
    }
  }

  // 4. Hard mass-weighted nonlinear position separation pass guaranteeing ZERO interpenetration
  for (let pass = 0; pass < 4; pass++) {
    for (let i = 0; i < bodies.length; i++) {
      for (let j = i + 1; j < bodies.length; j++) {
        const bodyA = bodies[i]!;
        const bodyB = bodies[j]!;
        const aX0 = bodyA.x;
        const aY0 = bodyA.y;
        const bX0 = bodyB.x;
        const bY0 = bodyB.y;
        const hullA = hullCircles(bodyA);
        const hullB = hullCircles(bodyB);
        const invA = 1 / bodyA.mass;
        const invB = 1 / bodyB.mass;
        const tot = invA + invB;
        for (const [ax0, ay0, ar] of hullA) {
          for (const [bx0, by0, br] of hullB) {
            // Re-evaluate live shifted circle centers so multi-circle parallel hulls never
            // accumulate N*pen overshoot in a single separation pass.
            const ax = ax0 + (bodyA.x - aX0);
            const ay = ay0 + (bodyA.y - aY0);
            const bx = bx0 + (bodyB.x - bX0);
            const by = by0 + (bodyB.y - bY0);
            const dx = ax - bx;
            const dy = ay - by;
            const dist = Math.hypot(dx, dy);
            const sumR = ar + br;
            if (dist < sumR - 0.0004) {
              const nx = dist > 1e-6 ? dx / dist : 1;
              const ny = dist > 1e-6 ? dy / dist : 0;
              const pen = sumR - dist;
              bodyA.x += nx * pen * (invA / tot);
              bodyA.y += ny * pen * (invA / tot);
              bodyB.x -= nx * pen * (invB / tot);
              bodyB.y -= ny * pen * (invB / tot);
            }
          }
        }
      }
      const body = bodies[i]!;
      const bodyHeight = body.heightM ?? 1.85;
      const x0 = body.x;
      const y0 = body.y;
      for (const [ax0, ay0, ar] of hullCircles(body)) {
        let ax = ax0 + (body.x - x0);
        let ay = ay0 + (body.y - y0);
        if (ax - ar < 0.05) {
          body.x += ar + 0.05 - ax;
          ax = ax0 + (body.x - x0);
        }
        if (ax + ar > roomW - 0.05) {
          body.x -= ax + ar - (roomW - 0.05);
          ax = ax0 + (body.x - x0);
        }
        if (ay - ar < 0.05) {
          body.y += ar + 0.05 - ay;
          ay = ay0 + (body.y - y0);
        }
        if (ay + ar > roomD - 0.05) {
          body.y -= ay + ar - (roomD - 0.05);
          ay = ay0 + (body.y - y0);
        }
        for (const obs of obstacles) {
          if (obs.min_m[2] > bodyHeight + 0.04) continue;
          ax = ax0 + (body.x - x0);
          ay = ay0 + (body.y - y0);
          const cx = clamp(ax, obs.min_m[0], obs.max_m[0]);
          const cy = clamp(ay, obs.min_m[1], obs.max_m[1]);
          const dx = ax - cx;
          const dy = ay - cy;
          const dist = Math.hypot(dx, dy);
          if (dist < ar - 0.0004) {
            if (dist > 1e-6) {
              const pen = ar - dist;
              body.x += (dx / dist) * pen;
              body.y += (dy / dist) * pen;
            } else {
              // Circle center is inside the obstacle AABB: escape toward the nearest face
              // that stays within room walls rather than pushing blindly in +x.
              const candidates: Array<[number, number, number, boolean]> = [
                [obs.min_m[0] - ar - ax, 0, ax - obs.min_m[0] + ar, obs.min_m[0] - ar >= 0.05],
                [obs.max_m[0] + ar - ax, 0, obs.max_m[0] - ax + ar, obs.max_m[0] + ar <= roomW - 0.05],
                [0, obs.min_m[1] - ar - ay, ay - obs.min_m[1] + ar, obs.min_m[1] - ar >= 0.05],
                [0, obs.max_m[1] + ar - ay, obs.max_m[1] - ay + ar, obs.max_m[1] + ar <= roomD - 0.05],
              ];
              const inRoom = candidates.filter((c) => c[3]);
              const pool = inRoom.length > 0 ? inRoom : candidates;
              pool.sort((a, b) => a[2] - b[2]);
              body.x += pool[0]![0];
              body.y += pool[0]![1];
            }
          }
        }
      }
    }
  }

  const impulseCounts = new Array<number>(bodies.length).fill(0);
  const maxContactForce = new Array<number>(bodies.length).fill(0);
  const contactPoints = new Array<[number, number] | null>(bodies.length).fill(null);
  for (const c of contacts) {
    const f = c.lambdaN / Math.max(1e-4, dtS);
    impulseCounts[c.idxA]! += 1;
    if (f >= maxContactForce[c.idxA]!) {
      maxContactForce[c.idxA] = f;
      contactPoints[c.idxA] = [c.cx, c.cy];
    }
    if (c.idxB >= 0) {
      impulseCounts[c.idxB]! += 1;
      if (f >= maxContactForce[c.idxB]!) {
        maxContactForce[c.idxB] = f;
        contactPoints[c.idxB] = [c.cx, c.cy];
      }
    }
  }
  return { impulseCounts, maxContactForce, contactPoints };
}
