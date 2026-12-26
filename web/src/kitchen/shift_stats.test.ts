import { expect, test } from "bun:test";
import { parseFactorFile } from "./shift_factors";
import { binomialCdf, bracketJobs, bracketMarkdown, bracketRows, breakEvenPercent, clopperPearson, runOutputs, tallyFirstFalls, unservedNote, unservedRun, worldSegmentObserved, type BracketPlan, type RunOutputs } from "./shift_stats";
import shipped from "./shift_factors.json";

const file = parseFactorFile(shipped);

test("a fall-free segment needs every physical tick at the recorded rate, including a fractional last tick", () => {
  const run = { ticks: 30, mechanicsStepS: 1 / 32, falls: [] };
  expect(worldSegmentObserved(run, 1)).toBe(false);
  expect(worldSegmentObserved({ ...run, ticks: 32 }, 1)).toBe(true);
  expect(worldSegmentObserved({ ...run, mechanicsStepS: 1 / 30 }, 1)).toBe(true);
  expect(worldSegmentObserved({ ...run, mechanicsStepS: 1 / 30 }, 1.001)).toBe(false);
  expect(worldSegmentObserved({ ...run, ticks: 20, mechanicsStepS: 1 / 20 }, 1)).toBe(true);
  expect(worldSegmentObserved({ ticks: 1000, falls: [] }, 1)).toBe(false);
  expect(worldSegmentObserved({ ...run, mechanicsStepS: Infinity }, 1)).toBe(false);
  for (const badSeconds of [0, -1, Number.NaN, Number.POSITIVE_INFINITY]) {
    expect(worldSegmentObserved({ ticks: 0, mechanicsStepS: 1 / 30, falls: [] }, badSeconds)).toBe(false);
  }
});
const plan: BracketPlan = { menu: "minestrone", mixed: "hybrid", control: "human", job: "pasta-in", worldJob: "dry", limitS: 3000, worldLimitS: 900, seed: 1,
  factorsPath: "/f.json" };

test("first falls are counted by robot, job and first sign, the commonest first", () => {
  const plant = { kind: "unloaded plant" }, straight = { kind: "straight leg" }, contact = { kind: "contact" };
  expect(tallyFirstFalls([
    { robot: "quad-arm-01", job: "base", leg: "Stage tomato", signs: [plant, straight] },
    { robot: "optimus-01", job: null, leg: "Clear the work surface", signs: [contact] },
    { robot: "quad-arm-01", job: "dry", leg: "Stage macaroni", signs: [] },
    { robot: "quad-arm-01", job: "base", leg: "Stage tomato", signs: [plant] },
    { robot: "g1-01", job: "water", leg: "Fill", signs: undefined },
  ])).toEqual({
    robot: { "quad-arm-01": 3, "g1-01": 1, "optimus-01": 1 },
    job: { base: 2, dry: 1, "no job (Clear the work surface)": 1, water: 1 },
    firstSign: { "unloaded plant": 2, contact: 1, none: 1, "not recorded": 1 },
  });
  expect(Object.keys(tallyFirstFalls([]).robot)).toEqual([]);
});

test("a final receipt gives the study outputs, and break-even is the panel's saved staffed time per robot hour", () => {
  const out = runOutputs({ elapsed: 5830.8667, staffedHours: { cooks: 11661.7333 / 3600, robots: 17492.6 / 3600 },
    workHours: { cooks: 1549.3667 / 3600, robots: 0.1 }, jobs: ["serve"], portions: { soup: 25, pasta: 25, broccoli: 0 } });
  expect(out.durationS).toBe(5830.8667);
  expect(out.staffedCookS).toBeCloseTo(11661.7333, 6);
  expect(out.finished).toBe(true);
  const control: RunOutputs = { durationS: 5822.1667, staffedCookS: 11644.3333, robotOnShiftS: 0, cookWorkS: 1825.4, finished: true };
  // The matched minestrone pair of kitchen_crew_job_times.test.ts: the mixed crew used 17.4 s more staffed cook time.
  expect(breakEvenPercent(out, control)).toBeCloseTo(100 * -17.4 / 17492.6, 6);
  expect(breakEvenPercent(control, out)).toBeNaN(); // No robot hours, no break-even.
  expect(runOutputs({ elapsed: 900, staffedHours: { cooks: 0.5, robots: 0.75 }, workHours: { cooks: 0.1 }, jobs: ["pasta-in"] }).finished).toBe(false);
});

test("the bracket check runs every factor at both ends for both crews, the world-only delay in world physics", () => {
  const jobs = bracketJobs(file, plan);
  // 2 nominal runs, 9 planar factors x 2 ends x 2 crews, and the reading delay's 2 world runs.
  expect(jobs.length).toBe(2 + 9 * 2 * 2 + 2);
  expect(new Set(jobs.map((j) => j.name)).size).toBe(jobs.length);
  const labourHigh = jobs.find((j) => j.name === "labour-high-human")!;
  expect(labourHigh.args).toEqual(expect.arrayContaining(["--mode", "human", "--job", "pasta-in", "--seconds", "3000", "--seed", "1", "--at", "labour=high", "--at", "tare=nominal"]));
  expect(labourHigh.args.filter((a) => a === "--at").length).toBe(10);
  const delay = jobs.filter((j) => j.name.startsWith("read-delay"));
  expect(delay.map((j) => j.name)).toEqual(["read-delay-low-hybrid", "read-delay-high-hybrid"]);
  for (const j of delay) expect(j.args).toEqual(expect.arrayContaining(["--physics", "world", "--job", "dry", "--seconds", "900", "--stall-s", "600"]));
  expect(jobs.filter((j) => !j.name.startsWith("read-delay")).every((j) => !j.args.includes("--physics"))).toBe(true);
});

test("the bracket table reports each end's change from nominal and its break-even, and says why a row is empty", () => {
  const o = (durationS: number, staffedCookS: number, robotOnShiftS = 0): RunOutputs => ({ durationS, staffedCookS, robotOnShiftS, cookWorkS: 0, finished: false });
  const runs = new Map([
    ["nominal-hybrid", { outputs: o(900, 1800, 2700), note: "exit 0", values: {} }],
    ["nominal-human", { outputs: o(950, 1900), note: "exit 0", values: {} }],
    ["labour-high-hybrid", { outputs: o(990, 1980, 2970), note: "exit 0", values: {} }],
    ["labour-high-human", { outputs: o(1000, 2000), note: "exit 0", values: {} }],
    ["read-delay-low-hybrid", { outputs: o(130, 260, 390), note: "exit 0", values: {} }],
    ["read-delay-high-hybrid", { outputs: null, note: "exit 1; stalled at 700 s (dry/quad-arm-01); milestone not reached", values: {} }],
  ]);
  const rows = bracketRows(file, plan, runs);
  expect(rows.length).toBe(1 + 10 * 2);
  expect(rows[0]).toMatchObject({ factor: "(all nominal)", durationChangePct: 0 });
  expect(rows[0]!.breakEvenPct).toBeCloseTo(100 * 100 / 2700, 9);
  const high = rows.find((r) => r.factor === "labour" && r.end === "high")!;
  expect(high).toMatchObject({ value: 1.5, provenance: "assumed", seed: 1 });
  expect(high.durationChangePct).toBeCloseTo(10, 9);
  expect(high.breakEvenPct).toBeCloseTo(100 * 20 / 2970, 9);
  const delayHigh = rows.find((r) => r.factor === "read-delay" && r.end === "high")!;
  expect(delayHigh.mixed).toBeNull();
  expect(delayHigh.note).toContain("stalled at 700 s");
  expect(rows.find((r) => r.factor === "tare" && r.end === "low")!.note).toContain("not run");
  const md = bracketMarkdown(rows, plan);
  expect(md).toContain("| labour | high | 1.500 | assumed | 990.0 | 10.00 | 1000.0 | 1980.0 | 2000.0 | 0.67 |");
});

test("Clopper-Pearson bounds on a fall probability match the exact beta quantiles", () => {
  // Reference values: scipy.stats.beta.ppf(alpha/2, k, n-k+1) and beta.ppf(1-alpha/2, k+1, n-k) (R binom.test agrees).
  const cases: [number, number, number, number, number][] = [
    [3, 10, 0.06673951117773447, 0.6524528500599973, 0.6066242161054123],
    [5, 20, 0.08657146910143461, 0.49104587170795744, 0.4555824040017489],
    [0, 10, 0, 0.3084971078187608, 0.2588655508930522],
    [3, 8, 0.08523341413725354, 0.7551367836334484, 0.7107591834981906],
  ];
  for (const [k, n, lower, upper, oneSided] of cases) {
    const b = clopperPearson(k, n);
    expect(b.lower).toBeCloseTo(lower, 9);
    expect(b.upper).toBeCloseTo(upper, 9);
    expect(b.upperOneSided).toBeCloseTo(oneSided, 9);
  }
  // Every trial fell: the lower bound is (alpha/2)^(1/n) and the upper bound is 1.
  expect(clopperPearson(10, 10)).toMatchObject({ upper: 1, upperOneSided: 1 });
  expect(clopperPearson(17, 17).lower).toBeCloseTo(0.8049356770309067, 9);
  // No fall in 59 trials is the least that bounds the probability below 5 % (one-sided, 95 %); 58 is not enough.
  expect(clopperPearson(0, 59).upperOneSided).toBeCloseTo(1 - 0.05 ** (1 / 59), 9);
  expect(clopperPearson(0, 59).upperOneSided).toBeLessThan(0.05);
  expect(clopperPearson(0, 58).upperOneSided).toBeGreaterThan(0.05);
  expect(binomialCdf(2, 4, 0.5)).toBeCloseTo(11 / 16, 12);
  expect(() => binomialCdf(Number.NaN, 10, 0.5)).toThrow(RangeError);
  expect(() => binomialCdf(2, 10, Number.NaN)).toThrow(RangeError);
  expect(() => binomialCdf(2, -1, 0.5)).toThrow(RangeError);
  // Large-n Clopper-Pearson runs in O(n) without quadratic blowup and matches exact beta quantiles.
  const large = clopperPearson(2500, 5000);
  expect(large.lower).toBeCloseTo(0.48604178, 5);
  expect(large.upper).toBeCloseTo(0.51395822, 5);
  expect(() => clopperPearson(3, 2)).toThrow();
  expect(() => clopperPearson(1, 2, 1)).toThrow();
});

test("a run that did not serve says what stopped it: the stalled job and the refused contact, or the failed check", () => {
  // The last receipt of mixed factor seed 6 on 264aa378, with its stall and contact as recorded.
  const stalled = unservedRun([{ t: 1534.03, history: [], contacts: [] }, { t: 2582.03, history: [],
    stall: { tick: 52470, t: 2582.0333333324, sinceS: 1681.0333333332194, fallen: [],
      assignments: [{ worker: "optimus-01", job: "pasta-pass", phase: "collect", progress: 0, fallen: false }] },
    contacts: [{ a: { agent: "optimus-01", link: "left.knee", shape: 0 }, b: { agent: "optimus-01", link: "right.knee", shape: 0 } },
      { a: { agent: "pasta-pan", link: "body", shape: 4 }, b: { fixture: "vessel:service-bowl-1", node: "body", shape: 18 } }] }]);
  expect(stalled.kind).toBe("stalled");
  expect(stalled.sinceS).toBeCloseTo(1681.03, 2);
  expect(stalled.jobs).toEqual([{ worker: "optimus-01", job: "pasta-pass", phase: "collect" }]);
  expect(unservedNote(stalled)).toBe("stalled since 1681 s: optimus-01 pasta-pass/collect; optimus-01 left.knee against optimus-01 right.knee; " +
    "pasta-pan body against vessel:service-bowl-1 body");
  const aborted = unservedRun([{ t: 900, history: [] }, { aborted: { tick: 3, t: 901.2, finalChecks: false, error: "The lid must stay on" } }]);
  expect(unservedNote(aborted)).toBe("aborted at 901 s: The lid must stay on");
  expect(unservedNote(unservedRun([{ t: 14400, history: [] }]))).toBe("ended at 14400 s unserved");
  expect(unservedRun([]).atS).toBeNull();
});

test("a timed segment uses the final assignments, including a reach with no refused motion", () => {
  const earlier = { t: 1445, assign: [{ id: "wash", worker: "optimus-01", phase: "collect" }],
    contacts: [{ a: { agent: "optimus-01" }, b: { fixture: "paddle" } }] };
  const pickup = { id: "board", worker: "optimus-01", phase: "collect", station: "sink",
    approachStage: 3, goalDistanceM: .00833247, gripErrorM: .65936957, accepted: 1, blocking: null };
  const end = { elapsed: 1500, history: [], assignments: [pickup] };
  const result = unservedRun([earlier, end]);
  expect(result).toMatchObject({ kind: "ended", atS: 1500, contacts: [],
    jobs: [{ job: "board", worker: pickup.worker, phase: "collect", approachStage: 3 }] });
  const note = unservedNote(result);
  expect(note).toContain("optimus-01 board/collect at sink");
  expect(note).toContain("stage 3");
  expect(note).toContain("8.33 mm from goal");
  expect(note).toContain("grip error 659.37 mm");
  expect(note).toContain("100% motion accepted");
  expect(note).not.toContain("paddle");
  expect(unservedRun([earlier, { ...end, assignments: [] }]).jobs).toEqual([]);
  const stall = { t: 1500, sinceS: 600, fallen: [], assignments: [{ worker: pickup.worker, job: pickup.id, phase: "collect" }] };
  const atStop = { ...earlier, t: 1500 };
  const stalled = unservedRun([atStop, { ...end, stall }]);
  expect(stalled.contacts).toEqual(["optimus-01 against paddle"]);
  expect(unservedNote(stalled)).toContain("grip error 659.37 mm");
  const different = unservedRun([earlier, { ...end, stall, assignments: [{ ...pickup, phase: "deliver" }] }]);
  expect(different.contacts).toEqual([]);
  expect(unservedNote(different)).not.toContain("grip error");
  const stop = { ...pickup, approachStage: 0, gripErrorM: null, accepted: 0, blocking: ["wrist", "sink", "rim"] };
  const wall = unservedNote(unservedRun([{ t: 5, assign: [stop] }], 124));
  expect(wall).toContain("stage 0");
  expect(wall).toContain("0% motion accepted");
  expect(wall).toContain("wrist against sink rim");
  expect(wall).not.toContain("grip error");
});

test("a wall timeout keeps the last observed task without inventing a stall or an end time", () => {
  // Reduced from the 0.75 labour run on 8e6f1651. No final receipt was written.
  const frame = { t: 1446.0333333326755,
    assign: [{ id: "load-veg", worker: "chef-prep", phase: "collect", accepted: 0 }],
    contacts: [{ a: { agent: "chef-prep", link: "index_01_R" },
      b: { fixture: "fx_preptable_prep_3", node: "fx_preptable_prep_3" } }] };
  const cut = unservedRun([frame], 124);
  expect(cut).toMatchObject({ kind: "timeout", atS: null, sinceS: null, lastSampleS: frame.t,
    jobs: [{ worker: "chef-prep", job: "load-veg", phase: "collect" }] });
  expect(unservedNote(cut)).toContain("last sample at 1446 s");
  expect(cut.contacts).toEqual(["chef-prep index_01_R against fx_preptable_prep_3"]);
  const newer = unservedRun([frame, { t: 1500, assign: [] }], 1);
  expect(newer).toMatchObject({ kind: "interrupted", lastSampleS: 1500, jobs: [], contacts: [] });
  expect(unservedNote(unservedRun([], 124))).toContain("no sample");
  expect(unservedNote(unservedRun([], 137, "memory"))).toBe("memory limit, no sample");
  expect(unservedRun([frame], 137, "wall").kind).toBe("timeout");
  expect(unservedRun([frame], 137).kind).toBe("interrupted");
  const assignments = [{id: "wash", worker: "optimus-01", phase: "collect", station: "sink"}];
  const failed = unservedRun([frame, {aborted: {t: 1450, error: "contact"}, assignments}], 137, "memory");
  expect(failed.kind).toBe("aborted");
  expect(unservedNote(failed)).toContain("optimus-01 wash/collect at sink");
  expect(unservedNote(failed)).not.toContain("load-veg");
  expect(unservedRun([frame, { aborted: { t: 1450, error: "physical check" } }], 124).kind).toBe("aborted");
  expect(unservedRun([frame, { history: [], elapsed: 1510 }], 0).atS).toBe(1510);
});
