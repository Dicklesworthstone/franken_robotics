/**
 * Authentic multi-body, DC actuator, and Coulomb tangential-contact mechanics
 * derived from `frankensim` (`fs-mbd::planar_drive`, `fs-mbd::roomba`,
 * `fs-mbd::articulated`, `fs-contact::tangential`) and `frob-worldmodel`
 * (`physics_audit.rs`, `KA-266`), covering all 18 landing-page archetypes.
 */

import type { Archetype } from '../figures/archetypes';
import { archetypes } from '../figures/archetypes';
import { makers } from '../figures/bodies';
import { envelope } from '../figures/envelope';

export const STANDARD_GRAVITY_MPS2 = 9.80665;
export const DRY_FLOOR_MU = 0.72;
export const WET_FLOOR_MU = 0.28;
const FLOOR_COULOMB_V_REG_MPS = 0.015;
const BUMPER_STIFFNESS_N_M = 2800.0;
const BUMPER_DAMPING_NS_M = 180.0;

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
  nominal_speed_mps: number;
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
  friction_cone_limit_n: number;
  friction_utilization: number;
  slip_ratio: number;
  bumper_force_n: number;
  friction_heat_w: number;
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

function buildSpec(a: Archetype): ArchetypePhysicsSpec {
  const body = makers[a.id]!(false);
  const env = envelope(body);
  const motionClass = inferMotionClass(a.id);

  // Extract optical eye/lens mount directly from the landing-page Body definition.
  let eyeLinkName = body.links[0]?.name ?? 'base';
  let eyeLocal: [number, number, number] = [0.22, Math.max(0.18, body.height * 0.6), 0];
  let pitchRad = -0.075;
  for (const link of body.links) {
    const lenses = link.parts.filter((p) => p.m === 'lens');
    if (lenses.length > 0) {
      // Average stereo eye pair cleanly when symmetric, otherwise take foremost sensor.
      const sorted = [...lenses].sort((p, q) => q.p[0] - p.p[0] || q.p[1] - p.p[1]);
      const primary = sorted[0]!;
      const paired = sorted.find(
        (p) => Math.abs(p.p[0] - primary.p[0]) < 0.015 && Math.abs(p.p[1] - primary.p[1]) < 0.015 && Math.abs(p.p[2] + primary.p[2]) < 0.015 && Math.abs(p.p[2]) > 0.005,
      );
      const yVal = paired ? primary.p[1] : primary.p[1];
      const zVal = paired ? 0 : primary.p[2];
      const clearanceX = a.id === 'hexapod-radial' || a.id === 'octopod' || a.id === 'omni-3' ? 0.14 : 0.045;
      eyeLinkName = link.name;
      eyeLocal = [primary.p[0] + clearanceX, yVal + (a.id === 'snake-crawler' ? 0.035 : 0.015), zVal];
      pitchRad = a.id === 'humanoid' ? -0.18 : a.id === 'snake-crawler' ? -0.03 : -0.085;
      break;
    }
  }
  if (a.id === 'swerve-4') {
    eyeLinkName = 'base';
    eyeLocal = [0.26, 0.245, 0];
    pitchRad = -0.09;
  }

  const sizeRadius = clamp(env.circle * 0.42, 0.25, 0.56);
  const trackW = clamp(env.width * 0.78, 0.28, 0.75);
  const wheelB = clamp(env.circle * 0.62, 0.35, 0.86);
  const massMap: Record<string, number> = {
    humanoid: 42.0,
    'mobile-manipulator': 54.0,
    'tracked-flipper': 48.0,
    ackermann: 36.0,
    'rocker-bogie': 34.0,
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
  const mass = massMap[a.id] ?? 22.0;
  const izz = Math.max(0.45, 0.24 * mass * (wheelB * wheelB + trackW * trackW));
  const nominal = body.speed > 0.05 ? body.speed : 0.65;
  const maxSpeed =
    motionClass === 'ackermann'
      ? 1.15
      : motionClass === 'holonomic'
        ? 1.05
        : a.id === 'humanoid' || a.id === 'quad-mammal' || a.id === 'wheel-leg'
          ? 1.05
          : a.id === 'snake-crawler'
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
  const stallTorque = clamp(mass * 0.72, 10, 42);
  const comHeight = clamp(env.height * 0.46, 0.08, 0.78);

  return {
    id: a.id,
    name: a.name,
    dof: a.dof,
    symmetry: a.symmetry,
    motionClass,
    mass_kg: mass,
    inertia_zz_kgm2: izz,
    com_height_m: comHeight,
    wheelbase_m: wheelB,
    track_width_m: trackW,
    wheel_radius_m: wheelR,
    nominal_speed_mps: nominal,
    max_speed_mps: maxSpeed,
    max_omega_rps: maxOmega,
    collision_radius_m: a.id === 'mobile-manipulator' || a.id === 'snake-crawler' ? 0.3 : clamp(sizeRadius, 0.24, 0.36),
    stall_torque_nm: stallTorque,
    no_load_rad_s: (maxSpeed * 1.45) / wheelR,
    gear_ratio: motionClass === 'legged' ? 12.0 : 8.5,
    actuator_names: actuatorNamesFor(a.id, motionClass),
    eyeMount: { linkName: eyeLinkName, localPos: eyeLocal, pitchRad },
  };
}

export const ARCHETYPE_CATALOG: Record<string, ArchetypePhysicsSpec> = Object.fromEntries(
  archetypes.map((a) => [a.id, buildSpec(a)]),
);

export const ARCHETYPE_LIST: ArchetypePhysicsSpec[] = archetypes.map((a) => ARCHETYPE_CATALOG[a.id]!);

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
    const vRef = Math.abs(inp.vx_body_mps) > 0.12 ? inp.vx_body_mps : 0.35 * Math.sign(inp.cmd_vx_mps || 1);
    const targetSteer = clamp(Math.atan2(inp.cmd_omega_rps * spec.wheelbase_m, Math.max(0.25, Math.abs(vRef))), -0.58, 0.58);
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

  let nextVx = clamp(inp.vx_body_mps + ax * dt_s, -spec.max_speed_mps * 1.15, spec.max_speed_mps * 1.15);
  let nextVy =
    spec.motionClass === 'holonomic' || spec.motionClass === 'legged'
      ? clamp(inp.vy_body_mps + ay * dt_s, -spec.max_speed_mps * 0.9, spec.max_speed_mps * 0.9)
      : clamp((inp.vy_body_mps + ay * dt_s) * Math.exp(-8.0 * dt_s), -0.35, 0.35);
  let nextW = clamp(inp.omega_z_rps + alphaZ * dt_s, -spec.max_omega_rps * 1.2, spec.max_omega_rps * 1.2);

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

  // Advance `bodies.ts` phase clock so grounded feet & belts track true ground speed + turning rate
  const turningEquiv = Math.abs(nextW) * Math.max(0.24, halfTrack);
  const effGroundRate = Math.max(nextSpeed, turningEquiv * 0.75);
  const mechClockDelta = effGroundRate > 0.015 ? (effGroundRate * dt_s) / Math.max(0.15, spec.nominal_speed_mps) : 0;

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
      friction_cone_limit_n: fFrictionLimit,
      friction_utilization: frictionUtil,
      slip_ratio: slipRatio,
      bumper_force_n: bumperForceMag,
      friction_heat_w: frictionHeatW,
    },
  };
}
