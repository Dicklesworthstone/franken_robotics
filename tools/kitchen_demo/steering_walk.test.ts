import {expect, test} from 'bun:test';
import {WORLD_SUBSTEP_S} from '../../web/src/kitchen/world_fleet';
import {digest, forward, freeze, initial, learn, reload, tie, type Arm} from './steering_policy';
import {seeds} from './steering_results';
import {demonstrations, drive, native} from './steering_study';
import {bindings, elapsed, matched, schedule, sense, twist, verify, walk} from './steering_walk';

test('reflection intertwines the observation and curvature maps and preserves twist/wrench power', () => {
  const x = sense({station: [11, 12.5], yaw: .13, vxBody: .25});
  expect(x[0]).toBeLessThan(-.5);
  expect(sense({station: [11, 11.5], yaw: -.13, vxBody: .25})).toEqual([-x[0], x[1]]);
  for (const steer of [-.8, -.17, 0, .15, .52]) {
    const a = twist([steer, .8, .1]), b = twist([-steer, .8, .1]);
    const u = drive('ackermann', [steer, .8, .1]);
    expect(a.vx).toBeGreaterThan(0);
    expect(a.vx / .30 + Math.abs(a.omega)).toBeLessThanOrEqual(1 + 1e-15);
    expect(Math.abs(a.omega)).toBeLessThanOrEqual(.50);
    expect(a.omega / a.vx).toBeCloseTo(u.omega / u.vx, 14);
    expect(b.vx).toBe(a.vx);
    expect(b.omega).toBeCloseTo(-a.omega, 14);
    expect(13 * a.vx + 5 * a.omega).toBeCloseTo(13 * b.vx - 5 * b.omega, 14);
  }
  expect(twist([.2, .2, .4]).vx).toBe(0);
  expect(() => twist([0, NaN, 0])).toThrow('invalid');
});

test('30 Hz deadlines land on the 4 ms clock without cumulative drift', () => {
  const ticks = Array.from({length: 480}, (_, k) => (elapsed(k + 1) - elapsed(k)) / WORLD_SUBSTEP_S);
  expect(ticks.map(Math.round).filter(n => n === 8)).toHaveLength(320);
  expect(ticks.map(Math.round).filter(n => n === 9)).toHaveLength(160);
  expect(Math.max(...ticks.map((_, i) => Math.abs(i / 30 - elapsed(i))))).toBeLessThan(.002);
  expect(elapsed(480)).toBe(16);
});

test('pair four starts on both walkers at two checkpoints, separate all controls', () => {
  const id = (seed: number, steps: number, a: Arm) => [seed, steps, a === 'paired' ? 'raw' : a].join('/');
  const trials = seeds.flatMap(seed => schedule(id, String(seed)));
  expect(new Set(trials.map(t => JSON.stringify(t))).size).toBe(640);
  expect(trials.filter(t => t.arm === 'paired').every(t => t.raw === t.model)).toBeTrue();
  expect(trials.filter(t => t.body === 'g1').map(t => t.model)).toEqual(
    trials.filter(t => t.body === 'optimus').map(t => t.model));
  expect(schedule(id, 'controls')).toHaveLength(28);
  expect(() => schedule(id, '0')).toThrow('unknown');
});

test('walk real tug checkpoints, replay traces and fall back on the signed load or uneven floor immediately', async () => {
  const plant = await native(), b = await bindings(), seed = seeds[0]!;
  const w = initial(seed), tied = w.slice();
  tie(tied);
  try {
    for (const d of demonstrations(plant, seed)) {
      learn(w, d.samples, 'raw');
      learn(tied, d.samples, 'tied');
    }
  } finally {
    plant.free?.();
  }
  const rawHead = freeze(w), tiedHead = freeze(tied);
  const heads = new Map([rawHead, tiedHead].map(m => [m.id, reload(m.bytes, m.id)]));
  const controls = schedule((_s, _n, arm) => arm === 'tied' ? tiedHead.id : rawHead.id, 'controls');
  const loaded = controls.find(t => t.body === 'g1' && t.arm === 'tied' && t.condition === 'load')!;
  const wet = controls.find(t => t.body === 'optimus' && t.arm === 'paired' && t.condition === 'wet')!;
  const a = walk(b, loaded, heads, 64), c = walk(b, wet, heads, 64);
  expect(a.digest).toBe(walk(b, loaded, heads, 64).digest);
  expect(a.outcome).toMatchObject({calls: 64, firstFallback: 60, fallback: 4});
  expect(a.trace[59]!.action).toEqual(forward(tied, a.trace[59]!.input));
  expect(a.trace[60]!.action).toEqual(forward(w, a.trace[60]!.input));
  expect(a.trace[60]!.t0).toBeCloseTo(2.5, 9);
  expect(c.outcome).toMatchObject({calls: 64, firstFallback: 0, fallback: 64});
  expect(c.outcome.slip.minMu!).toBeCloseTo(.28, 6);
  for (const row of [a, c]) {
    expect(row.outcome.progress).toBeGreaterThan(.1);
    expect(row.outcome.workJ).toBeGreaterThan(0);
    expect(row.outcome.supportChanges).toBeGreaterThan(1);
    expect(row.outcome.slip.loadedS).toBeGreaterThan(0);
    expect(row.trace[0]!.before).toEqual(row.outcome.initial);
    expect(row.trace[1]!.before).toEqual(row.trace[0]!.after);
  }
  expect(matched([loaded, wet], [a, c], heads, 64)).toHaveLength(2);
  expect(() => matched([loaded, wet], [a], heads, 64)).toThrow('incomplete');
  expect(() => matched([loaded, wet], [a, a], heads, 64)).toThrow('unpaired');
  expect(() => verify({...c, digest: a.digest}, wet, heads, 64)).toThrow('changed');
  const {trial, outcome, trace} = a;
  trace[60]!.action = forward(tied, trace[60]!.input);
  const rehash = () => ({...a, digest: digest(JSON.stringify({trial, outcome, trace}))});
  expect(() => verify(rehash(), loaded, heads, 64)).toThrow('actuation');
  trace[1]!.t1 += .004;
  expect(() => verify(rehash(), loaded, heads, 64)).toThrow('unaligned');
}, 30000);
