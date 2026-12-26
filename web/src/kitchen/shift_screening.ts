/**
 * Screening and spread of meal-shift outputs over the factor brackets (`shift_factors.ts`): Morris elementary-effects
 * trajectories and effects, screening shares, percentile bands and when a band is shown as a range, the labour
 * multiple that flips the break-even's sign, and the exact sign test of the crew difference. Pure arithmetic.
 */

import { FACTOR_KINDS, factorKind, resolveFactors, shiftTiming, type FactorFile } from "./shift_factors";
import { binomialCdf } from "./shift_stats";

/* ---------- Morris elementary-effects screening ---------- */

export interface MorrisFactor {
  id: string;
  low: number;
  high: number;
  /** A discrete factor's values; a whole-number factor rounds within its bracket. */
  values?: readonly number[];
  integer?: boolean;
}

export interface MorrisDesign {
  levels: number;
  /** The step in the unit cube: levels / (2 (levels - 1)). */
  delta: number;
  /** r trajectories of k + 1 points each, in unit coordinates, and which factor each step moved. */
  trajectories: { points: number[][]; moved: number[] }[];
}

/**
 * Morris's (1991) one-step-at-a-time trajectories in the unit cube on a `levels`-level grid: each starts at a grid
 * point from which every factor can move by delta, and moves each factor once, in a shuffled order, up by delta if it
 * can, else down. `uniform(t, key)` supplies the draws (a keyed stream: the design repeats from its seed).
 */
export function morrisDesign(k: number, r: number, levels: number, uniform: (trajectory: number, key: string) => number): MorrisDesign {
  if (!(Number.isInteger(k) && k >= 1 && Number.isInteger(r) && r >= 1 && Number.isInteger(levels) && levels >= 2 && levels % 2 === 0)) {
    throw new RangeError("Morris needs k >= 1 factors, r >= 1 trajectories and an even number of levels");
  }
  const delta = levels / (2 * (levels - 1));
  const trajectories = Array.from({ length: r }, (_, t) => {
    // Any grid level is a start: a factor that cannot step up by delta steps down, and stays on the grid.
    let x = Array.from({ length: k }, (_, i) => Math.min(levels - 1, Math.floor(uniform(t, `start:${i}`) * levels)) / (levels - 1));
    const order = Array.from({ length: k }, (_, i) => i);
    for (let i = k - 1; i > 0; i--) {
      const j = Math.floor(uniform(t, `order:${i}`) * (i + 1));
      [order[i], order[j]] = [order[j]!, order[i]!];
    }
    const points = [x.slice()];
    for (const i of order) {
      x = x.slice();
      x[i] = x[i]! + delta <= 1 + 1e-12 ? x[i]! + delta : x[i]! - delta;
      points.push(x);
    }
    return { points, moved: order };
  });
  return { levels, delta, trajectories };
}

/** A factor's value at a unit coordinate: linear in its bracket, rounded for whole-number factors, nearest for discrete. */
export function factorAt(f: MorrisFactor, u: number): number {
  const c = Math.max(0, Math.min(1, u));
  if (f.values) return f.values[Math.round(c * (f.values.length - 1))]!;
  // Clamped: rounding in low + c (high - low) must not step outside the bracket the runner validates against.
  const v = Math.min(f.high, Math.max(f.low, f.low + c * (f.high - f.low)));
  return f.integer ? Math.round(v) : v;
}

// A grid move from 0 to 2/3 takes the 30/32 Hz clock across its *whole*
// bracket. Use the signed change the runner received, including rounding.
function bracketStep(f: MorrisFactor, from: number, to: number): number {
  if (f.high === f.low) return 0;
  return (factorAt(f, to) - factorAt(f, from)) / (f.high - f.low);
}

export interface MorrisEffects {
  id: string;
  /** Mean, mean absolute (Campolongo's mu*) and standard deviation of the elementary effects per full bracket. */
  mu: number;
  muStar: number;
  sigma: number;
  /** Elementary effects counted (a step whose discrete value did not change gives none). */
  n: number;
}

/**
 * For each trajectory step divide the output change by the fraction of the bracket actually traversed.
 * `ys[t][j]` is the output at point j of trajectory t. Failed runs drop the effects they touch.
 */
export function morrisEffects(design: MorrisDesign, factors: readonly MorrisFactor[], ys: readonly (readonly (number | null)[])[]): MorrisEffects[] {
  const effects = factors.map(() => [] as number[]);
  design.trajectories.forEach((tr, t) => {
    tr.moved.forEach((i, step) => {
      const a = ys[t]?.[step], b = ys[t]?.[step + 1];
      const f = factors[i]!, from = tr.points[step]![i]!, to = tr.points[step + 1]![i]!;
      if (a == null || b == null || !Number.isFinite(a) || !Number.isFinite(b)) return;
      const dx = bracketStep(f, from, to);
      if (dx !== 0) effects[i]!.push((b - a) / dx);
    });
  });
  return factors.map((f, i) => {
    const e = effects[i]!, n = e.length;
    const mu = n ? e.reduce((s, x) => s + x, 0) / n : Number.NaN;
    const muStar = n ? e.reduce((s, x) => s + Math.abs(x), 0) / n : Number.NaN;
    const sigma = n > 1 ? Math.sqrt(e.reduce((s, x) => s + (x - mu) ** 2, 0) / (n - 1)) : Number.NaN;
    return { id: f.id, mu, muStar, sigma, n };
  });
}

/** Each factor's screening share of an output: mu*² normalised over the factors (a ranking, not a Sobol index). */
export function screeningShares(effects: readonly MorrisEffects[]): Record<string, number> {
  // A missing effect leaves the denominator unknown for every factor.
  // Preserve measured zero effects, including a fully observed constant output.
  const total = effects.reduce((s, e) => s + e.muStar ** 2, 0);
  return Object.fromEntries(effects.map(e => [e.id, total === 0 ? 0 : e.muStar ** 2 / total]));
}

/** Decompose the empirical variance of the planned runs, weighting each point equally.
 * Within a path, y[j] = y[0] + sum of the steps before j. Each factor gets the
 * covariance of y with its own step (zero before the move, delta-y thereafter).
 * These signed contributions sum to the within-path variance. Different path
 * means cannot be assigned to individual steps. This is conditional on the
 * sampled paths and their order, not a population sensitivity index. */
export function morrisVariance(design: MorrisDesign, factors: readonly MorrisFactor[],
  ys: readonly (readonly (number | null)[])[]) {
  const sums = factors.map(() => 0);
  let n = 0, within = 0, between = 0, mean = 0;
  const origin = ys[0]?.[0] ?? 0;
  for (const [t, { moved, points }] of design.trajectories.entries()) {
    const row = ys[t];
    if (!row?.length || row.length !== points.length || row.length !== moved.length + 1 || !row.every(Number.isFinite)) {
      return { total: null, betweenShare: null, shares: null };
    }
    // Shift first to preserve small changes on top of a large constant.
    const y = row.map(v => v! - origin);
    const avg = y.reduce((sum, v) => sum + v, 0) / y.length;
    const change = avg - mean;
    between += change ** 2 * n * y.length / (n + y.length);
    n += y.length;
    mean += change * y.length / n;
    within += y.reduce((sum, v) => sum + (v - avg) ** 2, 0);
    let tail = 0;
    for (let end = moved.length; end > 0; --end) {
      const start = end - 1, i = moved[start]!, dy = y[end]! - y[start]!;
      if (dy !== 0 && bracketStep(factors[i]!, points[start]![i]!, points[end]![i]!) === 0) {
        throw new Error(`Morris trajectory ${t} step ${start}: output changed with unchanged inputs`);
      }
      tail += y[end]! - avg;
      sums[i]! += dy * tail;
    }
  }
  const total = within + between;
  if (!n || !Number.isFinite(total)) return { total: null, betweenShare: null, shares: null };
  if (total === 0) return { total, betweenShare: null, shares: null };
  return { total: total / n, betweenShare: between / total,
    shares: Object.fromEntries(factors.map((f, i) => [f.id, sums[i]! / total])) };
}

/* ---------- Bands, the break-even curve and the sign test ---------- */

/** The q-quantile (0..1) of a sample by linear interpolation between order statistics (Hyndman and Fan type 7). */
export function quantile(sample: readonly number[], q: number): number {
  const xs = sample.filter(Number.isFinite).toSorted((a, b) => a - b);
  if (!xs.length || !(q >= 0 && q <= 1)) return Number.NaN;
  const h = (xs.length - 1) * q, lo = Math.floor(h);
  return lo + 1 < xs.length ? xs[lo]! + (h - lo) * (xs[lo + 1]! - xs[lo]!) : xs[lo]!;
}

export interface Band {
  p10: number;
  p50: number;
  p90: number;
  n: number;
  /** (p90 - p10) / |p50|. */
  relativeWidth: number;
}

/** The minimum measured sample in the meal panel's shift-bands file. */
export const MIN_PANEL_PAIRS = 5;

export function band(sample: readonly number[]): Band {
  const p10 = quantile(sample, 0.1), p50 = quantile(sample, 0.5), p90 = quantile(sample, 0.9);
  const spread = p90 - p10;
  const relativeWidth = spread === 0 ? 0 : spread / Math.abs(p50);
  return { p10, p50, p90, n: sample.filter(Number.isFinite).length, relativeWidth };
}

/**
 * Whether a band should be shown as a range: it crosses a decision boundary (a value the decision turns on, such as
 * zero saved cook time) or spans more than 20 % of its median.
 */
export function bandNeedsRange(b: Band, boundaries: readonly number[] = []): boolean {
  return boundaries.some((x) => b.p10 < x && x < b.p90) || b.relativeWidth > 0.2;
}

/** Measured zeros and sign changes interpolated only between adjacent measured settings. */
export function zeroCrossings(points: readonly { x: number; y: number }[]): number[] {
  // Keep failed pairs at their planned abscissae. Dropping one joins two
  // nonadjacent measurements across a region where service may be impossible.
  const ps = points.filter(p => Number.isFinite(p.x)).toSorted((a, b) => a.x - b.x);
  const zeros: number[] = [];
  for (let i = 0; i < ps.length; i++) {
    const a = ps[i]!, b = ps[i + 1];
    if (a.y === 0) zeros.push(a.x);
    else if (b && Number.isFinite(a.y) && Number.isFinite(b.y) && b.y !== 0 && Math.sign(a.y) !== Math.sign(b.y)) {
      zeros.push(a.x + (0 - a.y) * (b.x - a.x) / (b.y - a.y));
    }
  }
  return zeros;
}

/** First zero of the piecewise-linear curve, or null if the measured points do not bracket one. */
export function zeroCrossing(points: readonly { x: number; y: number }[]): number | null {
  return zeroCrossings(points)[0] ?? null;
}

export interface SignTest {
  positive: number;
  negative: number;
  ties: number;
  /** Exact two-sided binomial p-value of the split of signs (ties dropped). */
  p: number;
  /** Smallest non-tied sample in which unanimous signs could give p < alpha. */
  minimumNonTies: number;
  verdict: "positive" | "negative" | "inside the spread" | "too few non-tied pairs";
}

/** The two-sided exact sign test of paired differences, at level `alpha`. */
export function signTest(differences: readonly number[], alpha = 0.05): SignTest {
  if (!(alpha > 0 && alpha < 1)) throw new RangeError("sign test needs 0 < alpha < 1");
  const sample = differences.filter(Number.isFinite);
  const positive = sample.filter((d) => d > 0).length, negative = sample.filter((d) => d < 0).length;
  const ties = sample.length - positive - negative, n = positive + negative, k = Math.min(positive, negative);
  // Starting at 2^-n underflows for n >= 1075, even for an even split.
  const p = Math.min(1, 2 * binomialCdf(k, n, 0.5));
  // With n non-ties the best possible two-sided p is 2^(1-n).
  // At 5%, even five wins out of five cannot distinguish a direction.
  const minimumNonTies = 2 + Math.floor(-Math.log2(alpha));
  const verdict = n < minimumNonTies ? "too few non-tied pairs"
    : p < alpha ? (positive > negative ? "positive" : "negative") : "inside the spread";
  return { positive, negative, ties, p, minimumNonTies, verdict };
}

/* ---------- Plans over a factor file ---------- */

export function clockRates(file: FactorFile) {
  const clock = file.factors.find(f => f.id === "step-rate");
  if (!clock) throw new Error("missing step-rate factor");
  return clock.values?.toSorted((a, b) => a - b) ??
    Array.from({ length: clock.high - clock.low + 1 }, (_, i) => clock.low + i);
}

/** Index by the absolute seed so splitting a batch keeps both crews on the same clock. */
export function clockAtSeed(rates: readonly number[], seed: number) {
  return rates.at((seed - 1) % rates.length)!;
}

export function signSchedule(file: FactorFile, first: number, count: number) {
  const rates = clockRates(file);
  const samples: Record<number, { rate: number; offset: number; jitter: number }> = {};
  for (let i = 0; i < count; i++) {
    const seed = first + i, rate = clockAtSeed(rates, seed);
    const factors = resolveFactors(file, seed, { "step-rate": rate });
    const { startOffset } = shiftTiming(factors, false, "0");
    samples[seed] = { rate, offset: startOffset, jitter: factors.values["start-jitter"]! };
  }
  return { rates, samples };
}

export interface CrewDifference {
  stem: string;
  seed: number;
  rate?: number;
  offset?: number;
  durationDiff: number;
  staffedDiff: number;
}

/** Keep the per-clock results visible when a whole clock lost its controls.
 * Archived studies with no schedule describe only the pairs they measured. */
export function crewSigns(differences: CrewDifference[], rates?: number[]) {
  const complete = differences.filter(d => Number.isFinite(d.durationDiff) && Number.isFinite(d.staffedDiff));
  const tests = (pairs: CrewDifference[]) => ({
    duration: pairs.length ? signTest(pairs.map(p => p.durationDiff)) : null,
    staffed: pairs.length ? signTest(pairs.map(p => p.staffedDiff)) : null,
  });
  const measured = complete.flatMap(d => d.rate === undefined ? [] : [d.rate]);
  const byRate = (rates ?? [...new Set(measured)].sort((a, b) => a - b)).map(rate => {
    const matched = complete.filter(d => d.rate === rate);
    return { rate, planned: rates ? differences.filter(d => d.rate === rate).length : null,
      completed: matched.length, ...tests(matched) };
  });
  const missingRates = byRate.filter(r => !r.completed).map(r => r.rate);
  const offsets = [...new Set(complete.flatMap(d => d.offset === undefined ? [] : [d.offset]))].sort((a, b) => a - b);
  const covered = !rates || (!missingRates.length && offsets.length > 1);
  return { ...tests(covered ? complete : []), byRate, missingRates, offsets, differences };
}

/** The factors a Morris screen varies, from a factor file (all but those named in `skip`). */
export function morrisFactors(file: FactorFile, skip: readonly string[] = []): MorrisFactor[] {
  return file.factors.filter((f) => !skip.includes(f.id)).map((f) => ({
    id: f.id, low: f.low, high: f.high, ...(f.values ? { values: f.values } : {}),
    ...("integer" in FACTOR_KINDS[factorKind(f.id)!] ? { integer: true } : {}),
  }));
}

/** Each run of a Morris screen: its trajectory, its point, and every varied factor's value there. */
export function morrisRuns(design: MorrisDesign, factors: readonly MorrisFactor[]) {
  return design.trajectories.flatMap((tr, t) => tr.points.map((x, j) => ({
    t, j, values: Object.fromEntries(factors.map((f, i) => [f.id, factorAt(f, x[i]!)])) as Record<string, number>,
  })));
}

/**
 * Deprioritise a factor only when every measured full-bracket effect is smaller than
 * `threshold` relative to both endpoints. The direction of traversal cannot change the decision.
 * A missing endpoint leaves that factor undecided.
 */
export function insensitiveFactors(design: MorrisDesign, factors: readonly MorrisFactor[], ys: readonly (readonly (number | null)[])[],
  threshold = 0.02): string[] {
  const largest = factors.map(() => -Infinity);
  design.trajectories.forEach((tr, t) => tr.moved.forEach((i, step) => {
    const a = ys[t]?.[step], b = ys[t]?.[step + 1];
    const dx = bracketStep(factors[i]!, tr.points[step]![i]!, tr.points[step + 1]![i]!);
    if (dx === 0) return;
    if (a == null || b == null || !Number.isFinite(a) || !Number.isFinite(b)) {
      largest[i] = Infinity;
      return;
    }
    const scale = Math.min(Math.abs(a), Math.abs(b));
    const change = a === b ? 0 : Math.abs((b - a) / dx) / scale;
    largest[i] = Math.max(largest[i]!, change);
  }));
  return factors.filter((_, i) => largest[i]! >= 0 && largest[i]! < threshold).map((f) => f.id);
}
