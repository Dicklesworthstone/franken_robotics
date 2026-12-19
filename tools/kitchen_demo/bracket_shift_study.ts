/**
 * Logged dry-empty-room WASM E2E verification for the four-arc sideways shift
 * compiler using the shipped WasmKitchenPhysics.step_fleet at 1/60 s substeps.
 *
 * Usage:
 *   bun tools/kitchen_demo/bracket_shift_study.ts run <OUT_DIR>
 *   bun tools/kitchen_demo/bracket_shift_study.ts replay <OUT_DIR> <EXPECTED_TRIALS_BLAKE3>
 *
 * Honesty note: WasmKitchenPhysics.step_fleet accepts a body twist (vx, vy, omega)
 * and does not simulate a steering rack or per-wheel motor dynamics. Sampled
 * steering/wheel commands reconstructed from the kinematic plan are reported
 * separately from actual WASM readbacks; a shared body-twist plant is
 * insufficient evidence of motor feasibility.
 */
import {execFileSync} from 'node:child_process';
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {initKitchenWasm, type KitchenWasmBindings} from '../../web/src/kitchen/badas_edge';
import {
  compileBracketShift,
  defaultBracketConstraints,
  deriveBracketCurvature,
  vehicleGeometryFromArchetype,
  wrapAngleRad,
  type BracketPose2D,
  type BracketSequenceOrder,
  type BracketShiftPlan,
  type BracketWheelbaseKind,
} from '../../web/src/kitchen/bracket_shift';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {digest} from './steering_policy';

type Plant = InstanceType<KitchenWasmBindings['WasmKitchenPhysics']>;

export const BRACKET_BODIES: readonly BracketWheelbaseKind[] = ['ackermann', 'diff-drive'];
export const BRACKET_MAGNITUDES_M: readonly number[] = [0.005, 0.02, 0.08, 0.32];
export const BRACKET_SIGNS: readonly (1 | -1)[] = [1, -1];
export const BRACKET_HEADINGS_RAD: readonly number[] = [0, 0.17, 0.86, 1.54, 2.92, -3.12, -1.84, -0.73];
export const BRACKET_SUBSTEP_DT_S = 1 / 60;
export const BRACKET_ROOM_SIDE_M = 30;
export const BRACKET_START_XY: readonly [number, number] = [15, 15];
export const BRACKET_BACKEND = 'rust-wasm-delassus-frob-lie';
export const BRACKET_TRANSLATION_TOL_M = 0.001;
export const BRACKET_HEADING_TOL_RAD = 0.001;
export const BRACKET_FINAL_TWIST_TOL = 1e-8;
export const BRACKET_EVIDENCE_BOUNDARY = 'shared-body-twist-plant-insufficient-for-motor-feasibility';

export type BracketStudyArm = 'intended' | 'inverse-pairs' | 'fixed-80mm';
export const BRACKET_ARMS: readonly BracketStudyArm[] = ['intended', 'inverse-pairs', 'fixed-80mm'];

export interface ArcEndpointRecord {
  arc_index: number;
  label: string;
  step: number;
  planned_world: BracketPose2D;
  observed_world: BracketPose2D;
  translation_diff_m: number;
  heading_diff_rad: number;
}

export interface BracketTrialRecord {
  arm: BracketStudyArm;
  body: BracketWheelbaseKind;
  requested_displacement_m: number;
  compiled_displacement_m: number;
  heading_rad: number;
  curvature_m_inv: number;
  arc_angle_rad: number;
  arc_length_m: number;
  input_world_pose: BracketPose2D;
  target_world_pose: BracketPose2D;
  compiled_target_world_pose: BracketPose2D;
  observed_end_pose: BracketPose2D;
  planned_final_twist: {vx_mps: number; vy_mps: number; omega_rps: number};
  observed_final_twist: {vx_mps: number; vy_mps: number; omega_rps: number; norm: number};
  peak_cmd_twist: {vx_mps: number; vy_mps: number; omega_rps: number};
  peak_observed_twist: {vx_mps: number; vy_mps: number; omega_rps: number};
  arc_endpoints: ArcEndpointRecord[];
  reconstructed_plan_commands: {
    source: 'reconstructed-from-kinematic-plan';
    peak_steer_rad: number;
    peak_steer_rate_rps: number;
    peak_wheel_speed_mps: number;
    commanded_arc_travel_m: number;
    reconstructed_wheel_travel_m: {left_m: number; right_m: number};
  };
  observed_wasm_readback: {
    source: 'wasm-body-twist-plant-readback';
    evidence_boundary: typeof BRACKET_EVIDENCE_BOUNDARY;
    measured_path_travel_m: number;
    derived_wheel_travel_from_body_twist_m: {left_m: number; right_m: number};
    forward_excursion_m: number;
    planned_forward_excursion_m: number;
    elapsed_s: number;
    total_steps: number;
    effort_peaks: {
      peak_traction_fx_n: number;
      peak_traction_fy_n: number;
      peak_drive_yaw_nm: number;
      peak_power_w: number;
      motor_force_limit_n: number;
      motor_yaw_limit_nm: number;
    };
    contact_and_slip: {
      contact_count: number;
      peak_bumper_force_n: number;
      peak_slip_ratio: number;
      min_mu_eff: number;
    };
  };
  checks: {
    matched_requested_shift: boolean;
    matched_start_return: boolean;
    matched_fixed_80mm: boolean;
    translation_error_m: number;
    heading_error_rad: number;
    start_return_error_m: number;
    start_return_heading_error_rad: number;
    fixed_80mm_error_m: number;
    fixed_80mm_heading_error_rad: number;
    final_twist_norm_ok: boolean;
    zero_contact_ok: boolean;
    zero_slip_ok: boolean;
    zero_cmd_vy_ok: boolean;
    nonzero_travel_ok: boolean;
  };
  digest: string;
  reason: string;
}

export interface BracketArmSummary {
  arm: BracketStudyArm;
  total: number;
  matched_requested_shift: number;
  matched_start_return: number;
  matched_fixed_80mm: number;
  max_translation_error_m: number;
  max_heading_error_rad: number;
  max_start_return_error_m: number;
  max_start_return_heading_error_rad: number;
  max_fixed_80mm_error_m: number;
  max_fixed_80mm_heading_error_rad: number;
  max_final_twist_norm: number;
  max_observed_lateral_vel_mps: number;
  max_cmd_vy_mps: number;
  max_bumper_force_n: number;
  total_contacts: number;
  max_slip_ratio: number;
  min_commanded_travel_m: number;
  min_measured_travel_m: number;
  by_body: Record<BracketWheelbaseKind, {
    total: number;
    matched_requested_shift: number;
    matched_start_return: number;
    matched_fixed_80mm: number;
  }>;
}

export interface BracketStudySummary {
  backend: typeof BRACKET_BACKEND;
  evidence_boundary: typeof BRACKET_EVIDENCE_BOUNDARY;
  dt_s: number;
  cases_per_arm: number;
  total_trials: number;
  arms: Record<BracketStudyArm, BracketArmSummary>;
  passed: boolean;
  failures: string[];
  trials_blake3: string;
}

function lateralTargetPose(start: BracketPose2D, lateralShiftM: number): BracketPose2D {
  return {
    x: start.x - Math.sin(start.yawRad) * lateralShiftM,
    y: start.y + Math.cos(start.yawRad) * lateralShiftM,
    yawRad: wrapAngleRad(start.yawRad),
  };
}

function poseDelta(actual: BracketPose2D, expected: BracketPose2D) {
  return {
    translationM: Math.hypot(actual.x - expected.x, actual.y - expected.y),
    headingRad: Math.abs(wrapAngleRad(actual.yawRad - expected.yawRad)),
  };
}

export async function createDryEmptyWasmPlant(): Promise<Plant> {
  const bindings = await initKitchenWasm();
  if (!bindings?.WasmKitchenPhysics) {
    throw new Error('Shipped WasmKitchenPhysics bindings required');
  }
  const plant = new bindings.WasmKitchenPhysics();
  plant.set_obstacles(new Float64Array(0));
  return plant;
}

export function compilePlanForCase(
  body: BracketWheelbaseKind,
  displacementM: number,
  startPose: BracketPose2D,
  order: BracketSequenceOrder,
): BracketShiftPlan {
  const vehicle = vehicleGeometryFromArchetype(body);
  const constraints = defaultBracketConstraints(body, BRACKET_SUBSTEP_DT_S);
  const env = deriveBracketCurvature(vehicle, constraints);
  if (!env.ok) {
    throw new Error(`Failed to derive curvature for ${body}: ${env.reason} (${env.detail})`);
  }
  const res = compileBracketShift({
    displacementM,
    startPose,
    vehicle,
    curvatureMInv: env.envelope.kappaMaxMInv,
    constraints,
    allowReverse: true,
    order,
  });
  if (!res.ok) {
    throw new Error(`Failed to compile bracket shift for ${body} d=${displacementM}: ${res.reason} (${res.detail})`);
  }
  return res.plan;
}

export function executePlanOnWasmPlant(
  plant: Plant,
  arm: BracketStudyArm,
  body: BracketWheelbaseKind,
  requestedDisplacementM: number,
  plan: BracketShiftPlan,
): BracketTrialRecord {
  const spec = ARCHETYPE_CATALOG[body];
  if (!spec) throw new Error(`Missing ARCHETYPE_CATALOG entry for ${body}`);

  plant.clear_state();
  plant.set_obstacles(new Float64Array(0));

  const startPose: BracketPose2D = {
    x: plan.startPose.x,
    y: plan.startPose.y,
    yawRad: plan.startPose.yawRad,
  };
  const requestedTarget = lateralTargetPose(startPose, requestedDisplacementM);
  const fixed80M = Math.sign(requestedDisplacementM) * 0.08;
  const fixed80Target = lateralTargetPose(startPose, fixed80M);
  const compiledTarget: BracketPose2D = {
    x: plan.expectedEndPose.x,
    y: plan.expectedEndPose.y,
    yawRad: plan.expectedEndPose.yawRad,
  };

  const halfLen = Math.max(spec.hull_half_len_m, spec.wheelbase_m * 0.48);
  const halfWid = Math.max(spec.hull_half_wid_m, spec.track_width_m * 0.52);
  const maxAccel = Math.max(0, spec.stall_torque_nm) / Math.max(1e-6, spec.wheel_radius_m * spec.mass_kg);
  const bodyIn = Float64Array.of(
    1,
    startPose.x,
    startPose.y,
    startPose.yawRad,
    0,
    0,
    0,
    halfLen,
    halfWid,
    spec.mass_kg,
    spec.inertia_zz_kgm2,
    spec.wheelbase_m,
    spec.track_width_m,
    spec.com_height_m,
    requestedTarget.x,
    requestedTarget.y,
    requestedTarget.yawRad,
    0,
    0,
    0,
    maxAccel,
  );

  const cos0 = Math.cos(startPose.yawRad);
  const sin0 = Math.sin(startPose.yawRad);
  const halfTrack = 0.5 * spec.track_width_m;
  const dt = plan.dtS;

  const arcEndStepToInfo = new Map<number, {arcIndex: number; label: string; planned: BracketPose2D}>();
  let arcOrdinal = 0;
  for (const seg of plan.segments) {
    if (seg.kind === 'arc') {
      arcOrdinal++;
      arcEndStepToInfo.set(seg.endStep - 1, {
        arcIndex: arcOrdinal,
        label: seg.label,
        planned: {x: seg.endPose.x, y: seg.endPose.y, yawRad: seg.endPose.yawRad},
      });
    }
  }

  let prevX = startPose.x;
  let prevY = startPose.y;
  let measuredPathTravelM = 0;
  let derivedLeftTravelM = 0;
  let derivedRightTravelM = 0;
  let forwardExcursionM = 0;

  let peakCmdVx = 0;
  let peakCmdVy = 0;
  let peakCmdOmega = 0;
  let peakObsVx = 0;
  let peakObsVy = 0;
  let peakObsOmega = 0;

  let contactCount = 0;
  let peakBumperForceN = 0;
  let peakSlipRatio = 0;
  let minMuEff = Infinity;

  let peakTractionFxN = 0;
  let peakTractionFyN = 0;
  let peakDriveYawNm = 0;
  let peakPowerW = 0;
  let motorForceLimitN = 0;
  let motorYawLimitNm = 0;

  let lastX = startPose.x;
  let lastY = startPose.y;
  let lastYaw = startPose.yawRad;
  let lastVx = 0;
  let lastVy = 0;
  let lastOmega = 0;

  const arcEndpoints: ArcEndpointRecord[] = [];
  const traceChunks: string[] = [];

  for (let i = 0; i < plan.samples.length; i++) {
    const sample = plan.samples[i]!;
    bodyIn[17] = sample.vxMps;
    bodyIn[18] = sample.vyMps;
    bodyIn[19] = sample.omegaRps;

    const out = plant.step_fleet(BRACKET_ROOM_SIDE_M, BRACKET_ROOM_SIDE_M, dt, false, bodyIn);
    if (out.length < 30) {
      throw new Error(`Unexpected WasmKitchenPhysics.step_fleet output length ${out.length}`);
    }
    const effort = plant.last_drive_effort();
    if (effort.length < 5) {
      throw new Error(`Unexpected last_drive_effort length ${effort.length}`);
    }

    const nx = out[0]!;
    const ny = out[1]!;
    const nyaw = out[2]!;
    const vx = out[3]!;
    const vy = out[4]!;
    const omega = out[5]!;
    const slipRatio = out[9]!;
    const muEff = out[10]!;
    const stepContacts = Math.round(out[20]!);
    const maxForceN = out[21]!;
    const powerW = out[27]!;

    const fxN = effort[0]!;
    const fyN = effort[1]!;
    const yawNm = effort[2]!;
    motorForceLimitN = effort[3]!;
    motorYawLimitNm = effort[4]!;

    if (![nx, ny, nyaw, vx, vy, omega, slipRatio, muEff, maxForceN, powerW, fxN, fyN, yawNm,
      motorForceLimitN, motorYawLimitNm].every(Number.isFinite)) {
      throw new Error(`Non-finite WASM output at arm=${arm} body=${body} d=${requestedDisplacementM} step=${i}`);
    }

    bodyIn[1] = nx;
    bodyIn[2] = ny;
    bodyIn[3] = nyaw;
    bodyIn[4] = vx;
    bodyIn[5] = vy;
    bodyIn[6] = omega;

    measuredPathTravelM += Math.hypot(nx - prevX, ny - prevY);
    prevX = nx;
    prevY = ny;

    derivedLeftTravelM += Math.abs(vx - halfTrack * omega) * dt;
    derivedRightTravelM += Math.abs(vx + halfTrack * omega) * dt;

    const dxWorld = nx - startPose.x;
    const dyWorld = ny - startPose.y;
    const launchX = cos0 * dxWorld + sin0 * dyWorld;
    forwardExcursionM = Math.max(forwardExcursionM, launchX);

    peakCmdVx = Math.max(peakCmdVx, Math.abs(sample.vxMps));
    peakCmdVy = Math.max(peakCmdVy, Math.abs(sample.vyMps));
    peakCmdOmega = Math.max(peakCmdOmega, Math.abs(sample.omegaRps));
    peakObsVx = Math.max(peakObsVx, Math.abs(vx));
    peakObsVy = Math.max(peakObsVy, Math.abs(vy));
    peakObsOmega = Math.max(peakObsOmega, Math.abs(omega));

    contactCount += stepContacts;
    peakBumperForceN = Math.max(peakBumperForceN, maxForceN);
    peakSlipRatio = Math.max(peakSlipRatio, slipRatio);
    minMuEff = Math.min(minMuEff, muEff);

    peakTractionFxN = Math.max(peakTractionFxN, Math.abs(fxN));
    peakTractionFyN = Math.max(peakTractionFyN, Math.abs(fyN));
    peakDriveYawNm = Math.max(peakDriveYawNm, Math.abs(yawNm));
    peakPowerW = Math.max(peakPowerW, Math.abs(powerW));

    lastX = nx;
    lastY = ny;
    lastYaw = nyaw;
    lastVx = vx;
    lastVy = vy;
    lastOmega = omega;

    const arcEnd = arcEndStepToInfo.get(i);
    if (arcEnd) {
      const observedWorld: BracketPose2D = {x: nx, y: ny, yawRad: wrapAngleRad(nyaw)};
      const diff = poseDelta(observedWorld, arcEnd.planned);
      arcEndpoints.push({
        arc_index: arcEnd.arcIndex,
        label: arcEnd.label,
        step: i,
        planned_world: arcEnd.planned,
        observed_world: observedWorld,
        translation_diff_m: diff.translationM,
        heading_diff_rad: diff.headingRad,
      });
    }

    traceChunks.push(`${sample.vxMps},${sample.vyMps},${sample.omegaRps},${nx},${ny},${nyaw},${vx},${vy},${omega},${maxForceN},${slipRatio}`);
  }

  const observedEndPose: BracketPose2D = {x: lastX, y: lastY, yawRad: wrapAngleRad(lastYaw)};
  const lastSample = plan.samples[plan.samples.length - 1]!;
  const finalTwistNorm = Math.hypot(lastVx, lastVy, lastOmega);

  const reqErr = poseDelta(observedEndPose, requestedTarget);
  const startErr = poseDelta(observedEndPose, startPose);
  const fixed80Err = poseDelta(observedEndPose, fixed80Target);

  const matchedRequestedShift = reqErr.translationM <= BRACKET_TRANSLATION_TOL_M && reqErr.headingRad <= BRACKET_HEADING_TOL_RAD;
  const matchedStartReturn = startErr.translationM <= BRACKET_TRANSLATION_TOL_M && startErr.headingRad <= BRACKET_HEADING_TOL_RAD;
  const matchedFixed80mm = fixed80Err.translationM <= BRACKET_TRANSLATION_TOL_M && fixed80Err.headingRad <= BRACKET_HEADING_TOL_RAD;
  const finalTwistNormOk = finalTwistNorm < BRACKET_FINAL_TWIST_TOL;
  const zeroContactOk = contactCount === 0 && peakBumperForceN === 0;
  const zeroSlipOk = peakSlipRatio === 0;
  const zeroCmdVyOk = peakCmdVy === 0;
  const nonzeroTravelOk = plan.totalArcTravelM > 0 && measuredPathTravelM > 0.5 * plan.totalArcTravelM;

  let reason: string;
  if (!zeroCmdVyOk) {
    reason = 'fail-nonzero-cmd-vy';
  } else if (!zeroContactOk) {
    reason = 'fail-measured-contact';
  } else if (!zeroSlipOk) {
    reason = 'fail-measured-slip';
  } else if (!finalTwistNormOk) {
    reason = 'fail-final-twist-not-settled';
  } else if (!nonzeroTravelOk) {
    reason = 'fail-missing-commanded-or-measured-travel';
  } else if (arm === 'intended') {
    reason = matchedRequestedShift ? 'ok-intended-shift' : 'fail-intended-shift-missed';
  } else if (arm === 'inverse-pairs') {
    if (matchedRequestedShift) reason = 'fail-inverse-pairs-unexpectedly-matched-shift';
    else if (!matchedStartReturn) reason = 'fail-inverse-pairs-did-not-return-to-start';
    else reason = 'ok-inverse-pairs-cancelled';
  } else {
    const expectMatch = Math.abs(Math.abs(requestedDisplacementM) - 0.08) < 1e-12;
    if (!matchedFixed80mm) reason = 'fail-fixed-80mm-did-not-move-80mm';
    else if (expectMatch && !matchedRequestedShift) reason = 'fail-fixed-80mm-missed-80mm-target';
    else if (!expectMatch && matchedRequestedShift) reason = 'fail-fixed-80mm-unexpected-match';
    else reason = expectMatch ? 'ok-fixed-80mm-matched-80mm' : 'ok-fixed-80mm-mismatched-other-scale';
  }

  return {
    arm,
    body,
    requested_displacement_m: requestedDisplacementM,
    compiled_displacement_m: plan.displacementM,
    heading_rad: startPose.yawRad,
    curvature_m_inv: plan.curvatureMInv,
    arc_angle_rad: plan.arcAngleRad,
    arc_length_m: plan.arcLengthM,
    input_world_pose: startPose,
    target_world_pose: requestedTarget,
    compiled_target_world_pose: compiledTarget,
    observed_end_pose: observedEndPose,
    planned_final_twist: {
      vx_mps: lastSample.vxMps,
      vy_mps: lastSample.vyMps,
      omega_rps: lastSample.omegaRps,
    },
    observed_final_twist: {
      vx_mps: lastVx,
      vy_mps: lastVy,
      omega_rps: lastOmega,
      norm: finalTwistNorm,
    },
    peak_cmd_twist: {vx_mps: peakCmdVx, vy_mps: peakCmdVy, omega_rps: peakCmdOmega},
    peak_observed_twist: {vx_mps: peakObsVx, vy_mps: peakObsVy, omega_rps: peakObsOmega},
    arc_endpoints: arcEndpoints,
    reconstructed_plan_commands: {
      source: 'reconstructed-from-kinematic-plan',
      peak_steer_rad: plan.peakSteerRad,
      peak_steer_rate_rps: plan.peakSteerRateRps,
      peak_wheel_speed_mps: plan.peakWheelSpeedMps,
      commanded_arc_travel_m: plan.totalArcTravelM,
      reconstructed_wheel_travel_m: {
        left_m: plan.reconstructedWheelTravelM.leftM,
        right_m: plan.reconstructedWheelTravelM.rightM,
      },
    },
    observed_wasm_readback: {
      source: 'wasm-body-twist-plant-readback',
      evidence_boundary: BRACKET_EVIDENCE_BOUNDARY,
      measured_path_travel_m: measuredPathTravelM,
      derived_wheel_travel_from_body_twist_m: {
        left_m: derivedLeftTravelM,
        right_m: derivedRightTravelM,
      },
      forward_excursion_m: forwardExcursionM,
      planned_forward_excursion_m: plan.maxForwardExcursionCenterM,
      elapsed_s: plan.totalDurationS,
      total_steps: plan.totalSteps,
      effort_peaks: {
        peak_traction_fx_n: peakTractionFxN,
        peak_traction_fy_n: peakTractionFyN,
        peak_drive_yaw_nm: peakDriveYawNm,
        peak_power_w: peakPowerW,
        motor_force_limit_n: motorForceLimitN,
        motor_yaw_limit_nm: motorYawLimitNm,
      },
      contact_and_slip: {
        contact_count: contactCount,
        peak_bumper_force_n: peakBumperForceN,
        peak_slip_ratio: peakSlipRatio,
        min_mu_eff: minMuEff,
      },
    },
    checks: {
      matched_requested_shift: matchedRequestedShift,
      matched_start_return: matchedStartReturn,
      matched_fixed_80mm: matchedFixed80mm,
      translation_error_m: reqErr.translationM,
      heading_error_rad: reqErr.headingRad,
      start_return_error_m: startErr.translationM,
      start_return_heading_error_rad: startErr.headingRad,
      fixed_80mm_error_m: fixed80Err.translationM,
      fixed_80mm_heading_error_rad: fixed80Err.headingRad,
      final_twist_norm_ok: finalTwistNormOk,
      zero_contact_ok: zeroContactOk,
      zero_slip_ok: zeroSlipOk,
      zero_cmd_vy_ok: zeroCmdVyOk,
      nonzero_travel_ok: nonzeroTravelOk,
    },
    digest: digest(traceChunks.join('\n')),
    reason,
  };
}

export async function runBracketShiftStudy(): Promise<{trials: BracketTrialRecord[]; summary: BracketStudySummary; trialsJsonl: string}> {
  const plant = await createDryEmptyWasmPlant();
  const trials: BracketTrialRecord[] = [];
  try {
    for (const arm of BRACKET_ARMS) {
      for (const body of BRACKET_BODIES) {
        for (const magnitude of BRACKET_MAGNITUDES_M) {
          for (const sign of BRACKET_SIGNS) {
            const requestedD = sign * magnitude;
            const compiledD = arm === 'fixed-80mm' ? sign * 0.08 : requestedD;
            const order: BracketSequenceOrder = arm === 'inverse-pairs' ? 'inverse-pairs' : 'commutator';
            for (const heading of BRACKET_HEADINGS_RAD) {
              const startPose: BracketPose2D = {
                x: BRACKET_START_XY[0],
                y: BRACKET_START_XY[1],
                yawRad: heading,
              };
              const plan = compilePlanForCase(body, compiledD, startPose, order);
              trials.push(executePlanOnWasmPlant(plant, arm, body, requestedD, plan));
            }
          }
        }
      }
    }
  } finally {
    plant.free?.();
  }
  const trialsJsonl = trials.map(row => JSON.stringify(row)).join('\n') + '\n';
  const summary = summarizeBracketStudy(trials, digest(trialsJsonl));
  return {trials, summary, trialsJsonl};
}

export function summarizeBracketStudy(trials: readonly BracketTrialRecord[], trialsBlake3: string): BracketStudySummary {
  const expectedPerArm = BRACKET_BODIES.length * BRACKET_MAGNITUDES_M.length * BRACKET_SIGNS.length * BRACKET_HEADINGS_RAD.length;
  const failures: string[] = [];

  const summarizeArm = (arm: BracketStudyArm): BracketArmSummary => {
    const rows = trials.filter(r => r.arm === arm);
    const byBody: BracketArmSummary['by_body'] = {
      ackermann: {total: 0, matched_requested_shift: 0, matched_start_return: 0, matched_fixed_80mm: 0},
      'diff-drive': {total: 0, matched_requested_shift: 0, matched_start_return: 0, matched_fixed_80mm: 0},
    };
    let matchedRequested = 0;
    let matchedStart = 0;
    let matchedFixed80 = 0;
    let maxTransErr = 0;
    let maxHeadErr = 0;
    let maxStartReturnErr = 0;
    let maxStartReturnHeadErr = 0;
    let maxFixed80Err = 0;
    let maxFixed80HeadErr = 0;
    let maxTwist = 0;
    let maxObsVy = 0;
    let maxCmdVy = 0;
    let maxBumper = 0;
    let totalContacts = 0;
    let maxSlip = 0;
    let minCmdTravel = Infinity;
    let minMeasTravel = Infinity;

    for (const r of rows) {
      const bucket = byBody[r.body];
      bucket.total++;
      if (r.checks.matched_requested_shift) {
        matchedRequested++;
        bucket.matched_requested_shift++;
      }
      if (r.checks.matched_start_return) {
        matchedStart++;
        bucket.matched_start_return++;
      }
      if (r.checks.matched_fixed_80mm) {
        matchedFixed80++;
        bucket.matched_fixed_80mm++;
      }
      maxTransErr = Math.max(maxTransErr, r.checks.translation_error_m);
      maxHeadErr = Math.max(maxHeadErr, r.checks.heading_error_rad);
      maxStartReturnErr = Math.max(maxStartReturnErr, r.checks.start_return_error_m);
      maxStartReturnHeadErr = Math.max(maxStartReturnHeadErr, r.checks.start_return_heading_error_rad);
      maxFixed80Err = Math.max(maxFixed80Err, r.checks.fixed_80mm_error_m);
      maxFixed80HeadErr = Math.max(maxFixed80HeadErr, r.checks.fixed_80mm_heading_error_rad);
      maxTwist = Math.max(maxTwist, r.observed_final_twist.norm);
      maxObsVy = Math.max(maxObsVy, r.peak_observed_twist.vy_mps);
      maxCmdVy = Math.max(maxCmdVy, r.peak_cmd_twist.vy_mps);
      maxBumper = Math.max(maxBumper, r.observed_wasm_readback.contact_and_slip.peak_bumper_force_n);
      totalContacts += r.observed_wasm_readback.contact_and_slip.contact_count;
      maxSlip = Math.max(maxSlip, r.observed_wasm_readback.contact_and_slip.peak_slip_ratio);
      minCmdTravel = Math.min(minCmdTravel, r.reconstructed_plan_commands.commanded_arc_travel_m);
      minMeasTravel = Math.min(minMeasTravel, r.observed_wasm_readback.measured_path_travel_m);
    }

    if (rows.length !== expectedPerArm) {
      failures.push(`${arm}: expected ${expectedPerArm} cases, got ${rows.length}`);
    }
    if (maxTwist >= BRACKET_FINAL_TWIST_TOL) {
      failures.push(`${arm}: max final twist norm ${maxTwist} >= ${BRACKET_FINAL_TWIST_TOL}`);
    }
    if (maxCmdVy !== 0) {
      failures.push(`${arm}: nonzero commanded vy ${maxCmdVy}`);
    }
    if (totalContacts !== 0 || maxBumper !== 0) {
      failures.push(`${arm}: measured contact detected (contacts=${totalContacts}, force=${maxBumper})`);
    }
    if (maxSlip !== 0) {
      failures.push(`${arm}: measured slip detected (${maxSlip})`);
    }
    if (!(minCmdTravel > 0) || !(minMeasTravel > 0)) {
      failures.push(`${arm}: missing commanded or measured travel (cmd=${minCmdTravel}, meas=${minMeasTravel})`);
    }
    if (rows.some(r => !r.checks.nonzero_travel_ok)) {
      failures.push(`${arm}: one or more trials failed nonzero_travel_ok`);
    }

    if (arm === 'intended' && matchedRequested !== expectedPerArm) {
      failures.push(`intended: expected ${expectedPerArm}/${expectedPerArm} matches, got ${matchedRequested}/${expectedPerArm}`);
    }
    if (arm === 'inverse-pairs') {
      if (matchedRequested !== 0) {
        failures.push(`inverse-pairs: expected 0/${expectedPerArm} shift matches, got ${matchedRequested}/${expectedPerArm}`);
      }
      if (matchedStart !== expectedPerArm) {
        failures.push(`inverse-pairs: expected ${expectedPerArm}/${expectedPerArm} start returns, got ${matchedStart}/${expectedPerArm}`);
      }
    }
    if (arm === 'fixed-80mm') {
      const expectedFixedMatches = BRACKET_BODIES.length * BRACKET_SIGNS.length * BRACKET_HEADINGS_RAD.length;
      if (matchedRequested !== expectedFixedMatches) {
        failures.push(`fixed-80mm: expected ${expectedFixedMatches}/${expectedPerArm} requested matches, got ${matchedRequested}/${expectedPerArm}`);
      }
      if (matchedFixed80 !== expectedPerArm) {
        failures.push(`fixed-80mm: expected ${expectedPerArm}/${expectedPerArm} actual +-80mm moves, got ${matchedFixed80}/${expectedPerArm}`);
      }
    }

    return {
      arm,
      total: rows.length,
      matched_requested_shift: matchedRequested,
      matched_start_return: matchedStart,
      matched_fixed_80mm: matchedFixed80,
      max_translation_error_m: maxTransErr,
      max_heading_error_rad: maxHeadErr,
      max_start_return_error_m: maxStartReturnErr,
      max_start_return_heading_error_rad: maxStartReturnHeadErr,
      max_fixed_80mm_error_m: maxFixed80Err,
      max_fixed_80mm_heading_error_rad: maxFixed80HeadErr,
      max_final_twist_norm: maxTwist,
      max_observed_lateral_vel_mps: maxObsVy,
      max_cmd_vy_mps: maxCmdVy,
      max_bumper_force_n: maxBumper,
      total_contacts: totalContacts,
      max_slip_ratio: maxSlip,
      min_commanded_travel_m: Number.isFinite(minCmdTravel) ? minCmdTravel : 0,
      min_measured_travel_m: Number.isFinite(minMeasTravel) ? minMeasTravel : 0,
      by_body: byBody,
    };
  };

  const arms: Record<BracketStudyArm, BracketArmSummary> = {
    intended: summarizeArm('intended'),
    'inverse-pairs': summarizeArm('inverse-pairs'),
    'fixed-80mm': summarizeArm('fixed-80mm'),
  };

  return {
    backend: BRACKET_BACKEND,
    evidence_boundary: BRACKET_EVIDENCE_BOUNDARY,
    dt_s: BRACKET_SUBSTEP_DT_S,
    cases_per_arm: expectedPerArm,
    total_trials: trials.length,
    arms,
    passed: failures.length === 0,
    failures,
    trials_blake3: trialsBlake3,
  };
}

function writeStudyArtifacts(outDir: string, trialsJsonl: string, summary: BracketStudySummary) {
  const git = (...args: string[]) => execFileSync('git', args, {cwd: import.meta.dir, encoding: 'utf8'}).trim();
  const revision = git('rev-parse', 'HEAD');
  const changes = git(
    'status',
    '--porcelain',
    '--',
    'bracket_shift_study.ts',
    'bracket_shift.test.ts',
    '../../web/src/kitchen/bracket_shift.ts',
    '../../web/static/kitchen/pkg',
  );
  mkdirSync(outDir, {recursive: true});
  const setup = {
    revision,
    changes,
    backend: BRACKET_BACKEND,
    evidence_boundary: BRACKET_EVIDENCE_BOUNDARY,
    room_side_m: BRACKET_ROOM_SIDE_M,
    start_xy_m: BRACKET_START_XY,
    floor: 'dry-empty-room',
    dt_s: BRACKET_SUBSTEP_DT_S,
    bodies: BRACKET_BODIES,
    magnitudes_m: BRACKET_MAGNITUDES_M,
    signs: BRACKET_SIGNS,
    headings_rad: BRACKET_HEADINGS_RAD,
    arms: BRACKET_ARMS,
    tolerances: {
      translation_m: BRACKET_TRANSLATION_TOL_M,
      heading_rad: BRACKET_HEADING_TOL_RAD,
      final_twist_norm: BRACKET_FINAL_TWIST_TOL,
    },
  };
  writeFileSync(join(outDir, 'setup.json'), JSON.stringify(setup, null, 2) + '\n');
  writeFileSync(join(outDir, 'trials.jsonl'), trialsJsonl);
  writeFileSync(join(outDir, 'summary.json'), JSON.stringify(summary, null, 2) + '\n');
}

if (import.meta.main) {
  const [mode, dir, expectedHash] = process.argv.slice(2);
  if (mode === 'run') {
    if (!dir) throw new Error('Usage: bun tools/kitchen_demo/bracket_shift_study.ts run <OUT_DIR>');
    const {trialsJsonl, summary} = await runBracketShiftStudy();
    writeStudyArtifacts(dir, trialsJsonl, summary);
    console.log(JSON.stringify(summary, null, 2));
    if (!summary.passed) process.exit(1);
  } else if (mode === 'replay') {
    if (!dir || !expectedHash) {
      throw new Error('Usage: bun tools/kitchen_demo/bracket_shift_study.ts replay <OUT_DIR> <EXPECTED_TRIALS_BLAKE3>');
    }
    const {trialsJsonl, summary} = await runBracketShiftStudy();
    writeStudyArtifacts(dir, trialsJsonl, summary);
    const writtenDigest = digest(readFileSync(join(dir, 'trials.jsonl')));
    const digestMatches = writtenDigest === expectedHash && summary.trials_blake3 === expectedHash;
    const report = {
      mode: 'replay',
      expected_trials_blake3: expectedHash,
      observed_trials_blake3: writtenDigest,
      digest_matches: digestMatches,
      passed: summary.passed && digestMatches,
      summary,
    };
    console.log(JSON.stringify(report, null, 2));
    if (!report.passed) process.exit(1);
  } else if (!mode) {
    const {summary} = await runBracketShiftStudy();
    console.log(JSON.stringify(summary, null, 2));
    if (!summary.passed) process.exit(1);
  } else {
    throw new Error(`Unknown mode ${mode}; expected run | replay`);
  }
}
