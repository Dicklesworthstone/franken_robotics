/** Settled, single-gear measurements for a four-arc lateral displacement.
 * Only a forward-left observation enters the scalar search. The other
 * three signs are predictions to falsify on uninterrupted plant runs.
 */
import {
  defaultBracketConstraints, deriveBracketCurvature, vehicleGeometryFromArchetype,
  wrapAngleRad, type BracketPose2D, type BracketWheelbaseKind,
} from './bracket_shift';
import {ARCHETYPE_CATALOG} from './frankensim_physics';

export type ArcSide = 1 | -1;
export interface ArcScope {
  body: BracketWheelbaseKind;
  backend: 'ts' | 'wasm';
  version: string;
  controlHz: 30 | 60;
  substeps: 1 | 2 | 4;
  steeringCalibration: string;
  payloadKg: number;
  loadOffsetM: number;
  friction: number;
  allowReverse: boolean;
  curvatureMInv: number;
  speedLimitMps: number;
  dwellS: number;
  maxArcS: number;
}

export function dryArcScope(
  body: ArcScope['body'], backend: ArcScope['backend'], version: string,
  controlHz: ArcScope['controlHz'], substeps: ArcScope['substeps'],
): ArcScope {
  return {
    body, backend, version, controlHz, substeps,
    steeringCalibration: 'signed-yaw-v1', payloadKg: 0, loadOffsetM: 0,
    // The transient Ackermann rack uses actual speed. Leave headroom
    // below the planner's 0.52 rad limit while the chassis accelerates.
    friction: 0.78, allowReverse: true, curvatureMInv: body === 'ackermann' ? 0.6 : 1, speedLimitMps: 0.48,
    dwellS: 3.5, maxArcS: 6,
  };
}

/** A different actuator, physics build, clock or command envelope is a new
 * experiment. The current adapters measure only the unloaded dry bodies. */
export function arcScopeKey(s: ArcScope): string | null {
  if (!s || (s.body !== 'ackermann' && s.body !== 'diff-drive') ||
      typeof s.version !== 'string' || !s.version.trim() ||
      s.steeringCalibration !== 'signed-yaw-v1' || s.allowReverse !== true ||
      s.payloadKg !== 0 || s.loadOffsetM !== 0 || s.friction !== 0.78 ||
      ![30, 60].includes(s.controlHz) ||
      !(s.backend === 'ts' ? (s.substeps === 4 || s.substeps === 2 && s.controlHz === 60) :
        s.backend === 'wasm' && (s.substeps === 2 || s.substeps === 1 && s.controlHz === 60)) ||
      ![s.speedLimitMps, s.curvatureMInv, s.dwellS, s.maxArcS].every(Number.isFinite) ||
      !(s.speedLimitMps > 0 && s.speedLimitMps <= 0.48 && s.curvatureMInv > 0) ||
      s.dwellS < 1 || s.dwellS > 8 || s.maxArcS < 1.5 || s.maxArcS > 12 ||
      !Number.isInteger(s.dwellS * s.controlHz) || !Number.isInteger(s.maxArcS * s.controlHz)) return null;
  const vehicle = vehicleGeometryFromArchetype(s.body);
  const limits = defaultBracketConstraints(s.body, 1 / s.controlHz);
  const allowed = deriveBracketCurvature(vehicle, limits);
  if (!allowed.ok || s.curvatureMInv > allowed.envelope.kappaMaxMInv ||
      s.speedLimitMps * (1 + s.curvatureMInv * vehicle.trackWidthM / 2) > vehicle.maxWheelSpeedMps ||
      s.speedLimitMps * s.curvatureMInv > vehicle.maxYawRateRps ||
      s.speedLimitMps * Math.PI / 1.5 > limits.maxAccelMps2) return null;
  const spec = ARCHETYPE_CATALOG[s.body]!;
  return JSON.stringify([s.body, s.backend, s.version, s.controlHz, s.substeps,
    s.steeringCalibration, s.payloadKg, s.loadOffsetM, s.friction, s.allowReverse,
    s.curvatureMInv, s.speedLimitMps, s.dwellS, s.maxArcS,
    vehicle, spec.mass_kg, spec.inertia_zz_kgm2, spec.com_height_m, spec.stall_torque_nm,
    spec.no_load_rad_s, spec.gear_ratio, spec.motionClass]);
}

/** Express the measured endpoint in the initial body frame. */
export function relativeArc(start: BracketPose2D, end: BracketPose2D): BracketPose2D {
  const c = Math.cos(start.yawRad), s = Math.sin(start.yawRad);
  const dx = end.x - start.x, dy = end.y - start.y;
  return {x: c * dx + s * dy, y: c * dy - s * dx, yawRad: wrapAngleRad(end.yawRad - start.yawRad)};
}

export function predictedArcs(p: BracketPose2D, side: ArcSide): BracketPose2D[] {
  const x = p.x, y = side * p.y, a = side * p.yawRad;
  return [{x, y, yawRad: a}, {x, y: -y, yawRad: -a}, {x: -x, y, yawRad: -a}, {x: -x, y: -y, yawRad: a}];
}

/** Each pair has zero net rotation. Summing the two translated pairs
 * cancels their longitudinal components and doubles x sin(a) + y (1-cos(a)). */
export function predictedShift(p: BracketPose2D): number {
  return 2 * (Math.sin(p.yawRad) * p.x + 2 * Math.sin(p.yawRad / 2) ** 2 * p.y);
}

export interface ArcCommand {
  readonly phase: number; // even = dwell, odd = motion
  readonly vx: number;
  readonly omega: number;
}
export interface ArcSetting {peakMps: number; arcS: number}

/** sin² midpoint samples integrate to half the duration for any integer
 * count above one. The launch and the four stops are charged to the route. */
export function arcCommands(
  s: ArcScope, setting: ArcSetting, side: ArcSide, forwardOnly = false,
): readonly ArcCommand[] {
  const n = s.controlHz * setting.arcS;
  if (!arcScopeKey(s) || (side !== 1 && side !== -1) || !Number.isInteger(n) ||
      setting.arcS < 1.5 || setting.arcS > s.maxArcS ||
      !(setting.peakMps >= 0 && setting.peakMps <= s.speedLimitMps) || !Number.isFinite(setting.peakMps)) {
    throw new Error('invalid arc command envelope');
  }
  const commands: ArcCommand[] = [];
  const dwell = (phase: number) => {
    const stop = Object.freeze({phase, vx: 0, omega: 0});
    for (let i = 0; i < s.dwellS * s.controlHz; i++) commands.push(stop);
  };
  dwell(0);
  for (let j = 0; j < (forwardOnly ? 1 : 4); j++) {
    const k = (j % 2 === 0 ? side : -side) * s.curvatureMInv;
    for (let i = 0; i < n; i++) {
      const vx = (j < 2 ? 1 : -1) * setting.peakMps * Math.sin(Math.PI * (i + 0.5) / n) ** 2;
      commands.push(Object.freeze({phase: 2 * j + 1, vx, omega: k * vx}));
    }
    dwell(2 * j + 2);
  }
  return Object.freeze(commands);
}

export interface ArcState extends BracketPose2D {
  vx: number; vy: number; omega: number;
  /** The WASM body-twist backend has no steering rack. */
  steer: number | null;
  pitch: number; roll: number; heave: number;
  pitchRate: number; rollRate: number; heaveRate: number;
}
export interface ArcReadback {
  scopeKey: string;
  controlHz: number;
  integrationHz: number;
  ticks: number;
  peakSlip: number;
  contacts: number;
  minMu: number;
  peakSteer: number | null;
  peakSlew: number | null;
  /** One after each dwell, starting with the launch. */
  stops: ArcState[];
  /** Absolute state at every physics substep of a verification run. */
  path?: readonly ArcState[];
}
export type MeasureArcs = (commands: readonly ArcCommand[], setting: Readonly<ArcSetting>) => ArcReadback;

export function settledArc(state: ArcState, backend: ArcScope['backend']): boolean {
  return !!state && [state.x, state.y, state.yawRad].every(Number.isFinite) &&
    Math.hypot(state.vx, state.vy, state.omega) < 1e-8 &&
    [state.vx, state.vy, state.omega, state.pitch, state.roll, state.heave,
      state.pitchRate, state.rollRate, state.heaveRate].every(v => Number.isFinite(v) && Math.abs(v) < 1e-8) &&
    (backend === 'ts' ? state.steer !== null && Number.isFinite(state.steer) && Math.abs(state.steer) < 1e-8 : state.steer === null);
}

function observe(
  scope: ArcScope, runner: MeasureArcs, commands: readonly ArcCommand[], setting: ArcSetting, segments: number,
): ArcReadback {
  const key = arcScopeKey(scope);
  const record = runner(commands, Object.freeze({peakMps: setting.peakMps, arcS: setting.arcS}));
  if (!key || !record || key !== record.scopeKey || key !== arcScopeKey(scope) ||
      record.controlHz !== scope.controlHz || record.integrationHz !== scope.controlHz * scope.substeps ||
      record.ticks !== commands.length || record.contacts !== 0 || record.peakSlip !== 0 ||
      !Number.isFinite(record.minMu) || Math.abs(record.minMu - scope.friction) > 1e-10 ||
      (scope.backend === 'ts' ?
        !(record.peakSteer !== null && record.peakSteer >= 0 && record.peakSteer <= 0.52 &&
          record.peakSlew !== null && record.peakSlew >= 0 && record.peakSlew <= 2.2 + 1e-10) :
        record.peakSteer !== null || record.peakSlew !== null) ||
      !Array.isArray(record.stops) || record.stops.length !== segments + 1 ||
      !Array.from(record.stops).every(p => settledArc(p, scope.backend))) {
    throw new Error('missing, stale, slipping, obstructed or unsettled arc');
  }
  return record;
}

export interface ArcFit extends ArcSetting {
  predictedM: number;
  measured: BracketPose2D;
  bracketM: readonly [number, number];
}

/** Evaluate both endpoints anew at every duration, even the last one.
 * A measurement at another duration cannot be a candidate for this fit. */
export function fitForwardArc(scope: ArcScope, magnitudeM: number, run: MeasureArcs): ArcFit {
  if (!arcScopeKey(scope) || !Number.isFinite(magnitudeM) || magnitudeM < 0.005 || magnitudeM > 0.32) {
    throw new Error('invalid arc scope or displacement');
  }
  for (let arcS = 1.5; ; arcS = Math.min(scope.maxArcS, arcS * 2)) {
    const probe = (peakMps: number) => {
      const cmd = arcCommands(scope, {peakMps, arcS}, 1, true);
      const [a, b] = observe(scope, run, cmd, {peakMps, arcS}, 1).stops;
      const measured = relativeArc(a!, b!);
      const predictedM = predictedShift(measured);
      if (!Number.isFinite(predictedM) || (peakMps === 0
        ? Math.hypot(measured.x, measured.y, measured.yawRad) > 1e-9
        : !(measured.x > 0 && measured.yawRad > 0 && predictedM > 0))) {
        throw new Error('nonrestoring forward-left response');
      }
      return {peakMps, arcS, measured, predictedM};
    };
    let low = probe(0), high = probe(scope.speedLimitMps);
    if (high.predictedM >= magnitudeM && low.predictedM <= magnitudeM) {
      const bracketM = [low.predictedM, high.predictedM] as const;
      // Check both sides of the bracket before narrowing the observed interval.
      const points = [low, ...[0.25, 0.5, 0.75].map(t => probe(t * scope.speedLimitMps)), high];
      for (let i = 1; i < points.length; i++) {
        const l = points[i - 1]!, r = points[i]!;
        if (l.predictedM >= r.predictedM) throw new Error('nonmonotone forward response');
        if (l.predictedM <= magnitudeM && r.predictedM >= magnitudeM) [low, high] = [l, r];
      }
      for (let i = 0; i < 16 && Math.min(magnitudeM - low.predictedM, high.predictedM - magnitudeM) > 2e-5; i++) {
        const mid = probe((low.peakMps + high.peakMps) / 2);
        if (mid.predictedM < low.predictedM || mid.predictedM > high.predictedM) {
          throw new Error('nonmonotone forward response');
        }
        if (mid.predictedM <= magnitudeM) low = mid;
        else high = mid;
      }
      const best = magnitudeM - low.predictedM <= high.predictedM - magnitudeM ? low : high;
      if (Math.abs(best.predictedM - magnitudeM) > 0.0002) throw new Error('measured bracket did not converge');
      return {...best, bracketM};
    }
    if (arcS === scope.maxArcS) throw new Error('unbracketed forward response');
  }
}

function within(actual: BracketPose2D, predicted: BracketPose2D): boolean {
  return Math.hypot(actual.x - predicted.x, actual.y - predicted.y) <= 0.001 &&
    Math.abs(wrapAngleRad(actual.yawRad - predicted.yawRad)) <= 0.001;
}

/** The fit has already finished. A failed sign or leg can only revoke
 * the setting. It cannot change its amplitude or duration. */
export function checkArcSequence(stops: readonly BracketPose2D[], forward: BracketPose2D,
  displacementM: number): boolean {
  if (stops.length !== 5 || !displacementM) return false;
  const expected = predictedArcs(forward, displacementM > 0 ? 1 : -1);
  return expected.every((p, i) => within(relativeArc(stops[i]!, stops[i + 1]!), p)) &&
    within(relativeArc(stops[0]!, stops[4]!), {x: 0, y: displacementM, yawRad: 0});
}

export interface CalibratedArc {
  readonly key: string;
  readonly magnitudeM: number;
  readonly fit: Readonly<ArcFit>;
  readonly probeCount: number;
  readonly probeTicks: number;
  readonly verificationTicks: number;
  readonly durationS: number;
  readonly positive: readonly ArcCommand[];
  readonly negative: readonly ArcCommand[];
  /** Absent for endpoint-only measurements, which cannot authorize a route. */
  readonly paths: Readonly<Partial<Record<ArcSide, readonly Readonly<ArcState>[]>>>;
}

/** One entry per controller. Revocation also invalidates outstanding
 * playback handles, including when a previous configuration returns. */
export class ArcCalibration {
  #ready: CalibratedArc | undefined;

  clear() { this.#ready = undefined; }

  current(scope: ArcScope, magnitudeM: number): CalibratedArc | undefined {
    if (this.#ready && (this.#ready.key !== arcScopeKey(scope) || this.#ready.magnitudeM !== magnitudeM)) this.clear();
    return this.#ready;
  }

  measure(scope: ArcScope, magnitudeM: number, run: MeasureArcs): CalibratedArc {
    this.clear();
    const key = arcScopeKey(scope);
    if (!key) throw new Error('invalid arc scope');
    const frozen = Object.freeze({...scope});
    let probeCount = 0, probeTicks = 0;
    const fit = fitForwardArc(frozen, magnitudeM, (commands, setting) => {
      probeCount++;
      probeTicks += commands.length;
      return run(commands, setting);
    });
    const positive = arcCommands(frozen, fit, 1);
    const negative = arcCommands(frozen, fit, -1);
    const paths: Partial<Record<ArcSide, readonly Readonly<ArcState>[]>> = {};
    for (const commands of [positive, negative]) {
      const side = commands === positive ? 1 : -1;
      const {stops, path} = observe(frozen, run, commands, fit, 4);
      if (!checkArcSequence(stops, fit.measured, side * magnitudeM)) {
        throw new Error('signed arc prediction failed');
      }
      if (path) {
        if (path.length !== commands.length * frozen.substeps) throw new Error('incomplete substep path');
        let stop = 0;
        paths[side] = Object.freeze(Array.from(path, (p, i) => {
          const tick = Math.floor(i / frozen.substeps);
          if (!p || ![p.x, p.y, p.yawRad, p.vx, p.vy, p.omega, p.roll, p.pitch, p.heave,
            p.pitchRate, p.rollRate, p.heaveRate].every(Number.isFinite) ||
              (frozen.backend === 'ts' ? p.steer === null || !Number.isFinite(p.steer) : p.steer !== null)) {
            throw new Error('nonfinite substep');
          }
          if ((i + 1) % frozen.substeps === 0 && commands[tick]!.phase % 2 === 0 &&
              commands[tick + 1]?.phase !== commands[tick]!.phase &&
              (!settledArc(p, frozen.backend) || !within(p, stops[stop++]!))) {
            throw new Error('substep path disagrees with settled measurement');
          }
          return Object.freeze({...p, ...relativeArc(stops[0]!, p)});
        }));
      }
    }
    if (key !== arcScopeKey(scope)) throw new Error('arc scope changed during calibration');
    Object.freeze(fit.measured);
    Object.freeze(fit.bracketM);
    this.#ready = Object.freeze({
      key, magnitudeM, fit: Object.freeze(fit), probeCount, probeTicks,
      verificationTicks: positive.length + negative.length, durationS: positive.length / frozen.controlHz,
      positive, negative, paths: Object.freeze(paths),
    });
    return this.#ready;
  }

  /** A failed tick issues zero desired twist through the same plant. No
   * stale phase resumes after contact, slip or a change of calibration. */
  playback(scope: ArcScope, displacementM: number) {
    const selected = this.current(scope, Math.abs(displacementM));
    if (!selected) throw new Error('missing or stale arc calibration');
    const commands = displacementM > 0 ? selected.positive : selected.negative;
    let i = 0, aborted = false;
    return {
      next: (current: ArcScope, slip: number, contact: boolean): ArcCommand => {
        if (!aborted && i < commands.length) {
          if (this.#ready !== selected || arcScopeKey(current) !== selected.key ||
              contact !== false || slip !== 0) {
            if (this.#ready === selected) this.clear();
            aborted = true;
          } else return commands[i++]!;
        }
        return {phase: -1, vx: 0, omega: 0};
      },
      aborted: () => aborted,
      complete: () => i === commands.length && !aborted,
    };
  }
}
