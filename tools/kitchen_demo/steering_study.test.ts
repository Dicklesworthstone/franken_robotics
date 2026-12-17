import {expect, test} from 'bun:test';
import {breaker, centreline, defect, forward, freeze, gradient, initial, learn, project, reload, tie, withSteeringBias,
  type Action, type Observation, type Sample} from './steering_policy';
import {arms, atBudget, attainment, bodies, clips, clipLength, interval, seeds, summarize, type Point} from './steering_results';
import {audit, controller, demonstrations, drive, heldOut, native, teacher, track, validateSplit} from './steering_study';

test('Reynolds averaging removes an even steering bias, leaves fixed points and preserves even outputs', () => {
  const biased = ([x]: Observation): Action => [x + .3, .5, .1];
  const equivariant = (x: Observation) => project(biased, x);
  for (const x of [-.2, 0, .2]) {
    const u = equivariant([x, 1]);
    expect(u[0]).toBeCloseTo(x, 15);
    expect(u.slice(1)).toEqual([.5, .1]);
    expect(project(equivariant, [x, 1])).toEqual(u);
  }
  expect(() => project(() => [Infinity, 0, 0], [0, 1])).toThrow('nonfinite');
  const w = withSteeringBias(initial(9), .3);
  const checked = audit(w, 'paired');
  expect(checked.projectedMax).toBeLessThan(1e-14);
  expect(checked.rawMax).toBeGreaterThan(.1);
  expect(checked).toMatchObject({pairs: 1000, raw_calls: 2000, projected_calls: 4000});
  expect(() => audit(w, 'raw')).toThrow('bypassed');
  // Even a constant-zero policy passes the defect test. Count real calls.
  expect(() => audit(w.fill(0), 'raw')).toThrow('bypassed');
});

test('use the signed action only in the matching observation and task context', () => {
  const c = centreline('ackermann'), x: Observation = [.3, .75], raw = initial(8), w = raw.slice();
  tie(w);
  const p = controller(raw, 'paired', c.body, raw), e = controller(w, 'tied', c.body, raw);
  const baseline = forward(raw, x);
  expect(p.decide(x, c)).not.toEqual(baseline);
  expect(p.counts()).toEqual({calls: 2, fallback: 0});
  const breaks = {stale: {calibration: 'old'}, sensor: {sensorY: .02}, payload: {payloadY: -.1},
    goal: {goalY: .005}, terrain: {terrain: 'patch'}, contact: {contact: 'bumper'}} as const;
  for (const [reason, change] of Object.entries(breaks)) {
    const ctx = {...c, ...change};
    expect(breaker(ctx, c.body)).toBe(reason);
    expect(p.decide(x, ctx)).toEqual(baseline);
    expect(e.decide(x, ctx)).toEqual(baseline);
  }
  expect(p.counts()).toEqual({calls: 8, fallback: 6});
  expect(e.counts()).toEqual({calls: 6, fallback: 6});
  expect(breaker(c, 'diff-drive')).toBe('stale');
  expect(breaker({...c, payloadY: NaN}, c.body)).toBe('payload');
  for (const feature of ['camera', 'rgb', 'latent', 'chiral']) {
    const ctx = {...c, channels: [feature, ...c.channels.slice(1)]};
    expect(() => p.decide(x, ctx)).toThrow('chiral-channel');
    expect(() => p.decide(x, {...ctx, signs: []})).toThrow('undeclared-channel');
  }
  for (const signs of [[1, -1, -1, 1, 1], [-1, 1, 1, -1, 1], [-2, 1, -1, 1, 1], [NaN, 1, -1, 1, 1]]) {
    expect(() => p.decide(x, {...c, signs})).toThrow();
  }
  expect(() => p.decide([0, NaN], c)).toThrow('invalid head');
});

test('backpropagate both views of the augmented objective including the symmetry loss', () => {
  const w = initial(317);
  const sample: Sample = {input: [.53, .82], label: [.31, .72, .07]};
  const norm = (a: Action, b: Action) => a.reduce((s, x, i) => s + (x - b[i]!) ** 2, 0);
  const reflect = ([s, t, b]: Action): Action => [-s, t, b];
  for (const augmented of [true, false]) {
    const grad = new Float64Array(w.length);
    gradient(w, sample, augmented, grad);
    function loss() {
      const a = forward(w, sample.input), gb = reflect(forward(w, [-.53, .82]));
      return augmented ? .25 * (norm(a, sample.label) + norm(gb, sample.label)) + .1 * norm(a, gb)
        : .5 * norm(a, sample.label);
    }
    for (let i = 0; i < w.length; i++) {
      const x = w[i]!, eps = 1e-6;
      w[i] = x + eps;
      const pos = loss();
      w[i] = x - eps;
      const neg = loss();
      w[i] = x;
      expect(Math.abs(grad[i]! - (pos - neg) / (2 * eps))).toBeLessThan(2e-9);
    }
  }
});

test('tied weights retain odd steering through learning, reload and the actuator maps', () => {
  const w = initial(57), x: Observation = [.7, .65];
  tie(w);
  const before = w.slice();
  tie(w);
  expect(w).toEqual(before);
  learn(w, [{input: x, label: teacher(x)}], 'tied');
  expect(w).not.toEqual(before);
  const {id, bytes} = freeze(w);
  const restored = reload(bytes, id);
  expect(restored).toEqual(w);
  const u = forward(restored, x), v = forward(restored, [-x[0], x[1]]);
  expect(defect(u, v)).toBeLessThan(1e-14);
  expect(Math.abs(u[0])).toBeGreaterThan(.05);
  for (const body of bodies) {
    const a = drive(body, u), b = drive(body, v);
    expect(a.vx).toBeCloseTo(b.vx, 13);
    expect(a.omega).toBeCloseTo(-b.omega, 13);
    expect(drive(body, [u[0], u[1], 1]).vx).toBe(0);
  }
  expect(() => reload(bytes, freeze(before).id)).toThrow('identity');
  const altered = Buffer.from(bytes);
  altered[altered.indexOf('output.bias')] = 88;
  expect(() => reload(altered, id)).toThrow('layout');
  expect(() => reload(bytes.subarray(0, -8), id)).toThrow('layout');
  bytes[bytes.length - 1]! ^= 1;
  expect(() => reload(bytes, id)).toThrow();
});

test('join by seed and budget, charge the confirmation, keep censored cases and reject split leakage', () => {
  const [y, a, v] = heldOut[0]!;
  expect(() => validateSplit([[-y, -a, v]], [heldOut[0]!])).toThrow('overlapping');
  expect(() => validateSplit([], [heldOut[0]!, heldOut[0]!])).toThrow('overlapping');
  const points: Point[] = seeds.flatMap(seed => arms.flatMap(arm => clips.map((n, i) => ({
    seed, arm, steps: n * clipLength, model: 'w:' + '0'.repeat(64),
    cpu_us: n * (arm === 'augment' ? 2 : 1),
    passes: {ackermann: [18, 17, 18, 20, 20, 20, 19][i]!, 'diff-drive': 17},
  }))));
  const prefix = points.slice(0, clips.length);
  expect(atBudget(prefix, .99)).toBeNull();
  expect(atBudget(prefix, 2)).toBe(prefix[1]!);
  expect(attainment(prefix, 'ackermann')).toBe(prefix[3]!);
  expect(attainment(prefix, 'diff-drive')).toBeNull();
  const summary = summarize(points.slice().reverse());
  expect(summary[0]!.tied_vs_augmented_cpu).toMatchObject({estimate: .5, high: .5});
  expect(summary[1]!.tied_vs_raw_steps).toBeNull();
  expect(summary[1]!.arm_results[0]!.censored).toBe(seeds.length);
  expect(summary[0]!.clears_learning_thresholds).toBeFalse();
  expect(interval([6, 12], [10, 20], true).high).toBeCloseTo(.6, 14);
  expect(() => summarize(points.slice(1))).toThrow('missing');
  expect(() => summarize([...points, points[1]!])).toThrow('duplicate');
  expect(() => summarize(points.map(p => p.arm === 'paired' ? {...p, model: 'w:' + '1'.repeat(64)} : p))).toThrow('unmatched');
});

test('native trajectories consume steering, detect slip and reject a perfectly equivariant standstill', async () => {
  const plant = await native();
  try {
    const collect = () => demonstrations(plant, 5).slice(0, 2).map(d => d.samples);
    expect(collect()).toEqual(collect());
    for (const body of bodies) {
      const a = track(plant, body, heldOut[0]!, teacher);
      const b = track(plant, body, heldOut[1]!, teacher);
      expect(a.pass && b.pass).toBeTrue();
      expect(a.error).toBeCloseTo(-b.error, 11);
      expect(a.heading).toBeCloseTo(-b.heading, 11);
      expect(a.progress).toBeCloseTo(b.progress, 11);
      const zero = track(plant, body, heldOut[0]!, () => [0, 0, 0]);
      expect(zero.pass).toBeFalse();
      expect(zero.progress).toBeLessThan(.1);
      const patch = track(plant, body, heldOut[0]!, teacher, true);
      expect(patch.split).toBeGreaterThan(.01);
      expect(patch.slip).toBeGreaterThan(0);
      const w = withSteeringBias(initial(13).fill(0), .3);
      const bias = (x: Observation): Action => [forward(w, x)[0], .8, 0];
      const drift = track(plant, body, [0, 0, 0], bias);
      const corrected = track(plant, body, [0, 0, 0], x => project(bias, x));
      expect(drift.pass).toBeFalse();
      expect(corrected.pass).toBeTrue();
      expect(Math.abs(drift.error - corrected.error)).toBeGreaterThan(.5);
    }
  } finally {
    plant.free?.();
  }
});
