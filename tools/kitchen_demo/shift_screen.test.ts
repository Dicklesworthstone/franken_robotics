import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import shipped from "../../web/src/kitchen/shift_factors.json";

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
  for (const seed of [1, 2]) {
    const prefix = join(dir, "world-s" + seed);
    writeFileSync(prefix + ".meta.json", JSON.stringify({ exit: 124, wallS: 60 }));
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
