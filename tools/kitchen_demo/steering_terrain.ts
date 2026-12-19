/**
 * Opt-in terrain-only wheel steering alternative and per-substep traction
 * limiter matching apps/kitchen_wasm/src/vehicle_dyn.rs.
 *
 * Leaves steering_default.ts, steering_policy.ts, steering_study.ts, walker
 * behavior, the grip map, simulator, and pass thresholds untouched.
 */
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {steeringPolicy, type Checkpoint} from './steering_default';
import {
  channels,
  forward,
  width,
  type Action,
  type Body,
  type Context,
  type Observation,
} from './steering_policy';
import {drive} from './steering_study';

export const STANDARD_GRAVITY_MPS2 = 9.80665;
export const DRY_QUARRY_MU = 0.78;
export const GREASE_CORE_MU = 0.14;
export const TERRAIN_MAX_STEER_RAD = 0.52;
export const TERRAIN_SUBSTEP_DT_S = 1 / 60;
export const CURVATURE_PRESERVATION_TOL = 1e-11;

const REFLECTION_SIGNS = [-1, 1, -1, 1, 1] as const;
const REFERENCE_WHEELBASE_M = ARCHETYPE_CATALOG.ackermann!.wheelbase_m;
const PURE_PURSUIT_LOOKAHEAD_M = 1.15;
const CALIBRATION_PROBE_M = 0.01;
const CALIBRATION_SPEED_MPS = 0.82;
const MAX_CALIBRATION_GAIN = 3;
const TRACTION_MARGIN = 1 - 1e-6;

export type TerrainModeOption = 'raw-backup' | 'direct-unbounded' | 'direct-limited' | 'candidate';

export type BreakerFault =
  | 'stale'
  | 'sensor'
  | 'payload'
  | 'goal'
  | 'terrain'
  | 'unknown-terrain'
  | 'contact'
  | 'unknown-contact'
  | 'unknown-grip';

export type DecisionRoute = 'dry-symmetric' | 'terrain-only-direct' | 'raw-backup';

export interface TerrainContext extends Omit<Context, 'terrain' | 'contact'> {
  terrain: string;
  contact: string;
}

export interface TerrainEligibility {
  body: Body;
  terrain: string;
  contact: string;
  gripLowerBoundMu: number | null;
  faults: BreakerFault[];
  dryEligible: boolean;
  terrainOnlyEligible: boolean;
  gripValid: boolean;
  reason: string;
}

export interface SubstepState {
  vxPrev: number;
  vyPrev: number;
  omegaPrev: number;
}

export interface Twist2D {
  vx: number;
  omega: number;
}

export type TractionLimitStatus =
  | 'unchanged'
  | 'limited'
  | 'stop-preserved'
  | 'rejected';

export type TractionRejectionReason =
  | 'invalid-input'
  | 'unknown-grip'
  | 'infeasible-lateral-demand'
  | 'infeasible-reverse-recovery'
  | 'infeasible-speed-above-actuator-cap'
  | 'infeasible-wheel-saturation-at-traction-bound'
  | 'infeasible-centripetal-at-traction-bound'
  | 'curvature-preservation-mismatch';

export interface SubstepTractionResult {
  accepted: boolean;
  status: TractionLimitStatus;
  reason: TractionRejectionReason | null;
  limited: boolean;
  stopPreserved: boolean;
  curvaturePreserved: boolean;
  curvatureResidual: number;
  wheelSaturated: boolean;
  steerSaturated: boolean;
  netTarget: number;
  axMaxMps2: number;
  ayDemandMps2: number;
  requestedTwist: Twist2D;
  issuedTwist: Twist2D | null;
  /** Safe traction- and actuator-bounded twist available only when curvature preservation alone is infeasible. */
  safeFallbackTwist: Twist2D | null;
}

export interface TerrainDecisionRecord {
  tick: number | null;
  context: {
    body: Body;
    calibration: string;
    sensorY: number;
    payloadY: number;
    goalY: number;
    terrain: string;
    contact: string;
    gripLowerBoundMu: number | null;
  };
  eligibility: TerrainEligibility;
  route: DecisionRoute;
  usedMirroredInference: boolean;
  callsOnTick: number;
  steerSaturated: boolean;
  action: Action;
  netTarget: number;
  unboundedTwist: Twist2D;
  tractionLimitingEnabled: boolean;
}

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

function validateChannelsAndScalars(ctx: TerrainContext) {
  if (!ctx || typeof ctx !== 'object') throw new Error('invalid steering observation or context');
  if (!Array.isArray(ctx.channels) || !Array.isArray(ctx.signs) ||
      ctx.channels.length !== channels.length || ctx.signs.length !== channels.length ||
      channels.some((_, i) => !ctx.channels[i] || !Number.isFinite(ctx.signs[i]))) {
    throw new Error('undeclared-channel');
  }
  if (ctx.channels.some(c => /camera|rgb|latent|chiral/.test(c))) {
    throw new Error('chiral-channel');
  }
  if (channels.some((c, i) => ctx.channels[i] !== c || ctx.signs[i] !== REFLECTION_SIGNS[i])) {
    throw new Error('invalid signed channel action');
  }
  if (![ctx.sensorY, ctx.payloadY, ctx.goalY].every(Number.isFinite)) {
    throw new Error('invalid steering observation or context');
  }
}

export function isValidGripLowerBound(mu: number | null | undefined): mu is number {
  return typeof mu === 'number' && Number.isFinite(mu) && mu > 0 && mu <= 1.5;
}

/**
 * Evaluate EVERY breaker prerequisite independently on the same tick without
 * short-circuiting terrain ahead of contact, and without caching prior ticks.
 */
export function evaluateTerrainEligibility(
  ctx: TerrainContext,
  body: Body,
  gripLowerBoundMu: number | null | undefined = null,
): TerrainEligibility {
  validateChannelsAndScalars(ctx);

  const faults: BreakerFault[] = [];
  if (ctx.body !== body || (body !== 'ackermann' && body !== 'diff-drive') || ctx.calibration !== 'centre-v1') {
    faults.push('stale');
  }
  if (ctx.sensorY !== 0) faults.push('sensor');
  if (ctx.payloadY !== 0) faults.push('payload');
  if (ctx.goalY !== 0) faults.push('goal');

  if (ctx.terrain === 'patch') {
    faults.push('terrain');
  } else if (ctx.terrain !== 'dry') {
    faults.push('unknown-terrain');
  }

  if (ctx.contact === 'bumper') {
    faults.push('contact');
  } else if (ctx.contact !== 'free') {
    faults.push('unknown-contact');
  }

  const gripValid = isValidGripLowerBound(gripLowerBoundMu);
  const dryEligible = faults.length === 0;
  const terrainOnlyWithoutGrip = faults.length === 1 && faults[0] === 'terrain';
  const terrainOnlyEligible = terrainOnlyWithoutGrip;

  let reason: string;
  if (dryEligible) {
    reason = 'dry-eligible';
  } else if (terrainOnlyWithoutGrip) {
    reason = gripValid ? 'terrain-only-eligible' : 'terrain-only-missing-grip';
  } else {
    reason = `ineligible:${faults.join('+')}`;
  }

  return {
    body,
    terrain: ctx.terrain,
    contact: ctx.contact,
    gripLowerBoundMu: gripValid ? gripLowerBoundMu : null,
    faults,
    dryEligible,
    terrainOnlyEligible,
    gripValid,
    reason,
  };
}

/**
 * Exact 4-corner normal-load and Coulomb friction check matching
 * apps/kitchen_wasm/src/vehicle_dyn.rs::step_4corner_with_spill.
 */
export function evaluateFourCornerTraction(
  body: Body,
  muLowerBound: number,
  state: SubstepState,
  cmdVx: number,
  cmdOmega: number,
  dtS = TERRAIN_SUBSTEP_DT_S,
) {
  const s = ARCHETYPE_CATALOG[body]!;
  const m = s.mass_kg;
  const izz = Math.max(1e-6, s.inertia_zz_kgm2);
  const wb = Math.max(0.24, s.wheelbase_m);
  const tr = Math.max(0.22, s.track_width_m);
  const hl = 0.5 * wb;
  const cgH = clamp(s.com_height_m, 0.12, 1.1);
  const accelLimit = Math.max(0, s.stall_torque_nm) / Math.max(1e-6, s.wheel_radius_m * m);

  const ax = (cmdVx - state.vxPrev) / dtS;
  const ay = (0 - state.vyPrev) / dtS + state.vxPrev * state.omegaPrev;
  const reqMag = Math.hypot(ax, ay);

  const staticQ = 0.25 * m * STANDARD_GRAVITY_MPS2;
  const dfzLong = (0.5 * m * ax * cgH) / wb;
  const dfzLat = (0.5 * m * ay * cgH) / tr;
  const minFz = 0.06 * m * STANDARD_GRAVITY_MPS2;

  let fl = Math.max(minFz, staticQ - dfzLong - dfzLat);
  let fr = Math.max(minFz, staticQ - dfzLong + dfzLat);
  let rl = Math.max(minFz, staticQ + dfzLong - dfzLat);
  let rr = Math.max(minFz, staticQ + dfzLong + dfzLat);
  const renorm = (m * STANDARD_GRAVITY_MPS2) / Math.max(1e-6, fl + fr + rl + rr);
  fl *= renorm;
  fr *= renorm;
  rl *= renorm;
  rr *= renorm;

  const fmaxTotal = Math.max(1.0, muLowerBound * m * STANDARD_GRAVITY_MPS2);
  const fmaxLeft = Math.max(1e-3, muLowerBound * (fl + rl));
  const fmaxRight = Math.max(1e-3, muLowerBound * (fr + rr));
  const fxSide = 0.5 * m * Math.abs(ax);
  const fReqMag = m * reqMag;

  const tauZMax = Math.max(8.0, fmaxTotal * hl * 1.15);
  const motorYawLimitNm = Math.min(m * accelLimit * hl, tauZMax);
  const reqYawNm = Math.abs((izz * (cmdOmega - state.omegaPrev)) / dtS);
  const nextLatA = Math.abs(cmdVx * cmdOmega);
  const latCap = muLowerBound * STANDARD_GRAVITY_MPS2;

  const motorOk = reqMag <= accelLimit + 1e-12;
  const circleOk = fReqMag <= fmaxTotal + 1e-12;
  const sideOk = fxSide <= Math.min(fmaxLeft, fmaxRight) + 1e-12;
  const yawTorqueOk = reqYawNm <= motorYawLimitNm + 1e-12;
  const nextLatOk = nextLatA <= latCap + 1e-12;

  return {
    feasible: motorOk && circleOk && sideOk && yawTorqueOk && nextLatOk,
    tractionFeasible: motorOk && circleOk && sideOk,
    motorOk,
    circleOk,
    sideOk,
    yawTorqueOk,
    nextLatOk,
    ax,
    ay,
    fl,
    fr,
    rl,
    rr,
    fmaxLeft,
    fmaxRight,
    fmaxTotal,
    motorYawLimitNm,
    accelLimit,
  };
}

/**
 * Compute the maximum safe longitudinal acceleration magnitude |ax| for a
 * single wheel substep under the declared friction lower bound, accounting for
 * lateral centripetal/damping demand, motor effort limit, and left/right normal
 * load transfer in apps/kitchen_wasm/src/vehicle_dyn.rs.
 */
export function maxSafeLongitudinalAccelMps2(
  body: Body,
  muLowerBound: number,
  state: SubstepState,
  dtS = TERRAIN_SUBSTEP_DT_S,
): {feasible: boolean; axMaxMps2: number; ayDemandMps2: number} {
  const s = ARCHETYPE_CATALOG[body]!;
  const m = s.mass_kg;
  const tr = Math.max(0.22, s.track_width_m);
  const cgH = clamp(s.com_height_m, 0.12, 1.1);
  const accelLimit = Math.max(0, s.stall_torque_nm) / Math.max(1e-6, s.wheel_radius_m * m);

  const ay = (0 - state.vyPrev) / dtS + state.vxPrev * state.omegaPrev;
  const circleCap = Math.min(muLowerBound * STANDARD_GRAVITY_MPS2, accelLimit);
  if (!Number.isFinite(ay) || !Number.isFinite(circleCap) || Math.abs(ay) >= circleCap) {
    return {feasible: false, axMaxMps2: 0, ayDemandMps2: ay};
  }

  const axCircle = Math.sqrt(Math.max(0, circleCap * circleCap - ay * ay));
  // Unclamped left/right load transfer gives Fz_min_side = 0.5*m*g - m*|ay|*cgH/tr.
  const fzSideApprox = Math.max(0.12 * m * STANDARD_GRAVITY_MPS2, 0.5 * m * STANDARD_GRAVITY_MPS2 - (m * Math.abs(ay) * cgH) / tr);
  let axHi = Math.min(axCircle, (2 * muLowerBound * fzSideApprox) / m) * TRACTION_MARGIN;

  // Verify against the exact 4-corner clamped/renormalized load-transfer law in both +ax and -ax.
  const okAt = (ax: number) =>
    evaluateFourCornerTraction(body, muLowerBound, state, state.vxPrev + ax * dtS, state.omegaPrev, dtS).tractionFeasible &&
    evaluateFourCornerTraction(body, muLowerBound, state, state.vxPrev - ax * dtS, state.omegaPrev, dtS).tractionFeasible;

  if (!okAt(axHi)) {
    let lo = 0;
    let hi = axHi;
    for (let iter = 0; iter < 32; iter++) {
      const mid = 0.5 * (lo + hi);
      if (okAt(mid)) lo = mid;
      else hi = mid;
    }
    axHi = lo * TRACTION_MARGIN;
  }

  return {feasible: true, axMaxMps2: Math.max(0, axHi), ayDemandMps2: ay};
}

/**
 * Verify that an issued twist matches the original curvature v_old * w_new = v_new * w_old
 * within numerical tolerance (detecting e.g. stale state[19] yaw left after changing state[17]).
 */
export function verifyCurvaturePreservation(
  original: Twist2D,
  issued: Twist2D,
  tol = CURVATURE_PRESERVATION_TOL,
): {ok: boolean; residual: number} {
  if (![original.vx, original.omega, issued.vx, issued.omega, tol].every(Number.isFinite) || tol < 0) {
    return {ok: false, residual: Number.NaN};
  }
  const residual = Math.abs(original.vx * issued.omega - issued.vx * original.omega);
  const scale = Math.max(1, Math.abs(original.vx * issued.omega), Math.abs(issued.vx * original.omega));
  return {ok: Number.isFinite(residual) && residual <= tol * scale, residual};
}

function twistFromNetSpeedAndSteer(body: Body, clampedSteer: number, targetSpeed: number): {twist: Twist2D; wheelSaturated: boolean} {
  const s = ARCHETYPE_CATALOG[body]!;
  const v = clamp(targetSpeed, 0, s.max_speed_mps);
  const yaw = clamp((v * Math.tan(clampedSteer)) / REFERENCE_WHEELBASE_M, -s.max_omega_rps, s.max_omega_rps);
  const wheelPeak = v + (Math.abs(yaw) * s.track_width_m) / 2;
  const wheelSaturated = body === 'diff-drive' && wheelPeak > s.max_speed_mps + 1e-12;
  const scale = wheelSaturated ? s.max_speed_mps / wheelPeak : 1;
  return {twist: {vx: scale * v, omega: scale * yaw}, wheelSaturated};
}

/**
 * Bound one real wheel substep command to the declared friction lower bound while
 * preserving the net throttle-minus-brake convention, actuator limits, curvature
 * (v_old * omega_new = v_new * omega_old), and immediate stops on netTarget <= 0.
 */
export function limitWheelSubstep(
  body: Body,
  action: Action,
  state: SubstepState,
  muLowerBound: number | null | undefined,
  dtS = TERRAIN_SUBSTEP_DT_S,
): SubstepTractionResult {
  const zeroTwist: Twist2D = {vx: 0, omega: 0};
  if ((body !== 'ackermann' && body !== 'diff-drive') ||
      !Array.isArray(action) || action.length !== 3 ||
      ![action[0], action[1], action[2]].every(Number.isFinite) || !state ||
      ![state.vxPrev, state.vyPrev, state.omegaPrev, dtS].every(Number.isFinite) ||
      dtS <= 0) {
    return {
      accepted: false,
      status: 'rejected',
      reason: 'invalid-input',
      limited: false,
      stopPreserved: false,
      curvaturePreserved: false,
      curvatureResidual: Number.NaN,
      wheelSaturated: false,
      steerSaturated: false,
      netTarget: Number.NaN,
      axMaxMps2: 0,
      ayDemandMps2: Number.NaN,
      requestedTwist: zeroTwist,
      issuedTwist: null,
      safeFallbackTwist: null,
    };
  }

  const [rawSteer, rawThrottle, rawBrake] = action;
  const clampedSteer = clamp(rawSteer, -TERRAIN_MAX_STEER_RAD, TERRAIN_MAX_STEER_RAD);
  const steerSaturated = Math.abs(rawSteer) > TERRAIN_MAX_STEER_RAD + 1e-12;
  const netTarget = clamp(rawThrottle, 0, 1) - clamp(rawBrake, 0, 1);
  const requestedTwist = drive(body, action);

  if (!isValidGripLowerBound(muLowerBound)) {
    return {
      accepted: false,
      status: 'rejected',
      reason: 'unknown-grip',
      limited: false,
      stopPreserved: false,
      curvaturePreserved: false,
      curvatureResidual: 0,
      wheelSaturated: false,
      steerSaturated,
      netTarget,
      axMaxMps2: 0,
      ayDemandMps2: (0 - state.vyPrev) / dtS + state.vxPrev * state.omegaPrev,
      requestedTwist,
      issuedTwist: null,
      safeFallbackTwist: null,
    };
  }

  // Nonpositive drive target: preserve the immediate stop EXACTLY even when it produces slip.
  if (netTarget <= 0) {
    return {
      accepted: true,
      status: 'stop-preserved',
      reason: null,
      limited: false,
      stopPreserved: true,
      curvaturePreserved: true,
      curvatureResidual: 0,
      wheelSaturated: false,
      steerSaturated,
      netTarget,
      axMaxMps2: 0,
      ayDemandMps2: (0 - state.vyPrev) / dtS + state.vxPrev * state.omegaPrev,
      requestedTwist,
      issuedTwist: {vx: 0, omega: 0},
      safeFallbackTwist: {vx: 0, omega: 0},
    };
  }

  const s = ARCHETYPE_CATALOG[body]!;
  const accelBound = maxSafeLongitudinalAccelMps2(body, muLowerBound, state, dtS);
  if (!accelBound.feasible) {
    return {
      accepted: false,
      status: 'rejected',
      reason: 'infeasible-lateral-demand',
      limited: false,
      stopPreserved: false,
      curvaturePreserved: false,
      curvatureResidual: 0,
      wheelSaturated: false,
      steerSaturated,
      netTarget,
      axMaxMps2: 0,
      ayDemandMps2: accelBound.ayDemandMps2,
      requestedTwist,
      issuedTwist: null,
      safeFallbackTwist: null,
    };
  }

  const vMin = state.vxPrev - accelBound.axMaxMps2 * dtS;
  const vTractionMin = Math.max(0, vMin);
  const vTractionMax = state.vxPrev + accelBound.axMaxMps2 * dtS;
  const kappa = requestedTwist.vx > 0 ? requestedTwist.omega / requestedTwist.vx : 0;
  const absKappa = Math.abs(kappa);

  // Actuator limits preserving curvature kappa exactly.
  const vYawActCap = absKappa > 1e-12 ? s.max_omega_rps / absKappa : Infinity;
  const vWheelActCap = body === 'diff-drive'
    ? s.max_speed_mps / (1 + 0.5 * absKappa * s.track_width_m)
    : s.max_speed_mps;
  const vActCap = Math.min(s.max_speed_mps, vYawActCap, vWheelActCap);

  // Next-substep Coulomb lateral friction cap |v * omega| = v^2 * |kappa| <= mu * g.
  const vLatCap = absKappa > 1e-12
    ? Math.sqrt((muLowerBound * STANDARD_GRAVITY_MPS2 * TRACTION_MARGIN) / absKappa)
    : Infinity;

  const vLo = vTractionMin;
  const vHi = Math.min(vTractionMax, vActCap, vLatCap);

  if (vLo <= vHi) {
    const vNew = clamp(requestedTwist.vx, vLo, vHi);
    const omegaNew = vNew * kappa;
    const issued: Twist2D = {vx: vNew, omega: omegaNew};
    const curv = verifyCurvaturePreservation(requestedTwist, issued);
    if (!curv.ok) {
      return {
        accepted: false,
        status: 'rejected',
        reason: 'curvature-preservation-mismatch',
        limited: false,
        stopPreserved: false,
        curvaturePreserved: false,
        curvatureResidual: curv.residual,
        wheelSaturated: false,
        steerSaturated,
        netTarget,
        axMaxMps2: accelBound.axMaxMps2,
        ayDemandMps2: accelBound.ayDemandMps2,
        requestedTwist,
        issuedTwist: null,
        safeFallbackTwist: null,
      };
    }

    const wheelPeak = vNew + (Math.abs(omegaNew) * s.track_width_m) / 2;
    const wheelSaturated = body === 'diff-drive' && wheelPeak >= s.max_speed_mps - 1e-9;
    const changed = Math.abs(vNew - requestedTwist.vx) > 1e-12 || Math.abs(omegaNew - requestedTwist.omega) > 1e-12;
    return {
      accepted: true,
      status: changed ? 'limited' : 'unchanged',
      reason: null,
      limited: changed,
      stopPreserved: false,
      curvaturePreserved: true,
      curvatureResidual: curv.residual,
      wheelSaturated,
      steerSaturated,
      netTarget,
      axMaxMps2: accelBound.axMaxMps2,
      ayDemandMps2: accelBound.ayDemandMps2,
      requestedTwist,
      issuedTwist: issued,
      safeFallbackTwist: issued,
    };
  }

  // Curvature preservation is infeasible within traction + actuator bounds: reject explicitly.
  let reason: TractionRejectionReason;
  if (vTractionMax < 0) {
    reason = 'infeasible-reverse-recovery';
  } else if (vTractionMin > s.max_speed_mps) {
    reason = 'infeasible-speed-above-actuator-cap';
  } else if (vTractionMin > vActCap) {
    reason = 'infeasible-wheel-saturation-at-traction-bound';
  } else {
    reason = 'infeasible-centripetal-at-traction-bound';
  }

  // Provide an explicit traction- and actuator-safe fallback twist when body speed itself is feasible.
  let safeFallbackTwist: Twist2D | null = null;
  // A positive drive request can only issue nonnegative speeds. If even
  // zero is beyond the acceleration budget, no such fallback is reachable.
  const maxReachable = Math.min(vTractionMax, s.max_speed_mps);
  if (vTractionMin <= maxReachable) {
    const vxSafe = clamp(requestedTwist.vx, vTractionMin, maxReachable);
    const omegaWheelCap = body === 'diff-drive'
      ? Math.max(0, (s.max_speed_mps - vxSafe) / (0.5 * s.track_width_m))
      : Infinity;
    const omegaLatCap = vxSafe > 1e-9
      ? (muLowerBound * STANDARD_GRAVITY_MPS2 * TRACTION_MARGIN) / vxSafe
      : s.max_omega_rps;
    const omegaCap = Math.min(s.max_omega_rps, omegaWheelCap, omegaLatCap);
    const omegaSafe = clamp(vxSafe * kappa, -omegaCap, omegaCap);
    safeFallbackTwist = {vx: vxSafe, omega: omegaSafe};
  }

  // Also check wheel saturation on the recomputed unconstrained command for telemetry.
  const recomputed = twistFromNetSpeedAndSteer(body, clampedSteer, clamp(netTarget, vMin, vTractionMax));

  return {
    accepted: false,
    status: 'rejected',
    reason,
    limited: false,
    stopPreserved: false,
    curvaturePreserved: false,
    curvatureResidual: safeFallbackTwist
      ? verifyCurvaturePreservation(requestedTwist, safeFallbackTwist).residual
      : Number.NaN,
    wheelSaturated: recomputed.wheelSaturated,
    steerSaturated,
    netTarget,
    axMaxMps2: accelBound.axMaxMps2,
    ayDemandMps2: accelBound.ayDemandMps2,
    requestedTwist,
    issuedTwist: null,
    safeFallbackTwist,
  };
}

/**
 * Validate restoring steering gain on the direct [0, v]-subtracted augmented head
 * without hidden target labels and without mirrored inference on broken contexts.
 * Requires positive restoring slope on BOTH +probe and -probe.
 */
export function validateDirectRestoringGain(
  head: (x: Observation) => Action,
): {ok: true; gain: number; posSlope: number; negSlope: number; calibrationCalls: number}
  | {ok: false; reason: string; posSlope: number; negSlope: number; calibrationCalls: number} {
  const center = head([0, CALIBRATION_SPEED_MPS])[0];
  const pos = head([CALIBRATION_PROBE_M, CALIBRATION_SPEED_MPS])[0] - center;
  const neg = head([-CALIBRATION_PROBE_M, CALIBRATION_SPEED_MPS])[0] - center;
  const calibrationCalls = 3;
  if (![center, pos, neg].every(Number.isFinite) || !(pos > 0) || !(neg < 0)) {
    return {ok: false, reason: 'non-restoring direct steering response', posSlope: pos, negSlope: neg, calibrationCalls};
  }
  const nominal = Math.atan2(2 * REFERENCE_WHEELBASE_M * CALIBRATION_PROBE_M, PURE_PURSUIT_LOOKAHEAD_M ** 2);
  const meanSlope = 0.5 * (pos - neg);
  const gain = Math.min(MAX_CALIBRATION_GAIN, nominal / meanSlope);
  if (!Number.isFinite(gain) || !(gain > 0)) {
    return {ok: false, reason: 'invalid direct steering gain', posSlope: pos, negSlope: neg, calibrationCalls};
  }
  return {ok: true, gain, posSlope: pos, negSlope: neg, calibrationCalls};
}

export interface TerrainControllerOptions {
  mode: TerrainModeOption;
  /** Finite positive override for direct-unbounded/direct-limited diagnostics only. */
  directGain?: number;
  /** If true, refuse construction when direct restoring gain validation fails instead of falling back to raw backup. */
  throwOnNonRestoring?: boolean;
}

/**
 * Opt-in terrain-only kitchen wheel steering controller wrapping the unchanged
 * dry steeringPolicy(). On dry contexts it delegates identically to steeringPolicy.
 * On terrain-only contexts (and ONLY when all other breaker prerequisites pass on
 * the same tick), it evaluates the source-trained augmented head directly with
 * the [0, v] steering offset subtracted — never using mirrored inference on a
 * broken context.
 */
export function terrainSteeringController(
  body: Body,
  checkpoint: Checkpoint,
  options: TerrainControllerOptions,
) {
  if (body !== 'ackermann' && body !== 'diff-drive') {
    throw new Error('terrainSteeringController supports wheel bodies only (ackermann | diff-drive)');
  }
  // Keep the validated configuration fixed across ticks. A caller may reuse
  // and mutate its options object to instantiate another comparison arm.
  const mode = options?.mode;
  if (mode !== 'candidate' && mode !== 'raw-backup' && mode !== 'direct-unbounded' && mode !== 'direct-limited') {
    throw new Error('unknown terrain steering mode');
  }
  const gain = options.directGain;
  if (gain !== undefined && ((mode !== 'direct-unbounded' && mode !== 'direct-limited') ||
      !Number.isFinite(gain) || gain <= 0)) {
    throw new Error('directGain must be finite, positive and confined to diagnostic modes');
  }
  const limitTraction = mode === 'direct-limited' || mode === 'candidate';
  const dryActor = steeringPolicy(body, checkpoint);
  const {primary, backup} = checkpoint.weights();
  const hidden = new Float64Array(width);
  const directHead = (x: Observation) => forward(primary, x, hidden);
  const backupHead = (x: Observation) => forward(backup, x, hidden);

  let directCalibrationCalls = 0;
  let directRestoringOk = false;
  let effectiveDirectGain = 1;
  if (mode !== 'raw-backup') {
    const check = validateDirectRestoringGain(directHead);
    directCalibrationCalls = check.calibrationCalls;
    directRestoringOk = check.ok;
    if (!check.ok && options.throwOnNonRestoring) {
      throw new Error(check.reason);
    }
    if (check.ok) {
      effectiveDirectGain = gain ?? (mode === 'candidate' ? check.gain : 1);
    }
  }

  let totalCalls = 0;
  let dryCalls = 0;
  let terrainDirectCalls = 0;
  let fallbackCalls = 0;
  let fallbackTicks = 0;
  let terrainDirectTicks = 0;
  let dryTicks = 0;
  const decisions: TerrainDecisionRecord[] = [];

  function decide(
    x: Observation,
    ctx: TerrainContext,
    gripLowerBoundMu: number | null | undefined = null,
    tick: number | null = null,
  ): TerrainDecisionRecord {
    if (x.length !== 2 || !Number.isFinite(x[0]) || !Number.isFinite(x[1])) {
      throw new Error('invalid steering observation or context');
    }
    const eligibility = evaluateTerrainEligibility(ctx, body, gripLowerBoundMu);

    // 1. Dry context: unchanged shipping steeringPolicy behavior (identical dry outcomes).
    if (eligibility.dryEligible) {
      const before = dryActor.counts().calls;
      const action = dryActor.decide(x, ctx as Context);
      const callsOnTick = dryActor.counts().calls - before;
      totalCalls += callsOnTick;
      dryCalls += callsOnTick;
      dryTicks++;
      const netTarget = clamp(action[1], 0, 1) - clamp(action[2], 0, 1);
      const record: TerrainDecisionRecord = {
        tick,
        context: {
          body: ctx.body,
          calibration: ctx.calibration,
          sensorY: ctx.sensorY,
          payloadY: ctx.payloadY,
          goalY: ctx.goalY,
          terrain: ctx.terrain,
          contact: ctx.contact,
          gripLowerBoundMu: eligibility.gripLowerBoundMu,
        },
        eligibility,
        route: 'dry-symmetric',
        usedMirroredInference: true,
        callsOnTick,
        steerSaturated: Math.abs(action[0]) >= TERRAIN_MAX_STEER_RAD - 1e-12,
        action,
        netTarget,
        unboundedTwist: drive(body, action),
        tractionLimitingEnabled: false,
      };
      decisions.push(record);
      return record;
    }

    // 2. Known terrain-only context (all other prerequisites verified independently on the same tick).
    const canUseDirect =
      mode !== 'raw-backup' &&
      eligibility.terrainOnlyEligible &&
      directRestoringOk &&
      eligibility.gripValid;

    if (canUseDirect) {
      const rawAction = directHead(x);
      const centerAction = directHead([0, x[1]]);
      const callsOnTick = 2;
      totalCalls += callsOnTick;
      terrainDirectCalls += callsOnTick;
      terrainDirectTicks++;
      const rawSteer = effectiveDirectGain * (rawAction[0] - centerAction[0]);
      const clampedSteer = clamp(rawSteer, -TERRAIN_MAX_STEER_RAD, TERRAIN_MAX_STEER_RAD);
      const action: Action = [clampedSteer, rawAction[1], rawAction[2]];
      const netTarget = clamp(action[1], 0, 1) - clamp(action[2], 0, 1);
      const record: TerrainDecisionRecord = {
        tick,
        context: {
          body: ctx.body,
          calibration: ctx.calibration,
          sensorY: ctx.sensorY,
          payloadY: ctx.payloadY,
          goalY: ctx.goalY,
          terrain: ctx.terrain,
          contact: ctx.contact,
          gripLowerBoundMu: eligibility.gripLowerBoundMu,
        },
        eligibility,
        route: 'terrain-only-direct',
        usedMirroredInference: false,
        callsOnTick,
        steerSaturated: Math.abs(rawSteer) > TERRAIN_MAX_STEER_RAD + 1e-12,
        action,
        netTarget,
        unboundedTwist: drive(body, action),
        tractionLimitingEnabled: limitTraction,
      };
      decisions.push(record);
      return record;
    }

    // 3. Ordinary raw backup path: simultaneous faults, unknown terrain, unknown grip, non-restoring head, or raw-backup mode.
    const action = backupHead(x);
    const callsOnTick = 1;
    totalCalls += callsOnTick;
    fallbackCalls += callsOnTick;
    fallbackTicks++;
    const netTarget = clamp(action[1], 0, 1) - clamp(action[2], 0, 1);
    const record: TerrainDecisionRecord = {
      tick,
      context: {
        body: ctx.body,
        calibration: ctx.calibration,
        sensorY: ctx.sensorY,
        payloadY: ctx.payloadY,
        goalY: ctx.goalY,
        terrain: ctx.terrain,
        contact: ctx.contact,
        gripLowerBoundMu: eligibility.gripLowerBoundMu,
      },
      eligibility: {
        ...eligibility,
        faults: !eligibility.gripValid && eligibility.terrainOnlyEligible && mode !== 'raw-backup'
          ? [...eligibility.faults, 'unknown-grip']
          : eligibility.faults,
        reason: !directRestoringOk && mode !== 'raw-backup' && eligibility.terrainOnlyEligible
          ? 'ineligible:non-restoring-direct-head'
          : eligibility.reason,
      },
      route: 'raw-backup',
      usedMirroredInference: false,
      callsOnTick,
      steerSaturated: Math.abs(action[0]) > TERRAIN_MAX_STEER_RAD + 1e-12,
      action,
      netTarget,
      unboundedTwist: drive(body, action),
      tractionLimitingEnabled: false,
    };
    decisions.push(record);
    return record;
  }

  return {
    decide,
    dryCalibrationCalls: dryActor.calibrationCalls,
    directCalibrationCalls,
    directRestoringOk,
    effectiveDirectGain,
    decisions: () => decisions,
    counts: () => ({
      calls: totalCalls,
      dryCalls,
      terrainDirectCalls,
      fallbackCalls,
      dryTicks,
      terrainDirectTicks,
      fallbackTicks,
    }),
  };
}
