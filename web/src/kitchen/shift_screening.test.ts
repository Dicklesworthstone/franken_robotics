import { expect, test } from "bun:test";
import { keyedUniform, parseFactorFile } from "./shift_factors";
import {
  band, bandNeedsRange, crewSigns, factorAt, insensitiveFactors, morrisDesign, morrisEffects, morrisFactors, morrisRuns, quantile, screeningShares,
  morrisVariance, signSchedule, signTest, zeroCrossing, zeroCrossings, type MorrisFactor,
} from "./shift_screening";
import shipped from "./shift_factors.json";

const draws = (seed: number) => (t: number, key: string) => keyedUniform(seed, `morris:${t}:${key}`);

test("each measured zero appears once and interpolation stops at a failed shift", () => {
  const points = [2, 0, -2, Number.NaN, 2, -2, 6].map((y, x) => ({ x, y })).reverse();
  expect(zeroCrossings(points)).toEqual([1, 4.5, 5.25]);
  expect(zeroCrossing(points)).toBe(1);
  expect(zeroCrossings([{ x: 0, y: 1 }, { x: 1, y: Number.NaN }, { x: 2, y: -1 }])).toEqual([]);
});

test("sign clocks follow the factor file and stay balanced across seed zero, odd chunks and integer brackets", () => {
  const file = parseFactorFile(shipped);
  const clock = file.factors.find(f => f.id === "step-rate")!;
  clock.values = [32, 30, 31];
  const study = signSchedule(file, 0, 7);
  expect(study.rates).toEqual([30, 31, 32]);
  expect(Object.values(study.samples).map(s => s.rate)).toEqual([32, 30, 31, 32, 30, 31, 32]);
  expect(signSchedule(file, 4, 1).samples[4]).toEqual(study.samples[4]);
  clock.values = undefined;
  expect(signSchedule(file, 0, 7)).toEqual(study);
  const offset = file.factors.find(f => f.id === "start-offset")!;
  offset.low = 30;
  offset.high = 31;
  offset.nominal = 30;
  expect(() => signSchedule(file, 1, 1)).toThrow(/start offset/);
});

test("one offset cannot establish a cross-offset result, and archived observations keep their original scope", () => {
  const rows = [30, 32].map((rate, seed) => ({
    stem: `s${seed}`, seed, rate, offset: 9, durationDiff: -1, staffedDiff: -2,
  }));
  expect(crewSigns(rows, [30, 32])).toMatchObject({ offsets: [9], duration: null, staffed: null });
  const archived = crewSigns(rows);
  expect(archived.duration?.negative).toBe(2);
  expect(archived.byRate.map(row => row.planned)).toEqual([null, null]);
  expect(crewSigns([{ ...rows[0]!, offset: 2 }, rows[1]!], [30, 32]).duration?.negative).toBe(2);
});

test("a clock with five non-ties cannot reach the two-sided 5% threshold even with a unanimous crew advantage", () => {
  const five = signTest([1, 1, 1, 1, 1, 0, Number.NaN]);
  expect(five).toMatchObject({ positive: 5, ties: 1, minimumNonTies: 6, verdict: "too few non-tied pairs" });
  expect(five.p).toBeCloseTo(2 / 32, 15);
  expect(signTest([0, 0]).verdict).toBe("too few non-tied pairs");
  expect(signTest([1, 1, 1, 1, 1], 0.1)).toMatchObject({ minimumNonTies: 5, verdict: "positive" });
  expect(signTest([1, 1, 1, 1, 1], 1 / 16)).toMatchObject({ minimumNonTies: 6, verdict: "too few non-tied pairs" });
  expect(signTest([1, 1, 1, 1, 1, -1]).verdict).toBe("inside the spread");
  const pairs = Array.from({ length: 10 }, (_, seed) => ({ seed, stem: `s${seed}`, rate: seed % 2 ? 30 : 32,
    offset: seed, durationDiff: 1, staffedDiff: -1 }));
  const combined = crewSigns(pairs, [30, 32]);
  expect(combined.byRate.map(row => row.duration?.verdict)).toEqual(["too few non-tied pairs", "too few non-tied pairs"]);
  expect(combined.duration?.verdict).toBe("positive");
  expect(combined.staffed?.verdict).toBe("negative");
});

test("Morris trajectories move one factor at a time by delta, stay on the grid, and repeat from their seed", () => {
  const d = morrisDesign(5, 12, 4, draws(3));
  expect(d.delta).toBeCloseTo(2 / 3, 15);
  expect(d.trajectories.length).toBe(12);
  for (const { points, moved } of d.trajectories) {
    expect(points.length).toBe(6);
    expect(moved.toSorted()).toEqual([0, 1, 2, 3, 4]);
    for (let j = 1; j < points.length; j++) {
      const changed = points[j]!.map((x, i) => [i, x - points[j - 1]![i]!] as const).filter(([, dx]) => Math.abs(dx) > 1e-12);
      expect(changed.length).toBe(1);
      expect(changed[0]![0]).toBe(moved[j - 1]!);
      expect(Math.abs(Math.abs(changed[0]![1]) - 2 / 3)).toBeLessThan(1e-12);
    }
    for (const p of points) for (const x of p) {
      expect(x).toBeGreaterThanOrEqual(-1e-12);
      expect(x).toBeLessThanOrEqual(1 + 1e-12);
      expect(Math.abs(x * 3 - Math.round(x * 3))).toBeLessThan(1e-9);
    }
  }
  expect(morrisDesign(5, 12, 4, draws(3))).toEqual(d);
  expect(morrisDesign(5, 12, 4, draws(4))).not.toEqual(d);
  expect(() => morrisDesign(5, 12, 3, draws(3))).toThrow(/even/);
});

test("elementary effects recover a known function: linear, quadratic, interacting and inert factors", () => {
  const factors: MorrisFactor[] = ["a", "b", "c", "inert", "lin"].map((id) => ({ id, low: 0, high: 1 }));
  // y = 3a + 2b² + a·c + 5·lin; `inert` does nothing.
  const f = (x: number[]) => 3 * x[0]! + 2 * x[1]! ** 2 + x[0]! * x[2]! + 5 * x[4]!;
  const d = morrisDesign(5, 40, 4, draws(11));
  const ys = d.trajectories.map((tr) => tr.points.map(f));
  const e = Object.fromEntries(morrisEffects(d, factors, ys).map((x) => [x.id, x]));
  expect(e.lin!.mu).toBeCloseTo(5, 12);
  expect(e.lin!.muStar).toBeCloseTo(5, 12);
  expect(e.lin!.sigma).toBeCloseTo(0, 12);
  expect(e.inert!.muStar).toBe(0);
  expect(e.inert!.n).toBe(40);
  // a: 3 + c, c on {0, 1/3, 2/3, 1}: effects in [3, 4], and they vary.
  expect(e.a!.muStar).toBeGreaterThanOrEqual(3);
  expect(e.a!.muStar).toBeLessThanOrEqual(4);
  expect(e.a!.sigma).toBeGreaterThan(0);
  // b: 2 (x + x') over a step between grid points 0<->2/3 or 1/3<->1: 4/3 or 8/3 exactly.
  expect(e.b!.mu).toBeGreaterThanOrEqual(4 / 3 - 1e-12);
  expect(e.b!.mu).toBeLessThanOrEqual(8 / 3 + 1e-12);
  const shares = screeningShares(Object.values(e));
  expect(Object.values(shares).reduce((s, x) => s + x, 0)).toBeCloseTo(1, 12);
  expect(shares.lin).toBeGreaterThan(shares.a!);
  expect(shares.inert).toBe(0);
  const variance = morrisVariance(d, factors, ys);
  const all = ys.flat(), mean = all.reduce((sum, y) => sum + y, 0) / all.length;
  expect(variance.total).toBeCloseTo(all.reduce((sum, y) => sum + (y - mean) ** 2, 0) / all.length, 12);
  expect(variance.shares?.inert).toBe(0);
  expect(Object.values(variance.shares!).reduce((sum, x) => sum + x, variance.betweenShare!)).toBeCloseTo(1, 12);
  // A failed run drops only the effects it touches.
  const holed = ys.map((row, t) => (t === 0 ? row.map((y, j) => (j === 2 ? null : y)) : row));
  const fewer = morrisEffects(d, factors, holed);
  expect(fewer.reduce((s, x) => s + x.n, 0)).toBe(5 * 40 - 2);
});

test("observed variance keeps cancelling steps signed and leaves differences between paths unassigned", () => {
  const factors = [{ id: "a", low: 0, high: 3 }, { id: "b", low: 0, high: 3 }];
  const path = { points: [[0, 0], [2 / 3, 0], [2 / 3, 2 / 3]], moved: [0, 1] };
  const d = { levels: 4, delta: 2 / 3, trajectories: [path] };
  // y = 1.5 a - 0.5 b. The two steps add 3 then subtract 1. The three
  // pairwise squared differences are 9, 1 and 4. The last splits into 6 and -2.
  const variance = morrisVariance(d, factors, [[0, 3, 2]]);
  expect(variance.total).toBeCloseTo(14 / 9, 12);
  expect(variance.shares?.a).toBeCloseTo(15 / 14, 12);
  expect(variance.shares?.b).toBeCloseTo(-1 / 14, 12);
  expect(variance.betweenShare).toBe(0);
  const reversed = { points: path.points.toReversed(), moved: [1, 0] };
  const reverse = morrisVariance({ ...d, trajectories: [reversed] }, factors, [[1e12 + 2, 1e12 + 3, 1e12]]);
  expect(reverse.shares?.a).toBeCloseTo(15 / 14, 12);
  expect(reverse.shares?.b).toBeCloseTo(-1 / 14, 12);
  const shifted = { ...path, points: [[1 / 3, 1 / 3], [1, 1 / 3], [1, 1]] };
  const both = morrisVariance({ ...d, trajectories: [path, shifted] }, factors, [[0, 3, 2], [1, 4, 3]]);
  expect(both.total).toBeCloseTo(14 / 9 + 1 / 4, 12);
  expect(both.betweenShare).toBeCloseTo(9 / 65, 12);
  expect(both.shares?.a).toBeCloseTo(60 / 65, 12);
  expect(both.shares?.b).toBeCloseTo(-4 / 65, 12);
});

test("constant, incomplete and unchanged input steps do not manufacture variance shares", () => {
  const d = morrisDesign(1, 1, 2, draws(2));
  const f = [{ id: "a", low: 0, high: 1 }];
  expect(morrisVariance(d, f, [[0.1, 0.1]])).toMatchObject({ total: 0, shares: null, betweenShare: null });
  for (const ys of [[], [[1]], [[null, 2]], [[1, Number.NaN]], [[-1e300, 1e300]]]) {
    expect(morrisVariance(d, f, ys)).toMatchObject({ total: null, shares: null, betweenShare: null });
  }
  expect(() => morrisVariance(d, [{ id: "a", low: 1, high: 1 }], [[1, 2]])).toThrow(/unchanged/);
});

test("discrete and whole-number factors map the unit interval onto their values", () => {
  expect(factorAt({ id: "step-rate", low: 30, high: 32, values: [30, 32] }, 1 / 3)).toBe(30);
  expect(factorAt({ id: "step-rate", low: 30, high: 32, values: [30, 32] }, 2 / 3)).toBe(32);
  expect(factorAt({ id: "start-offset", low: 0, high: 29, integer: true }, 1 / 3)).toBe(10);
  expect(factorAt({ id: "labour", low: 0.75, high: 1.5 }, 2 / 3)).toBeCloseTo(1.25, 12);
  // A step that does not change a discrete value gives no elementary effect.
  const d = { levels: 4, delta: 2 / 3, trajectories: [{ points: [[0], [1 / 3]], moved: [0] }] };
  expect(morrisEffects(d, [{ id: "s", low: 30, high: 32, values: [30, 32] }], [[1, 2]])[0]!.n).toBe(0);
});

test("Morris effects scale by the actual clock and integer steps, in both directions", () => {
  const d = { levels: 4, delta: 2 / 3, trajectories: [
    { points: [[0, 0], [2 / 3, 0], [2 / 3, 2 / 3]], moved: [0, 1] },
    { points: [[1, 1], [1 / 3, 1], [1 / 3, 1 / 3]], moved: [0, 1] },
  ] };
  const factors = [{ id: "step-rate", low: 30, high: 32, values: [30, 32] },
    { id: "start-offset", low: 0, high: 29, integer: true }];
  // A 2 Hz change adds 10 seconds. Each offset tick adds one second.
  const [rate, offset] = morrisEffects(d, factors, [[100, 110, 129], [139, 129, 110]]);
  expect(rate).toMatchObject({ n: 2, mu: 10, muStar: 10, sigma: 0 });
  expect(offset?.mu).toBeCloseTo(29, 12);
  expect(offset?.sigma).toBeCloseTo(0, 12);
});

test("a 2% full-bracket effect is not dismissed after a smaller step or a reversed trajectory", () => {
  const f = [{ id: "labour", low: 0, high: 1 }];
  const d = { levels: 4, delta: 2 / 3, trajectories: [{ points: [[0], [2 / 3]], moved: [0] }] };
  expect(insensitiveFactors(d, f, [[100, 101.5]])).toEqual([]);
  expect(insensitiveFactors(d, f, [[101.5, 100]])).toEqual([]);
  expect(insensitiveFactors(d, f, [[100, 101]])).toEqual(["labour"]);
  const full = { levels: 2, delta: 1, trajectories: [{ points: [[1], [0]], moved: [0] }] };
  expect(insensitiveFactors(full, f, [[102, 100]])).toEqual([]);
  expect(insensitiveFactors(full, f, [[0, 0]])).toEqual(["labour"]);
  expect(insensitiveFactors(full, f, [[1, 0]])).toEqual([]);
});

test("a missing Morris observation can neither poison a measured effect nor establish insensitivity", () => {
  const f = [{ id: "labour", low: 0.75, high: 1.5 }];
  const d = morrisDesign(1, 2, 2, draws(5));
  for (const missing of [null, Number.NaN]) {
    const ys = [[100, 101], [missing, 110]];
    expect(morrisEffects(d, f, ys)[0]).toMatchObject({ n: 1, muStar: 1 });
    expect(insensitiveFactors(d, f, ys)).toEqual([]);
  }
  expect(insensitiveFactors(d, f, [[100, 100], [100, 101]])).toEqual(["labour"]);
});

test("an unmeasured Morris factor cannot give its neighbour a 100% share", () => {
  const factors = ["labour", "burner-power"].map(id => ({ id, low: 0, high: 1 }));
  const design = { levels: 2, delta: 1, trajectories: [{ points: [[0, 0], [1, 0], [1, 1]], moved: [0, 1] }] };
  const partial = morrisEffects(design, factors, [[10, 20, null]]);
  expect(partial.map(e => e.n)).toEqual([1, 0]);
  const shares = screeningShares(partial);
  expect(shares.labour).toBeNaN();
  expect(shares["burner-power"]).toBeNaN();
  expect(screeningShares(morrisEffects(design, factors, [[10, 20, 20]]))).toEqual({ labour: 1, "burner-power": 0 });
});

test("a missing labour multiple interrupts interpolation but leaves later measured crossings intact", () => {
  const points = [{ x: 0.75, y: -2 }, { x: 1, y: Number.NaN }, { x: 1.25, y: 1 }];
  expect(zeroCrossing(points)).toBeNull();
  expect(zeroCrossing([...points, { x: 1.5, y: -1 }])).toBeCloseTo(1.375, 12);
  expect(zeroCrossing([...points, { x: 1.5, y: 0 }])).toBe(1.5);
});

test("the sign test keeps a large, nearly even split and drops missing observations", () => {
  const balanced = [...Array(550).fill(1), ...Array(550).fill(-1), Number.NaN];
  const result = signTest(balanced);
  expect(result).toMatchObject({ positive: 550, negative: 550, ties: 0, verdict: "inside the spread" });
  expect(result.p).toBeCloseTo(1, 10);
});

test("a Morris plan over the factor file pins every varied factor at each point, and finds the inert ones", () => {
  const file = parseFactorFile(shipped);
  const factors = morrisFactors(file, ["read-delay"]);
  expect(factors.map((f) => f.id)).toEqual(["labour", "tare", "cook-walk-speed", "robot-speed-cap", "start-jitter",
    "burner-power", "pot-heat-loss", "step-rate", "start-offset"]);
  expect(factors.find((f) => f.id === "start-offset")?.integer).toBe(true);
  expect(factors.find((f) => f.id === "step-rate")?.values).toEqual([30, 32]);
  const d = morrisDesign(factors.length, 3, 4, draws(5));
  const runs = morrisRuns(d, factors);
  expect(runs.length).toBe(3 * (factors.length + 1));
  for (const r of runs) {
    for (const f of file.factors.filter((x) => x.id !== "read-delay")) {
      expect(r.values[f.id]).toBeGreaterThanOrEqual(f.low);
      expect(r.values[f.id]).toBeLessThanOrEqual(f.high);
    }
    expect([30, 32]).toContain(r.values["step-rate"]!);
    expect(Number.isInteger(r.values["start-offset"])).toBe(true);
  }
  // An output that only labour moves by more than 2 %: every other factor is insensitive.
  const ys = d.trajectories.map((tr, t) => tr.points.map((_, j) => {
    const v = runs.find((r) => r.t === t && r.j === j)!.values;
    return 1000 * v.labour! + 0.1 * v["burner-power"]!;
  }));
  expect(insensitiveFactors(d, factors, ys)).toEqual(factors.map((f) => f.id).filter((id) => id !== "labour"));
});

test("bands, ranges, the break-even sign flip and the sign test on fixed inputs", () => {
  expect(quantile([1, 2, 3, 4, 5], 0.5)).toBe(3);
  expect(quantile([1, 2, 3, 4], 0.1)).toBeCloseTo(1.3, 12);
  expect(quantile([10, 1, 4, 7], 0.9)).toBeCloseTo(9.1, 12);
  expect(quantile([], 0.5)).toBeNaN();
  const b = band([100, 101, 99, 102, 98, 100, 100, 103, 97, 100]);
  expect(b.p50).toBe(100);
  expect(b.n).toBe(10);
  expect(bandNeedsRange(b)).toBe(false);
  expect(bandNeedsRange(b, [100.5])).toBe(true);
  expect(bandNeedsRange(band([1, 2, 3]))).toBe(true); // Wider than 20 % of its median.
  // Constant non-zero series have 0 relative width; constant-zero has 0/0 = NaN (formatted as "–" in shift_screen).
  expect(band([5, 5, 5, 5, 5]).relativeWidth).toBe(0);
  expect(bandNeedsRange(band([5, 5, 5, 5, 5]))).toBe(false);
  expect(band([0, 0, 0, 0, 0]).relativeWidth).toBeNaN();
  expect(bandNeedsRange(band([0, 0, 0, 0, 0]))).toBe(false);
  expect(band([-1, 0, 1]).relativeWidth).toBe(Infinity);
  expect(bandNeedsRange(band([-1, 0, 1]))).toBe(true);
  expect(band([]).relativeWidth).toBeNaN();
  expect(zeroCrossing([{ x: 0.75, y: -2 }, { x: 1, y: -1 }, { x: 1.5, y: 1 }])).toBeCloseTo(1.25, 12);
  expect(zeroCrossing([{ x: 1.5, y: 1 }, { x: 0.75, y: -2 }, { x: 1, y: -1 }])).toBeCloseTo(1.25, 12);
  expect(zeroCrossing([{ x: 1, y: 0 }, { x: 2, y: 3 }])).toBe(1);
  expect(zeroCrossing([{ x: 1, y: 2 }, { x: 2, y: 3 }])).toBeNull();
  // 9 of 10 positive: p = 2 * 11/1024.
  const t = signTest([1, 2, 3, 4, 5, 6, 7, 8, 9, -1, 0]);
  expect(t).toMatchObject({ positive: 9, negative: 1, ties: 1, verdict: "positive" });
  expect(t.p).toBeCloseTo(22 / 1024, 15);
  expect(signTest([1, -1, 2, -2, 3, -3, 4])).toMatchObject({ verdict: "inside the spread" });
  expect(signTest([-1, -2, -3, -4, -5, -6]).p).toBeCloseTo(2 / 64, 15);
  expect(signTest([-1, -2, -3, -4, -5, -6]).verdict).toBe("negative");
  expect(signTest([0, 0]).p).toBe(1);
});
