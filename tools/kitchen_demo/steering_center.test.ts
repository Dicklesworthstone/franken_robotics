import {expect, test} from 'bun:test';
import {center, checkEdit, dispatch, hash, methods, panel, stages, trials, type Method} from './steering_center';
import {compare, earlyBenefit, worse} from './steering_center_study';
import {centreline, defect, forward, freeze, initial, learn, project, reload, tie, withSteeringBias} from './steering_policy';
import {seeds} from './steering_results';
import {controller, demonstrations, native} from './steering_study';
import {bindings, verify, walk} from './steering_walk';

test('subtract the signed centre residual at one speed, leaving every other tensor byte alone', () => {
  for (const sign of [-1, 1]) {
    const w = withSteeringBias(initial(7), 2 * sign), parent = freeze(w);
    for (const method of ['center30', 'center82'] as const) {
      const edit = center(parent, method), speed = method === 'center30' ? .30 : .82;
      expect(Math.sign(edit.bias)).toBe(sign);
      expect(edit.bias).toBe(forward(w, [0, speed])[0]);
      const v = checkEdit(parent, edit, method);
      expect(forward(v, [0, speed])[0]).toBeCloseTo(0, 14);
      const other = speed === .30 ? .82 : .30;
      expect(Math.abs(forward(v, [0, other])[0])).toBeGreaterThan(.001);
      const a = forward(v, [.3, other]), b = forward(v, [-.3, other]);
      expect(defect(a, b)).toBeGreaterThan(.001);
      expect(a.slice(1)).toEqual(forward(w, [.3, other]).slice(1));
      // Fixed F64 layout: hidden.bias[16], hidden.weight[16,2], output.bias[3], output.weight[3,16].
      expect([...v].flatMap((value, i) => Object.is(value, w[i]) ? [] : [i])).toEqual([48]);
      expect(freeze(w).bytes.equals(parent.bytes)).toBeTrue();
      expect(reload(edit.bytes, edit.id)).toEqual(v);
    }
  }
});

test('reject a stale parent, wrong speed or sign, altered header and a second, rehashed edit', () => {
  const parent = freeze(initial(11)), other = freeze(initial(23)), edited = center(parent, 'center30');
  const wrong = reload(edited.bytes, edited.id);
  wrong[49]! += .001;
  const bytes = Buffer.from(edited.bytes);
  bytes[12] = 0;
  for (const change of [{parent: other.id}, {bias: -edited.bias}, {speed: .82}, {bytes}, freeze(wrong),
    freeze(withSteeringBias(initial(11), edited.bias)), center(parent, 'center82')]) {
    expect(() => checkEdit(parent, {...edited, ...change}, 'center30')).toThrow();
  }
  expect(() => checkEdit(other, edited, 'center30')).toThrow();
  expect(() => center({...parent, bytes: other.bytes}, 'center30')).toThrow();
});

async function trained() {
  const seed = panel[0]!, plant = await native();
  const raw = initial(seed), aug = raw.slice(), tied = raw.slice();
  tie(tied);
  try {
    for (const clip of demonstrations(plant, seed).slice(0, 8)) {
      learn(raw, clip.samples, 'raw');
      learn(aug, clip.samples, 'augment');
      learn(tied, clip.samples, 'tied');
    }
  } finally { plant.free?.(); }
  const parent = freeze(aug);
  const edits = {center30: center(parent, 'center30'), center82: center(parent, 'center82')};
  const heads = new Map([parent, freeze(raw), freeze(tied), ...Object.values(edits)].map(m => [m.id, reload(m.bytes, m.id)]));
  const p = {seed, steps: 96, raw: freeze(raw).id, tied: freeze(tied).id, augment: parent.id, edits,
    passes: {augment: {ackermann: 0, 'diff-drive': 0}, tied: {ackermann: 0, 'diff-drive': 0}}};
  return {p, heads, aug, raw};
}

test('fresh disjoint cohorts, exact reflection of the augmented head and guarded raw backup', async () => {
  const {p, heads, aug, raw} = await trained();
  expect(panel).toEqual([16, 17, 18, 19, 20].flatMap(i => seeds.map(s => i * 10000 + s)));
  expect(new Set(panel).size).toBe(50);
  expect(stages).toEqual([96, 768]);
  const jobs = panel.flatMap(seed => stages.flatMap(steps => [...trials({...p, seed, steps})]));
  expect(jobs).toHaveLength(4800);
  expect(jobs.filter(j => j.trial.start >= 4)).toHaveLength(800);
  expect(jobs.every(j => j.trial.condition === 'dry' && j.trial.frame === 'support')).toBeTrue();
  expect(jobs.filter(j => j.trial.start >= 4).every(j => j.trial.seed < 170000)).toBeTrue();
  for (const method of methods) {
    const {arm, model} = dispatch(p, method);
    const ctx = centreline('ackermann'), actor = controller(heads.get(model)!, arm, ctx.body, raw);
    const a = actor.decide([.36, .3], ctx), b = actor.decide([-.36, .3], ctx);
    if (method === 'reflect') {
      expect(model).toBe(p.augment);
      expect(model).not.toBe(p.raw);
      const x = forward(aug, [.36, .3]), y = forward(aug, [-.36, .3]);
      expect(a).toEqual([(x[0] - y[0]) / 2, (x[1] + y[1]) / 2, (x[2] + y[2]) / 2]);
      expect(defect(a, b)).toBe(0);
    }
    expect(actor.counts().calls).toBe(method === 'reflect' ? 4 : 2);
    if (method === 'augment') continue;
    for (const loss of [{sensorY: .1}, {payloadY: .1}, {goalY: .1}, {calibration: 'old'},
      {terrain: 'patch' as const}, {contact: 'bumper' as const}]) {
      expect(actor.decide([.36, .3], {...ctx, ...loss})).toEqual(forward(raw, [.36, .3]));
    }
    expect(actor.counts().fallback).toBe(6);
  }
});

test('real support commands consume the edited or projected actions and drop to raw on the first invalid tick', async () => {
  const {p, heads, raw, aug} = await trained(), b = await bindings();
  for (const body of ['g1', 'optimus'] as const) {
    for (const method of ['center30', 'center82', 'reflect'] as const) {
      const {trial} = [...trials(p)].find(j => j.trial.body === body && j.method === method)!;
      const loaded = {...trial, condition: 'load' as const}, run = walk(b, loaded, heads, 64);
      verify(run, loaded, heads, 64);
      expect(run.outcome).toMatchObject({firstFallback: 60, fallback: 4, calls: method === 'reflect' ? 124 : 64});
      expect(run.outcome.workJ).toBeGreaterThan(0);
      expect(run.outcome.progress).toBeGreaterThan(0);
      expect(run.trace.some(t => t.issued?.mask)).toBeTrue();
      const before = run.trace[59]!, changed = run.trace[60]!;
      const expected = method === 'reflect' ? project(x => forward(aug, x), before.input)
        : forward(heads.get(trial.model!)!, before.input);
      expect(before.action).toEqual(expected);
      expect(changed.action).toEqual(forward(raw, changed.input));
      expect(changed.issued?.why).toBe('payload');
      changed.action = forward(aug, changed.input);
      const {outcome, trace} = run;
      expect(() => verify({...run, digest: hash({trial: loaded, outcome, trace})}, loaded, heads, 64)).toThrow('actuation');
      const wet = {...trial, condition: 'wet' as const}, bypass = walk(b, wet, heads, 8);
      verify(bypass, wet, heads, 8);
      expect(bypass.outcome).toMatchObject({firstFallback: 0, fallback: 8, calls: 8});
      expect(bypass.trace.every(t => t.issued?.why === 'terrain')).toBeTrue();
    }
  }
}, 30000);

test('bootstrap whole training seeds, reject unpaired starts and veto each new fault at the strict boundary', () => {
  const row = (seed: number, method: Method, start: number): Parameters<typeof worse>[0] => ({
    seed, method, start, steps: 96, model: 'test', raw: 'backup', body: 'g1', split: 'extra',
    pass: method !== 'augment' && seed < panel[5]!, progress: 3, error: .01, heading: 0, peak: .3, force: 0,
    calls: 480, fallback: 0, digest: 'test', motor: {fallen: false, qpFailures: 0, overloaded: 0, peakRatio: .6,
      jointOverS: 0, workJ: 5, slips: 0, slideM: 0, supportChanges: 10, transported: 480}});
  const data = panel.slice(0, 10).flatMap(seed => methods.flatMap(m => [0, 1, 2, 3].map(i => row(seed, m, i))));
  const result = compare(data, 'g1', 96, 'extra').results[1]!;
  expect(result.runs).toBe(40);
  expect(result.vsAugment.pass).toEqual({estimate: .5, low: .2, high: .8});
  expect(earlyBenefit([.21, .20], 0)).toBeFalse();
  expect(earlyBenefit([.21, .25], 0)).toBeTrue();
  expect(earlyBenefit([.21, .25], 1)).toBeFalse();
  expect(earlyBenefit([], 0)).toBeFalse();
  const first = data[0]!;
  for (const fault of [{fallen: true}, {qpFailures: 1}, {overloaded: 1}, {jointOverS: .004}, {slips: 1}]) {
    expect(worse({...first, motor: {...first.motor!, ...fault}}, first)).toBeTrue();
  }
  expect(() => compare(data.slice(1), 'g1', 96, 'extra')).toThrow('incomplete');
  expect(() => compare([first, ...data.slice(0, -1)], 'g1', 96, 'extra')).toThrow('incomplete');
});
