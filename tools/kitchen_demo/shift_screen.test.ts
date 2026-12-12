import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import shipped from "../../web/src/kitchen/shift_factors.json";
import { checkInputs, currentInputs, type ShiftJob } from "./shift_inputs";

const scratch = () => mkdtempSync(join(process.env.BIG_SCRATCH ?? process.env.TMPDIR ?? "/tmp", "frob-screen-"));
const read = (path: string) => JSON.parse(readFileSync(path, "utf8"));
const screen = (...args: string[]) => spawnSync(process.execPath, [join(import.meta.dir, "shift_screen.ts"), ...args],
  { encoding: "utf8", timeout: 60_000 });

test("partial factor files produce runnable world and planar jobs without pins for absent factors", () => {
  const dir = scratch(), path = join(dir, "labour.json");
  writeFileSync(path, JSON.stringify({ ...shipped, factors: shipped.factors.filter(f => f.id === "labour") }));
  for (const kind of ["world", "morris"]) {
    const out = join(dir, kind + ".json");
    const run = screen(kind, "--factors", path, "--out", out, "--n", "1", "--r", "1");
    expect(run.status, run.stderr).toBe(0);
    const jobs = read(out);
    expect(jobs).toHaveLength(kind === "world" ? 1 : 2);
    for (const job of jobs) {
      expect(job.args).toContain(path);
      expect(job.args).not.toContain("step-rate=nominal");
      expect(job.args).not.toContain("read-delay=nominal");
    }
  }
}, 150_000);

test("world analysis distinguishes a cut-short 32 Hz run from a full segment and rejects a different seed", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  const plan = screen("world", "--n", "2", "--seconds", "1", "--out", out);
  expect(plan.status, plan.stderr).toBe(0);
  const analyze = () => screen("analyze", "--runs", dir, "--factors", join(dir, "moved.json"));
  // Synthetic interrupted logs straddling the end of the segment. Both had reached the old 30-tick cutoff.
  const line = (seed: number, ticks: number) => JSON.stringify({ t: ticks / 32, temperaturesC: {}, worldReadback: {
    mode: "hybrid", menu: "minestrone", ticks, mechanicsStepS: 1 / 32, readDelayTicks: 2,
    factors: { seed, values: { "step-rate": 32, "read-delay": 2 }, inactive: [] },
  } }) + '\n{"history":';
  const jobs = read(out);
  for (const seed of [1, 2]) {
    const prefix = join(dir, "world-s" + seed);
    const { name, args, factorSha256 } = jobs[seed - 1];
    writeFileSync(prefix + ".meta.json", JSON.stringify({ run: name, args, factorSha256, exit: 124, wallS: 60 }));
    writeFileSync(prefix + ".jsonl", line(seed, seed === 1 ? 31 : 32));
  }
  const run = analyze();
  expect(run.status, run.stderr).toBe(0);
  const { members, bound } = read(join(dir, "analysis.json"));
  expect(bound).toMatchObject({ n: 1, k: 0 });
  expect(members[0]).toMatchObject({ exposed: false, ticks: 31, values: { "read-delay": 2 } });
  expect(members[1]).toMatchObject({ exposed: true, ticks: 32, mechanicsStepS: 1 / 32 });
  writeFileSync(join(dir, "world-s1.jsonl"), line(99, 32));
  const wrong = analyze();
  expect(wrong.status).not.toBe(0);
  expect(wrong.stderr).toContain("recorded seed 99 differs from planned seed 1");
}, 210_000);

test("resume checks the plan, including a factor file edited at the same path, before reusing any run", () => {
  const dir = scratch(), path = join(dir, "factors.json"), out = join(dir, "jobs.json");
  writeFileSync(path, JSON.stringify(shipped));
  const plan = (seconds: string) => screen("world", "--n", "1", "--out", out, "--seconds", seconds, "--factors", path);
  expect(plan("1").status).toBe(0);
  const [job] = read(out);
  expect(job.factorSha256).toMatch(/^[a-f0-9]{64}$/);
  expect(currentInputs(job)).toEqual(job);
  const meta = { run: job.name, args: job.args, factorSha256: job.factorSha256, exit: 124, wallS: 60 };
  writeFileSync(join(dir, job.name + ".meta.json"), JSON.stringify(meta));
  const log = join(dir, job.name + ".jsonl");
  writeFileSync(log, '{"t":0.5,"temperaturesC":{}}\n');
  const resume = () => spawnSync(process.execPath, [join(import.meta.dir, "shift_batch.ts"), "--jobs", out, "--out", dir],
    { encoding: "utf8", timeout: 60_000 });
  const same = resume();
  expect(same.status, same.stderr).toBe(0);
  expect(same.stdout).toContain("1 already done");
  writeFileSync(path, JSON.stringify({ ...shipped, factors: shipped.factors.slice(1) }));
  expect(resume().stderr).toContain("factor file changed since planning");
  const worker = spawnSync(process.execPath, [join(import.meta.dir, "../../web/src/kitchen_service_mechanics.ts"),
    ...job.args, "--factor-sha256", job.factorSha256], { encoding: "utf8", timeout: 60_000 });
  expect(worker.status).toBe(1);
  expect(worker.stderr).toContain("factor file changed since planning");
  expect(worker.stdout).toBe("");
  expect(plan("1").status).toBe(0);
  expect(resume().stderr).toContain("recorded factor file differs");
  expect(screen("analyze", "--runs", dir).stderr).toContain("recorded factor file differs");
  expect(plan("2").status).toBe(0);
  expect(resume().stderr).toContain("recorded arguments differ");
  expect(screen("analyze", "--runs", dir).stderr).toContain("recorded arguments differ");
  expect(readFileSync(log, "utf8")).toBe('{"t":0.5,"temperaturesC":{}}\n');
  const legacy = { run: job.name, args: job.args };
  expect(() => checkInputs(job, legacy)).toThrow("recorded factor file differs");
  expect(() => checkInputs({ name: job.name, args: job.args }, legacy)).not.toThrow();
}, 660_000);

test("a labour curve requires four runnable labour pins and does not count failed final checks", () => {
  const dir = scratch(), path = join(dir, "factors.json"), out = join(dir, "jobs.json");
  const plan = () => screen("pairs", "--kind", "curve", "--factors", path, "--out", out);
  writeFileSync(path, JSON.stringify({ ...shipped, factors: shipped.factors.filter(f => f.id !== "labour") }));
  expect(plan().stderr).toContain("labour: no such factor");
  const labour = shipped.factors.find(f => f.id === "labour")!;
  writeFileSync(path, JSON.stringify({ ...shipped, factors: [{ ...labour, high: 1.25 }] }));
  expect(plan().stderr).toContain("labour=1.5: outside");
  writeFileSync(path, JSON.stringify({ ...shipped, factors: [labour] }));
  expect(plan().status).toBe(0);
  const jobs: ShiftJob[] = read(out);
  expect(jobs).toHaveLength(8);
  expect(new Set(jobs.map(j => j.args.find(a => a.startsWith("labour="))))).toEqual(
    new Set(["labour=0.75", "labour=1", "labour=1.25", "labour=1.5"]));
  for (const [i, job] of jobs.slice(0, 4).entries()) {
    const log = join(dir, job.name);
    writeFileSync(log + ".meta.json", JSON.stringify({ ...job, run: job.name, exit: i === 0 ? 1 : 0, wallS: 100 }));
    const final = { elapsed: 90, history: [], jobs: ["serve"], portions: { soup: 25, pasta: 25 },
      staffedHours: { cooks: i % 2 ? 2 : 1, robots: 2 }, workHours: { cooks: 1, robots: 1 } };
    writeFileSync(log + ".jsonl", JSON.stringify(final) + "\n" +
      (i === 0 ? JSON.stringify({ aborted: { t: 90, finalChecks: true, error: "portion check failed" } }) : ""));
  }
  const run = screen("analyze", "--runs", dir);
  expect(run.status, run.stderr).toBe(0);
  const result = read(join(dir, "analysis.json"));
  expect(result.failedChecks).toEqual([{ name: jobs[0]!.name, reason: "exit 1, portion check failed" }]);
  expect(result.curve.points).toEqual([{ x: 0.75, y: null }, { x: 1, y: 50 }, { x: 1.25, y: null }, { x: 1.5, y: null }]);
  expect(run.stdout).toContain("Too few completed pairs");
}, 300_000);

test("a bracket milestone printed just before a failed check supplies no comparison", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  const brackets = (...args: string[]) => spawnSync(process.execPath, [join(import.meta.dir, "shift_brackets.ts"), ...args],
    { encoding: "utf8", timeout: 60_000 });
  expect(brackets("jobs", "--out", out).status).toBe(0);
  const jobs: ShiftJob[] = read(out);
  for (const [i, job] of jobs.slice(0, 2).entries()) {
    const log = join(dir, job.name);
    writeFileSync(log + ".meta.json", JSON.stringify({ ...job, run: job.name, exit: i, wallS: 3 }));
    writeFileSync(log + ".jsonl", JSON.stringify({ elapsed: 10, history: [], jobs: ["pasta-in"],
      staffedHours: { cooks: 1, robots: 2 }, workHours: { cooks: 1 } }));
  }
  const run = brackets("table", "--runs", dir);
  expect(run.status, run.stderr).toBe(0);
  expect(read(join(dir, "bracket-table.json")).rows[0]).toMatchObject({
    mixed: { durationS: 10 }, control: null, breakEvenPct: null, note: expect.stringContaining("exit 1"),
  });
}, 180_000);
