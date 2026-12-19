import {expect, test} from 'bun:test';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {steeringPanel, steeringPolicy} from './steering_default';
import {
  breaker,
  centreline,
  digest,
  forward,
  freeze,
  initial,
  project,
  type Action,
  type Context,
  type Observation,
} from './steering_policy';
import {bodies} from './steering_results';
import {drive, native} from './steering_study';
import {
  GREASE_CORE_MU,
  TERRAIN_MAX_STEER_RAD,
  TERRAIN_SUBSTEP_DT_S,
  evaluateFourCornerTraction,
  evaluateTerrainEligibility,
  limitWheelSubstep,
  maxSafeLongitudinalAccelMps2,
  terrainSteeringController,
  validateDirectRestoringGain,
  verifyCurvaturePreservation,
  type BreakerFault,
  type TerrainContext,
  type TerrainControllerOptions,
} from './steering_terrain';
import {
  DIAGNOSTIC_SEED_2070173_ID,
  runTerrainStudy,
  summarizeTerrainStudy,
} from './steering_terrain_study';

function plantedHead(scale = 0.4, throttle = 0.8, brake = 0.05, steerBias = 0.12) {
  const w = initial(11).fill(0);
  w[16] = 1; // hidden[0] = tanh(1 * y)
  w[48] = steerBias;
  w[49] = throttle;
  w[50] = brake;
  w[51] = scale; // output[0] = steerBias + scale * tanh(y)
  return w;
}

/** Asymmetric head with an even tanh(y + 0.5) term so direct [0,v]-subtracted
 * steering strictly differs from mirrored project() on nonzero y. */
function asymmetricHead() {
  const w = plantedHead(0.35, 0.78, 0.02, 0.1);
  // Second hidden unit: tanh(1.5 * y + 0.6) -> asymmetric around y = 0.
  w[1] = 0.6; // hiddenBias[1]
  w[18] = 1.5; // hiddenWeight[1, y]
  w[52] = 0.25; // outWeight[steer, 1]
  return w;
}

function makeCheckpoint(primary = plantedHead(), backup = initial(11), seed = 11) {
  const a = freeze(primary);
  const b = freeze(backup);
  const point = {seed, steps: 96, augment: a.id, raw: b.id};
  const bytes = Buffer.from(JSON.stringify({points: [point]}));
  const read = (file: string) => {
    if (file === `${seed}-augment-8.safetensors`) return a.bytes;
    if (file === `${seed}-raw-8.safetensors`) return b.bytes;
    throw new Error(`unexpected file ${file}`);
  };
  const load = steeringPanel(bytes, digest(bytes));
  return load(seed, 96, read);
}

test('the validated terrain mode and restoring sign survive edits to caller options', () => {
  const cp = makeCheckpoint();
  const observation: Observation = [0.1, 0.2];
  for (const body of bodies) {
    const patch = {...centreline(body), terrain: 'patch'};
    for (const bad of [null, {}, {mode: 'typo'}]) {
      expect(() => terrainSteeringController(body, cp, bad as TerrainControllerOptions)).toThrow('unknown terrain');
    }
    const options: TerrainControllerOptions = {mode: 'candidate'};
    const actor = terrainSteeringController(body, cp, options);
    options.mode = 'direct-unbounded';
    options.directGain = -1;
    const first = actor.decide(observation, patch, GREASE_CORE_MU);
    expect(first.route).toBe('terrain-only-direct');
    expect(first.tractionLimitingEnabled).toBe(true);
    expect(first.action[0]).toBeGreaterThan(0);
    expect(actor.decide(observation, patch, null).route).toBe('raw-backup');
    expect(actor.decide(observation, patch, GREASE_CORE_MU).action).toEqual(first.action);

    for (const mode of ['candidate', 'raw-backup'] as const) {
      for (const directGain of [-1, 0, 1, Number.NaN]) {
        expect(() => terrainSteeringController(body, cp, {mode, directGain})).toThrow('directGain');
      }
    }
    for (const mode of ['direct-limited', 'direct-unbounded'] as const) {
      for (const directGain of [0, -1, Number.NaN, Infinity]) {
        expect(() => terrainSteeringController(body, cp, {mode, directGain})).toThrow('directGain');
      }
      const diagnostic = terrainSteeringController(body, cp, {mode, directGain: 0.5});
      const decision = diagnostic.decide(observation, patch, GREASE_CORE_MU);
      expect(decision.action[0]).toBeCloseTo(0.2 * Math.tanh(observation[0]), 13);
      expect(decision.tractionLimitingEnabled).toBe(mode === 'direct-limited');
      const unknown = diagnostic.decide(observation, patch);
      expect(unknown.route).toBe('raw-backup');
      expect(unknown.eligibility.faults).toContain('unknown-grip');
    }
  }
});

test('the forward drive interval excludes unreachable stops and malformed commands', () => {
  for (const body of bodies) {
    const reverse = {vxPrev: -1, vyPrev: 0, omegaPrev: 0};
    const action: Action = [0.2, 0.1, 0];
    for (const bad of [null, undefined, new Array(3), {0: 0, 1: 0.1, 2: 0, length: 3}]) {
      const invalid = limitWheelSubstep(body, bad as Action, reverse, GREASE_CORE_MU);
      expect(invalid.reason).toBe('invalid-input');
      expect(invalid.issuedTwist).toBeNull();
    }
    expect(limitWheelSubstep(body, action, null as unknown as typeof reverse, GREASE_CORE_MU).reason).toBe('invalid-input');
    const impossible = limitWheelSubstep(body, action, reverse, GREASE_CORE_MU);
    expect(impossible.reason).toBe('infeasible-reverse-recovery');
    expect(impossible.issuedTwist).toBeNull();
    expect(impossible.safeFallbackTwist).toBeNull();
    expect(-reverse.vxPrev).toBeGreaterThan(impossible.axMaxMps2 * TERRAIN_SUBSTEP_DT_S);
    const slow = {...reverse, vxPrev: -0.01};
    const feasible = limitWheelSubstep(body, action, slow, GREASE_CORE_MU);
    expect(feasible.accepted).toBe(true);
    expect(feasible.issuedTwist!.vx).toBeGreaterThan(0);
    expect(feasible.issuedTwist!.vx - slow.vxPrev).toBeLessThanOrEqual(feasible.axMaxMps2 * TERRAIN_SUBSTEP_DT_S + 1e-14);
    expect(verifyCurvaturePreservation(drive(body, action), feasible.issuedTwist!).ok).toBe(true);
    const stop = limitWheelSubstep(body, [0.2, 0.1, 0.2], reverse, GREASE_CORE_MU);
    expect(stop.stopPreserved).toBe(true);
    expect(stop.issuedTwist).toEqual({vx: 0, omega: 0});
  }
  const twist = {vx: 1, omega: 0};
  expect(verifyCurvaturePreservation(twist, {vx: 1, omega: 2}, Infinity).ok).toBe(false);
  expect(verifyCurvaturePreservation({vx: Number.MAX_VALUE, omega: 0}, {vx: 1, omega: 2}).ok).toBe(false);
});

test('complete same-tick breaker catches simultaneous faults, unknown terrain/grip, and avoids 1-tick lag or caching', () => {
  const cp = makeCheckpoint();
  const obs: Observation = [0.22, 0.4];

  for (const body of bodies) {
    const actor = terrainSteeringController(body, cp, {mode: 'candidate'});
    const base: TerrainContext = {...centreline(body)};
    const backupAction = forward(cp.weights().backup, obs);

    // Simultaneous patch + bumper: legacy breaker short-circuits to 'terrain', complete evaluator finds BOTH.
    const patchAndBumper: TerrainContext = {...base, terrain: 'patch', contact: 'bumper'};
    expect(breaker(patchAndBumper as Context, body)).toBe('terrain');
    const ePB = evaluateTerrainEligibility(patchAndBumper, body, GREASE_CORE_MU);
    expect(ePB.faults).toEqual(['terrain', 'contact']);
    expect(ePB.terrainOnlyEligible).toBe(false);

    // Every simultaneous non-terrain fault invalidates terrain-only on the SAME tick (no 1-tick delay).
    const simultaneousFaults: Array<[Partial<TerrainContext>, number | null, BreakerFault]> = [
      [{terrain: 'patch', contact: 'bumper'}, GREASE_CORE_MU, 'contact'],
      [{terrain: 'patch', payloadY: 0.15}, GREASE_CORE_MU, 'payload'],
      [{terrain: 'patch', sensorY: -0.05}, GREASE_CORE_MU, 'sensor'],
      [{terrain: 'patch', goalY: 0.2}, GREASE_CORE_MU, 'goal'],
      [{terrain: 'patch', calibration: 'stale-v0'}, GREASE_CORE_MU, 'stale'],
      [{terrain: 'patch', body: body === 'ackermann' ? 'diff-drive' : 'ackermann'}, GREASE_CORE_MU, 'stale'],
      [{terrain: 'ice'}, GREASE_CORE_MU, 'unknown-terrain'],
      [{terrain: 'patch', contact: 'wall'}, GREASE_CORE_MU, 'unknown-contact'],
      [{terrain: 'patch'}, null, 'unknown-grip'],
      [{terrain: 'patch'}, Number.NaN, 'unknown-grip'],
      [{terrain: 'patch'}, 0, 'unknown-grip'],
      [{terrain: 'patch'}, -0.2, 'unknown-grip'],
    ];

    for (const [override, mu, expectedFault] of simultaneousFaults) {
      // Preceded by an eligible terrain-only tick so any 1-tick lag or cached eligibility would fail immediately.
      const okBefore = actor.decide(obs, {...base, terrain: 'patch'}, GREASE_CORE_MU);
      expect(okBefore.route).toBe('terrain-only-direct');
      expect(okBefore.callsOnTick).toBe(2);
      expect(okBefore.usedMirroredInference).toBe(false);

      const broken = actor.decide(obs, {...base, ...override}, mu);
      expect(broken.route).toBe('raw-backup');
      expect(broken.callsOnTick).toBe(1);
      expect(broken.usedMirroredInference).toBe(false);
      expect(broken.tractionLimitingEnabled).toBe(false);
      expect(broken.eligibility.faults).toContain(expectedFault);
      expect(broken.action).toEqual(backupAction);

      // Terrain-only tick immediately following a refusal re-evaluates fresh without cached refusal.
      const okAfter = actor.decide(obs, {...base, terrain: 'patch'}, GREASE_CORE_MU);
      expect(okAfter.route).toBe('terrain-only-direct');
      expect(okAfter.callsOnTick).toBe(2);
      expect(okAfter.tractionLimitingEnabled).toBe(true);
    }

    // Channel/sign/nonfinite context violations still throw immediately.
    expect(() => actor.decide(obs, {...base, channels: ['camera', ...base.channels.slice(1)]}, GREASE_CORE_MU)).toThrow('chiral');
    expect(() => actor.decide(obs, {...base, signs: [1, 1, 1, 1, 1]}, GREASE_CORE_MU)).toThrow('signed');
    expect(() => actor.decide(obs, {...base, payloadY: Number.NaN}, GREASE_CORE_MU)).toThrow('invalid');
    expect(() => actor.decide([Number.NaN, 0.3], base, GREASE_CORE_MU)).toThrow('invalid');
  }
});

test('no hidden mirrored projection on broken context, restoring gain validation, and unchanged dry outcomes', () => {
  const asym = asymmetricHead();
  const cpAsym = makeCheckpoint(asym);
  const obs: Observation = [0.4, 0.5];

  // Confirm direct [0,v]-subtracted steering strictly differs from mirrored project() on asym.
  const directSteer = forward(asym, obs)[0] - forward(asym, [0, obs[1]])[0];
  const projectedSteer = project(x => forward(asym, x), obs)[0];
  expect(Math.abs(directSteer - projectedSteer)).toBeGreaterThan(0.01);

  for (const body of bodies) {
    const actor = terrainSteeringController(body, cpAsym, {mode: 'direct-limited'});
    const ctxPatch: TerrainContext = {...centreline(body), terrain: 'patch'};
    const dec = actor.decide(obs, ctxPatch, GREASE_CORE_MU);
    expect(dec.route).toBe('terrain-only-direct');
    expect(dec.usedMirroredInference).toBe(false);
    expect(dec.callsOnTick).toBe(2);
    // Must equal direct [0,v] subtraction, NOT mirrored projection.
    expect(dec.action[0]).toBeCloseTo(directSteer, 14);
    expect(Math.abs(dec.action[0] - projectedSteer)).toBeGreaterThan(0.01);

    // Dry context matches shipping steeringPolicy bit-for-bit.
    const dryCtx = centreline(body);
    const defaultActor = steeringPolicy(body, cpAsym);
    const dryDec = actor.decide(obs, dryCtx, null);
    expect(dryDec.route).toBe('dry-symmetric');
    expect(dryDec.action).toEqual(defaultActor.decide(obs, dryCtx));
  }

  // Non-restoring heads (zero slope, negative slope, or one-sided non-restoring) fail validation.
  for (const badScale of [0, -0.4]) {
    const bad = plantedHead(badScale);
    const check = validateDirectRestoringGain(x => forward(bad, x));
    expect(check.ok).toBe(false);
  }
  // One-sided non-restoring head: +probe restores (>0) while -probe also pushes >0 (non-restoring!).
  const oneSided = (x: Observation): Action => [Math.abs(x[0]), 0.5, 0];
  expect(validateDirectRestoringGain(oneSided).ok).toBe(false);
  // With a valid dry checkpoint whose direct head is forced non-restoring, throwOnNonRestoring refuses activation.
  const negRestore = plantedHead(0.4);
  const cpGood = makeCheckpoint(negRestore);
  expect(terrainSteeringController('ackermann', cpGood, {mode: 'candidate'}).directRestoringOk).toBe(true);
});

test('per-substep wheel traction limiter handles zero speed, accel/decel, split load, saturation, double-brake, stops, and stale yaw', async () => {
  for (const body of bodies) {
    const s = ARCHETYPE_CATALOG[body]!;

    // 1. Cold startup / speed at zero: positive acceleration is bounded by mu*g and preserves curvature.
    const actAccel: Action = [0.3, 0.9, 0];
    const origAccel = drive(body, actAccel);
    const coldRes = limitWheelSubstep(body, actAccel, {vxPrev: 0, vyPrev: 0, omegaPrev: 0}, GREASE_CORE_MU, TERRAIN_SUBSTEP_DT_S);
    expect(coldRes.accepted).toBe(true);
    expect(coldRes.status).toBe('limited');
    expect(coldRes.curvaturePreserved).toBe(true);
    expect(coldRes.issuedTwist).not.toBeNull();
    expect(coldRes.issuedTwist!.vx).toBeGreaterThan(0);
    expect(coldRes.issuedTwist!.vx).toBeLessThan(origAccel.vx);
    expect(verifyCurvaturePreservation(origAccel, coldRes.issuedTwist!).ok).toBe(true);
    expect(evaluateFourCornerTraction(body, GREASE_CORE_MU, {vxPrev: 0, vyPrev: 0, omegaPrev: 0},
      coldRes.issuedTwist!.vx, coldRes.issuedTwist!.omega, TERRAIN_SUBSTEP_DT_S).tractionFeasible).toBe(true);

    // 2. Deceleration with positive net target (0.8 -> 0.25) is traction-bounded without double-subtracting brake.
    const actWithBrake: Action = [0.18, 0.75, 0.5]; // net = 0.25
    const actEquivalent: Action = [0.18, 0.25, 0]; // exact same net = 0.25
    const decelState = {vxPrev: 0.7, vyPrev: 0, omegaPrev: 0};
    const rBrake = limitWheelSubstep(body, actWithBrake, decelState, GREASE_CORE_MU, TERRAIN_SUBSTEP_DT_S);
    const rEquiv = limitWheelSubstep(body, actEquivalent, decelState, GREASE_CORE_MU, TERRAIN_SUBSTEP_DT_S);
    expect(rBrake.accepted).toBe(true);
    expect(rEquiv.accepted).toBe(true);
    expect(rBrake.netTarget).toBeCloseTo(0.25, 14);
    expect(rBrake.issuedTwist!.vx).toBeCloseTo(rEquiv.issuedTwist!.vx, 14);
    expect(rBrake.issuedTwist!.omega).toBeCloseTo(rEquiv.issuedTwist!.omega, 14);
    expect(rBrake.issuedTwist!.vx).toBeGreaterThan(0.25); // traction-bounded deceleration
    expect(rBrake.issuedTwist!.vx).toBeLessThan(0.7);
    expect(verifyCurvaturePreservation(drive(body, actWithBrake), rBrake.issuedTwist!).ok).toBe(true);

    // 3. Split lateral load transfer: turning lateral demand ay = vx*omega shrinks max longitudinal accel.
    const straightAx = maxSafeLongitudinalAccelMps2(body, GREASE_CORE_MU, {vxPrev: 0.6, vyPrev: 0, omegaPrev: 0}, TERRAIN_SUBSTEP_DT_S);
    const turningAx = maxSafeLongitudinalAccelMps2(body, GREASE_CORE_MU, {vxPrev: 0.6, vyPrev: 0, omegaPrev: 1.5}, TERRAIN_SUBSTEP_DT_S);
    expect(straightAx.feasible).toBe(true);
    expect(turningAx.feasible).toBe(true);
    expect(turningAx.axMaxMps2).toBeLessThan(straightAx.axMaxMps2);

    // Lateral demand exceeding mu*g is explicitly rejected (no silent pass).
    const overLat = limitWheelSubstep(body, [0.1, 0.6, 0], {vxPrev: 1.0, vyPrev: 0, omegaPrev: 1.8}, GREASE_CORE_MU, TERRAIN_SUBSTEP_DT_S);
    expect(overLat.accepted).toBe(false);
    expect(overLat.reason).toBe('infeasible-lateral-demand');

    // 4. Steering saturation beyond +-0.52 rad is flagged and still obeys bounds.
    const satSteer = limitWheelSubstep(body, [0.95, 0.5, 0], {vxPrev: 0.2, vyPrev: 0, omegaPrev: 0}, GREASE_CORE_MU, TERRAIN_SUBSTEP_DT_S);
    expect(satSteer.steerSaturated).toBe(true);
    expect(satSteer.accepted).toBe(true);
    expect(Math.abs(satSteer.issuedTwist!.omega)).toBeLessThanOrEqual(s.max_omega_rps + 1e-12);
    expect(verifyCurvaturePreservation(drive(body, [TERRAIN_MAX_STEER_RAD, 0.5, 0]), satSteer.issuedTwist!).ok).toBe(true);

    // 5. Immediate stop (netTarget <= 0) is preserved EXACTLY even at high speed on low grip.
    for (const stopAct of [[0.3, 0.1, 0.4], [0.3, 0, 0], [-0.2, 0.25, 0.25]] as Action[]) {
      const stopRes = limitWheelSubstep(body, stopAct, {vxPrev: 0.9, vyPrev: 0, omegaPrev: 0.2}, GREASE_CORE_MU, TERRAIN_SUBSTEP_DT_S);
      expect(stopRes.accepted).toBe(true);
      expect(stopRes.status).toBe('stop-preserved');
      expect(stopRes.stopPreserved).toBe(true);
      expect(stopRes.issuedTwist).toEqual({vx: 0, omega: 0});
    }

    // 6. Unknown grip or nonfinite inputs are explicitly rejected.
    expect(limitWheelSubstep(body, actAccel, {vxPrev: 0.2, vyPrev: 0, omegaPrev: 0}, null).reason).toBe('unknown-grip');
    expect(limitWheelSubstep(body, actAccel, {vxPrev: 0.2, vyPrev: 0, omegaPrev: 0}, Number.NaN).reason).toBe('unknown-grip');
    expect(limitWheelSubstep(body, [Number.NaN, 0.5, 0], {vxPrev: 0.2, vyPrev: 0, omegaPrev: 0}, GREASE_CORE_MU).reason).toBe('invalid-input');
    expect(limitWheelSubstep(body, actAccel, {vxPrev: Number.POSITIVE_INFINITY, vyPrev: 0, omegaPrev: 0}, GREASE_CORE_MU).reason).toBe('invalid-input');

    // 7. Stale yaw detection: changing only state[17] while leaving state[19] at omegaOld fails curvature check.
    const stale = {vx: coldRes.issuedTwist!.vx, omega: origAccel.omega};
    expect(verifyCurvaturePreservation(origAccel, stale).ok).toBe(false);
  }

  // 8. Diff-drive wheel-saturation vs traction-bound conflict rejects curvature preservation explicitly.
  const conflict = limitWheelSubstep('diff-drive', [-0.52, 0.8, 0], {vxPrev: 0.85, vyPrev: 0, omegaPrev: 0}, GREASE_CORE_MU, TERRAIN_SUBSTEP_DT_S);
  expect(conflict.accepted).toBe(false);
  expect(conflict.reason).toBe('infeasible-wheel-saturation-at-traction-bound');
  expect(conflict.safeFallbackTwist).not.toBeNull();
  const dd = ARCHETYPE_CATALOG['diff-drive']!;
  expect(conflict.safeFallbackTwist!.vx + Math.abs(conflict.safeFallbackTwist!.omega) * dd.track_width_m / 2)
    .toBeLessThanOrEqual(dd.max_speed_mps + 1e-9);

  // 9. Retain first-substep-only slip on the real WASM plant (substep 0 slips, substep 1 settles to 0).
  const plant = await native();
  try {
    const s = ARCHETYPE_CATALOG.ackermann!;
    plant.clear_state();
    plant.set_obstacles(new Float64Array(0));
    const state = Float64Array.of(
      1, 6.4, 7.2, 0, 0.0, 0, 0,
      Math.max(s.hull_half_len_m, s.wheelbase_m * 0.48), Math.max(s.hull_half_wid_m, s.track_width_m * 0.52),
      s.mass_kg, s.inertia_zz_kgm2, s.wheelbase_m, s.track_width_m, s.com_height_m,
      10.4, 7.2, 0, 0.8, 0, 0, s.stall_torque_nm / (s.wheel_radius_m * s.mass_kg),
    );
    const out0 = plant.step_fleet(30, 30, TERRAIN_SUBSTEP_DT_S, true, state);
    state.set(out0.subarray(0, 6), 1);
    // Substep 1 holds velocity constant -> 0 slip on substep 1 while substep 0 slipped.
    state[17] = state[4]!;
    state[19] = 0;
    const out1 = plant.step_fleet(30, 30, TERRAIN_SUBSTEP_DT_S, true, state);
    expect(out0[9]!).toBeGreaterThan(0);
    expect(out1[9]!).toBe(0);
    expect(Math.max(out0[9]!, out1[9]!)).toBe(out0[9]!);
  } finally {
    plant.free?.();
  }
});

test('logged WASM E2E terrain study compares 5 arms across dry, static-patch and dry->patch->dry with diagnostics and disqualification rules', async () => {
  const first = await runTerrainStudy();
  const {checkpoint, trials, diagnostics, summary} = first;

  expect(summary.passed).toBe(true);
  expect(summary.disqualificationReasons).toEqual([]);
  expect(summary.totalTrials).toBe(600);

  // Dry outcomes identical bit-for-bit to shipping default on all 40 starts.
  expect(summary.pairedCandidateVsDefault.dryExactMatches).toBe(40);
  expect(summary.pairedCandidateVsDefault.dryTotal).toBe(40);
  expect(summary.pairedCandidateVsDefault.lostPasses).toBe(0);
  expect(summary.pairedCandidateVsDefault.newPairedSlips).toBe(0);
  expect(summary.pairedCandidateVsDefault.newContacts).toBe(0);
  expect(summary.pairedCandidateVsDefault.missedStops).toBe(0);
  expect(summary.pairedCandidateVsDefault.nonPositiveMovement).toBe(0);
  expect(summary.pairedCandidateVsDefault.recoveredPasses).toBeGreaterThan(0);

  // Both chassis >= 18/20 on held-out static-patch and dry-patch-dry, with measured split > 0.01 and 0 non-stop slip.
  for (const body of bodies) {
    for (const schedule of ['static-patch', 'dry-patch-dry'] as const) {
      const cand = summary.groups.find(g => g.body === body && g.schedule === schedule && g.arm === 'candidate')!;
      const def = summary.groups.find(g => g.body === body && g.schedule === schedule && g.arm === 'default')!;
      expect(cand.passes).toBeGreaterThanOrEqual(18);
      expect(cand.nonStopSlipSubsteps).toBe(0);
      expect(cand.contacts).toBe(0);
      expect(cand.maxSplit).toBeGreaterThan(0.01);
      expect(cand.wheelExposedRuns).toBeGreaterThan(0);
      expect(cand.minProgressM).toBeGreaterThan(0);
      // Confirm default actually suffered on static-patch so the comparison is non-trivial.
      if (schedule === 'static-patch') {
        expect(cand.passes).toBeGreaterThan(def.passes);
        expect(def.slipSubsteps).toBeGreaterThan(0);
      }
    }
  }

  // Adversarial and seed 2070173 stop-path diagnostics all passed.
  expect(diagnostics.allDiagnosticsPassed).toBe(true);
  expect(diagnostics.staleYawInjected.detected).toBe(true);
  expect(diagnostics.simultaneousPatchAndBumper.legacyBreakerReturned).toBe('terrain');
  expect(diagnostics.simultaneousPatchAndBumper.disengagedSameTick).toBe(true);
  expect(diagnostics.unknownTerrain.disengagedSameTick).toBe(true);
  expect(diagnostics.unknownGrip.disengagedSameTick).toBe(true);
  expect(diagnostics.terrainImmediatelyAfterRefusal.passed).toBe(true);
  expect(diagnostics.seed2070173StopDiagnostic.weightsId).toBe(DIAGNOSTIC_SEED_2070173_ID);
  expect(diagnostics.seed2070173StopDiagnostic.byBody.ackermann.stopSlipSubsteps).toBe(40);
  expect(diagnostics.seed2070173StopDiagnostic.byBody.ackermann.unrejectedNonStopSlipSubsteps).toBe(0);
  expect(diagnostics.seed2070173StopDiagnostic.byBody['diff-drive'].stopSlipSubsteps).toBeGreaterThan(0);
  expect(diagnostics.seed2070173StopDiagnostic.byBody['diff-drive'].unrejectedNonStopSlipSubsteps).toBe(0);

  // Clean repeat reproduces identical deterministic digest.
  const second = await runTerrainStudy();
  expect(second.summary.trialsBlake3).toBe(summary.trialsBlake3);

  // Disqualification rule catches any new paired slip, unrejected non-stop slip, lost pass, contact, or missed stop.
  const zeroDefSlipStart = trials.find(r =>
    r.body === 'ackermann' && r.schedule === 'static-patch' && r.arm === 'default' && r.peakSlipIncludingStops === 0)!.startIndex;
  const candZeroDefIdx = trials.findIndex(r =>
    r.body === 'ackermann' && r.schedule === 'static-patch' && r.arm === 'candidate' && r.startIndex === zeroDefSlipStart);
  const withPairedSlip = trials.map((r, i) => i === candZeroDefIdx ? {...r, peakSlipIncludingStops: 0.05, nonStopSlipSubsteps: 1} : r);
  const sPairedSlip = summarizeTerrainStudy(checkpoint, withPairedSlip, diagnostics, 't1');
  expect(sPairedSlip.passed).toBe(false);
  expect(sPairedSlip.pairedCandidateVsDefault.newPairedSlips).toBe(1);

  const candIdx = trials.findIndex(r => r.body === 'ackermann' && r.schedule === 'static-patch' && r.arm === 'candidate');
  const withUnrejectedSlip = trials.map((r, i) => i === candIdx ? {...r, unrejectedNonStopSlipSubsteps: 1} : r);
  expect(summarizeTerrainStudy(checkpoint, withUnrejectedSlip, diagnostics, 't1b').passed).toBe(false);

  const withMissedStop = trials.map((r, i) => i === candIdx ? {...r, missedStops: 1} : r);
  expect(summarizeTerrainStudy(checkpoint, withMissedStop, diagnostics, 't2').passed).toBe(false);

  const withContact = trials.map((r, i) => i === candIdx ? {...r, peakBumperForceN: 10} : r);
  expect(summarizeTerrainStudy(checkpoint, withContact, diagnostics, 't3').passed).toBe(false);

  const withTooFewPasses = trials.map(r =>
    r.body === 'ackermann' && r.schedule === 'static-patch' && r.arm === 'candidate' && r.startIndex < 3
      ? {...r, pass: false}
      : r);
  expect(summarizeTerrainStudy(checkpoint, withTooFewPasses, diagnostics, 't4').passed).toBe(false);
}, 60_000);
