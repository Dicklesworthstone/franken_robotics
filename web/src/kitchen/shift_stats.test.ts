import { expect, test } from "bun:test";
import { parseFactorFile } from "./shift_factors";
import { bracketJobs, bracketMarkdown, bracketRows, breakEvenPercent, runOutputs, type BracketPlan, type RunOutputs } from "./shift_stats";
import shipped from "./shift_factors.json";

const file = parseFactorFile(shipped);
const plan: BracketPlan = { menu: "minestrone", mixed: "hybrid", control: "human", job: "pasta-in", worldJob: "dry", limitS: 3000, worldLimitS: 900, seed: 1,
  factorsPath: "/f.json" };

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
