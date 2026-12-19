/**
 * Opt-in four-arc SE(2) group-commutator sideways shift compiler for nonholonomic
 * kitchen wheelbases (Ackermann and differential drive).
 *
 * A forward left arc A, forward right arc B, reverse with the first curvature A^-1,
 * and reverse with the second curvature B^-1 compose to [A, B] = A B A^-1 B^-1,
 * cancelling forward travel and heading while producing lateral shift
 * |d| = 4 (1 - cos a) / kappa on the short branch 0 <= a <= pi.
 *
 * This module computes maneuver availability, typed segments, discretized twist
 * samples, reconstructed actuator commands, and the sampled hull footprint envelope.
 * It intentionally leaves obstacle clearance ("path-clear") to callers such as
 * floorRectGap checks.
 */
import {ARCHETYPE_CATALOG} from './frankensim_physics';
import type {FloorRect} from './patrol_footprint';

export const BRACKET_ACKERMANN_MAX_STEER_RAD = 0.52;
export const BRACKET_ACKERMANN_MAX_STEER_RATE_RPS = 2.2;
const DEFAULT_MIN_INNER_WHEEL_RATIO = 0.1;
const DEFAULT_MAX_STEPS_PER_ARC = 60_000;
const MIN_ARC_STEPS = 4;
const LIMIT_TOL = 1e-9;

export type BracketWheelbaseKind = 'ackermann' | 'diff-drive';
export type BracketSequenceOrder = 'commutator' | 'inverse-pairs';

export interface BracketPose2D {
  x: number;
  y: number;
  yawRad: number;
}

export interface BracketPose extends BracketPose2D {
  unwrappedYawRad: number;
  launchX: number;
  launchY: number;
  launchYawRad: number;
}

export interface BracketVehicleGeometry {
  kind: BracketWheelbaseKind;
  wheelbaseM: number;
  trackWidthM: number;
  maxWheelSpeedMps: number;
  maxBodySpeedMps: number;
  maxYawRateRps: number;
  hullHalfLengthM: number;
  hullHalfWidthM: number;
  wheelRadiusM?: number;
  nominalSpeedMps?: number;
  /** Ackermann steering angle limit in radians, strictly in (0, pi/2). */
  maxSteerRad?: number;
  /** Ackermann steering slew rate limit in rad/s, strictly positive. */
  maxSteerRateRps?: number;
  /** Minimum inner-wheel speed fraction (1 - kappa * b / 2 >= ratio) to prevent pivot/counter-rotation. */
  minInnerWheelRatio?: number;
}

export interface BracketMotionConstraints {
  dtS: number;
  maxSpeedMps: number;
  maxAccelMps2: number;
  stopDwellS: number;
  maxYawRateRps?: number;
  maxYawAccelRps2?: number;
  maxLateralAccelMps2?: number;
  maxSteerRad?: number;
  maxSteerRateRps?: number;
  maxJerkMps3?: number;
  minTurnRadiusM?: number;
  minCruiseSpeedMps?: number;
  /** May lower the allocation ceiling of 60,000 samples per segment. */
  maxStepsPerArc?: number;
}

export interface BracketShiftRequest {
  displacementM: number;
  startPose: BracketPose2D;
  vehicle: BracketVehicleGeometry;
  curvatureMInv: number;
  constraints: BracketMotionConstraints;
  allowReverse: boolean;
  order?: BracketSequenceOrder;
}

export type BracketRefusalReason =
  | 'reverse-not-permitted'
  | 'non-finite-input'
  | 'invalid-track-width'
  | 'invalid-wheelbase'
  | 'invalid-hull'
  | 'invalid-speed-limit'
  | 'invalid-accel-limit'
  | 'invalid-yaw-rate-limit'
  | 'invalid-steer-angle'
  | 'invalid-steer-rate'
  | 'invalid-stop-dwell'
  | 'invalid-dt'
  | 'invalid-curvature'
  | 'speed-envelope-empty'
  | 'impossible-radius'
  | 'curvature-displacement-overflow'
  | 'displacement-out-of-range'
  | 'discretization-budget-exceeded'
  | 'sample-validation-failed';

export type CurvatureLimitFactor =
  | 'steering-angle'
  | 'track-no-pivot'
  | 'wheel-speed-envelope'
  | 'yaw-rate-envelope'
  | 'lateral-accel-envelope'
  | 'min-turn-radius';

export interface CurvatureEnvelope {
  kappaMaxMInv: number;
  minTurnRadiusM: number;
  limitingFactor: CurvatureLimitFactor;
  maxBodySpeedAtKappaMaxMps: number;
  bounds: {
    steeringMInv: number | null;
    trackNoPivotMInv: number;
    wheelSpeedMInv: number | null;
    yawRateMInv: number | null;
    lateralAccelMInv: number | null;
    minTurnRadiusMInv: number | null;
  };
}

export type CurvatureEnvelopeResult =
  | {ok: true; envelope: CurvatureEnvelope}
  | {ok: false; reason: BracketRefusalReason; detail: string};

export interface BracketSegment {
  index: number;
  kind: 'stop' | 'arc';
  label: string;
  direction: -1 | 0 | 1;
  curvatureMInv: number;
  arcAngleRad: number;
  arcLengthM: number;
  signedTravelM: number;
  durationS: number;
  stepCount: number;
  startStep: number;
  endStep: number;
  startPose: BracketPose;
  endPose: BracketPose;
  steerStartRad: number;
  steerEndRad: number;
  peakBodySpeedMps: number;
  peakYawRateRps: number;
  peakWheelSpeedMps: number;
  peakAccelMps2: number;
}

export interface BracketSample {
  step: number;
  timeS: number;
  segmentIndex: number;
  segmentKind: 'stop' | 'arc';
  vxMps: number;
  vyMps: 0;
  omegaRps: number;
  curvatureMInv: number;
  reconstructedSteerRad: number;
  reconstructedSteerRateRps: number;
  reconstructedLeftWheelMps: number;
  reconstructedRightWheelMps: number;
  pose: BracketPose;
}

export interface Bounds2D {
  minX: number;
  maxX: number;
  minY: number;
  maxY: number;
}

export interface BracketFootprintEnvelope {
  availability: 'compiled';
  pathClearVerdict: 'unchecked';
  hullHalfLengthM: number;
  hullHalfWidthM: number;
  rects: FloorRect[];
  worldBounds: Bounds2D;
  launchBounds: Bounds2D;
}

export interface BracketShiftPlan {
  availability: 'compiled';
  pathClearVerdict: 'unchecked';
  order: BracketSequenceOrder;
  stationary: boolean;
  vehicleKind: BracketWheelbaseKind;
  displacementM: number;
  curvatureMInv: number;
  arcAngleRad: number;
  arcLengthM: number;
  totalArcTravelM: number;
  dtS: number;
  totalSteps: number;
  totalDurationS: number;
  startPose: BracketPose;
  expectedEndPose: BracketPose;
  envelope: CurvatureEnvelope;
  segments: BracketSegment[];
  samples: BracketSample[];
  footprint: BracketFootprintEnvelope;
  maxForwardExcursionCenterM: number;
  maxForwardExcursionHullM: number;
  peakBodySpeedMps: number;
  peakYawRateRps: number;
  peakWheelSpeedMps: number;
  peakAccelMps2: number;
  peakSteerRad: number;
  peakSteerRateRps: number;
  reconstructedWheelTravelM: {leftM: number; rightM: number};
}

export type BracketShiftResult =
  | {ok: true; plan: BracketShiftPlan}
  | {ok: false; reason: BracketRefusalReason; detail: string};

export interface SampleValidationResult {
  ok: boolean;
  reason?: BracketRefusalReason;
  detail?: string;
}

export function wrapAngleRad(angle: number): number {
  return Math.atan2(Math.sin(angle), Math.cos(angle));
}

function sincHalf(halfAngle: number): number {
  const a2 = halfAngle * halfAngle;
  if (a2 < 1e-12) return 1 - a2 / 6 + (a2 * a2) / 120;
  return Math.sin(halfAngle) / halfAngle;
}

/**
 * Exact SE(2) constant-twist exponential step for body twist (vxMps, 0, omegaRps)
 * over duration dtS using the cancellation-free chord formulation.
 */
export function integrateConstantTwistChord(
  pose: BracketPose2D,
  vxMps: number,
  omegaRps: number,
  dtS: number,
): BracketPose2D {
  const ds = vxMps * dtS;
  const dYaw = omegaRps * dtS;
  const chord = ds * sincHalf(0.5 * dYaw);
  const midYaw = pose.yawRad + 0.5 * dYaw;
  return {
    x: pose.x + chord * Math.cos(midYaw),
    y: pose.y + chord * Math.sin(midYaw),
    yawRad: wrapAngleRad(pose.yawRad + dYaw),
  };
}

function makePose(start: BracketPose2D, cos0: number, sin0: number, launchX: number, launchY: number, launchYawRad: number): BracketPose {
  const unwrappedYawRad = start.yawRad + launchYawRad;
  return {
    x: start.x + cos0 * launchX - sin0 * launchY,
    y: start.y + sin0 * launchX + cos0 * launchY,
    yawRad: wrapAngleRad(unwrappedYawRad),
    unwrappedYawRad,
    launchX,
    launchY,
    launchYawRad,
  };
}

function advanceLaunchPose(launchX: number, launchY: number, launchYawRad: number, vxMps: number, omegaRps: number, dtS: number) {
  const ds = vxMps * dtS;
  const dYaw = omegaRps * dtS;
  const chord = ds * sincHalf(0.5 * dYaw);
  const midYaw = launchYawRad + 0.5 * dYaw;
  return {
    launchX: launchX + chord * Math.cos(midYaw),
    launchY: launchY + chord * Math.sin(midYaw),
    launchYawRad: launchYawRad + dYaw,
  };
}

/**
 * Build vehicle geometry directly from the shipped kitchen ARCHETYPE_CATALOG.
 */
export function vehicleGeometryFromArchetype(body: BracketWheelbaseKind): BracketVehicleGeometry {
  const spec = ARCHETYPE_CATALOG[body];
  if (!spec) throw new Error(`Missing kitchen archetype ${body}`);
  const hullHalfLengthM = Math.max(spec.hull_half_len_m, spec.wheelbase_m * 0.48);
  const hullHalfWidthM = Math.max(spec.hull_half_wid_m, spec.track_width_m * 0.52);
  const base: BracketVehicleGeometry = {
    kind: body,
    wheelbaseM: spec.wheelbase_m,
    trackWidthM: spec.track_width_m,
    maxWheelSpeedMps: spec.max_speed_mps,
    maxBodySpeedMps: spec.max_speed_mps,
    maxYawRateRps: spec.max_omega_rps,
    hullHalfLengthM,
    hullHalfWidthM,
    wheelRadiusM: spec.wheel_radius_m,
    nominalSpeedMps: spec.nominal_speed_mps,
    minInnerWheelRatio: DEFAULT_MIN_INNER_WHEEL_RATIO,
  };
  if (body === 'ackermann') {
    base.maxSteerRad = BRACKET_ACKERMANN_MAX_STEER_RAD;
    base.maxSteerRateRps = BRACKET_ACKERMANN_MAX_STEER_RATE_RPS;
  }
  return base;
}

/**
 * Conservative dry-floor constraints matching the 1/60 s kitchen substep and
 * keeping peak longitudinal/centripetal demand well inside dry traction.
 */
export function defaultBracketConstraints(body: BracketWheelbaseKind, dtS = 1 / 60): BracketMotionConstraints {
  const spec = ARCHETYPE_CATALOG[body];
  if (!spec) throw new Error(`Missing kitchen archetype ${body}`);
  return {
    dtS,
    maxSpeedMps: Math.min(spec.max_speed_mps, body === 'ackermann' ? 0.72 : 0.6),
    maxAccelMps2: 1.2,
    maxYawRateRps: spec.max_omega_rps,
    maxYawAccelRps2: 3.5,
    maxLateralAccelMps2: 1.6,
    stopDwellS: 0.1,
    minCruiseSpeedMps: body === 'diff-drive' ? spec.nominal_speed_mps : 0.35,
    ...(body === 'ackermann'
      ? {maxSteerRad: BRACKET_ACKERMANN_MAX_STEER_RAD, maxSteerRateRps: BRACKET_ACKERMANN_MAX_STEER_RATE_RPS}
      : {}),
  };
}

function validateGeometryAndConstraints(
  vehicle: BracketVehicleGeometry,
  constraints: BracketMotionConstraints,
): {ok: true; effectiveMaxSteerRad: number | null; effectiveMaxSteerRateRps: number | null; effectiveMaxYawRateRps: number; effectiveMaxBodySpeedMps: number; minInnerWheelRatio: number}
  | {ok: false; reason: BracketRefusalReason; detail: string} {
  if (!vehicle || !constraints) {
    return {ok: false, reason: 'non-finite-input', detail: 'vehicle geometry and motion constraints are required'};
  }
  if (vehicle.kind !== 'ackermann' && vehicle.kind !== 'diff-drive') {
    return {ok: false, reason: 'invalid-wheelbase', detail: `Unsupported wheelbase kind: ${String(vehicle.kind)}`};
  }
  if (!Number.isFinite(vehicle.trackWidthM) || vehicle.trackWidthM <= 0) {
    return {ok: false, reason: 'invalid-track-width', detail: 'trackWidthM must be finite and strictly positive'};
  }
  if (!Number.isFinite(vehicle.wheelbaseM) || vehicle.wheelbaseM <= 0) {
    return {ok: false, reason: 'invalid-wheelbase', detail: 'wheelbaseM must be finite and strictly positive'};
  }
  if (!Number.isFinite(vehicle.hullHalfLengthM) || vehicle.hullHalfLengthM <= 0 ||
      !Number.isFinite(vehicle.hullHalfWidthM) || vehicle.hullHalfWidthM <= 0) {
    return {ok: false, reason: 'invalid-hull', detail: 'hull half-extents must be finite and strictly positive'};
  }
  if (vehicle.wheelRadiusM !== undefined && (!Number.isFinite(vehicle.wheelRadiusM) || vehicle.wheelRadiusM <= 0)) {
    return {ok: false, reason: 'non-finite-input', detail: 'wheelRadiusM must be finite and positive'};
  }
  if (vehicle.nominalSpeedMps !== undefined && (!Number.isFinite(vehicle.nominalSpeedMps) || vehicle.nominalSpeedMps <= 0)) {
    return {ok: false, reason: 'invalid-speed-limit', detail: 'nominalSpeedMps must be finite and positive'};
  }
  if (!Number.isFinite(vehicle.maxWheelSpeedMps) || vehicle.maxWheelSpeedMps <= 0 ||
      !Number.isFinite(vehicle.maxBodySpeedMps) || vehicle.maxBodySpeedMps <= 0) {
    return {ok: false, reason: 'invalid-speed-limit', detail: 'vehicle speed limits must be finite and positive'};
  }
  if (!Number.isFinite(vehicle.maxYawRateRps) || vehicle.maxYawRateRps <= 0) {
    return {ok: false, reason: 'invalid-yaw-rate-limit', detail: 'vehicle maxYawRateRps must be finite and positive'};
  }
  const minInnerWheelRatio = vehicle.minInnerWheelRatio ?? DEFAULT_MIN_INNER_WHEEL_RATIO;
  if (!Number.isFinite(minInnerWheelRatio) || minInnerWheelRatio <= 0 || minInnerWheelRatio >= 1) {
    return {ok: false, reason: 'invalid-track-width', detail: 'minInnerWheelRatio must lie strictly inside (0, 1)'};
  }
  if (!Number.isFinite(constraints.dtS) || constraints.dtS <= 0) {
    return {ok: false, reason: 'invalid-dt', detail: 'dtS must be finite and strictly positive'};
  }
  if (!Number.isFinite(constraints.maxSpeedMps) || constraints.maxSpeedMps <= 0) {
    return {ok: false, reason: 'invalid-speed-limit', detail: 'constraints.maxSpeedMps must be finite and positive'};
  }
  if (!Number.isFinite(constraints.maxAccelMps2) || constraints.maxAccelMps2 <= 0) {
    return {ok: false, reason: 'invalid-accel-limit', detail: 'constraints.maxAccelMps2 must be finite and positive'};
  }
  if (!Number.isFinite(constraints.stopDwellS) || constraints.stopDwellS <= 0) {
    return {ok: false, reason: 'invalid-stop-dwell', detail: 'stopDwellS must be finite and strictly positive'};
  }
  if (constraints.maxYawRateRps !== undefined && (!Number.isFinite(constraints.maxYawRateRps) || constraints.maxYawRateRps <= 0)) {
    return {ok: false, reason: 'invalid-yaw-rate-limit', detail: 'constraints.maxYawRateRps must be finite and positive'};
  }
  if (constraints.maxYawAccelRps2 !== undefined && (!Number.isFinite(constraints.maxYawAccelRps2) || constraints.maxYawAccelRps2 <= 0)) {
    return {ok: false, reason: 'invalid-accel-limit', detail: 'constraints.maxYawAccelRps2 must be finite and positive'};
  }
  if (constraints.maxLateralAccelMps2 !== undefined && (!Number.isFinite(constraints.maxLateralAccelMps2) || constraints.maxLateralAccelMps2 <= 0)) {
    return {ok: false, reason: 'invalid-accel-limit', detail: 'constraints.maxLateralAccelMps2 must be finite and positive'};
  }
  if (constraints.maxJerkMps3 !== undefined && (!Number.isFinite(constraints.maxJerkMps3) || constraints.maxJerkMps3 <= 0)) {
    return {ok: false, reason: 'invalid-accel-limit', detail: 'constraints.maxJerkMps3 must be finite and positive'};
  }
  if (constraints.minTurnRadiusM !== undefined && (!Number.isFinite(constraints.minTurnRadiusM) || constraints.minTurnRadiusM <= 0)) {
    return {ok: false, reason: 'impossible-radius', detail: 'minTurnRadiusM must be finite and strictly positive'};
  }
  if (constraints.minCruiseSpeedMps !== undefined && (!Number.isFinite(constraints.minCruiseSpeedMps) || constraints.minCruiseSpeedMps < 0)) {
    return {ok: false, reason: 'invalid-speed-limit', detail: 'minCruiseSpeedMps must be finite and non-negative'};
  }
  const steps = constraints.maxStepsPerArc;
  if (steps !== undefined && (!Number.isSafeInteger(steps) || steps < MIN_ARC_STEPS || steps > DEFAULT_MAX_STEPS_PER_ARC)) {
    return {ok: false, reason: 'discretization-budget-exceeded',
      detail: `maxStepsPerArc must be an integer from ${MIN_ARC_STEPS} to ${DEFAULT_MAX_STEPS_PER_ARC}`};
  }

  let effectiveMaxSteerRad: number | null = null;
  let effectiveMaxSteerRateRps: number | null = null;
  if (vehicle.kind === 'ackermann') {
    if (vehicle.maxSteerRad === undefined || !Number.isFinite(vehicle.maxSteerRad) ||
        vehicle.maxSteerRad <= 0 || vehicle.maxSteerRad >= Math.PI / 2) {
      return {ok: false, reason: 'invalid-steer-angle', detail: 'Ackermann maxSteerRad must lie strictly in (0, pi/2)'};
    }
    if (constraints.maxSteerRad !== undefined &&
        (!Number.isFinite(constraints.maxSteerRad) || constraints.maxSteerRad <= 0 || constraints.maxSteerRad >= Math.PI / 2)) {
      return {ok: false, reason: 'invalid-steer-angle', detail: 'constraints.maxSteerRad must lie strictly in (0, pi/2)'};
    }
    effectiveMaxSteerRad = Math.min(vehicle.maxSteerRad, constraints.maxSteerRad ?? Infinity);

    if (vehicle.maxSteerRateRps === undefined || !Number.isFinite(vehicle.maxSteerRateRps) || vehicle.maxSteerRateRps <= 0) {
      return {ok: false, reason: 'invalid-steer-rate', detail: 'Ackermann maxSteerRateRps must be finite and strictly positive'};
    }
    if (constraints.maxSteerRateRps !== undefined &&
        (!Number.isFinite(constraints.maxSteerRateRps) || constraints.maxSteerRateRps <= 0)) {
      return {ok: false, reason: 'invalid-steer-rate', detail: 'constraints.maxSteerRateRps must be finite and strictly positive'};
    }
    effectiveMaxSteerRateRps = Math.min(vehicle.maxSteerRateRps, constraints.maxSteerRateRps ?? Infinity);
  }

  const effectiveMaxYawRateRps = Math.min(vehicle.maxYawRateRps, constraints.maxYawRateRps ?? Infinity);
  const effectiveMaxBodySpeedMps = Math.min(vehicle.maxBodySpeedMps, constraints.maxSpeedMps);
  return {
    ok: true,
    effectiveMaxSteerRad,
    effectiveMaxSteerRateRps,
    effectiveMaxYawRateRps,
    effectiveMaxBodySpeedMps,
    minInnerWheelRatio,
  };
}

/**
 * Derive the maximum feasible curvature magnitude kappa from the intersected
 * steering angle, non-pivot track geometry, wheel-speed, yaw-rate, lateral-accel,
 * and minimum turning radius envelopes.
 */
export function deriveBracketCurvature(
  vehicle: BracketVehicleGeometry,
  constraints: BracketMotionConstraints,
): CurvatureEnvelopeResult {
  const checked = validateGeometryAndConstraints(vehicle, constraints);
  if (!checked.ok) return checked;

  const {
    effectiveMaxSteerRad,
    effectiveMaxYawRateRps,
    effectiveMaxBodySpeedMps,
    minInnerWheelRatio,
  } = checked;

  const trackNoPivotMInv = (2 * (1 - minInnerWheelRatio)) / vehicle.trackWidthM;
  if (!Number.isFinite(trackNoPivotMInv) || trackNoPivotMInv <= 0) {
    return {ok: false, reason: 'invalid-track-width', detail: 'non-pivot curvature limit overflowed or collapsed'};
  }

  let steeringMInv: number | null = null;
  if (effectiveMaxSteerRad !== null) {
    const tanSteer = Math.tan(effectiveMaxSteerRad);
    const kSteer = tanSteer / vehicle.wheelbaseM;
    if (!Number.isFinite(kSteer) || kSteer <= 0) {
      return {ok: false, reason: 'invalid-steer-angle', detail: 'tan(maxSteerRad) / wheelbaseM must be finite and positive'};
    }
    steeringMInv = kSteer;
  }

  let wheelSpeedMInv: number | null = null;
  let yawRateMInv: number | null = null;
  let lateralAccelMInv: number | null = null;
  const vFloor = constraints.minCruiseSpeedMps ?? 0;
  if (vFloor > 0) {
    if (vFloor > effectiveMaxBodySpeedMps || vFloor >= vehicle.maxWheelSpeedMps) {
      return {
        ok: false,
        reason: 'speed-envelope-empty',
        detail: 'minCruiseSpeedMps leaves no wheel-speed margin for nonzero curvature',
      };
    }
    wheelSpeedMInv = (2 / vehicle.trackWidthM) * (vehicle.maxWheelSpeedMps / vFloor - 1);
    yawRateMInv = effectiveMaxYawRateRps / vFloor;
    if (constraints.maxLateralAccelMps2 !== undefined) {
      lateralAccelMInv = constraints.maxLateralAccelMps2 / (vFloor * vFloor);
    }
    if (!Number.isFinite(wheelSpeedMInv) || wheelSpeedMInv <= 0 || !Number.isFinite(yawRateMInv) || yawRateMInv <= 0 ||
        (lateralAccelMInv !== null && (!Number.isFinite(lateralAccelMInv) || lateralAccelMInv <= 0))) {
      return {ok: false, reason: 'speed-envelope-empty', detail: 'wheel-speed or yaw-rate curvature envelope is empty'};
    }
  }

  let minTurnRadiusMInv: number | null = null;
  if (constraints.minTurnRadiusM !== undefined) {
    minTurnRadiusMInv = 1 / constraints.minTurnRadiusM;
    if (!Number.isFinite(minTurnRadiusMInv) || minTurnRadiusMInv <= 0) {
      return {ok: false, reason: 'impossible-radius', detail: '1 / minTurnRadiusM is not finite and positive'};
    }
  }

  const candidates: Array<{factor: CurvatureLimitFactor; value: number}> = [
    {factor: 'track-no-pivot', value: trackNoPivotMInv},
  ];
  if (steeringMInv !== null) candidates.push({factor: 'steering-angle', value: steeringMInv});
  if (wheelSpeedMInv !== null) candidates.push({factor: 'wheel-speed-envelope', value: wheelSpeedMInv});
  if (yawRateMInv !== null) candidates.push({factor: 'yaw-rate-envelope', value: yawRateMInv});
  if (lateralAccelMInv !== null) candidates.push({factor: 'lateral-accel-envelope', value: lateralAccelMInv});
  if (minTurnRadiusMInv !== null) candidates.push({factor: 'min-turn-radius', value: minTurnRadiusMInv});

  let best = candidates[0]!;
  for (let i = 1; i < candidates.length; i++) {
    const c = candidates[i]!;
    if (c.value < best.value) best = c;
  }

  const kappaMaxMInv = best.value;
  const minTurnRadiusM = 1 / kappaMaxMInv;
  if (!Number.isFinite(kappaMaxMInv) || kappaMaxMInv <= 0 || !Number.isFinite(minTurnRadiusM)) {
    return {ok: false, reason: 'impossible-radius', detail: 'intersected curvature envelope is empty'};
  }

  const wheelSpeedCap = vehicle.maxWheelSpeedMps / (1 + 0.5 * kappaMaxMInv * vehicle.trackWidthM);
  const yawSpeedCap = effectiveMaxYawRateRps / kappaMaxMInv;
  const latSpeedCap = constraints.maxLateralAccelMps2 !== undefined
    ? Math.sqrt(constraints.maxLateralAccelMps2 / kappaMaxMInv)
    : Infinity;
  const maxBodySpeedAtKappaMaxMps = Math.min(effectiveMaxBodySpeedMps, wheelSpeedCap, yawSpeedCap, latSpeedCap);
  if (!Number.isFinite(maxBodySpeedAtKappaMaxMps) || maxBodySpeedAtKappaMaxMps <= 0) {
    return {ok: false, reason: 'speed-envelope-empty', detail: 'maximum body speed at derived curvature is non-positive'};
  }

  return {
    ok: true,
    envelope: {
      kappaMaxMInv,
      minTurnRadiusM,
      limitingFactor: best.factor,
      maxBodySpeedAtKappaMaxMps,
      bounds: {
        steeringMInv,
        trackNoPivotMInv,
        wheelSpeedMInv,
        yawRateMInv,
        lateralAccelMInv,
        minTurnRadiusMInv,
      },
    },
  };
}

function steeringAngleForCurvature(vehicle: BracketVehicleGeometry, signedCurvatureMInv: number): number {
  if (vehicle.kind !== 'ackermann') return 0;
  return Math.atan(vehicle.wheelbaseM * signedCurvatureMInv);
}

function wheelSpeedsForTwist(vxMps: number, signedCurvatureMInv: number, trackWidthM: number) {
  const halfTrackKappa = 0.5 * signedCurvatureMInv * trackWidthM;
  return {
    leftMps: vxMps * (1 - halfTrackKappa),
    rightMps: vxMps * (1 + halfTrackKappa),
  };
}

function updateBoundsFromRect(bounds: Bounds2D, rect: FloorRect) {
  const dx = rect.length * Math.abs(rect.c) + rect.width * Math.abs(rect.s);
  const dy = rect.width * Math.abs(rect.c) + rect.length * Math.abs(rect.s);
  bounds.minX = Math.min(bounds.minX, rect.x - dx);
  bounds.maxX = Math.max(bounds.maxX, rect.x + dx);
  bounds.minY = Math.min(bounds.minY, rect.y - dy);
  bounds.maxY = Math.max(bounds.maxY, rect.y + dy);
}

function updateBoundsFromPose(bounds: Bounds2D, x: number, y: number, yawRad: number, halfLen: number, halfWid: number) {
  const c = Math.cos(yawRad), s = Math.sin(yawRad);
  updateBoundsFromRect(bounds, {x, y, c, s, length: halfLen, width: halfWid});
}

/**
 * Post-discretization validator verifying every emitted sample and stop segment
 * against speed, wheel-speed, yaw-rate, acceleration, steering angle/rate,
 * zero lateral command, no pivot-from-rest, and rest-before-transition rules.
 */
export function validateBracketSamples(
  samples: readonly BracketSample[],
  segments: readonly BracketSegment[],
  vehicle: BracketVehicleGeometry,
  constraints: BracketMotionConstraints,
  expectedCurvatureMInv: number,
): SampleValidationResult {
  const checked = validateGeometryAndConstraints(vehicle, constraints);
  if (!checked.ok) return {ok: false, reason: checked.reason, detail: checked.detail};
  if (!Number.isFinite(expectedCurvatureMInv) || expectedCurvatureMInv <= 0) {
    return {ok: false, reason: 'invalid-curvature', detail: 'expected curvature must be finite and positive'};
  }
  const allowed = deriveBracketCurvature(vehicle, constraints);
  if (!allowed.ok) return allowed;
  if (expectedCurvatureMInv > allowed.envelope.kappaMaxMInv + LIMIT_TOL) {
    return {ok: false, reason: 'impossible-radius', detail: 'plan exceeds the current curvature envelope'};
  }
  if (!Array.isArray(samples) || !Array.isArray(segments) || samples.length === 0 || segments.length === 0) {
    return {ok: false, reason: 'sample-validation-failed', detail: 'plan must contain at least one segment and one sample'};
  }

  const {
    effectiveMaxSteerRad,
    effectiveMaxSteerRateRps,
    effectiveMaxYawRateRps,
    effectiveMaxBodySpeedMps,
  } = checked;
  const dt = constraints.dtS;

  // The time stamps and segment labels are consumed by the route executor.
  // Derive their expected values from integer steps, never from other labels.
  const maxSteps = constraints.maxStepsPerArc ?? DEFAULT_MAX_STEPS_PER_ARC;
  let cursor = 0;
  for (let idx = 0; idx < segments.length; idx++) {
    const seg = segments[idx];
    if (!seg || seg.index !== idx || seg.startStep !== cursor || !Number.isSafeInteger(seg.stepCount) ||
        seg.stepCount < 1 || seg.stepCount > maxSteps || seg.endStep !== cursor + seg.stepCount ||
        seg.endStep > samples.length || !Number.isFinite(seg.durationS) || seg.durationS !== seg.stepCount * dt) {
      return {ok: false, reason: 'sample-validation-failed', detail: `segment clock mismatch at segment ${idx}`};
    }
    if (seg.kind === 'stop') {
      if (seg.direction !== 0 || seg.curvatureMInv !== 0 || seg.durationS + 1e-9 < constraints.stopDwellS) {
        return {ok: false, reason: 'sample-validation-failed', detail: `invalid stop segment ${idx}`};
      }
    } else if (seg.kind !== 'arc' || !Number.isFinite(seg.curvatureMInv) ||
               Math.abs(seg.curvatureMInv) !== expectedCurvatureMInv ||
               (seg.direction !== 1 && seg.direction !== -1)) {
      return {ok: false, reason: 'sample-validation-failed', detail: `invalid arc segment ${idx}`};
    }
    cursor = seg.endStep;
  }
  if (cursor !== samples.length) {
    return {ok: false, reason: 'sample-validation-failed', detail: 'segment step counts do not sum to samples.length'};
  }

  let prevVx = 0;
  let prevAccel = 0;
  let prevOmega = 0;
  let prevSteer = 0;
  let prevArcDir = 0;
  let prevArcCurvature = 0;
  let restDurationSinceLastArc = 0;
  let hadMovingArc = false;

  for (let i = 0; i < samples.length; i++) {
    const s = samples[i];
    if (!s?.pose || s.step !== i || s.timeS !== (i + 1) * dt || !Number.isSafeInteger(s.segmentIndex)) {
      return {ok: false, reason: 'sample-validation-failed', detail: `inconsistent sample clock at step ${i}`};
    }
    const segment = segments[s.segmentIndex];
    if (!segment || i < segment.startStep || i >= segment.endStep || s.segmentKind !== segment.kind ||
        s.curvatureMInv !== segment.curvatureMInv || !Number.isFinite(s.vxMps) || Math.sign(s.vxMps) !== segment.direction) {
      return {ok: false, reason: 'sample-validation-failed', detail: `inconsistent segment at step ${i}`};
    }
    const numeric = [
      s.timeS, s.vxMps, s.vyMps, s.omegaRps, s.curvatureMInv,
      s.reconstructedSteerRad, s.reconstructedSteerRateRps,
      s.reconstructedLeftWheelMps, s.reconstructedRightWheelMps,
      s.pose.x, s.pose.y, s.pose.yawRad, s.pose.unwrappedYawRad,
      s.pose.launchX, s.pose.launchY, s.pose.launchYawRad,
    ];
    if (!numeric.every(Number.isFinite)) {
      return {ok: false, reason: 'non-finite-input', detail: `non-finite sample value at step ${i}`};
    }
    if (s.vyMps !== 0) {
      return {ok: false, reason: 'sample-validation-failed', detail: `nonzero lateral body command at step ${i}`};
    }
    if (s.vxMps === 0 && s.omegaRps !== 0) {
      return {ok: false, reason: 'sample-validation-failed', detail: `pivot from rest detected at step ${i}`};
    }
    if (Math.abs(s.vxMps) > effectiveMaxBodySpeedMps + LIMIT_TOL) {
      return {ok: false, reason: 'sample-validation-failed', detail: `body speed exceeded limit at step ${i}`};
    }
    if (Math.abs(s.omegaRps) > effectiveMaxYawRateRps + LIMIT_TOL) {
      return {ok: false, reason: 'sample-validation-failed', detail: `yaw rate exceeded limit at step ${i}`};
    }
    const expectedWheels = wheelSpeedsForTwist(s.vxMps, s.curvatureMInv, vehicle.trackWidthM);
    if (Math.abs(s.reconstructedLeftWheelMps - expectedWheels.leftMps) > 1e-9 ||
        Math.abs(s.reconstructedRightWheelMps - expectedWheels.rightMps) > 1e-9) {
      return {ok: false, reason: 'sample-validation-failed', detail: `wheel speed mismatch at step ${i}`};
    }
    if (Math.abs(s.reconstructedLeftWheelMps) > vehicle.maxWheelSpeedMps + LIMIT_TOL ||
        Math.abs(s.reconstructedRightWheelMps) > vehicle.maxWheelSpeedMps + LIMIT_TOL) {
      return {ok: false, reason: 'sample-validation-failed', detail: `wheel speed exceeded limit at step ${i}`};
    }

    const signedAccel = (s.vxMps - prevVx) / dt;
    const accel = Math.abs(signedAccel);
    if (accel > constraints.maxAccelMps2 + 1e-6) {
      return {ok: false, reason: 'sample-validation-failed', detail: `longitudinal acceleration exceeded limit at step ${i}`};
    }
    if (constraints.maxJerkMps3 !== undefined) {
      const jerk = Math.abs(signedAccel - prevAccel) / dt;
      if (jerk > constraints.maxJerkMps3 + 1e-5) {
        return {ok: false, reason: 'sample-validation-failed', detail: `longitudinal jerk exceeded limit at step ${i}`};
      }
    }
    if (constraints.maxYawAccelRps2 !== undefined) {
      const yawAccel = Math.abs(s.omegaRps - prevOmega) / dt;
      if (yawAccel > constraints.maxYawAccelRps2 + 1e-6) {
        return {ok: false, reason: 'sample-validation-failed', detail: `yaw acceleration exceeded limit at step ${i}`};
      }
    }
    if (constraints.maxLateralAccelMps2 !== undefined) {
      const latAccel = Math.abs(s.vxMps * s.omegaRps);
      if (latAccel > constraints.maxLateralAccelMps2 + 1e-6) {
        return {ok: false, reason: 'sample-validation-failed', detail: `lateral acceleration exceeded limit at step ${i}`};
      }
    }

    if (vehicle.kind === 'ackermann') {
      if (Math.abs(s.reconstructedSteerRad) > effectiveMaxSteerRad! + LIMIT_TOL) {
        return {ok: false, reason: 'sample-validation-failed', detail: `steering angle exceeded limit at step ${i}`};
      }
      const steerRate = (s.reconstructedSteerRad - prevSteer) / dt;
      if (Math.abs(steerRate) > effectiveMaxSteerRateRps! + 1e-6 ||
          Math.abs(steerRate - s.reconstructedSteerRateRps) > LIMIT_TOL) {
        return {ok: false, reason: 'sample-validation-failed', detail: `invalid steering slew rate at step ${i}`};
      }
      if (s.segmentKind === 'arc') {
        const expectedSteer = Math.atan(vehicle.wheelbaseM * s.curvatureMInv);
        if (Math.abs(s.reconstructedSteerRad - expectedSteer) > 1e-9) {
          return {ok: false, reason: 'sample-validation-failed', detail: `Ackermann steering angle mismatch during arc at step ${i}`};
        }
      }
    } else if (s.reconstructedSteerRad !== 0 || s.reconstructedSteerRateRps !== 0) {
      return {ok: false, reason: 'sample-validation-failed', detail: `nonzero steering angle on diff-drive at step ${i}`};
    }

    if (s.segmentKind === 'stop') {
      if (s.vxMps !== 0 || s.omegaRps !== 0) {
        return {ok: false, reason: 'sample-validation-failed', detail: `nonzero twist during stop segment at step ${i}`};
      }
      restDurationSinceLastArc += dt;
    } else {
      const expectedOmega = s.vxMps * s.curvatureMInv;
      if (Math.abs(s.omegaRps - expectedOmega) > 1e-9) {
        return {ok: false, reason: 'sample-validation-failed', detail: `omega != v * kappa at step ${i}`};
      }
      const dir = Math.sign(s.vxMps);
      if (dir !== 0) {
        if (hadMovingArc && (dir !== prevArcDir || Math.sign(s.curvatureMInv) !== Math.sign(prevArcCurvature))) {
          if (restDurationSinceLastArc + 1e-9 < constraints.stopDwellS) {
            return {ok: false, reason: 'sample-validation-failed', detail: `insufficient stop dwell before transition at step ${i}`};
          }
        }
        if (prevVx !== 0 && Math.sign(prevVx) !== dir) {
          return {ok: false, reason: 'sample-validation-failed', detail: `gear reversal without rest at step ${i}`};
        }
        prevArcDir = dir;
        prevArcCurvature = s.curvatureMInv;
        hadMovingArc = true;
        restDurationSinceLastArc = 0;
      }
    }

    prevVx = s.vxMps;
    prevAccel = signedAccel;
    prevOmega = s.omegaRps;
    prevSteer = s.reconstructedSteerRad;
  }

  const last = samples[samples.length - 1]!;
  if (last.vxMps !== 0 || last.omegaRps !== 0) {
    return {ok: false, reason: 'sample-validation-failed', detail: 'plan must terminate at rest (vx = 0, omega = 0)'};
  }
  if (vehicle.kind === 'ackermann' && Math.abs(last.reconstructedSteerRad) > 1e-9) {
    return {ok: false, reason: 'sample-validation-failed', detail: 'Ackermann plan must recenter steering at final stop'};
  }

  return {ok: true};
}

function chooseArcStepCount(
  arcLengthM: number,
  kappa: number,
  vehicle: BracketVehicleGeometry,
  constraints: BracketMotionConstraints,
  effectiveMaxBodySpeedMps: number,
  effectiveMaxYawRateRps: number,
): {ok: true; stepCount: number} | {ok: false; reason: BracketRefusalReason; detail: string} {
  const dt = constraints.dtS;
  const maxSteps = constraints.maxStepsPerArc ?? DEFAULT_MAX_STEPS_PER_ARC;
  const wheelSpeedCap = vehicle.maxWheelSpeedMps / (1 + 0.5 * kappa * vehicle.trackWidthM);
  const yawSpeedCap = effectiveMaxYawRateRps / kappa;
  const latSpeedCap = constraints.maxLateralAccelMps2 !== undefined
    ? Math.sqrt(constraints.maxLateralAccelMps2 / kappa)
    : Infinity;
  const vLimit = Math.min(effectiveMaxBodySpeedMps, wheelSpeedCap, yawSpeedCap, latSpeedCap);
  if (!Number.isFinite(vLimit) || vLimit <= 0) {
    return {ok: false, reason: 'speed-envelope-empty', detail: 'effective arc body speed limit is non-positive'};
  }

  const yawAccelCap = constraints.maxYawAccelRps2 !== undefined ? constraints.maxYawAccelRps2 / kappa : Infinity;
  const aLimit = Math.min(constraints.maxAccelMps2, yawAccelCap);
  if (!Number.isFinite(aLimit) || aLimit <= 0) {
    return {ok: false, reason: 'invalid-accel-limit', detail: 'effective arc acceleration limit is non-positive'};
  }

  // Exact Hann profile w_i = sin^2(pi*(i+1)/(N+1)) over i = 0..N-1 sums to (N+1)/2.
  // With T_eff = (N+1)*dt:
  //   v_peak = 2*L / T_eff <= vLimit
  //   max |dv/dt| <= v_peak * pi / T_eff = 2*pi*L / T_eff^2 <= aLimit
  //   max |d2v/dt2| <= 2*v_peak * (pi/T_eff)^2 = 4*pi^2*L / T_eff^3 <= jLimit
  let tEffMin = Math.max(
    (2 * arcLengthM) / vLimit,
    Math.sqrt((2 * Math.PI * arcLengthM) / aLimit),
  );
  if (constraints.maxJerkMps3 !== undefined) {
    tEffMin = Math.max(tEffMin, Math.cbrt((4 * Math.PI * Math.PI * arcLengthM) / constraints.maxJerkMps3));
  }
  if (!Number.isFinite(tEffMin)) {
    return {ok: false, reason: 'discretization-budget-exceeded', detail: 'required arc duration is not finite'};
  }

  let n = Math.max(MIN_ARC_STEPS, Math.ceil(tEffMin / dt) - 1);
  if (!Number.isFinite(n) || n > maxSteps) {
    return {ok: false, reason: 'discretization-budget-exceeded', detail: `arc requires ${n} steps, exceeding budget ${maxSteps}`};
  }

  // Verify discrete peaks with margin and increment if floating-point rounding touches a bound.
  while (n <= maxSteps) {
    const tEff = (n + 1) * dt;
    const vPeak = (2 * arcLengthM) / tEff;
    const sinStep = Math.sin(Math.PI / (n + 1));
    const maxAccel = (vPeak * sinStep) / dt;
    const maxJerk = (2 * vPeak * sinStep * sinStep) / (dt * dt);
    const jerkOk = constraints.maxJerkMps3 === undefined || maxJerk <= constraints.maxJerkMps3 * (1 - 1e-12) + 1e-15;
    if (vPeak <= vLimit * (1 - 1e-12) + 1e-15 && maxAccel <= aLimit * (1 - 1e-12) + 1e-15 && jerkOk) {
      return {ok: true, stepCount: n};
    }
    n++;
  }
  return {ok: false, reason: 'discretization-budget-exceeded', detail: `arc step count exceeded budget ${maxSteps}`};
}

/**
 * Compile a reversible sideways shift into four curvature-limited arcs
 * (or a stationary rest plan for zero displacement).
 */
export function compileBracketShift(request: BracketShiftRequest): BracketShiftResult {
  if (!request || typeof request !== 'object') {
    return {ok: false, reason: 'non-finite-input', detail: 'request must be an object'};
  }
  if (request.allowReverse !== true) {
    return {ok: false, reason: 'reverse-not-permitted', detail: 'explicit allowReverse: true is required for the four-arc shift'};
  }
  const order: BracketSequenceOrder = request.order ?? 'commutator';
  if (order !== 'commutator' && order !== 'inverse-pairs') {
    return {ok: false, reason: 'non-finite-input', detail: `unsupported sequence order: ${String(order)}`};
  }

  const {displacementM, startPose, vehicle, curvatureMInv, constraints} = request;
  if (!Number.isFinite(displacementM)) {
    return {ok: false, reason: 'non-finite-input', detail: 'displacementM must be finite'};
  }
  if (!startPose || !Number.isFinite(startPose.x) || !Number.isFinite(startPose.y) || !Number.isFinite(startPose.yawRad)) {
    return {ok: false, reason: 'non-finite-input', detail: 'startPose x, y, and yawRad must all be finite'};
  }
  if (!Number.isFinite(curvatureMInv) || curvatureMInv <= 0) {
    return {ok: false, reason: 'invalid-curvature', detail: 'curvatureMInv must be finite and strictly positive'};
  }

  const checked = validateGeometryAndConstraints(vehicle, constraints);
  if (!checked.ok) return checked;

  const envRes = deriveBracketCurvature(vehicle, constraints);
  if (!envRes.ok) return envRes;
  const {envelope} = envRes;

  if (curvatureMInv > envelope.kappaMaxMInv + LIMIT_TOL) {
    return {
      ok: false,
      reason: 'impossible-radius',
      detail: `requested curvature ${curvatureMInv} exceeds intersected envelope ${envelope.kappaMaxMInv} (${envelope.limitingFactor})`,
    };
  }

  const dt = constraints.dtS;
  const maxStepsBudget = constraints.maxStepsPerArc ?? DEFAULT_MAX_STEPS_PER_ARC;
  const cos0 = Math.cos(startPose.yawRad);
  const sin0 = Math.sin(startPose.yawRad);
  const initialPose = makePose(startPose, cos0, sin0, 0, 0, 0);
  const halfLen = vehicle.hullHalfLengthM;
  const halfWid = vehicle.hullHalfWidthM;

  // Stationary case: d === 0 (including -0). Geometry, curvature, and reverse permission were already validated.
  if (displacementM === 0) {
    const stopSteps = Math.max(1, Math.ceil(constraints.stopDwellS / dt));
    if (!Number.isFinite(stopSteps) || stopSteps > maxStepsBudget) {
      return {ok: false, reason: 'discretization-budget-exceeded', detail: `stationary dwell requires ${stopSteps} steps, exceeding budget ${maxStepsBudget}`};
    }
    const samples: BracketSample[] = [];
    for (let i = 0; i < stopSteps; i++) {
      samples.push({
        step: i,
        timeS: (i + 1) * dt,
        segmentIndex: 0,
        segmentKind: 'stop',
        vxMps: 0,
        vyMps: 0,
        omegaRps: 0,
        curvatureMInv: 0,
        reconstructedSteerRad: 0,
        reconstructedSteerRateRps: 0,
        reconstructedLeftWheelMps: 0,
        reconstructedRightWheelMps: 0,
        pose: initialPose,
      });
    }
    const segment: BracketSegment = {
      index: 0,
      kind: 'stop',
      label: 'stationary',
      direction: 0,
      curvatureMInv: 0,
      arcAngleRad: 0,
      arcLengthM: 0,
      signedTravelM: 0,
      durationS: stopSteps * dt,
      stepCount: stopSteps,
      startStep: 0,
      endStep: stopSteps,
      startPose: initialPose,
      endPose: initialPose,
      steerStartRad: 0,
      steerEndRad: 0,
      peakBodySpeedMps: 0,
      peakYawRateRps: 0,
      peakWheelSpeedMps: 0,
      peakAccelMps2: 0,
    };
    const worldBounds: Bounds2D = {minX: Infinity, maxX: -Infinity, minY: Infinity, maxY: -Infinity};
    const launchBounds: Bounds2D = {minX: Infinity, maxX: -Infinity, minY: Infinity, maxY: -Infinity};
    const rect: FloorRect = {x: initialPose.x, y: initialPose.y, c: cos0, s: sin0, length: halfLen, width: halfWid};
    updateBoundsFromRect(worldBounds, rect);
    updateBoundsFromPose(launchBounds, 0, 0, 0, halfLen, halfWid);

    const validation = validateBracketSamples(samples, [segment], vehicle, constraints, curvatureMInv);
    if (!validation.ok) {
      return {ok: false, reason: validation.reason ?? 'sample-validation-failed', detail: validation.detail ?? 'stationary validation failed'};
    }
    return {
      ok: true,
      plan: {
        availability: 'compiled',
        pathClearVerdict: 'unchecked',
        order,
        stationary: true,
        vehicleKind: vehicle.kind,
        displacementM: 0,
        curvatureMInv,
        arcAngleRad: 0,
        arcLengthM: 0,
        totalArcTravelM: 0,
        dtS: dt,
        totalSteps: stopSteps,
        totalDurationS: stopSteps * dt,
        startPose: initialPose,
        expectedEndPose: initialPose,
        envelope,
        segments: [segment],
        samples,
        footprint: {
          availability: 'compiled',
          pathClearVerdict: 'unchecked',
          hullHalfLengthM: halfLen,
          hullHalfWidthM: halfWid,
          rects: [rect],
          worldBounds,
          launchBounds,
        },
        maxForwardExcursionCenterM: 0,
        maxForwardExcursionHullM: Math.max(0, launchBounds.maxX),
        peakBodySpeedMps: 0,
        peakYawRateRps: 0,
        peakWheelSpeedMps: 0,
        peakAccelMps2: 0,
        peakSteerRad: 0,
        peakSteerRateRps: 0,
        reconstructedWheelTravelM: {leftM: 0, rightM: 0},
      },
    };
  }

  // Guard overflow in kappa * |d| BEFORE taking the square root.
  const absD = Math.abs(displacementM);
  const kd = curvatureMInv * absD;
  if (!Number.isFinite(kd)) {
    return {ok: false, reason: 'curvature-displacement-overflow', detail: 'kappa * |d| overflowed before square root'};
  }
  if (kd > 8) {
    return {
      ok: false,
      reason: 'displacement-out-of-range',
      detail: `kappa * |d| = ${kd} exceeds the short-branch maximum 8 (max |d| = ${8 / curvatureMInv} m)`,
    };
  }
  const sinHalfSq = kd / 8;
  if (!Number.isFinite(sinHalfSq) || sinHalfSq <= 0 || sinHalfSq > 1) {
    return {ok: false, reason: 'displacement-out-of-range', detail: 'kappa * |d| / 8 underflowed or left (0, 1]'};
  }

  // Cancellation-free short branch 0 < a <= pi for |d| = 4*(1 - cos a) / kappa.
  const arcAngleRad = 2 * Math.asin(Math.sqrt(sinHalfSq));
  const arcLengthM = arcAngleRad / curvatureMInv;
  if (!Number.isFinite(arcAngleRad) || arcAngleRad <= 0 || arcAngleRad > Math.PI + 1e-12 ||
      !Number.isFinite(arcLengthM) || arcLengthM <= 0) {
    return {ok: false, reason: 'displacement-out-of-range', detail: 'arc angle or arc length is not finite and positive'};
  }

  const arcStepsRes = chooseArcStepCount(
    arcLengthM,
    curvatureMInv,
    vehicle,
    constraints,
    checked.effectiveMaxBodySpeedMps,
    checked.effectiveMaxYawRateRps,
  );
  if (!arcStepsRes.ok) return arcStepsRes;
  const arcStepCount = arcStepsRes.stepCount;

  const signD: 1 | -1 = displacementM > 0 ? 1 : -1;
  const kFirst = signD * curvatureMInv;
  const kSecond = -signD * curvatureMInv;
  const arcSpecs: Array<{label: string; direction: 1 | -1; curvature: number}> = order === 'commutator'
    ? [
        {label: 'arc-1-fwd-first', direction: 1, curvature: kFirst},
        {label: 'arc-2-fwd-second', direction: 1, curvature: kSecond},
        {label: 'arc-3-rev-first', direction: -1, curvature: kFirst},
        {label: 'arc-4-rev-second', direction: -1, curvature: kSecond},
      ]
    : [
        {label: 'arc-1-fwd-first', direction: 1, curvature: kFirst},
        {label: 'arc-2-rev-first', direction: -1, curvature: kFirst},
        {label: 'arc-3-fwd-second', direction: 1, curvature: kSecond},
        {label: 'arc-4-rev-second', direction: -1, curvature: kSecond},
      ];

  const stopLabels = ['pre-steer', 'dwell-1-2', 'dwell-2-3', 'dwell-3-4', 'post-rest'] as const;
  const samples: BracketSample[] = [];
  const segments: BracketSegment[] = [];
  const rects: FloorRect[] = [{x: initialPose.x, y: initialPose.y, c: cos0, s: sin0, length: halfLen, width: halfWid}];
  const worldBounds: Bounds2D = {minX: Infinity, maxX: -Infinity, minY: Infinity, maxY: -Infinity};
  const launchBounds: Bounds2D = {minX: Infinity, maxX: -Infinity, minY: Infinity, maxY: -Infinity};
  updateBoundsFromRect(worldBounds, rects[0]!);
  updateBoundsFromPose(launchBounds, 0, 0, 0, halfLen, halfWid);

  let launchX = 0;
  let launchY = 0;
  let launchYawRad = 0;
  let currentPose = initialPose;
  let currentSteerRad = 0;
  let prevVx = 0;

  let maxForwardExcursionCenterM = 0;
  let peakBodySpeedMps = 0;
  let peakYawRateRps = 0;
  let peakWheelSpeedMps = 0;
  let peakAccelMps2 = 0;
  let peakSteerRad = 0;
  let peakSteerRateRps = 0;
  let leftWheelTravelM = 0;
  let rightWheelTravelM = 0;

  const appendStop = (label: string, targetSteerRad: number): {ok: true} | {ok: false; reason: BracketRefusalReason; detail: string} => {
    const steerDelta = targetSteerRad - currentSteerRad;
    const slewTimeS = vehicle.kind === 'ackermann' && checked.effectiveMaxSteerRateRps !== null
      ? Math.abs(steerDelta) / checked.effectiveMaxSteerRateRps
      : 0;
    const minDurationS = Math.max(constraints.stopDwellS, slewTimeS);
    const stepCount = Math.max(1, Math.ceil(minDurationS / dt));
    if (!Number.isFinite(stepCount) || stepCount > maxStepsBudget) {
      return {
        ok: false,
        reason: 'discretization-budget-exceeded',
        detail: `stop segment ${label} requires ${stepCount} steps, exceeding budget ${maxStepsBudget}`,
      };
    }
    const segIndex = segments.length;
    const startStep = samples.length;
    const steerStart = currentSteerRad;
    let segPeakAccel = 0;

    for (let k = 0; k < stepCount; k++) {
      const frac = (k + 1) / stepCount;
      const nextSteer = vehicle.kind === 'ackermann' ? steerStart + steerDelta * frac : 0;
      const steerRate = (nextSteer - currentSteerRad) / dt;
      const accel = Math.abs(0 - prevVx) / dt;
      segPeakAccel = Math.max(segPeakAccel, accel);
      peakAccelMps2 = Math.max(peakAccelMps2, accel);
      peakSteerRad = Math.max(peakSteerRad, Math.abs(nextSteer));
      peakSteerRateRps = Math.max(peakSteerRateRps, Math.abs(steerRate));

      const stepIndex = samples.length;
      samples.push({
        step: stepIndex,
        timeS: (stepIndex + 1) * dt,
        segmentIndex: segIndex,
        segmentKind: 'stop',
        vxMps: 0,
        vyMps: 0,
        omegaRps: 0,
        curvatureMInv: 0,
        reconstructedSteerRad: nextSteer,
        reconstructedSteerRateRps: steerRate,
        reconstructedLeftWheelMps: 0,
        reconstructedRightWheelMps: 0,
        pose: currentPose,
      });
      currentSteerRad = nextSteer;
      prevVx = 0;
    }

    segments.push({
      index: segIndex,
      kind: 'stop',
      label,
      direction: 0,
      curvatureMInv: 0,
      arcAngleRad: 0,
      arcLengthM: 0,
      signedTravelM: 0,
      durationS: stepCount * dt,
      stepCount,
      startStep,
      endStep: samples.length,
      startPose: currentPose,
      endPose: currentPose,
      steerStartRad: steerStart,
      steerEndRad: currentSteerRad,
      peakBodySpeedMps: 0,
      peakYawRateRps: 0,
      peakWheelSpeedMps: 0,
      peakAccelMps2: segPeakAccel,
    });
    return {ok: true};
  };

  const appendArc = (spec: {label: string; direction: 1 | -1; curvature: number}) => {
    const segIndex = segments.length;
    const startStep = samples.length;
    const segStartPose = currentPose;
    const steerAngle = steeringAngleForCurvature(vehicle, spec.curvature);
    const tEff = (arcStepCount + 1) * dt;
    const vPeak = (2 * arcLengthM) / tEff;

    let segPeakSpeed = 0;
    let segPeakYaw = 0;
    let segPeakWheel = 0;
    let segPeakAccel = 0;

    for (let i = 0; i < arcStepCount; i++) {
      const s = Math.sin((Math.PI * (i + 1)) / (arcStepCount + 1));
      const vxMps = spec.direction * vPeak * s * s;
      const omegaRps = vxMps * spec.curvature;
      const wheels = wheelSpeedsForTwist(vxMps, spec.curvature, vehicle.trackWidthM);
      const wheelPeak = Math.max(Math.abs(wheels.leftMps), Math.abs(wheels.rightMps));
      const accel = Math.abs(vxMps - prevVx) / dt;
      const steerRate = (steerAngle - currentSteerRad) / dt;

      const nextLaunch = advanceLaunchPose(launchX, launchY, launchYawRad, vxMps, omegaRps, dt);
      launchX = nextLaunch.launchX;
      launchY = nextLaunch.launchY;
      launchYawRad = nextLaunch.launchYawRad;
      currentPose = makePose(startPose, cos0, sin0, launchX, launchY, launchYawRad);

      const cWorld = Math.cos(currentPose.yawRad);
      const sWorld = Math.sin(currentPose.yawRad);
      const rect: FloorRect = {x: currentPose.x, y: currentPose.y, c: cWorld, s: sWorld, length: halfLen, width: halfWid};
      rects.push(rect);
      updateBoundsFromRect(worldBounds, rect);
      updateBoundsFromPose(launchBounds, launchX, launchY, launchYawRad, halfLen, halfWid);

      maxForwardExcursionCenterM = Math.max(maxForwardExcursionCenterM, launchX);
      segPeakSpeed = Math.max(segPeakSpeed, Math.abs(vxMps));
      segPeakYaw = Math.max(segPeakYaw, Math.abs(omegaRps));
      segPeakWheel = Math.max(segPeakWheel, wheelPeak);
      segPeakAccel = Math.max(segPeakAccel, accel);
      peakBodySpeedMps = Math.max(peakBodySpeedMps, Math.abs(vxMps));
      peakYawRateRps = Math.max(peakYawRateRps, Math.abs(omegaRps));
      peakWheelSpeedMps = Math.max(peakWheelSpeedMps, wheelPeak);
      peakAccelMps2 = Math.max(peakAccelMps2, accel);
      peakSteerRad = Math.max(peakSteerRad, Math.abs(steerAngle));
      peakSteerRateRps = Math.max(peakSteerRateRps, Math.abs(steerRate));
      leftWheelTravelM += Math.abs(wheels.leftMps) * dt;
      rightWheelTravelM += Math.abs(wheels.rightMps) * dt;

      const stepIndex = samples.length;
      samples.push({
        step: stepIndex,
        timeS: (stepIndex + 1) * dt,
        segmentIndex: segIndex,
        segmentKind: 'arc',
        vxMps,
        vyMps: 0,
        omegaRps,
        curvatureMInv: spec.curvature,
        reconstructedSteerRad: steerAngle,
        reconstructedSteerRateRps: steerRate,
        reconstructedLeftWheelMps: wheels.leftMps,
        reconstructedRightWheelMps: wheels.rightMps,
        pose: currentPose,
      });
      currentSteerRad = steerAngle;
      prevVx = vxMps;
    }

    segments.push({
      index: segIndex,
      kind: 'arc',
      label: spec.label,
      direction: spec.direction,
      curvatureMInv: spec.curvature,
      arcAngleRad: spec.direction * spec.curvature * arcLengthM,
      arcLengthM,
      signedTravelM: spec.direction * arcLengthM,
      durationS: arcStepCount * dt,
      stepCount: arcStepCount,
      startStep,
      endStep: samples.length,
      startPose: segStartPose,
      endPose: currentPose,
      steerStartRad: steerAngle,
      steerEndRad: steerAngle,
      peakBodySpeedMps: segPeakSpeed,
      peakYawRateRps: segPeakYaw,
      peakWheelSpeedMps: segPeakWheel,
      peakAccelMps2: segPeakAccel,
    });
  };

  for (let i = 0; i < arcSpecs.length; i++) {
    const spec = arcSpecs[i]!;
    const targetSteer = steeringAngleForCurvature(vehicle, spec.curvature);
    const stopRes = appendStop(stopLabels[i]!, targetSteer);
    if (!stopRes.ok) return stopRes;
    appendArc(spec);
  }
  const finalStopRes = appendStop(stopLabels[4], 0);
  if (!finalStopRes.ok) return finalStopRes;

  const validation = validateBracketSamples(samples, segments, vehicle, constraints, curvatureMInv);
  if (!validation.ok) {
    return {
      ok: false,
      reason: validation.reason ?? 'sample-validation-failed',
      detail: validation.detail ?? 'post-discretization sample validation failed',
    };
  }

  return {
    ok: true,
    plan: {
      availability: 'compiled',
      pathClearVerdict: 'unchecked',
      order,
      stationary: false,
      vehicleKind: vehicle.kind,
      displacementM,
      curvatureMInv,
      arcAngleRad,
      arcLengthM,
      totalArcTravelM: 4 * arcLengthM,
      dtS: dt,
      totalSteps: samples.length,
      totalDurationS: samples.length * dt,
      startPose: initialPose,
      expectedEndPose: currentPose,
      envelope,
      segments,
      samples,
      footprint: {
        availability: 'compiled',
        pathClearVerdict: 'unchecked',
        hullHalfLengthM: halfLen,
        hullHalfWidthM: halfWid,
        rects,
        worldBounds,
        launchBounds,
      },
      maxForwardExcursionCenterM,
      maxForwardExcursionHullM: Math.max(0, launchBounds.maxX),
      peakBodySpeedMps,
      peakYawRateRps,
      peakWheelSpeedMps,
      peakAccelMps2,
      peakSteerRad,
      peakSteerRateRps,
      reconstructedWheelTravelM: {leftM: leftWheelTravelM, rightM: rightWheelTravelM},
    },
  };
}
