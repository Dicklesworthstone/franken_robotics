import {expect, test} from 'bun:test';
import {
  ArcCalibration, arcCommands, arcScopeKey, fitForwardArc, predictedArcs, predictedShift, relativeArc,
  type ArcReadback, type ArcScope, type ArcState, type MeasureArcs,
} from '../../web/src/kitchen/arc_response';
import {type BracketPose2D} from '../../web/src/kitchen/bracket_shift';
import {BRACKET_BODIES, createDryEmptyWasmPlant} from './bracket_shift_study';
import {
  ARC_CLOCKS, evaluateArc, matchedGeometric, measureArcRun, measureSignedShift, studyScope, type Probe,
} from './arc_response_study';

// Independent scalar SE(2) product, with no use of commanded radius or arc length.
function compose(a: BracketPose2D, b: BracketPose2D): BracketPose2D {
  return {
    x: a.x + b.x * Math.cos(a.yawRad) - b.y * Math.sin(a.yawRad),
    y: a.y + b.x * Math.sin(a.yawRad) + b.y * Math.cos(a.yawRad),
    yawRad: a.yawRad + b.yawRad,
  };
}
const origin = {x: 0, y: 0, yawRad: 0};
const scope = studyScope('ackermann', ['ts', 60, 2]);

test('the four measured signs compose to the predicted shift even for asymmetric arcs and zero yaw', () => {
  const launch = {x: 1, y: 3, yawRad: 3.11};
  for (const yawRad of [0, 1e-13, -0.3, 0.7, 1.2]) for (const side of [1, -1] as const) {
    const p = {x: 0.83, y: -0.17, yawRad};
    const legs = predictedArcs(p, side);
    const actual = relativeArc(launch, legs.reduce(compose, launch));
    expect(actual.x).toBeCloseTo(0, 13);
    expect(actual.y).toBeCloseTo(side * predictedShift(p), 13);
    expect(actual.yawRad).toBeCloseTo(0, 13);
    if (yawRad === 0) expect(predictedShift(p)).toBe(0);
    if (yawRad === 0.7) {
      // A reverse leg is not generally the inverse of this forward displacement.
      const inversePair = compose(legs[0]!, legs[2]!);
      expect(Math.hypot(inversePair.x, inversePair.y)).toBeGreaterThan(0.1);
    }
  }
});

// Analytic response for unit-level search counterexamples. The end-to-end
// tests below run both real plants and do not use this law.
const rest = (p: BracketPose2D): ArcState => ({
  ...p, vx: 0, vy: 0, omega: 0, steer: 0, pitch: 0, roll: 0, heave: 0, pitchRate: 0, rollRate: 0, heaveRate: 0,
});
function analytic(s: ArcScope, response: (speed: number, duration: number) => number): MeasureArcs {
  return (commands, {peakMps, arcS}) => {
    const yawRad = peakMps > 0 ? 0.2 : 0;
    const x = yawRad ? response(peakMps, arcS) / (2 * Math.sin(yawRad)) : 0;
    const forward = {x, y: 0, yawRad};
    const stops = [rest(origin)];
    const side = commands.find(c => c.vx !== 0)?.omega ?? 0;
    const legs = commands.at(-1)!.phase === 2 ? [forward] : predictedArcs(forward, side < 0 ? -1 : 1);
    for (const p of legs) stops.push(rest(compose(stops.at(-1)!, p)));
    return {scopeKey: arcScopeKey(s)!, ticks: commands.length, stops, controlHz: s.controlHz,
      integrationHz: s.controlHz * s.substeps, peakSlip: 0, contacts: 0, minMu: 0.78, peakSteer: 0, peakSlew: 0};
  };
}

test('a bracket includes both measured endpoints at maximum duration and never borrows a nearer failed probe', () => {
  const s = {...scope, maxArcS: 3.25};
  const measured: number[][] = [];
  const probe = analytic(s, (v, t) => t < 3.25 ? v / 0.48 * 0.079999999 : v * 0.3);
  const fit = fitForwardArc(s, 0.08, (commands, setting) => {
    expect(commands.every(c => c.vx >= 0 && c.omega >= 0 && c.phase <= 2)).toBe(true);
    measured.push([setting.arcS, setting.peakMps]);
    return probe(commands, setting);
  });
  expect(measured.slice(0, 6)).toEqual([[1.5, 0], [1.5, 0.48], [3, 0], [3, 0.48], [3.25, 0], [3.25, 0.48]]);
  expect(fit.arcS).toBe(3.25);
  expect(measured).toContainEqual([3.25, fit.peakMps]);
  expect(fit.predictedM).toBeCloseTo(0.08, 4);
  expect(() => fitForwardArc(s, 0.08, analytic(s, v => v * 0.1))).toThrow('unbracketed');
  expect(() => fitForwardArc(s, 0.08, analytic(s, v => v === 0.24 ? 0.01 : v))).toThrow('nonmonotone');
  expect(() => fitForwardArc(s, 0.08, analytic(s, v => v < 0.3 ? 0.02 : 0.14))).toThrow('nonmonotone');
  expect(() => fitForwardArc(s, 0.08, analytic(s, v => v < 0.3 ? v / 10 : v / 2))).toThrow('converge');
  expect(() => fitForwardArc(s, 0.08, analytic(s, v => -v))).toThrow('nonrestoring');
});

test('a missing observation, bad clock, wet tire or unrelaxed joint revokes calibration', () => {
  const ok = analytic(scope, v => v);
  const edit: Array<(r: ArcReadback) => void> = [
    r => { r.stops.pop(); }, r => { r.ticks--; }, r => { r.integrationHz++; },
    r => { r.controlHz--; }, r => { r.scopeKey += 'old'; }, r => { r.peakSlip = 1e-12; },
    r => { r.contacts = 1; }, r => { r.minMu = 0.14; }, r => { r.peakSteer = 0.521; },
    r => { r.peakSlew = 2.21; }, r => { r.stops[1]!.vx = 1e-8; }, r => { r.stops[1]!.y = NaN; },
    r => { r.stops[1]!.pitchRate = 1e-5; }, r => { r.stops[1]!.steer = 0.01; },
    r => { r.stops[1]!.roll = 1e-6; }, r => { r.stops[1]!.heaveRate = 1e-7; },
  ];
  for (const mutate of edit) {
    expect(() => fitForwardArc(scope, 0.08, (c, p) => {
      const r = ok(c, p);
      mutate(r);
      return r;
    })).toThrow('arc');
  }
  for (const invalid of [{payloadKg: 3}, {loadOffsetM: 0.1}, {allowReverse: false}, {friction: 0.14},
    {maxArcS: Infinity}, {dwellS: 0}, {speedLimitMps: NaN}, {curvatureMInv: 10},
    {controlHz: 30 as const, substeps: 2 as const}]) {
    expect(arcScopeKey({...scope, ...invalid})).toBeNull();
  }
});

test('held-out failures cannot tune or partially activate a fit, and rollback never revives it', () => {
  const cache = new ArcCalibration();
  const run = analytic(scope, v => v);
  const first = cache.measure(scope, 0.08, run);
  expect(first.verificationTicks).toBe(2 * first.positive.length);
  expect(Object.isFrozen(first.positive[100])).toBe(true);
  const held = cache.playback(scope, 0.08);
  const chosen: number[] = [];
  expect(() => cache.measure(scope, 0.08, (c, p) => {
    const reading = run(c, p);
    if (reading.stops.length === 5) {
      chosen.push(p.peakMps);
      // Corrupt the first reverse leg alone. The final pose still looks ideal.
      if (chosen.length === 2) reading.stops[3]!.x += 0.01;
    }
    return reading;
  })).toThrow('signed arc prediction');
  expect(chosen).toEqual([first.fit.peakMps, first.fit.peakMps]);
  expect(cache.current(scope, 0.08)).toBeUndefined();
  expect(() => cache.playback(scope, -0.08)).toThrow('missing');
  cache.measure(scope, 0.08, run);
  expect(held.next(scope, 0, false)).toEqual({phase: -1, vx: 0, omega: 0});
  expect(held.aborted()).toBe(true);
  expect(cache.current(scope, 0.08)).toBeDefined();
  for (const change of [{version: 'new'}, {steeringCalibration: 'new'}, {allowReverse: false},
    {substeps: 4 as const}, {speedLimitMps: 0.47}, {payloadKg: 1}, {loadOffsetM: 0.1}, {friction: 0.2},
    {curvatureMInv: 0.58}, {body: 'diff-drive' as const}, {backend: 'wasm' as const}]) {
    cache.measure(scope, 0.08, run);
    expect(cache.current({...scope, ...change}, 0.08)).toBeUndefined();
    expect(cache.current(scope, 0.08)).toBeUndefined();
  }
  for (const fault of ['slip', 'contact', 'stale'] as const) {
    const fitted = cache.measure(scope, 0.08, run);
    const player = cache.playback(scope, -0.08);
    const motion = fitted.negative.findIndex(c => c.vx > 0);
    for (let i = 0; i <= motion; i++) expect(player.next(scope, 0, false)).toEqual(fitted.negative[i]!);
    const stop = player.next(fault === 'stale' ? {...scope, version: 'obsolete'} : scope,
      fault === 'slip' ? 0.01 : 0, fault === 'contact');
    expect(stop).toEqual({phase: -1, vx: 0, omega: 0});
    expect(player.next(scope, 0, false)).toEqual(stop);
    expect(player.complete()).toBe(false);
    expect(player.aborted()).toBe(true);
    expect(cache.current(scope, 0.08)).toBeUndefined();
  }
});

test('both real plants preserve signed forward-only fits, every measured boundary and the original drive clock', async () => {
  const plant = await createDryEmptyWasmPlant();
  try {
    for (const clock of ARC_CLOCKS) for (const body of BRACKET_BODIES) {
      const s = studyScope(body, clock);
      const probes: Probe[] = [];
      const {fitted, calibration} = measureSignedShift(plant, s, 0.06, probes);
      expect(fitted.durationS).toBeLessThan(30);
      expect(fitted.probeCount).toBe(probes.length - 2);
      expect(probes.slice(0, -2).every(p => p.kind === 'forward-left')).toBe(true);
      expect(probes.slice(-2).map(p => p.kind)).toEqual(['verify-positive', 'verify-negative']);
      expect(fitted.probeTicks).toBe(probes.slice(0, -2).reduce((n, p) => n + p.reading.ticks, 0));
      expect(probes.slice(0, -2).some(p => p.setting.peakMps === fitted.fit.peakMps &&
        p.setting.arcS === fitted.fit.arcS && p.responseM === fitted.fit.predictedM)).toBe(true);
      for (const side of [1, -1] as const) {
        const player = calibration.playback(s, side * 0.06);
        const commands = fitted.positive.map(() => player.next(s, 0, false));
        expect(player.complete()).toBe(true);
        expect(player.aborted()).toBe(false);
        const measured = measureArcRun(plant, s, commands, -3.1);
        expect(measured.boundaries).toHaveLength(9);
        expect(measured.stops).toHaveLength(5);
        expect(measured.integrationHz).toBe(s.controlHz * s.substeps);
        expect(measured.contacts).toBe(0);
        expect(measured.peakSlip).toBe(0);
        expect(measured.wheelLeftM).toBeGreaterThan(0.06);
        expect(measured.wheelRightM).toBeGreaterThan(0.06);
        expect(evaluateArc(measured, s, side * 0.06, fitted.fit.measured).pass).toBe(true);
        const geometric = matchedGeometric(s, fitted, side);
        expect(geometric.map(c => c.phase)).toEqual(commands.map(c => c.phase));
        expect(geometric.every(c => Math.abs(c.vx) <= s.speedLimitMps)).toBe(true);
        const wrong = commands.map(c => c.vx < 0 ? {...c, omega: -c.omega} : c);
        const mutant = measureArcRun(plant, s, wrong, -3.1);
        expect(evaluateArc(mutant, s, side * 0.06, fitted.fit.measured).geometryPass).toBe(false);
        const longer = {...s, dwellS: 4.5};
        const patient = measureArcRun(plant, longer, arcCommands(longer, fitted.fit, side), -3.1);
        expect(evaluateArc(patient, longer, side * 0.06, fitted.fit.measured).pass).toBe(true);
      }
    }
  } finally {
    plant.free?.();
  }
}, 60_000);
