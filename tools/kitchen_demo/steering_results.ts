/** Paired, fixed-horizon kitchen comparison. Never estimate an attainment
 * ratio from just the lucky seeds. All times are cumulative CPU microseconds. */
import {rng, type Arm, type Body} from './steering_policy';

export const seeds = [11, 23, 47, 71, 101, 127, 149, 173, 211, 251];
export const clips = [1, 2, 4, 8, 16, 32, 64];
export const arms: Arm[] = ['raw', 'augment', 'tied', 'paired'];
export const bodies: Body[] = ['ackermann', 'diff-drive'];
export const clipLength = 12, tests = 20, target = .9, ticks = 150;

export interface Point {
  seed: number;
  arm: Arm;
  steps: number;
  model: string;
  cpu_us: number;
  passes: Record<Body, number>;
}

export function atBudget(rows: Point[], cpu: number): Point | null {
  if (!Number.isFinite(cpu) || cpu < 0) throw new Error('invalid CPU budget');
  return rows.findLast(p => p.cpu_us <= cpu) ?? null;
}

export function attainment(rows: Point[], body: Body): Point | null {
  return rows.find((p, i) => i > 0 && p.passes[body] >= tests * target &&
    rows[i - 1]!.passes[body] >= tests * target) ?? null;
}

function mean(xs: number[]) {
  return xs.reduce((sum, x) => sum + x, 0) / xs.length;
}

// The resampling unit is a training seed with all its matched starts and
// trajectories. Descriptive percentile intervals, no multiple testing claim.
export function interval(xs: number[], ys: number[], ratio = false) {
  if (!xs.length || xs.length !== ys.length || !xs.every(Number.isFinite) ||
      !ys.every(y => Number.isFinite(y) && (!ratio || y > 0))) throw new Error('unpaired measurement');
  const stat = (a: number, b: number) => ratio ? a / b : a - b;
  const random = rng(49157);
  const values = Array.from({length: 4096}, () => {
    let x = 0, y = 0;
    for (let i = 0; i < xs.length; i++) {
      const j = Math.floor(random() * xs.length);
      x += xs[j]!;
      y += ys[j]!;
    }
    return stat(x / xs.length, y / ys.length);
  }).sort((a, b) => a - b);
  return {estimate: stat(mean(xs), mean(ys)), low: values[102]!, high: values[3993]!};
}

export function summarize(points: Point[]) {
  const rows = new Map<string, Point>();
  const key = (seed: number, arm: Arm, steps: number) => [seed, arm, steps].join('/');
  for (const p of points) {
    const k = key(p.seed, p.arm, p.steps);
    if (rows.has(k) || !seeds.includes(p.seed) || !arms.includes(p.arm) || !clips.includes(p.steps / clipLength) ||
      !(p.cpu_us > 0 && Number.isFinite(p.cpu_us)) || !/^w:[0-9a-f]{64}$/.test(p.model) ||
      !bodies.every(b => Number.isInteger(p.passes[b]) && p.passes[b] >= 0 && p.passes[b] <= tests)) {
      throw new Error('invalid or duplicate point ' + k);
    }
    rows.set(k, p);
  }
  const curves = seeds.map(seed => {
    const curve = (arm: Arm) => {
      let prev = 0;
      return clips.map(n => {
        const k = key(seed, arm, n * clipLength), p = rows.get(k);
        if (!p || p.cpu_us <= prev) throw new Error('missing or misordered point ' + k);
        prev = p.cpu_us;
        if (arm === 'paired' && p.model !== rows.get(key(seed, 'raw', p.steps))?.model) {
          throw new Error('unmatched paired checkpoint ' + k);
        }
        return p;
      });
    };
    return {raw: curve('raw'), augment: curve('augment'), tied: curve('tied'), paired: curve('paired')};
  });
  const budgets = curves.map(c => Math.min(...arms.map(a => c[a].at(-1)!.cpu_us)));
  return bodies.map(body => {
    const times = (a: Arm) => curves.map(c => attainment(c[a], body));
    const final = (a: Arm) => curves.map(c => c[a].at(-1)!.passes[body] / tests);
    const matched = (a: Arm) => curves.map((c, i) => atBudget(c[a], budgets[i]!));
    const ratio = (a: Arm, b: Arm, field: 'steps' | 'cpu_us') => {
      const left = times(a), right = times(b);
      return left.includes(null) || right.includes(null) ? null :
        interval(left.map(p => p![field]), right.map(p => p![field]), true);
    };
    const equalCost = (a: Arm) => matched(a).map(p => p ? p.passes[body] / tests : null);
    const delta = (a: Arm, b: Arm) => {
      const x = equalCost(a), y = equalCost(b);
      return x.includes(null) || y.includes(null) ? null : interval(x as number[], y as number[]);
    };
    const samples = ratio('tied', 'raw', 'steps'), compute = ratio('tied', 'augment', 'cpu_us');
    const vsRaw = interval(final('tied'), final('raw'));
    return {body, budgets_us: budgets,
      arm_results: arms.map(arm => ({
        arm, steps_to_target: times(arm).map(p => p?.steps ?? null),
        cpu_to_target_us: times(arm).map(p => p?.cpu_us ?? null),
        censored: times(arm).filter(p => !p).length,
        mean_return_by_clip_count: clips.map((_, i) => mean(curves.map(c => c[arm][i]!.passes[body] / tests))),
        final_return: mean(final(arm)), equal_cpu_return: equalCost(arm),
        equal_cpu_steps: matched(arm).map(p => p?.steps ?? null),
        equal_cpu_used_us: matched(arm).map(p => p?.cpu_us ?? null),
        equal_cpu_vs_raw: delta(arm, 'raw'), final_vs_raw: interval(final(arm), final('raw')),
      })),
      tied_vs_raw_steps: samples, tied_vs_augmented_cpu: compute, tied_vs_augmented_equal_cpu: delta('tied', 'augment'),
      clears_learning_thresholds: samples !== null && compute !== null && samples.high <= .7 &&
        compute.high < 1 && vsRaw.estimate >= 0,
    };
  });
}
