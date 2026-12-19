/** bun tools/kitchen_demo/arc_response_study.ts run OUT
 *  bun tools/kitchen_demo/arc_response_study.ts replay OUT EXPECTED_BLAKE3
 * Each observation starts a fresh plant. Each four-arc run retains all
 * dynamics across stops. The native body-twist plant has no steering rack.
 */
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {
  ArcCalibration, arcCommands, arcScopeKey, checkArcSequence, dryArcScope, predictedShift,
  relativeArc, settledArc, type ArcCommand, type ArcReadback, type ArcScope, type ArcSide,
  type ArcSetting, type ArcState, type CalibratedArc,
} from '../../web/src/kitchen/arc_response';
import {
  compileBracketShift, defaultBracketConstraints, deriveBracketCurvature, vehicleGeometryFromArchetype,
  type BracketPose2D,
} from '../../web/src/kitchen/bracket_shift';
import {ARCHETYPE_CATALOG, stepRobotMechanics} from '../../web/src/kitchen/frankensim_physics';
import {integrateCayleyBounded, quatFromRpy, type Se3Pose} from '../../web/src/kitchen/lie_fleet';
import {
  BRACKET_BODIES, BRACKET_HEADINGS_RAD, BRACKET_MAGNITUDES_M, BRACKET_SIGNS, createDryEmptyWasmPlant,
} from './bracket_shift_study';
import {digest} from './steering_policy';

type Plant = Awaited<ReturnType<typeof createDryEmptyWasmPlant>>;
type Clock = readonly [ArcScope['backend'], ArcScope['controlHz'], ArcScope['substeps']];
export const ARC_CLOCKS: readonly Clock[] = [
  ['ts', 60, 2], ['ts', 30, 4], ['ts', 60, 4],
  ['wasm', 60, 1], ['wasm', 30, 2], ['wasm', 60, 2],
];
const versions = {
  ts: digest(Buffer.concat(['frankensim_physics', 'lie_fleet'].map(file =>
    readFileSync(new URL('../../web/src/kitchen/' + file + '.ts', import.meta.url))))),
  wasm: digest(readFileSync(new URL('../../web/static/kitchen/pkg/frob_kitchen_wasm_bg.wasm', import.meta.url))),
};
export function studyScope(body: ArcScope['body'], [backend, hz, sub]: Clock): ArcScope {
  return dryArcScope(body, backend, versions[backend], hz, sub);
}

const cpu = () => {
  const t = process.cpuUsage();
  return t.user + t.system;
};

/** Callback is also used for sweeping the hull at the actual plant cadence. */
export function measureArcRun(
  plant: Plant, scope: ArcScope, commands: readonly ArcCommand[], heading = 0,
  sample?: (pose: Readonly<ArcState>, controlTick: number, substep: number) => void,
) {
  const scopeKey = arcScopeKey(scope);
  if (!scopeKey || scope.version !== versions[scope.backend] || !commands.length || !Number.isFinite(heading)) {
    throw new Error('unknown arc measurement scope');
  }
  const t0 = cpu(), {body, controlHz, substeps} = scope;
  const ts = scope.backend === 'ts';
  const spec = ARCHETYPE_CATALOG[body]!;
  const vehicle = vehicleGeometryFromArchetype(body);
  const dt = 1 / (controlHz * substeps);
  const {hullHalfLengthM: hl, hullHalfWidthM: hw} = vehicle;
  const start = {x: 15, y: 15, yawRad: heading};
  let pose: Se3Pose = {q: quatFromRpy(0, 0, heading), t: [15, 15, 0]};
  const state: ArcState = {
    ...start, vx: 0, vy: 0, omega: 0, steer: ts ? 0 : null,
    roll: 0, pitch: 0, heave: 0, rollRate: 0, pitchRate: 0, heaveRate: 0,
  };
  const z = Float64Array.of(1, 15, 15, heading, 0, 0, 0, hl, hw, spec.mass_kg, spec.inertia_zz_kgm2,
    spec.wheelbase_m, spec.track_width_m, spec.com_height_m, 15, 15, heading, 0, 0, 0,
    spec.stall_torque_nm / (spec.wheel_radius_m * spec.mass_kg));
  if (!ts) {
    plant.clear_state();
    plant.set_obstacles(new Float64Array(0));
  }
  let peakSlip = 0, contacts = 0, peakSlew = 0, peakSteer = 0, peakTorque = 0, peakYawTorque = 0;
  let wheelLeftM = 0, wheelRightM = 0, workJ = 0, maxLongitudinalM = 0;
  let saturatedSteps = 0, minMu = Infinity, peakSpeed = 0, peakOmega = 0;
  const bounds = {minX: Infinity, minY: Infinity, maxX: -Infinity, maxY: -Infinity};
  const stops: ArcState[] = [], boundaries: ArcState[] = [];
  const trace = new Float64Array(commands.length * substeps * 12);
  let offset = 0;
  for (let i = 0; i < commands.length; i++) {
    const cmd = commands[i]!;
    if (![cmd.vx, cmd.omega].every(Number.isFinite)) throw new Error('nonfinite command');
    for (let step = 0; step < substeps; step++) {
      let slip: number, force: number;
      if (ts) {
        const m = stepRobotMechanics({
          spec, dt_s: dt, yaw_rad: state.yawRad, vx_body_mps: state.vx, vy_body_mps: state.vy,
          omega_z_rps: state.omega, pitch_rad: state.pitch, pitch_rate_rps: state.pitchRate,
          roll_rad: state.roll, roll_rate_rps: state.rollRate, steer_rad: state.steer!,
          cmd_vx_mps: cmd.vx, cmd_vy_mps: 0, cmd_omega_rps: cmd.omega,
          contact_fx_world_n: 0, contact_fy_world_n: 0, mu_floor: scope.friction,
        });
        state.vx = m.next_vx_body_mps;
        state.vy = m.next_vy_body_mps;
        state.omega = m.next_omega_z_rps;
        const cay = integrateCayleyBounded(pose, {linear: [state.vx, state.vy, 0], angular: [0, 0, state.omega]}, dt);
        if (!cay.admitted) throw new Error('outside the Cayley integration domain');
        pose = cay.next;
        const [qx, qy, qz, qw] = pose.q;
        state.x = pose.t[0];
        state.y = pose.t[1];
        state.yawRad = Math.atan2(2 * (qw * qz + qx * qy), 1 - 2 * (qy * qy + qz * qz));
        state.pitch = m.next_pitch_rad;
        state.pitchRate = m.next_pitch_rate_rps;
        state.roll = m.next_roll_rad;
        state.rollRate = m.next_roll_rate_rps;
        const slew = Math.abs(m.next_steer_rad - state.steer!) / dt;
        peakSlew = Math.max(peakSlew, slew);
        state.steer = m.next_steer_rad;
        peakSteer = Math.max(peakSteer, Math.abs(state.steer));
        let saturated = slew >= 2.2 - 1e-10 || Math.abs(state.steer) >= 0.58 - 1e-10;
        for (const [index, motor] of m.actuators.entries()) {
          const torque = Math.abs(motor.torque_nm);
          peakTorque = Math.max(peakTorque, torque);
          const droop = Math.max(0.15, 1 - Math.abs(motor.omega_rps) / spec.no_load_rad_s);
          if (index < 2 && torque >= spec.stall_torque_nm * droop - 1e-10) saturated = true;
        }
        if (saturated) saturatedSteps++;
        slip = m.contact.slip_ratio;
        minMu = Math.min(minMu, m.contact.mu_floor);
        force = m.contact.bumper_force_n;
        if (force > 0 || Math.max(Math.abs(state.x - 15), Math.abs(state.y - 15)) + Math.hypot(hl, hw) >= 15) contacts++;
        wheelLeftM += Math.abs(m.left_wheel_delta_rad) * spec.wheel_radius_m;
        wheelRightM += Math.abs(m.right_wheel_delta_rad) * spec.wheel_radius_m;
        workJ += m.mechanical_power_w * dt;
      } else {
        z[17] = cmd.vx;
        z[19] = cmd.omega;
        const out = plant.step_fleet(30, 30, dt, false, z);
        const drive = plant.last_drive_effort();
        if (out.length !== 30 || drive.length !== 5) throw new Error('wrong fleet readback layout');
        z.set(out.subarray(0, 6), 1);
        [state.x, state.y, state.yawRad, state.vx, state.vy, state.omega] =
          [out[0]!, out[1]!, out[2]!, out[3]!, out[4]!, out[5]!];
        // Semi-implicit suspension integrator stores q_next = q + dt*v_next.
        // A clipped displacement cannot be used to recover the hidden velocity.
        if (Math.abs(out[6]!) >= 0.045 || Math.max(Math.abs(out[7]!), Math.abs(out[8]!)) >= 0.14) {
          throw new Error('clipped suspension state');
        }
        state.heaveRate = (out[6]! - state.heave) / dt;
        state.pitchRate = (out[7]! - state.pitch) / dt;
        state.rollRate = (out[8]! - state.roll) / dt;
        state.heave = out[6]!;
        state.pitch = out[7]!;
        state.roll = out[8]!;
        slip = out[9]!;
        minMu = Math.min(minMu, out[10]!);
        force = out[21]!;
        contacts += Math.max(out[20]!, Number(force > 0));
        peakYawTorque = Math.max(peakYawTorque, Math.abs(drive[2]!));
        if (Math.abs(drive[2]!) >= drive[4]! - 1e-10 || Math.hypot(drive[0]!, drive[1]!) >= drive[3]! - 1e-10) saturatedSteps++;
        wheelLeftM += Math.abs(state.vx - spec.track_width_m * state.omega / 2) * dt;
        wheelRightM += Math.abs(state.vx + spec.track_width_m * state.omega / 2) * dt;
        workJ += Math.abs(out[27]!) * dt;
      }
      const local = relativeArc(start, state);
      const c = Math.abs(Math.cos(local.yawRad)), s = Math.abs(Math.sin(local.yawRad));
      const dx = hl * c + hw * s, dy = hl * s + hw * c;
      bounds.minX = Math.min(bounds.minX, local.x - dx);
      bounds.minY = Math.min(bounds.minY, local.y - dy);
      bounds.maxX = Math.max(bounds.maxX, local.x + dx);
      bounds.maxY = Math.max(bounds.maxY, local.y + dy);
      maxLongitudinalM = Math.max(maxLongitudinalM, Math.abs(local.x));
      peakSlip = Math.max(peakSlip, slip);
      peakSpeed = Math.max(peakSpeed, Math.hypot(state.vx, state.vy));
      peakOmega = Math.max(peakOmega, Math.abs(state.omega));
      trace.set([cmd.vx, cmd.omega, state.x, state.y, state.yawRad, state.vx, state.vy, state.omega,
        state.pitch, state.roll, slip, force], offset);
      offset += 12;
      sample?.(state, i, step);
    }
    if (commands[i + 1]?.phase !== cmd.phase) {
      boundaries.push({...state});
      if (cmd.phase % 2 === 0) stops.push({...state});
    }
  }
  const cpuUs = cpu() - t0;
  if (!trace.every(Number.isFinite) || ![peakSlew, peakSteer, peakTorque, peakYawTorque, wheelLeftM,
    wheelRightM, workJ, contacts, minMu].every(Number.isFinite)) throw new Error('nonfinite plant observation');
  return {
    scopeKey, ticks: commands.length, controlHz, integrationHz: substeps * controlHz, seconds: commands.length / controlHz,
    stops, boundaries, delta: relativeArc(start, state), peakSlip, contacts, minMu, bounds, maxLongitudinalM,
    wheelLeftM, wheelRightM, workJ, peakSpeed, peakOmega, saturatedSteps,
    peakSteer: ts ? peakSteer : null, peakSlew: ts ? peakSlew : null,
    peakMotorTorqueNm: ts ? peakTorque : null, peakDriveYawNm: ts ? null : peakYawTorque,
    traceBlake3: digest(new Uint8Array(trace.buffer)), cpuUs,
  } satisfies ArcReadback & Record<string, unknown>;
}

type Reading = ReturnType<typeof measureArcRun>;
export interface Probe {
  kind: 'forward-left' | 'verify-positive' | 'verify-negative';
  setting: Readonly<ArcSetting>;
  responseM: number;
  reading: Reading;
}

/** Keep the complete probe stream available to callers even on refusal.
 * Held-out steering runs use their own reset, with all four legs in sequence. */
export function measureSignedShift(plant: Plant, scope: ArcScope, magnitudeM: number, probes: Probe[]) {
  const calibration = new ArcCalibration();
  const fitted = calibration.measure(scope, magnitudeM, (commands, setting) => {
    const path: ArcState[] = [];
    const verify = commands.at(-1)?.phase === 8;
    const reading = measureArcRun(plant, scope, commands, 0.421, verify ? p => path.push({...p}) : undefined);
    const kind = reading.stops.length === 2 ? 'forward-left' :
      commands.find(c => c.omega !== 0)!.omega > 0 ? 'verify-positive' : 'verify-negative';
    probes.push({kind, setting, responseM: predictedShift(relativeArc(reading.stops[0]!, reading.stops[1]!)), reading});
    return verify ? {...reading, path} : reading;
  });
  return {calibration, fitted};
}

function originalCommands(scope: ArcScope, displacementM: number): readonly ArcCommand[] {
  const vehicle = vehicleGeometryFromArchetype(scope.body);
  const constraints = defaultBracketConstraints(scope.body, 1 / scope.controlHz);
  const limit = deriveBracketCurvature(vehicle, constraints);
  if (!limit.ok) throw new Error(limit.reason);
  const plan = compileBracketShift({
    vehicle, constraints, startPose: {x: 15, y: 15, yawRad: 0}, allowReverse: true,
    displacementM, curvatureMInv: limit.envelope.kappaMaxMInv,
  });
  if (!plan.ok) throw new Error(plan.detail);
  return plan.plan.samples.map(c => ({phase: c.segmentIndex, vx: c.vxMps, omega: c.omegaRps}));
}

export function matchedGeometric(scope: ArcScope, fitted: CalibratedArc, side: ArcSide) {
  const k = scope.curvatureMInv;
  const length = 2 * Math.asin(Math.sqrt(k * fitted.magnitudeM / 8)) / k;
  return arcCommands(scope, {arcS: fitted.fit.arcS, peakMps: 2 * length / fitted.fit.arcS}, side);
}

const arms = ['original', 'geometric', 'forward-sized', 'wrong-reverse', 'short-dwell', 'long-dwell', 'cross-clock'] as const;
type Arm = typeof arms[number];

function comparison(
  scope: ArcScope, fitted: CalibratedArc, side: ArcSide, arm: Arm,
): [ArcScope, readonly ArcCommand[]] {
  const selected = side > 0 ? fitted.positive : fitted.negative;
  switch (arm) {
    case 'original': return [scope, originalCommands(scope, side * fitted.magnitudeM)];
    case 'geometric': return [scope, matchedGeometric(scope, fitted, side)];
    case 'forward-sized': return [scope, selected];
    case 'wrong-reverse': return [scope, selected.map(c => c.vx < 0 ? {...c, omega: -c.omega} : c)];
    case 'short-dwell':
    case 'long-dwell': {
      const changed = {...scope, dwellS: arm === 'long-dwell' ? 4.5 : 1.5};
      return [changed, arcCommands(changed, fitted.fit, side)];
    }
    case 'cross-clock': {
      // Deliberately reuse the *setting* at another command clock for
      // stress testing only. Never issue a permit for a foreign clock.
      const alternate = studyScope(scope.body, scope.backend === 'ts'
        ? scope.controlHz === 30 ? ['ts', 60, 4] : ['ts', 30, 4]
        : scope.controlHz === 30 ? ['wasm', 60, 2] : ['wasm', 30, 2]);
      return [alternate, arcCommands(alternate, fitted.fit, side)];
    }
  }
}

export function evaluateArc(reading: Reading, scope: ArcScope, displacementM: number, forward: BracketPose2D) {
  const {x, y, yawRad} = reading.delta;
  const residualM = Math.hypot(x, y - displacementM);
  const headingError = Math.abs(yawRad);
  const final = reading.stops.at(-1)!;
  const terminalTwist = Math.hypot(final.vx, final.vy, final.omega);
  const signsAgree = checkArcSequence(reading.stops, forward, displacementM);
  const settled = reading.stops.length === 5 && reading.stops.every(p => settledArc(p, scope.backend));
  const geometryPass = residualM <= 0.001 && headingError <= 0.001 && terminalTwist < 1e-8 &&
    displacementM * y > 0 && reading.contacts === 0 && reading.peakSlip === 0;
  const insideRack = (reading.peakSteer ?? 0) <= 0.52 && (reading.peakSlew ?? 0) <= 2.2 + 1e-10;
  return {residualM, headingError, terminalTwist, signsAgree, settled, insideRack, geometryPass,
    pass: geometryPass && settled && signsAgree && insideRack};
}

/** Fixed denominators across the two bodies and signed launches. Always
 * write the observations before deciding eligibility or reporting a mismatch. */
export async function runArcStudy(outDir: string, expected?: string) {
  mkdirSync(outDir, {recursive: true});
  const path = join(outDir, 'observations.jsonl');
  const hashes: string[] = [];
  const record = (value: unknown) => {
    const line = JSON.stringify(value);
    hashes.push(digest(JSON.stringify(value, (key, v) => key === 'cpuUs' ? undefined : v)));
    writeFileSync(path, line + '\n', {flag: hashes.length === 1 ? 'wx' : 'a'});
  };
  const plant = await createDryEmptyWasmPlant();
  const groups = [];
  let probeCount = 0, probeTicks = 0, verificationTicks = 0, calibrationCpuUs = 0;
  try {
    for (const clock of ARC_CLOCKS) {
      const rows = arms.map(arm => ({arm, total: 0, geometryPass: 0, settled: 0, pass: 0, contacts: 0, slips: 0,
        maxResidualM: 0, maxYawRad: 0, maxTwist: 0, maxExcursionM: 0, maxSeconds: 0, cpuUs: 0}));
      for (const body of BRACKET_BODIES) for (const magnitudeM of BRACKET_MAGNITUDES_M) {
        const scope = studyScope(body, clock);
        const probes: Probe[] = [];
        let fitted: CalibratedArc;
        const started = cpu();
        try {
          fitted = measureSignedShift(plant, scope, magnitudeM, probes).fitted;
        } catch (error) {
          record({scope, magnitudeM, probes, refusal: String(error)});
          throw error;
        }
        const cpuUs = cpu() - started;
        probeCount += fitted.probeCount;
        probeTicks += fitted.probeTicks;
        verificationTicks += fitted.verificationTicks;
        calibrationCpuUs += cpuUs;
        record({scope, magnitudeM, fit: fitted.fit, probes, probeCount: fitted.probeCount,
          probeTicks: fitted.probeTicks, verificationTicks: fitted.verificationTicks, cpuUs});
        for (const side of BRACKET_SIGNS) for (const row of rows) {
          const [actualScope, commands] = comparison(scope, fitted, side, row.arm);
          for (const heading of BRACKET_HEADINGS_RAD) {
            const reading = measureArcRun(plant, actualScope, commands, heading);
            const result = evaluateArc(reading, actualScope, side * magnitudeM, fitted.fit.measured);
            record({body, clock, arm: row.arm, heading, displacementM: side * magnitudeM, reading, result});
            row.total++;
            row.geometryPass += Number(result.geometryPass);
            row.settled += Number(result.settled);
            row.pass += Number(result.pass);
            row.contacts += reading.contacts;
            row.slips += Number(reading.peakSlip > 0);
            row.maxResidualM = Math.max(row.maxResidualM, result.residualM);
            row.maxYawRad = Math.max(row.maxYawRad, result.headingError);
            row.maxTwist = Math.max(row.maxTwist, result.terminalTwist);
            row.maxExcursionM = Math.max(row.maxExcursionM, reading.maxLongitudinalM);
            row.maxSeconds = Math.max(row.maxSeconds, reading.seconds);
            row.cpuUs += reading.cpuUs;
          }
        }
      }
      const sized = rows.find(r => r.arm === 'forward-sized')!;
      const passed = rows.every(r => r.total === 128) && sized.pass === 128 &&
        rows.find(r => r.arm === 'wrong-reverse')!.geometryPass === 0 &&
        rows.find(r => r.arm === 'long-dwell')!.pass === 128;
      groups.push({clock, rows, passed});
      console.log(JSON.stringify({clock, passed, sized}));
    }
  } finally {
    plant.free?.();
  }
  const blake3 = digest(hashes.join('\n'));
  const passed = groups.every(g => g.passed) && (expected === undefined || expected === blake3);
  const result = {versions, groups, probeCount, probeTicks, verificationTicks, calibrationCpuUs,
    observations: hashes.length, blake3, expected, passed};
  writeFileSync(join(outDir, 'summary.json'), JSON.stringify(result, null, 2) + '\n', {flag: 'wx'});
  return result;
}

if (import.meta.main) {
  const [mode, out, expected] = process.argv.slice(2);
  if (!out || !(mode === 'run' || mode === 'replay' && expected)) throw new Error('run OUT or replay OUT EXPECTED_BLAKE3');
  const summary = await runArcStudy(out, expected);
  const {passed, blake3, observations, probeCount, probeTicks, verificationTicks, calibrationCpuUs} = summary;
  console.log(JSON.stringify({passed, blake3, observations, probeCount, probeTicks, verificationTicks, calibrationCpuUs}));
  if (!passed) process.exitCode = 1;
}
