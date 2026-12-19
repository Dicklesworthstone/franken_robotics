/**
 * Logged Bun WASM E2E study for opt-in terrain-only wheel disengagement and
 * per-substep traction limiting beside steering_default_study.ts.
 *
 * Usage (each command in a clean process):
 *   bun tools/kitchen_demo/steering_terrain_study.ts run <OUT_DIR> [PANEL_DIR PANEL_PIN [SEED [STEPS]]]
 *   bun tools/kitchen_demo/steering_terrain_study.ts replay <OUT_DIR> <EXPECTED_BLAKE3> [PANEL_DIR PANEL_PIN [SEED [STEPS]]]
 *
 * If PANEL_DIR and PANEL_PIN are omitted, fits the deterministic default
 * confirmation seed (410011 at 96 steps) in-memory using the exact same
 * native demonstrations() and learn() schedule as steering_default_study.ts.
 * Also runs the seed 2070173 (96 steps) stop-path diagnostic and all
 * adversarial/transition controls (stale yaw, patch+bumper, unknown terrain,
 * unknown grip, and terrain-only immediately following a refusal).
 */
import {execFileSync} from 'node:child_process';
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {loadCheckpoint, steeringPanel, steeringPolicy, type Checkpoint} from './steering_default';
import {
  breaker,
  centreline,
  digest,
  forward,
  freeze,
  initial,
  learn,
  rng,
  type Action,
  type Body,
  type Context,
  type Observation,
} from './steering_policy';
import {bodies, clipLength, ticks} from './steering_results';
import {demonstrations, drive, heldOut, native} from './steering_study';
import {
  DRY_QUARRY_MU,
  GREASE_CORE_MU,
  TERRAIN_SUBSTEP_DT_S,
  evaluateTerrainEligibility,
  limitWheelSubstep,
  terrainSteeringController,
  verifyCurvaturePreservation,
  type DecisionRoute,
  type TerrainContext,
  type TerrainModeOption,
  type Twist2D,
} from './steering_terrain';

type Plant = Awaited<ReturnType<typeof native>>;
type Start = [offsetM: number, yawRad: number, speedMps: number];

export type TerrainSchedule = 'dry' | 'static-patch' | 'dry-patch-dry';
export type StudyArm = 'raw' | 'default' | 'direct-unbounded' | 'direct-limited' | 'candidate';

export const STUDY_SCHEDULES: readonly TerrainSchedule[] = ['dry', 'static-patch', 'dry-patch-dry'];
export const STUDY_ARMS: readonly StudyArm[] = ['raw', 'default', 'direct-unbounded', 'direct-limited', 'candidate'];
export const TRANSITION_ON_TICK = 15;
export const TRANSITION_OFF_TICK = 105;
export const DIAGNOSTIC_SEED_2070173 = 2070173;
export const DIAGNOSTIC_SEED_2070173_ID = 'w:849907d34da3ff24439bafea0559a9ee5b55300ed8ce505862191cf229dc87e7';
export const DEFAULT_CONFIRMATION_SEED = 410011;
export const DEFAULT_CONFIRMATION_STEPS = 96;

const HZ = 30;
const LOOKAHEAD_M = 1.15;
const MIN_SPLIT_THRESHOLD = 0.01;
const MIN_PASSES_PER_CHASSIS = 18;

const cpuUs = () => {
  const u = process.cpuUsage();
  return u.user + u.system;
};

export interface TransitionProbe {
  tick: number;
  terrain: string;
  contact: string;
  route: DecisionRoute;
  callsOnTick: number;
  usedMirroredInference: boolean;
  tractionLimitingEnabled: boolean;
  faults: string[];
}

export interface RejectionEvent {
  tick: number;
  substep: 0 | 1;
  reason: string;
  requestedTwist: Twist2D;
  fallbackTwist: Twist2D | null;
}

export interface TerrainTrialRecord {
  seed: number;
  steps: number;
  body: Body;
  schedule: TerrainSchedule;
  arm: StudyArm;
  startIndex: number;
  start: Start;
  pass: boolean;
  progressM: number;
  errorM: number;
  headingRad: number;
  peakLateralM: number;
  peakBumperForceN: number;
  contactSubsteps: number;
  peakSlipIncludingStops: number;
  peakNonStopSlip: number;
  slipSubsteps: number;
  stopSlipSubsteps: number;
  rejectionStopSlipSubsteps: number;
  nonStopSlipSubsteps: number;
  unrejectedNonStopSlipSubsteps: number;
  firstSubstepOnlySlipTicks: number;
  stopTicksRequested: number;
  stopTicksPreserved: number;
  missedStops: number;
  limitedSubsteps: number;
  wheelSaturatedSubsteps: number;
  steerSaturatedTicks: number;
  rejectionCount: number;
  rejections: RejectionEvent[];
  patchEnabled: boolean;
  wheelExposedToPatch: boolean;
  minMu: number;
  maxSplit: number;
  calls: number;
  calibrationCalls: number;
  fallbackTicks: number;
  terrainDirectTicks: number;
  dryTicks: number;
  transitionProbes: TransitionProbe[];
  cpuUs: number;
  traceDigest: string;
}

export interface ArmScheduleSummary {
  body: Body;
  schedule: TerrainSchedule;
  arm: StudyArm;
  total: number;
  passes: number;
  minProgressM: number;
  meanProgressM: number;
  meanAbsErrorM: number;
  maxAbsHeadingRad: number;
  contacts: number;
  peakBumperForceN: number;
  slippingRuns: number;
  nonStopSlippingRuns: number;
  peakSlipIncludingStops: number;
  peakNonStopSlip: number;
  slipSubsteps: number;
  stopSlipSubsteps: number;
  rejectionStopSlipSubsteps: number;
  nonStopSlipSubsteps: number;
  unrejectedNonStopSlipSubsteps: number;
  firstSubstepOnlySlipTicks: number;
  missedStops: number;
  limitedSubsteps: number;
  wheelSaturatedSubsteps: number;
  steerSaturatedTicks: number;
  rejectionCount: number;
  patchEnabledRuns: number;
  wheelExposedRuns: number;
  splitAboveThresholdRuns: number;
  minMu: number;
  maxSplit: number;
  totalCalls: number;
  calibrationCalls: number;
  fallbackTicks: number;
  terrainDirectTicks: number;
  dryTicks: number;
  cpuUs: number;
}

export interface PairedStartDiff {
  body: Body;
  schedule: TerrainSchedule;
  startIndex: number;
  defaultPass: boolean;
  candidatePass: boolean;
  defaultSlip: number;
  candidateSlip: number;
  candidateNonStopSlip: number;
  defaultForce: number;
  candidateForce: number;
  candidateProgressM: number;
  candidateMissedStops: number;
  lostPass: boolean;
  recoveredPass: boolean;
  newPairedSlip: boolean;
  newContact: boolean;
  dryExactMatch: boolean;
}

export interface DiagnosticSuiteResult {
  staleYawInjected: {
    detected: boolean;
    curvatureResidual: number;
    cleanEndYawRad: number;
    staleEndYawRad: number;
    yawDivergenceRad: number;
  };
  simultaneousPatchAndBumper: {
    legacyBreakerReturned: string | null;
    completeFaults: string[];
    route: DecisionRoute;
    callsOnTick: number;
    usedMirroredInference: boolean;
    disengagedSameTick: boolean;
  };
  unknownTerrain: {
    completeFaults: string[];
    route: DecisionRoute;
    callsOnTick: number;
    disengagedSameTick: boolean;
  };
  unknownGrip: {
    completeFaults: string[];
    route: DecisionRoute;
    callsOnTick: number;
    disengagedSameTick: boolean;
  };
  terrainImmediatelyAfterRefusal: {
    tick0Route: DecisionRoute;
    tick0Calls: number;
    tick1Route: DecisionRoute;
    tick1Calls: number;
    tick2Route: DecisionRoute;
    tick2Calls: number;
    tick3Route: DecisionRoute;
    tick3Calls: number;
    passed: boolean;
  };
  seed2070173StopDiagnostic: {
    seed: number;
    steps: number;
    weightsId: string;
    expectedWeightsId: string;
    weightsIdMatches: boolean;
    startsPerBody: number;
    byBody: Record<Body, {
      passes: number;
      total: number;
      slipSubsteps: number;
      stopSlipSubsteps: number;
      rejectionStopSlipSubsteps: number;
      nonStopSlipSubsteps: number;
      unrejectedNonStopSlipSubsteps: number;
      stopTicksRequested: number;
      stopTicksPreserved: number;
      missedStops: number;
      rejectionCount: number;
      maxSplit: number;
    }>;
    passed: boolean;
  };
  allDiagnosticsPassed: boolean;
}

export interface TerrainStudySummary {
  seed: number;
  steps: number;
  augmentId: string;
  rawId: string;
  bodies: readonly Body[];
  schedules: readonly TerrainSchedule[];
  arms: readonly StudyArm[];
  startsPerGroup: number;
  totalTrials: number;
  groups: ArmScheduleSummary[];
  pairedCandidateVsDefault: {
    totalPairs: number;
    dryExactMatches: number;
    dryTotal: number;
    lostPasses: number;
    recoveredPasses: number;
    newPairedSlips: number;
    newContacts: number;
    missedStops: number;
    nonPositiveMovement: number;
    pairs: PairedStartDiff[];
  };
  diagnostics: DiagnosticSuiteResult;
  passed: boolean;
  disqualificationReasons: string[];
  trialsBlake3: string;
}

export function buildInMemoryCheckpoint(plant: Plant, seed: number, steps = 96): Checkpoint {
  const numClips = steps / clipLength;
  if (!Number.isInteger(numClips) || numClips < 1) throw new Error(`unsupported steps ${steps}`);
  const wAug = initial(seed);
  const wRaw = wAug.slice();
  for (const clip of demonstrations(plant, seed).slice(0, numClips)) {
    learn(wAug, clip.samples, 'augment');
    learn(wRaw, clip.samples, 'raw');
  }
  const a = freeze(wAug);
  const r = freeze(wRaw);
  const point = {seed, steps, augment: a.id, raw: r.id};
  const bytes = Buffer.from(JSON.stringify({points: [point]}));
  const loader = steeringPanel(bytes, digest(bytes));
  return loader(seed, steps, (file: string) => {
    if (file === `${seed}-augment-${numClips}.safetensors`) return a.bytes;
    if (file === `${seed}-raw-${numClips}.safetensors`) return r.bytes;
    throw new Error(`unexpected checkpoint file ${file}`);
  });
}

function scheduleTerrainAtTick(schedule: TerrainSchedule, tick: number): {wetFloor: boolean; terrain: 'dry' | 'patch'; muLowerBound: number | null} {
  if (schedule === 'dry') return {wetFloor: false, terrain: 'dry', muLowerBound: null};
  if (schedule === 'static-patch') return {wetFloor: true, terrain: 'patch', muLowerBound: GREASE_CORE_MU};
  const inPatch = tick >= TRANSITION_ON_TICK && tick < TRANSITION_OFF_TICK;
  return inPatch
    ? {wetFloor: true, terrain: 'patch', muLowerBound: GREASE_CORE_MU}
    : {wetFloor: false, terrain: 'dry', muLowerBound: null};
}

export function runTerrainTrial(
  plant: Plant,
  checkpoint: Checkpoint,
  body: Body,
  schedule: TerrainSchedule,
  arm: StudyArm,
  start: Start,
  startIndex: number,
  horizon = ticks,
): TerrainTrialRecord {
  const s = ARCHETYPE_CATALOG[body]!;
  const x0 = 6.4;
  const y0 = schedule === 'dry' ? 14 : 7.2;
  const ctx: TerrainContext = {...centreline(body)};
  plant.clear_state();
  plant.set_obstacles(new Float64Array(0));

  const state = Float64Array.of(
    1,
    x0,
    y0 + start[0],
    start[1],
    start[2],
    0,
    0,
    Math.max(s.hull_half_len_m, s.wheelbase_m * 0.48),
    Math.max(s.hull_half_wid_m, s.track_width_m * 0.52),
    s.mass_kg,
    s.inertia_zz_kgm2,
    s.wheelbase_m,
    s.track_width_m,
    s.com_height_m,
    x0 + 4,
    y0,
    0,
    0,
    0,
    0,
    s.stall_torque_nm / (s.wheel_radius_m * s.mass_kg),
  );

  const {backup} = checkpoint.weights();
  const defaultActor = arm === 'default' ? steeringPolicy(body, checkpoint) : null;
  const terrainMode: TerrainModeOption | null =
    arm === 'direct-unbounded' || arm === 'direct-limited' || arm === 'candidate'
      ? arm
      : null;
  const terrainActor = terrainMode ? terrainSteeringController(body, checkpoint, {mode: terrainMode}) : null;

  let peakLateralM = Math.abs(start[0]);
  let peakBumperForceN = 0;
  let contactSubsteps = 0;
  let peakSlipIncludingStops = 0;
  let peakNonStopSlip = 0;
  let slipSubsteps = 0;
  let stopSlipSubsteps = 0;
  let rejectionStopSlipSubsteps = 0;
  let nonStopSlipSubsteps = 0;
  let unrejectedNonStopSlipSubsteps = 0;
  let firstSubstepOnlySlipTicks = 0;
  let stopTicksRequested = 0;
  let stopTicksPreserved = 0;
  let missedStops = 0;
  let limitedSubsteps = 0;
  let wheelSaturatedSubsteps = 0;
  let steerSaturatedTicks = 0;
  let minMu = Infinity;
  let maxSplit = 0;
  let rawCalls = 0;
  let prevRoute: DecisionRoute | null = null;

  const rejections: RejectionEvent[] = [];
  const transitionProbes: TransitionProbe[] = [];
  const traceChunks: string[] = [];
  const startCpu = cpuUs();

  for (let t = 0; t < horizon; t++) {
    const sched = scheduleTerrainAtTick(schedule, t);
    ctx.terrain = sched.terrain;

    const yaw = state[3]!;
    const lateral = (y0 - state[2]!) * Math.cos(yaw) - LOOKAHEAD_M * Math.sin(yaw);
    const obs: Observation = [lateral, state[4]!];

    let action: Action;
    let route: DecisionRoute;
    let callsOnTick: number;
    let usedMirroredInference: boolean;
    let tractionLimitingEnabled: boolean;
    let steerSaturated: boolean;
    let faults: string[];

    if (arm === 'raw') {
      action = forward(backup, obs);
      rawCalls++;
      route = 'raw-backup';
      callsOnTick = 1;
      usedMirroredInference = false;
      tractionLimitingEnabled = false;
      steerSaturated = Math.abs(action[0]) > 0.52 + 1e-12;
      faults = evaluateTerrainEligibility(ctx, body, sched.muLowerBound).faults;
    } else if (arm === 'default' && defaultActor) {
      const before = defaultActor.counts().calls;
      const beforeFb = defaultActor.counts().fallback;
      action = defaultActor.decide(obs, ctx as Context);
      callsOnTick = defaultActor.counts().calls - before;
      const didFallback = defaultActor.counts().fallback > beforeFb;
      route = didFallback ? 'raw-backup' : 'dry-symmetric';
      usedMirroredInference = !didFallback;
      tractionLimitingEnabled = false;
      steerSaturated = Math.abs(action[0]) >= 0.52 - 1e-12;
      faults = evaluateTerrainEligibility(ctx, body, sched.muLowerBound).faults;
    } else {
      const dec = terrainActor!.decide(obs, ctx, sched.muLowerBound, t);
      action = dec.action;
      route = dec.route;
      callsOnTick = dec.callsOnTick;
      usedMirroredInference = dec.usedMirroredInference;
      tractionLimitingEnabled = dec.tractionLimitingEnabled;
      steerSaturated = dec.steerSaturated;
      faults = dec.eligibility.faults;
    }

    if (steerSaturated) steerSaturatedTicks++;

    const isKeyTick = t === 0 || t === TRANSITION_ON_TICK - 1 || t === TRANSITION_ON_TICK ||
      t === TRANSITION_OFF_TICK - 1 || t === TRANSITION_OFF_TICK;
    if (isKeyTick || route !== prevRoute) {
      transitionProbes.push({
        tick: t,
        terrain: ctx.terrain,
        contact: ctx.contact,
        route,
        callsOnTick,
        usedMirroredInference,
        tractionLimitingEnabled,
        faults: [...faults],
      });
    }
    prevRoute = route;

    const netTarget = Math.max(0, Math.min(1, action[1])) - Math.max(0, Math.min(1, action[2]));
    const isStopRequest = netTarget <= 0;
    if (isStopRequest) stopTicksRequested++;
    const origCmd = drive(body, action);

    let sub0Slip = 0;
    let sub1Slip = 0;
    let tickStopPreserved = true;

    for (let sub = 0 as 0 | 1; sub < 2; sub = (sub + 1) as 0 | 1) {
      let issued: Twist2D = origCmd;
      let isHardRejectionStop = false;
      let subWheelSat = body === 'diff-drive' &&
        origCmd.vx + (Math.abs(origCmd.omega) * s.track_width_m) / 2 >= s.max_speed_mps - 1e-9;

      if (tractionLimitingEnabled) {
        const res = limitWheelSubstep(
          body,
          action,
          {vxPrev: state[4]!, vyPrev: state[5]!, omegaPrev: state[6]!},
          sched.muLowerBound,
          TERRAIN_SUBSTEP_DT_S,
        );
        if (res.accepted && res.issuedTwist) {
          issued = res.issuedTwist;
          if (res.limited) limitedSubsteps++;
          if (res.wheelSaturated) subWheelSat = true;
          if (isStopRequest && (!res.stopPreserved || issued.vx !== 0 || issued.omega !== 0)) {
            tickStopPreserved = false;
          }
        } else {
          rejections.push({
            tick: t,
            substep: sub,
            reason: res.reason ?? 'unknown-rejection',
            requestedTwist: res.requestedTwist,
            fallbackTwist: res.safeFallbackTwist,
          });
          if (res.safeFallbackTwist) {
            issued = res.safeFallbackTwist;
            subWheelSat = body === 'diff-drive' &&
              issued.vx + (Math.abs(issued.omega) * s.track_width_m) / 2 >= s.max_speed_mps - 1e-9;
          } else {
            // Infeasible even for safe fallback (e.g. start speed exceeds actuator cap): preserve immediate stop.
            issued = {vx: 0, omega: 0};
            isHardRejectionStop = true;
          }
        }
      } else if (isStopRequest && (issued.vx !== 0 || issued.omega !== 0)) {
        tickStopPreserved = false;
      }

      if (subWheelSat) wheelSaturatedSubsteps++;
      state[17] = issued.vx;
      state[18] = 0;
      state[19] = issued.omega;

      const out = plant.step_fleet(30, 30, 0.5 / HZ, sched.wetFloor, state);
      if (out.length !== 30 || !out.every(Number.isFinite)) {
        throw new Error(`Invalid native step at ${arm}/${body}/${schedule}/start=${startIndex}/t=${t}/sub=${sub}`);
      }
      state.set(out.subarray(0, 6), 1);

      const force = out[21]!;
      const slip = out[9]!;
      const muEff = out[10]!;
      const splitNow = Math.max(Math.abs(out[15]! - out[16]!), Math.abs(out[17]! - out[18]!));

      peakLateralM = Math.max(peakLateralM, Math.abs(state[2]! - y0));
      peakBumperForceN = Math.max(peakBumperForceN, force);
      if (force > 0) {
        contactSubsteps++;
        ctx.contact = 'bumper';
      }
      minMu = Math.min(minMu, muEff);
      maxSplit = Math.max(maxSplit, splitNow);
      peakSlipIncludingStops = Math.max(peakSlipIncludingStops, slip);
      if (!isStopRequest) peakNonStopSlip = Math.max(peakNonStopSlip, slip);
      if (slip > 0) {
        slipSubsteps++;
        if (isStopRequest) stopSlipSubsteps++;
        else {
          nonStopSlipSubsteps++;
          if (isHardRejectionStop) rejectionStopSlipSubsteps++;
          else unrejectedNonStopSlipSubsteps++;
        }
      }
      if (sub === 0) sub0Slip = slip;
      else sub1Slip = slip;

      traceChunks.push(`${t},${sub},${route},${issued.vx},${issued.omega},${state[1]},${state[2]},${state[3]},${force},${slip},${muEff},${splitNow}`);
    }

    if (sub0Slip > 0 && sub1Slip === 0) firstSubstepOnlySlipTicks++;
    if (isStopRequest) {
      if (tickStopPreserved) stopTicksPreserved++;
      else missedStops++;
    }
  }

  const elapsedCpu = Math.max(0, cpuUs() - startCpu);
  const progressM = state[1]! - x0;
  const errorM = state[2]! - y0;
  const headingRad = state[3]!;
  const pass = progressM >= 3 && Math.abs(errorM) <= 0.07 && Math.abs(headingRad) <= 0.08 &&
    peakLateralM <= 1.3 && peakBumperForceN === 0;

  let calls: number;
  let calibrationCalls: number;
  let fallbackTicks: number;
  let terrainDirectTicks: number;
  let dryTicks: number;
  if (arm === 'raw') {
    calls = rawCalls;
    calibrationCalls = 0;
    fallbackTicks = horizon;
    terrainDirectTicks = 0;
    dryTicks = 0;
  } else if (arm === 'default' && defaultActor) {
    const c = defaultActor.counts();
    calls = c.calls;
    calibrationCalls = defaultActor.calibrationCalls;
    fallbackTicks = c.fallback;
    terrainDirectTicks = 0;
    dryTicks = horizon - c.fallback;
  } else {
    const c = terrainActor!.counts();
    calls = c.calls;
    calibrationCalls = terrainActor!.dryCalibrationCalls + terrainActor!.directCalibrationCalls;
    fallbackTicks = c.fallbackTicks;
    terrainDirectTicks = c.terrainDirectTicks;
    dryTicks = c.dryTicks;
  }

  const patchEnabled = schedule !== 'dry';
  const wheelExposedToPatch = minMu < DRY_QUARRY_MU - 1e-6 || maxSplit > MIN_SPLIT_THRESHOLD;

  return {
    seed: checkpoint.seed,
    steps: checkpoint.steps,
    body,
    schedule,
    arm,
    startIndex,
    start,
    pass,
    progressM,
    errorM,
    headingRad,
    peakLateralM,
    peakBumperForceN,
    contactSubsteps,
    peakSlipIncludingStops,
    peakNonStopSlip,
    slipSubsteps,
    stopSlipSubsteps,
    rejectionStopSlipSubsteps,
    nonStopSlipSubsteps,
    unrejectedNonStopSlipSubsteps,
    firstSubstepOnlySlipTicks,
    stopTicksRequested,
    stopTicksPreserved,
    missedStops,
    limitedSubsteps,
    wheelSaturatedSubsteps,
    steerSaturatedTicks,
    rejectionCount: rejections.length,
    rejections,
    patchEnabled,
    wheelExposedToPatch,
    minMu,
    maxSplit,
    calls,
    calibrationCalls,
    fallbackTicks,
    terrainDirectTicks,
    dryTicks,
    transitionProbes,
    cpuUs: elapsedCpu,
    traceDigest: digest(traceChunks.join('\n')),
  };
}

export function runAdversarialDiagnostics(plant: Plant, checkpoint: Checkpoint): DiagnosticSuiteResult {
  // 1. Injected stale yaw: update state[17] to traction-limited vx while leaving state[19] stale at omegaOld.
  const ack = ARCHETYPE_CATALOG.ackermann!;
  const act: Action = [0.42, 0.85, 0];
  const orig = drive('ackermann', act);
  const lim = limitWheelSubstep('ackermann', act, {vxPrev: 0.25, vyPrev: 0, omegaPrev: 0}, GREASE_CORE_MU, TERRAIN_SUBSTEP_DT_S);
  if (!lim.accepted || !lim.issuedTwist) throw new Error('expected feasible Ackermann acceleration limit');
  const staleTwist: Twist2D = {vx: lim.issuedTwist.vx, omega: orig.omega};
  const staleCheck = verifyCurvaturePreservation(orig, staleTwist);

  const runSingleSubstep = (cmd: Twist2D) => {
    plant.clear_state();
    plant.set_obstacles(new Float64Array(0));
    const st = Float64Array.of(
      1, 6.4, 7.2, 0, 0.25, 0, 0,
      Math.max(ack.hull_half_len_m, ack.wheelbase_m * 0.48), Math.max(ack.hull_half_wid_m, ack.track_width_m * 0.52),
      ack.mass_kg, ack.inertia_zz_kgm2, ack.wheelbase_m, ack.track_width_m, ack.com_height_m,
      10.4, 7.2, 0, cmd.vx, 0, cmd.omega, ack.stall_torque_nm / (ack.wheel_radius_m * ack.mass_kg),
    );
    const out = plant.step_fleet(30, 30, TERRAIN_SUBSTEP_DT_S, true, st);
    return out[2]!;
  };
  const cleanYaw = runSingleSubstep(lim.issuedTwist);
  const staleYaw = runSingleSubstep(staleTwist);

  // 2. Simultaneous patch + bumper contact.
  const actor = terrainSteeringController('ackermann', checkpoint, {mode: 'candidate'});
  const obs: Observation = [0.22, 0.45];
  const patchAndBumper: TerrainContext = {...centreline('ackermann'), terrain: 'patch', contact: 'bumper'};
  const legacyRes = breaker(patchAndBumper as Context, 'ackermann');
  const decPB = actor.decide(obs, patchAndBumper, GREASE_CORE_MU, 0);

  // 3. Unknown terrain ('ice') and unknown grip (null).
  const decUnknownTerrain = actor.decide(obs, {...centreline('ackermann'), terrain: 'ice'}, GREASE_CORE_MU, 1);
  const decUnknownGrip = actor.decide(obs, {...centreline('ackermann'), terrain: 'patch'}, null, 2);

  // 4. Terrain-only tick immediately following a refusal, then refusal again, then dry.
  const seqActor = terrainSteeringController('diff-drive', checkpoint, {mode: 'candidate'});
  const diffCtx = centreline('diff-drive');
  const t0 = seqActor.decide(obs, {...diffCtx, terrain: 'patch', contact: 'bumper'}, GREASE_CORE_MU, 0);
  const t1 = seqActor.decide(obs, {...diffCtx, terrain: 'patch', contact: 'free'}, GREASE_CORE_MU, 1);
  const t2 = seqActor.decide(obs, {...diffCtx, terrain: 'ice', contact: 'free'}, GREASE_CORE_MU, 2);
  const t3 = seqActor.decide(obs, {...diffCtx, terrain: 'dry', contact: 'free'}, null, 3);
  const seqPassed =
    t0.route === 'raw-backup' && t0.callsOnTick === 1 && !t0.usedMirroredInference &&
    t1.route === 'terrain-only-direct' && t1.callsOnTick === 2 && !t1.usedMirroredInference &&
    t2.route === 'raw-backup' && t2.callsOnTick === 1 && !t2.usedMirroredInference &&
    t3.route === 'dry-symmetric' && t3.callsOnTick === 2 && t3.usedMirroredInference;

  // 5. Seed 2070173 at 96 steps stop-path diagnostic (reproducing source panel + 10 rng(15413) mirror pairs).
  const cp207 = buildInMemoryCheckpoint(plant, DIAGNOSTIC_SEED_2070173, 96);
  const next = rng(15413);
  const extraPairs: Start[] = [];
  for (let i = 0; i < 10; i++) {
    const p: Start = [0.1 + 0.8 * next(), 0.7 * (next() - 0.5), next() * 1.1];
    extraPairs.push(p, [-p[0], -p[1], p[2]]);
  }
  const starts40: Start[] = [...heldOut, ...extraPairs];
  const byBody207 = {} as DiagnosticSuiteResult['seed2070173StopDiagnostic']['byBody'];
  for (const body of bodies) {
    const rows = starts40.map((st, idx) => runTerrainTrial(plant, cp207, body, 'static-patch', 'direct-limited', st, idx));
    byBody207[body] = {
      passes: rows.filter(r => r.pass).length,
      total: rows.length,
      slipSubsteps: rows.reduce((a, r) => a + r.slipSubsteps, 0),
      stopSlipSubsteps: rows.reduce((a, r) => a + r.stopSlipSubsteps, 0),
      rejectionStopSlipSubsteps: rows.reduce((a, r) => a + r.rejectionStopSlipSubsteps, 0),
      nonStopSlipSubsteps: rows.reduce((a, r) => a + r.nonStopSlipSubsteps, 0),
      unrejectedNonStopSlipSubsteps: rows.reduce((a, r) => a + r.unrejectedNonStopSlipSubsteps, 0),
      stopTicksRequested: rows.reduce((a, r) => a + r.stopTicksRequested, 0),
      stopTicksPreserved: rows.reduce((a, r) => a + r.stopTicksPreserved, 0),
      missedStops: rows.reduce((a, r) => a + r.missedStops, 0),
      rejectionCount: rows.reduce((a, r) => a + r.rejectionCount, 0),
      maxSplit: Math.max(...rows.map(r => r.maxSplit)),
    };
  }
  const weightsIdMatches = cp207.augment === DIAGNOSTIC_SEED_2070173_ID;
  const seed207Passed =
    weightsIdMatches &&
    byBody207.ackermann.stopSlipSubsteps > 0 &&
    byBody207.ackermann.unrejectedNonStopSlipSubsteps === 0 &&
    byBody207.ackermann.missedStops === 0 &&
    byBody207['diff-drive'].stopSlipSubsteps > 0 &&
    byBody207['diff-drive'].unrejectedNonStopSlipSubsteps === 0 &&
    byBody207['diff-drive'].missedStops === 0;

  const stalePassed = !staleCheck.ok && staleCheck.residual > 1e-3 && Math.abs(staleYaw - cleanYaw) > 1e-4;
  const pbPassed = legacyRes === 'terrain' &&
    decPB.eligibility.faults.includes('terrain') &&
    decPB.eligibility.faults.includes('contact') &&
    decPB.route === 'raw-backup' &&
    decPB.callsOnTick === 1 &&
    !decPB.usedMirroredInference;
  const utPassed = decUnknownTerrain.eligibility.faults.includes('unknown-terrain') &&
    decUnknownTerrain.route === 'raw-backup' &&
    decUnknownTerrain.callsOnTick === 1;
  const ugPassed = decUnknownGrip.eligibility.faults.includes('unknown-grip') &&
    decUnknownGrip.route === 'raw-backup' &&
    decUnknownGrip.callsOnTick === 1;

  return {
    staleYawInjected: {
      detected: !staleCheck.ok,
      curvatureResidual: staleCheck.residual,
      cleanEndYawRad: cleanYaw,
      staleEndYawRad: staleYaw,
      yawDivergenceRad: Math.abs(staleYaw - cleanYaw),
    },
    simultaneousPatchAndBumper: {
      legacyBreakerReturned: legacyRes,
      completeFaults: decPB.eligibility.faults,
      route: decPB.route,
      callsOnTick: decPB.callsOnTick,
      usedMirroredInference: decPB.usedMirroredInference,
      disengagedSameTick: pbPassed,
    },
    unknownTerrain: {
      completeFaults: decUnknownTerrain.eligibility.faults,
      route: decUnknownTerrain.route,
      callsOnTick: decUnknownTerrain.callsOnTick,
      disengagedSameTick: utPassed,
    },
    unknownGrip: {
      completeFaults: decUnknownGrip.eligibility.faults,
      route: decUnknownGrip.route,
      callsOnTick: decUnknownGrip.callsOnTick,
      disengagedSameTick: ugPassed,
    },
    terrainImmediatelyAfterRefusal: {
      tick0Route: t0.route,
      tick0Calls: t0.callsOnTick,
      tick1Route: t1.route,
      tick1Calls: t1.callsOnTick,
      tick2Route: t2.route,
      tick2Calls: t2.callsOnTick,
      tick3Route: t3.route,
      tick3Calls: t3.callsOnTick,
      passed: seqPassed,
    },
    seed2070173StopDiagnostic: {
      seed: DIAGNOSTIC_SEED_2070173,
      steps: 96,
      weightsId: cp207.augment,
      expectedWeightsId: DIAGNOSTIC_SEED_2070173_ID,
      weightsIdMatches,
      startsPerBody: starts40.length,
      byBody: byBody207,
      passed: seed207Passed,
    },
    allDiagnosticsPassed: stalePassed && pbPassed && utPassed && ugPassed && seqPassed && seed207Passed,
  };
}

export function summarizeTerrainStudy(
  checkpoint: Checkpoint,
  trials: readonly TerrainTrialRecord[],
  diagnostics: DiagnosticSuiteResult,
  trialsBlake3: string,
): TerrainStudySummary {
  const disqualificationReasons: string[] = [];
  const groups: ArmScheduleSummary[] = [];

  for (const body of bodies) {
    for (const schedule of STUDY_SCHEDULES) {
      for (const arm of STUDY_ARMS) {
        const rows = trials.filter(r => r.body === body && r.schedule === schedule && r.arm === arm);
        const total = rows.length;
        const passes = rows.filter(r => r.pass).length;
        groups.push({
          body,
          schedule,
          arm,
          total,
          passes,
          minProgressM: total ? Math.min(...rows.map(r => r.progressM)) : 0,
          meanProgressM: total ? rows.reduce((a, r) => a + r.progressM, 0) / total : 0,
          meanAbsErrorM: total ? rows.reduce((a, r) => a + Math.abs(r.errorM), 0) / total : 0,
          maxAbsHeadingRad: total ? Math.max(...rows.map(r => Math.abs(r.headingRad))) : 0,
          contacts: rows.filter(r => r.peakBumperForceN > 0).length,
          peakBumperForceN: total ? Math.max(...rows.map(r => r.peakBumperForceN)) : 0,
          slippingRuns: rows.filter(r => r.slipSubsteps > 0).length,
          nonStopSlippingRuns: rows.filter(r => r.nonStopSlipSubsteps > 0).length,
          peakSlipIncludingStops: total ? Math.max(...rows.map(r => r.peakSlipIncludingStops)) : 0,
          peakNonStopSlip: total ? Math.max(...rows.map(r => r.peakNonStopSlip)) : 0,
          slipSubsteps: rows.reduce((a, r) => a + r.slipSubsteps, 0),
          stopSlipSubsteps: rows.reduce((a, r) => a + r.stopSlipSubsteps, 0),
          rejectionStopSlipSubsteps: rows.reduce((a, r) => a + r.rejectionStopSlipSubsteps, 0),
          nonStopSlipSubsteps: rows.reduce((a, r) => a + r.nonStopSlipSubsteps, 0),
          unrejectedNonStopSlipSubsteps: rows.reduce((a, r) => a + r.unrejectedNonStopSlipSubsteps, 0),
          firstSubstepOnlySlipTicks: rows.reduce((a, r) => a + r.firstSubstepOnlySlipTicks, 0),
          missedStops: rows.reduce((a, r) => a + r.missedStops, 0),
          limitedSubsteps: rows.reduce((a, r) => a + r.limitedSubsteps, 0),
          wheelSaturatedSubsteps: rows.reduce((a, r) => a + r.wheelSaturatedSubsteps, 0),
          steerSaturatedTicks: rows.reduce((a, r) => a + r.steerSaturatedTicks, 0),
          rejectionCount: rows.reduce((a, r) => a + r.rejectionCount, 0),
          patchEnabledRuns: rows.filter(r => r.patchEnabled).length,
          wheelExposedRuns: rows.filter(r => r.wheelExposedToPatch).length,
          splitAboveThresholdRuns: rows.filter(r => r.maxSplit > MIN_SPLIT_THRESHOLD).length,
          minMu: total ? Math.min(...rows.map(r => r.minMu)) : Infinity,
          maxSplit: total ? Math.max(...rows.map(r => r.maxSplit)) : 0,
          totalCalls: rows.reduce((a, r) => a + r.calls, 0),
          calibrationCalls: rows.reduce((a, r) => a + r.calibrationCalls, 0),
          fallbackTicks: rows.reduce((a, r) => a + r.fallbackTicks, 0),
          terrainDirectTicks: rows.reduce((a, r) => a + r.terrainDirectTicks, 0),
          dryTicks: rows.reduce((a, r) => a + r.dryTicks, 0),
          cpuUs: rows.reduce((a, r) => a + r.cpuUs, 0),
        });
      }
    }
  }

  // Paired per-start comparison of candidate vs default BEFORE reducing to totals.
  const index = new Map<string, TerrainTrialRecord>();
  for (const r of trials) {
    const k = `${r.body}/${r.schedule}/${r.arm}/${r.startIndex}`;
    if (index.has(k)) disqualificationReasons.push(`duplicate trial ${k}`);
    index.set(k, r);
  }

  const pairs: PairedStartDiff[] = [];
  let dryExactMatches = 0;
  let dryTotal = 0;
  let lostPasses = 0;
  let recoveredPasses = 0;
  let newPairedSlips = 0;
  let newContacts = 0;
  let missedStops = 0;
  let nonPositiveMovement = 0;

  for (const body of bodies) {
    for (const schedule of STUDY_SCHEDULES) {
      for (let i = 0; i < heldOut.length; i++) {
        const def = index.get(`${body}/${schedule}/default/${i}`);
        const cand = index.get(`${body}/${schedule}/candidate/${i}`);
        if (!def || !cand) {
          disqualificationReasons.push(`missing paired trial ${body}/${schedule}/${i}`);
          continue;
        }
        const lostPass = def.pass && !cand.pass;
        const recoveredPass = !def.pass && cand.pass;
        const newPairedSlip = cand.peakSlipIncludingStops > def.peakSlipIncludingStops + 1e-12 ||
          cand.nonStopSlipSubsteps > def.nonStopSlipSubsteps;
        const newContact = cand.peakBumperForceN > 0 || cand.peakBumperForceN > def.peakBumperForceN;
        const dryExactMatch = schedule !== 'dry' || (
          cand.pass === def.pass &&
          cand.progressM === def.progressM &&
          cand.errorM === def.errorM &&
          cand.headingRad === def.headingRad &&
          cand.peakSlipIncludingStops === def.peakSlipIncludingStops &&
          cand.peakBumperForceN === def.peakBumperForceN
        );

        if (schedule === 'dry') {
          dryTotal++;
          if (dryExactMatch) dryExactMatches++;
          else disqualificationReasons.push(`dry outcome diverged at ${body}/start=${i}`);
        }
        if (lostPass) {
          lostPasses++;
          disqualificationReasons.push(`lost pass at ${body}/${schedule}/start=${i}`);
        }
        if (recoveredPass) recoveredPasses++;
        if (newPairedSlip) {
          newPairedSlips++;
          disqualificationReasons.push(`new paired slip at ${body}/${schedule}/start=${i}`);
        }
        if (cand.unrejectedNonStopSlipSubsteps > 0) {
          disqualificationReasons.push(`unrejected non-stop slip at ${body}/${schedule}/start=${i}`);
        }
        if (newContact) {
          newContacts++;
          disqualificationReasons.push(`contact at ${body}/${schedule}/start=${i}`);
        }
        if (cand.missedStops > 0) {
          missedStops += cand.missedStops;
          disqualificationReasons.push(`missed stop at ${body}/${schedule}/start=${i}`);
        }
        if (!(cand.progressM > 0)) {
          nonPositiveMovement++;
          disqualificationReasons.push(`non-positive movement at ${body}/${schedule}/start=${i}`);
        }

        // Check transition probes at ticks 14, 15, 104, 105 on dry-patch-dry.
        if (schedule === 'dry-patch-dry') {
          const probeAt = (tick: number) => cand.transitionProbes.find(p => p.tick === tick);
          const p14 = probeAt(14);
          const p15 = probeAt(15);
          const p104 = probeAt(104);
          const p105 = probeAt(105);
          if (!p14 || p14.route !== 'dry-symmetric' || p14.callsOnTick !== 2 || !p14.usedMirroredInference) {
            disqualificationReasons.push(`tick 14 transition mismatch at ${body}/start=${i}`);
          }
          if (!p15 || p15.route !== 'terrain-only-direct' || p15.callsOnTick !== 2 || p15.usedMirroredInference || !p15.tractionLimitingEnabled) {
            disqualificationReasons.push(`tick 15 transition mismatch at ${body}/start=${i}`);
          }
          if (!p104 || p104.route !== 'terrain-only-direct' || p104.callsOnTick !== 2 || p104.usedMirroredInference) {
            disqualificationReasons.push(`tick 104 transition mismatch at ${body}/start=${i}`);
          }
          if (!p105 || p105.route !== 'dry-symmetric' || p105.callsOnTick !== 2 || !p105.usedMirroredInference || p105.tractionLimitingEnabled) {
            disqualificationReasons.push(`tick 105 transition mismatch at ${body}/start=${i}`);
          }
        }

        pairs.push({
          body,
          schedule,
          startIndex: i,
          defaultPass: def.pass,
          candidatePass: cand.pass,
          defaultSlip: def.peakSlipIncludingStops,
          candidateSlip: cand.peakSlipIncludingStops,
          candidateNonStopSlip: cand.peakNonStopSlip,
          defaultForce: def.peakBumperForceN,
          candidateForce: cand.peakBumperForceN,
          candidateProgressM: cand.progressM,
          candidateMissedStops: cand.missedStops,
          lostPass,
          recoveredPass,
          newPairedSlip,
          newContact,
          dryExactMatch,
        });
      }
    }
  }

  // Enforce >= 18/20 per chassis on held-out terrain schedules and measured split > 0.01 in affected cases.
  for (const body of bodies) {
    for (const schedule of ['static-patch', 'dry-patch-dry'] as const) {
      const g = groups.find(x => x.body === body && x.schedule === schedule && x.arm === 'candidate');
      if (!g) {
        disqualificationReasons.push(`missing candidate summary ${body}/${schedule}`);
        continue;
      }
      if (g.passes < MIN_PASSES_PER_CHASSIS) {
        disqualificationReasons.push(`candidate below ${MIN_PASSES_PER_CHASSIS}/${g.total} on ${body}/${schedule} (got ${g.passes}/${g.total})`);
      }
      if (!(g.maxSplit > MIN_SPLIT_THRESHOLD) || g.splitAboveThresholdRuns === 0) {
        disqualificationReasons.push(`expected measured split > ${MIN_SPLIT_THRESHOLD} on ${body}/${schedule}, got ${g.maxSplit}`);
      }
      if (g.wheelExposedRuns === 0) {
        disqualificationReasons.push(`patch enabled but zero wheels exposed on ${body}/${schedule}`);
      }
    }
  }

  if (!diagnostics.allDiagnosticsPassed) {
    disqualificationReasons.push('one or more adversarial or stop-path diagnostics failed');
  }

  return {
    seed: checkpoint.seed,
    steps: checkpoint.steps,
    augmentId: checkpoint.augment,
    rawId: checkpoint.raw,
    bodies,
    schedules: STUDY_SCHEDULES,
    arms: STUDY_ARMS,
    startsPerGroup: heldOut.length,
    totalTrials: trials.length,
    groups,
    pairedCandidateVsDefault: {
      totalPairs: pairs.length,
      dryExactMatches,
      dryTotal,
      lostPasses,
      recoveredPasses,
      newPairedSlips,
      newContacts,
      missedStops,
      nonPositiveMovement,
      pairs,
    },
    diagnostics,
    passed: disqualificationReasons.length === 0,
    disqualificationReasons,
    trialsBlake3,
  };
}

export interface RunTerrainStudyOptions {
  panelDir?: string;
  panelPin?: string;
  seed?: number;
  steps?: number;
}

export async function runTerrainStudy(options: RunTerrainStudyOptions = {}) {
  const plant = await native();
  try {
    const seed = options.seed ?? DEFAULT_CONFIRMATION_SEED;
    const steps = options.steps ?? DEFAULT_CONFIRMATION_STEPS;
    const checkpoint = options.panelDir && options.panelPin
      ? loadCheckpoint(options.panelDir, options.panelPin, seed, steps)
      : buildInMemoryCheckpoint(plant, seed, steps);

    const trials: TerrainTrialRecord[] = [];
    for (const body of bodies) {
      for (const schedule of STUDY_SCHEDULES) {
        for (const arm of STUDY_ARMS) {
          for (let i = 0; i < heldOut.length; i++) {
            trials.push(runTerrainTrial(plant, checkpoint, body, schedule, arm, heldOut[i]!, i));
          }
        }
      }
    }

    const diagnostics = runAdversarialDiagnostics(plant, checkpoint);
    // Deterministic digest excludes wall/CPU timing noise while binding every trace, rejection, probe, and outcome.
    const deterministicPayload = trials.map(r => ({...r, cpuUs: 0}));
    const trialsJsonl = trials.map(r => JSON.stringify(r)).join('\n') + '\n';
    const trialsBlake3 = digest(JSON.stringify({trials: deterministicPayload, diagnostics}));
    const summary = summarizeTerrainStudy(checkpoint, trials, diagnostics, trialsBlake3);
    return {checkpoint, trials, diagnostics, summary, trialsJsonl};
  } finally {
    plant.free?.();
  }
}

function writeStudyArtifacts(outDir: string, trialsJsonl: string, summary: TerrainStudySummary) {
  const git = (...args: string[]) => execFileSync('git', args, {cwd: import.meta.dir, encoding: 'utf8'}).trim();
  const revision = git('rev-parse', 'HEAD');
  const changes = git(
    'status',
    '--porcelain',
    '--',
    'steering_terrain.ts',
    'steering_terrain_study.ts',
    'steering_terrain.test.ts',
    'steering_default.ts',
    'steering_policy.ts',
    'steering_study.ts',
  );
  mkdirSync(outDir, {recursive: true});
  const setup = {
    revision,
    changes,
    seed: summary.seed,
    steps: summary.steps,
    augmentId: summary.augmentId,
    rawId: summary.rawId,
    bodies: STUDY_ARMS.length ? summary.bodies : bodies,
    schedules: STUDY_SCHEDULES,
    arms: STUDY_ARMS,
    transitionTicks: {on: TRANSITION_ON_TICK, off: TRANSITION_OFF_TICK},
    heldOutCount: heldOut.length,
    substepDtS: TERRAIN_SUBSTEP_DT_S,
    declaredPatchMuLowerBound: GREASE_CORE_MU,
    dryQuarryMu: DRY_QUARRY_MU,
  };
  writeFileSync(join(outDir, 'setup.json'), JSON.stringify(setup, null, 2) + '\n');
  writeFileSync(join(outDir, 'trials.jsonl'), trialsJsonl);
  writeFileSync(join(outDir, 'diagnostics.json'), JSON.stringify(summary.diagnostics, null, 2) + '\n');
  writeFileSync(join(outDir, 'summary.json'), JSON.stringify(summary, null, 2) + '\n');
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const mode = args[0];
  if (mode === 'run') {
    const [, outDir, panelDir, panelPin, seedStr, stepsStr] = args;
    if (!outDir) {
      throw new Error('Usage: bun tools/kitchen_demo/steering_terrain_study.ts run <OUT_DIR> [PANEL_DIR PANEL_PIN [SEED [STEPS]]]');
    }
    const opts: RunTerrainStudyOptions = {
      ...(panelDir && panelPin ? {panelDir, panelPin} : {}),
      ...(seedStr ? {seed: Number(seedStr)} : {}),
      ...(stepsStr ? {steps: Number(stepsStr)} : {}),
    };
    const {trialsJsonl, summary} = await runTerrainStudy(opts);
    writeStudyArtifacts(outDir, trialsJsonl, summary);
    console.log(JSON.stringify({
      passed: summary.passed,
      trialsBlake3: summary.trialsBlake3,
      totalTrials: summary.totalTrials,
      disqualificationReasons: summary.disqualificationReasons,
      pairedSummary: {
        dryExactMatches: `${summary.pairedCandidateVsDefault.dryExactMatches}/${summary.pairedCandidateVsDefault.dryTotal}`,
        lostPasses: summary.pairedCandidateVsDefault.lostPasses,
        recoveredPasses: summary.pairedCandidateVsDefault.recoveredPasses,
        newPairedSlips: summary.pairedCandidateVsDefault.newPairedSlips,
        newContacts: summary.pairedCandidateVsDefault.newContacts,
        missedStops: summary.pairedCandidateVsDefault.missedStops,
      },
      groups: summary.groups.map(g => ({
        body: g.body, schedule: g.schedule, arm: g.arm,
        passes: `${g.passes}/${g.total}`,
        slipRuns: `${g.slippingRuns}/${g.total}`,
        nonStopSlips: g.nonStopSlipSubsteps,
        stopSlips: g.stopSlipSubsteps,
        rej: g.rejectionCount,
        split: Number(g.maxSplit.toFixed(4)),
        exposed: `${g.wheelExposedRuns}/${g.total}`,
      })),
      diagnostics: summary.diagnostics,
    }, null, 2));
    if (!summary.passed) process.exit(1);
  } else if (mode === 'replay') {
    const [, outDir, expectedHash, panelDir, panelPin, seedStr, stepsStr] = args;
    if (!outDir || !expectedHash) {
      throw new Error('Usage: bun tools/kitchen_demo/steering_terrain_study.ts replay <OUT_DIR> <EXPECTED_BLAKE3> [PANEL_DIR PANEL_PIN [SEED [STEPS]]]');
    }
    const opts: RunTerrainStudyOptions = {
      ...(panelDir && panelPin ? {panelDir, panelPin} : {}),
      ...(seedStr ? {seed: Number(seedStr)} : {}),
      ...(stepsStr ? {steps: Number(stepsStr)} : {}),
    };
    const {trialsJsonl, summary} = await runTerrainStudy(opts);
    writeStudyArtifacts(outDir, trialsJsonl, summary);
    const saved = JSON.parse(readFileSync(join(outDir, 'summary.json'), 'utf8')) as TerrainStudySummary;
    const hashMatches = saved.trialsBlake3 === expectedHash && summary.trialsBlake3 === expectedHash;
    console.log(JSON.stringify({
      mode: 'replay',
      expectedHash,
      observedHash: summary.trialsBlake3,
      hashMatches,
      passed: summary.passed && hashMatches,
      disqualificationReasons: summary.disqualificationReasons,
    }, null, 2));
    if (!summary.passed || !hashMatches) process.exit(1);
  } else {
    throw new Error('Expected mode run or replay');
  }
}
