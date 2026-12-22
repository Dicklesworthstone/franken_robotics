import { expect, test } from "bun:test";
import { execFileSync, spawnSync, type SpawnSyncOptionsWithStringEncoding } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import shipped from "../../web/src/kitchen/shift_factors.json";
import { parseFactorFile, parsePins, resolveFactors } from "../../web/src/kitchen/shift_factors";
import { checkInputs, currentInputs, shiftPaths, shiftWorkerDefaults, type ShiftJob } from "./shift_inputs";
import { comparisonBands, divergenceInputs, divergenceTable } from "../../web/src/kitchen/shift_divergence";
import { summarizeShift } from "../../web/src/kitchen/shift_report";

const scratch = () => mkdtempSync(join(process.env.BIG_SCRATCH ?? process.env.TMPDIR ?? "/tmp", "frob-screen-"));
const read = (path: string) => JSON.parse(readFileSync(path, "utf8"));
const candidate = process.env.FROB_KITCHEN_WORLD_MODULE;
const worldModule = candidate ? ["--world-module", candidate] : [];
// A launch failure must never count as an expected refusal. In particular, Bun 1.4.0
// on macOS can exhaust spawnable descriptors scanning the whole checkout for a filter.
function runChild(exe: string, args: string[], options: SpawnSyncOptionsWithStringEncoding) {
  const child = spawnSync(exe, args, options);
  if (child.error && "code" in child.error && child.error.code === "EBADF") {
    throw new Error("Child launch failed. Run bun test ./tools/kitchen_demo/shift_screen.test.ts from the repo root " +
      "with the explicit ./ path to avoid repository-wide discovery.", { cause: child.error });
  }
  if (child.error) throw child.error;
  if (child.signal) throw new Error(`${args[0]} terminated by ${child.signal}: ${child.stderr}`);
  return child;
}
const screen = (...args: string[]) => runChild(process.execPath, [join(import.meta.dir, "shift_screen.ts"), ...args],
  { encoding: "utf8", timeout: 60_000 });
const brackets = (...args: string[]) => runChild(process.execPath, [join(import.meta.dir, "shift_brackets.ts"), ...args],
  { encoding: "utf8", timeout: 60_000 });

test("workers and analysis use the same local receipt names", () => {
  expect(shiftPaths("runs", "curve-labour1.5-human")).toEqual({
    meta: join("runs", "curve-labour1.5-human.meta.json"), log: join("runs", "curve-labour1.5-human.jsonl"),
    err: join("runs", "curve-labour1.5-human.stderr.log"),
  });
  for (const name of ["", "../other", "subdir/shift"]) expect(() => shiftPaths("runs", name)).toThrow("bad job name");
});

test("Linux workers avoid large Wasm reservations within the E0 batch budget", () => {
  expect(shiftWorkerDefaults("linux")).toEqual({ parallel: 1, memGiB: 12, wasmFastMemory: "false" });
  expect(shiftWorkerDefaults("linux", "2")).toEqual({ parallel: 2, memGiB: 7, wasmFastMemory: "false" });
  expect(shiftWorkerDefaults("darwin")).toEqual({ parallel: 3, memGiB: 5 });
  for (const n of [1, 2, 3, 4]) {
    const limits = shiftWorkerDefaults("linux", String(n));
    expect(limits.parallel).toBe(n);
    expect(limits.memGiB * n).toBeLessThan(16);
  }
  for (const n of ["0", "-1", "1.5", "5", "NaN"]) expect(() => shiftWorkerDefaults("linux", n)).toThrow("--parallel");
});

test("a single world shift uses the batch memory default and records all three robots' torques", () => {
  const dir = scratch(), name = "minestrone-hybrid-world-d3-2s";
  const { BUN_JSC_useWasmFastMemory: _, ...env } = process.env;
  const paths = shiftPaths(dir, name);
  const run = runChild("sh", [join(import.meta.dir, "world_shift.sh"), dir, "minestrone", "hybrid",
    "world", "3", "2", "--torque-readback", ...worldModule], {
    env: { ...env, WALL_S: "180", MEM_GIB: "6", CORES: "2" }, encoding: "utf8", timeout: 210_000,
  });
  expect(run.status, run.stderr + (existsSync(paths.err) ? readFileSync(paths.err, "utf8") : "")).toBe(0);
  const meta = read(paths.meta);
  expect(meta.wasmFastMemory).toBe(shiftWorkerDefaults(process.platform).wasmFastMemory);
  expect(meta.jscRamSize).toBe(process.env.BUN_JSC_forceRAMSize);
  expect(meta).toMatchObject({ exit: 0, physics: "world", readDelay: 3, mechanicsStepS: 1 / 30, outcome: "limit" });
  const shift = summarizeShift(readFileSync(paths.log, "utf8"));
  expect(shift.ticks).toBe(60);
  for (const [id, count] of [["g1-01", 29], ["optimus-01", 54], ["quad-arm-01", 19]] as const)
    expect(Object.keys(shift.torques?.[id] ?? {})).toHaveLength(count);
}, 240_000);

// A timed shift alone misses a finger strike during replanting. Run the
// milestone-specific bumper, pressure, release and opposed-grip checks.
function d2Milestone(job: "wash" | "board") {
  const seconds = job === "wash" ? "450" : "650";
  const wall = job === "wash" ? 840 : 1080;
  const dir = scratch(), paths = shiftPaths(dir, `minestrone-hybrid-world-d2-${seconds}s`);
  const run = runChild("sh", [join(import.meta.dir, "world_shift.sh"), dir, "minestrone", "hybrid",
    "world", "2", seconds, "--job", job, "--floor-zones", "shift", ...worldModule], {
    env: { ...process.env, WALL_S: String(wall), MEM_GIB: "3", CORES: "1" },
    encoding: "utf8", timeout: (wall + 30) * 1000,
  });
  expect(run.status, run.stderr + readFileSync(paths.err, "utf8")).toBe(0);
  expect(read(paths.meta).jscRamSize).toBe(process.env.BUN_JSC_forceRAMSize ?? "536870912");
  const shift = summarizeShift(readFileSync(paths.log, "utf8"));
  expect(shift).toMatchObject({ readDelayTicks: 2, outcome: "milestone", witnessedJob: job, falls: [], qpFailures: 0 });
  return shift;
}

test("D2 delivers the pantry base and the produce tray, then washes and releases the paddle", () => {
  const shift = d2Milestone("wash");
  const base = shift.jobs.find(job => job.id === "base");
  expect(base?.worker).toBe("quad-arm-01");
  expect(base?.atS).toBeLessThanOrEqual(120);
  expect(shift.jobs.find(job => job.id === "produce")?.worker).toBe("optimus-01");
  expect(shift.jobs.find(job => job.id === "wash")?.worker).toBe("optimus-01");
}, 900_000);

test("D2 holds the washed tray between opposing pads from pickup to board support", () => {
  const shift = d2Milestone("board");
  expect(shift.jobs.find(job => job.id === "board")?.worker).toBe("optimus-01");
  const trip = shift.boardTrip!;
  expect(trip.worker).toBe("optimus-01");
  expect(trip.carriedTicks).toBeGreaterThan(0);
  expect(trip.opposedTicks).toBe(trip.carriedTicks);
  expect(trip.travelM).toBeGreaterThan(8);
  expect(trip.support).toBeTruthy();
}, 1_140_000);

test("a coupled D2 shift records each motor on all three robots or identifies the legacy package", () => {
  const dir = scratch(), paths = shiftPaths(dir, "minestrone-hybrid-world-d2-2s");
  const run = runChild("sh", [join(import.meta.dir, "world_shift.sh"), dir, "minestrone", "hybrid",
    "world", "2", "2", "--floor-zones", "shift", "--torque-readback", "--drivetrains", ...worldModule], {
    env: { ...process.env, WALL_S: "180", MEM_GIB: "2", CORES: "1" }, encoding: "utf8", timeout: 210_000,
  });
  const err = run.stderr + readFileSync(paths.err, "utf8");
  // A candidate is required to solve. The shipped module may still predate the motor API.
  if (!candidate && !readFileSync(new URL("../../web/static/kitchen/world/frob_kitchen_world.js", import.meta.url),
      "utf8").includes("install_drivetrains")) {
    expect(run.status).toBe(1);
    expect(err).toContain("This kitchen world has no coupled drivetrains");
    expect(read(paths.meta).exit).toBe(1);
    return;
  }
  expect(run.status, err).toBe(0);
  const shift = summarizeShift(readFileSync(paths.log, "utf8"));
  expect(shift).toMatchObject({ ticks: 60, readDelayTicks: 2, outcome: "limit", falls: [] });
  const drives = shift.drivetrains!;
  expect(drives.substepS).toBe(0.0005);
  expect(run.stdout).toContain("0.5 ms substep");
  expect(drives.includesPlacement).toBe(true);
  expect(drives.robots).toHaveLength(3);
  for (const [id, n] of [["g1-01", 12], ["optimus-01", 12], ["quad-arm-01", 14]] as const) {
    const { motors } = drives.robots.find(robot => robot.id === id)!;
    expect(motors).toHaveLength(n);
    expect(new Set(motors.map(m => m.motor)).size).toBe(n);
    for (const m of motors) {
      expect(m.timeS).toBeGreaterThan(2);
      expect(Number.isFinite(m.windingC) && Number.isFinite(m.peakC)).toBe(true);
      expect(m.peakC).toBeGreaterThanOrEqual(m.windingC);
      for (const seconds of [m.deratedS, m.voltageLimitedS, m.clippedS]) {
        expect(seconds).toBeGreaterThanOrEqual(0);
        expect(seconds).toBeLessThanOrEqual(m.timeS);
      }
    }
    expect(motors.some(m => m.windingC > 25)).toBe(true);
  }
}, 240_000);

test.each(["2", "3"])("a %s GiB world shift keeps its first reading and the same motion with a smaller heap", mem => {
  const { BUN_JSC_forceRAMSize: _, ...env } = process.env;
  function run(hint?: string) {
    const dir = scratch(), paths = shiftPaths(dir, "minestrone-hybrid-world-d2-1s");
    const child = runChild("sh", [join(import.meta.dir, "world_shift.sh"), dir, "minestrone", "hybrid",
      "world", "2", "1", "--floor-zones", "shift", ...worldModule], {
      env: { ...env, ...(hint && { BUN_JSC_forceRAMSize: hint }), WALL_S: "180", MEM_GIB: mem, CORES: "1" },
      encoding: "utf8", timeout: 210_000,
    });
    expect(child.status, child.stderr + (existsSync(paths.err) ? readFileSync(paths.err, "utf8") : "")).toBe(0);
    expect(read(paths.meta)).toMatchObject({ jscRamSize: hint ?? "536870912", mechanicsStepS: 1 / 30, readDelay: 2 });
    const log = readFileSync(paths.log, "utf8");
    expect(summarizeShift(log.split("\n")[0]!)).toMatchObject({ physics: "world", menu: "minestrone", mode: "hybrid",
      readDelayTicks: 2, mechanicsStepS: 1 / 30, ticks: 1, outcome: "interrupted" });
    const result = summarizeShift(log);
    expect(result.ticks).toBe(30);
    expect(result.digest).toMatch(/^[0-9a-f]{16}$/);
    return result.digest;
  }
  expect(run()).toBe(run("402653184"));
}, 430_000);

test("a 3 GiB planar shift leaves the host heap default alone", () => {
  const { BUN_JSC_forceRAMSize: _, ...env } = process.env;
  const dir = scratch(), paths = shiftPaths(dir, "minestrone-hybrid-planar-1s");
  const run = runChild("sh", [join(import.meta.dir, "world_shift.sh"), dir, "minestrone", "hybrid",
    "planar", "0", "1"], {
    env: { ...env, WALL_S: "180", MEM_GIB: "3", CORES: "1" }, encoding: "utf8", timeout: 210_000,
  });
  expect(run.status, run.stderr + (existsSync(paths.err) ? readFileSync(paths.err, "utf8") : "")).toBe(0);
  const meta = read(paths.meta);
  expect(meta).toMatchObject({ exit: 0, physics: "planar", outcome: "limit" });
  expect(meta.jscRamSize).toBeUndefined();
}, 240_000);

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

test("world plans put every member on the shift's wet floor unless asked for a dry one", () => {
  const dir = scratch();
  const args = (name: string, ...extra: string[]) => {
    const out = join(dir, name + ".json"), run = screen("world", "--n", "2", "--seconds", "1", "--out", out, ...extra);
    expect(run.status, run.stderr).toBe(0);
    return read(out).map((job: ShiftJob) => job.args.slice(job.args.indexOf("--stop-at-fall") + 1));
  };
  const tail = (zones?: string) => ["--at", "step-rate=nominal", ...(zones ? ["--floor-zones", zones] : [])];
  expect(args("default")).toEqual([tail("shift"), tail("shift")]);
  expect(args("dry", "--floor-zones", "none")).toEqual([tail(), tail()]);
  expect(args("sink", "--floor-zones", "sink=0.14,dish=0.24")).toEqual([tail("sink=0.14,dish=0.24"), tail("sink=0.14,dish=0.24")]);
  const bad = screen("world", "--n", "1", "--out", join(dir, "bad.json"), "--floor-zones", "hall=0.2");
  expect(bad.status).not.toBe(0);
  expect(bad.stderr).toContain("Floor zones are");
  expect(existsSync(join(dir, "bad.json"))).toBe(false);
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
    writeFileSync(prefix + ".meta.json", JSON.stringify({ run: name, args, factorSha256, exit: seed === 1 ? 137 : 124, wallS: 60 }));
    writeFileSync(prefix + ".stderr.log", JSON.stringify({ schema: "frob.e2elog/1", event: "assert", script: "envelope",
      status: "fail", name: seed === 1 ? "envelope:memory" : "envelope:wall_time" }));
    writeFileSync(prefix + ".jsonl", line(seed, seed === 1 ? 31 : 32));
  }
  const run = analyze();
  expect(run.status, run.stderr).toBe(0);
  const { members, bound } = read(join(dir, "analysis.json"));
  expect(bound).toMatchObject({ n: 1, k: 0 });
  expect(members[0]).toMatchObject({ outcome: "memory", exposed: false, ticks: 31, values: { "read-delay": 2 } });
  expect(members[1]).toMatchObject({ outcome: "wall", exposed: true, ticks: 32, mechanicsStepS: 1 / 32 });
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
  const resume = () => runChild(process.execPath, [join(import.meta.dir, "shift_batch.ts"), "--jobs", out, "--out", dir],
    { encoding: "utf8", timeout: 60_000 });
  const same = resume();
  expect(same.status, same.stderr).toBe(0);
  expect(same.stdout).toContain("1 already done");
  writeFileSync(path, JSON.stringify({ ...shipped, factors: shipped.factors.slice(1) }));
  expect(resume().stderr).toContain("factor file changed since planning");
  const worker = runChild(process.execPath, [join(import.meta.dir, "../../web/src/kitchen_service_mechanics.ts"),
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

test("a historical batch can be analyzed together but never mixed with a different runner or commit", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  expect(screen("pairs", "--kind", "sign", "--n", "1", "--out", out).status).toBe(0);
  const jobs: ShiftJob[] = read(out);
  const old = { commit: "1".repeat(40), runnerBlob: "2".repeat(40) };
  const record = (job: ShiftJob, source = old) => {
    writeFileSync(join(dir, job.name + ".meta.json"), JSON.stringify({ ...job, run: job.name, ...source, exit: 124, wallS: 60 }));
    writeFileSync(join(dir, job.name + ".jsonl"), '{"t":0.5,"temperaturesC":{}}\n');
  };
  const analyze = () => screen("analyze", "--runs", dir);
  for (const job of jobs) record(job);
  const archived = analyze();
  expect(archived.status, archived.stderr).toBe(0);
  const resume = runChild(process.execPath, [join(import.meta.dir, "shift_batch.ts"), "--jobs", out, "--out", dir],
    { encoding: "utf8", timeout: 60_000 });
  expect(resume.status).not.toBe(0);
  expect(resume.stderr).toContain("recorded commit differs");
  record(jobs[1]!, { ...old, runnerBlob: "3".repeat(40) });
  expect(analyze().stderr).toContain("recorded runnerBlob differs");
  record(jobs[1]!, { ...old, commit: "4".repeat(40) });
  expect(analyze().stderr).toContain("recorded commit differs");
  expect(read(join(dir, "analysis.json")).source).toEqual(old);
}, 360_000);

test("resuming beside a running or interrupted worker preserves both streams", () => {
  const dir = scratch(), jobs = join(dir, "jobs.json"), log = join(dir, "started.jsonl"), err = join(dir, "started.stderr.log");
  writeFileSync(jobs, JSON.stringify([{ name: "started", args: ["--seconds", "1"] }]));
  const partial = '{"t":0.5,"temperaturesC":{}}\n{"t":0.';
  writeFileSync(log, partial);
  writeFileSync(err, "running\n");
  const resume = runChild(process.execPath, [join(import.meta.dir, "shift_batch.ts"), "--jobs", jobs, "--out", dir],
    { encoding: "utf8", timeout: 60_000 });
  expect(resume.status).not.toBe(0);
  expect(resume.stderr).toContain("shift log without final metadata");
  expect(readFileSync(log, "utf8")).toBe(partial);
  expect(readFileSync(err, "utf8")).toBe("running\n");
}, 90_000);

test("a failed worker makes the batch fail after the remaining jobs run and keep their receipts", () => {
  const dir = scratch(), jobs = join(dir, "jobs.json");
  const names = ["first", "second"];
  // Reject before loading the scene. Exercise the real child, envelope and exit handling.
  writeFileSync(jobs, JSON.stringify(names.map(name => ({ name, args: ["--seed", "1"] }))));
  const run = runChild(process.execPath, [join(import.meta.dir, "shift_batch.ts"), "--jobs", jobs, "--out", dir,
    "--parallel", "1", "--cores", "1", "--mem-gib", "2", "--wall-s", "90"], { encoding: "utf8", timeout: 240_000 });
  expect(run.status).toBe(1);
  expect(run.stderr).toContain("2 of 2 new runs failed");
  expect(run.stdout).not.toContain("batch done");
  for (const name of names) {
    expect(read(join(dir, name + ".meta.json"))).toMatchObject({ run: name, exit: 1 });
    expect(readFileSync(join(dir, name + ".stderr.log"), "utf8")).toContain("--seed and --at need a --factors file");
  }
}, 270_000);

test("bounded batches advance through the same jobs without touching deferred runs", () => {
  const dir = scratch(), path = join(dir, "jobs.json");
  const jobs = ["first", "second"].map(name => ({ name, args: ["--seed", "1"] }));
  writeFileSync(path, JSON.stringify(jobs));
  // macOS may have created an AppleDouble file alongside the plan on an external disk.
  const initialFiles = readdirSync(dir).sort();
  const batch = (n: string) => runChild(process.execPath, [join(import.meta.dir, "shift_batch.ts"), "--jobs", path,
    "--out", dir, "--max-new", n, "--cores", "1", "--wall-s", "90"], { encoding: "utf8", timeout: 120_000 });
  const invalid = batch("0");
  expect(invalid.status).not.toBe(0);
  expect(invalid.stderr).toContain("--max-new needs a positive whole number");
  expect(readdirSync(dir).sort()).toEqual(initialFiles);
  expect(readFileSync(path, "utf8")).toBe(JSON.stringify(jobs));
  const first = batch("1");
  expect(first.status, first.stderr).toBe(1);
  expect(first.stdout).toContain("1 deferred");
  expect(first.stderr).toContain("1 of 1 new runs failed: first");
  const meta = shiftPaths(dir, "first").meta;
  const before = readFileSync(meta);
  for (const file of Object.values(shiftPaths(dir, "second"))) expect(existsSync(file)).toBe(false);
  const second = batch("1");
  expect(second.status, second.stderr).toBe(1);
  expect(second.stdout).toContain("1 already done");
  expect(second.stderr).toContain("1 of 1 new runs failed: second");
  expect(readFileSync(meta)).toEqual(before);
  expect(read(path)).toEqual(jobs);
  for (const job of jobs) {
    const paths = shiftPaths(dir, job.name);
    expect(readFileSync(paths.err, "utf8")).toContain("--seed and --at need a --factors file");
    expect(read(paths.meta).wasmFastMemory).toBe(process.env.BUN_JSC_useWasmFastMemory ?? (process.platform === "linux" ? "false" : undefined));
  }
}, 360_000);

test("a fresh retry copies a checked stall and relaunches only failed and missing jobs", () => {
  const prior = scratch(), target = scratch(), jobsPath = join(prior, "jobs.json");
  const jobs = [{ name: "stalled", args: ["--complete"] }, { name: "failed", args: ["--seed", "2"] },
    { name: "missing", args: ["--seed", "3"] }];
  const plan = JSON.stringify({ jobs });
  writeFileSync(jobsPath, JSON.stringify(jobs));
  writeFileSync(join(prior, "plan.json"), plan);
  const repo = join(import.meta.dir, "../.."), frozen = join(repo, "FROZEN_COMMIT");
  const git = (...args: string[]) => execFileSync("git", ["-C", repo, ...args], { encoding: "utf8" }).trim();
  const commit = existsSync(frozen) ? readFileSync(frozen, "utf8").trim() : git("rev-parse", "HEAD");
  const runnerBlob = git("hash-object", "web/src/kitchen_service_mechanics.ts");
  // Synthetic prior outcomes. The two bad argument lists exercise actual worker launches below.
  const previous = (index: number, revision: string) => {
    const job = jobs[index]!, paths = shiftPaths(prior, job.name);
    writeFileSync(paths.meta, JSON.stringify({ run: job.name, args: job.args, exit: index, commit: revision, runnerBlob }));
    writeFileSync(paths.log, index ? "interrupted" : '{"history":[],"stall":{"t":901}}\n');
    writeFileSync(paths.err, "old stderr\n");
  };
  previous(0, commit);
  previous(1, "different-build");
  const retry = () => runChild(process.execPath, [join(import.meta.dir, "shift_batch.ts"), "--jobs", jobsPath,
    "--out", target, "--retry-from", prior, "--parallel", "1", "--cores", "1", "--mem-gib", "2", "--wall-s", "90"],
    { encoding: "utf8", timeout: 240_000 });
  expect(retry().stderr).toContain("recorded commit differs");
  expect(readdirSync(target)).toEqual([]);
  const truncated = shiftPaths(prior, "failed").meta;
  writeFileSync(truncated, '{"run":');
  const corrupt = retry();
  expect(corrupt.status).not.toBe(0);
  expect(corrupt.stderr).toMatch(/invalid JSON in [^\n]*failed\.meta\.json/);
  expect(readdirSync(target)).toEqual([]);
  previous(1, commit);
  const run = retry();
  expect(run.status, run.stderr).toBe(1);
  expect(run.stdout).toContain("3 runs, 1 already done, 1 at a time, 2 GiB");
  expect(run.stderr).toContain("2 of 2 new runs failed");
  expect(readFileSync(join(target, "plan.json"), "utf8")).toBe(plan);
  for (const file of readdirSync(prior).filter(name => name.startsWith("stalled."))) {
    expect(readFileSync(join(target, file))).toEqual(readFileSync(join(prior, file)));
  }
  for (const name of ["failed", "missing"]) {
    expect(readFileSync(shiftPaths(target, name).err, "utf8")).toContain("--seed and --at need a --factors file");
  }
  expect(readFileSync(shiftPaths(prior, "failed").log, "utf8")).toBe("interrupted");
  expect(retry().stderr).toContain("fresh output directory");
}, 420_000);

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

test("the curve report never bridges a missing pair or declares its interval clear", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  const plan = screen("pairs", "--kind", "curve", "--out", out);
  expect(plan.status, plan.stderr).toBe(0);
  const jobs: ShiftJob[] = read(out);
  // Synthetic receipts. The two measured pairs have opposite signs, but the
  // intermediate 1.0 multiple has no completed mixed shift.
  for (const [i, job] of jobs.entries()) {
    if (i === 2 || i >= 6) continue;
    const log = join(dir, job.name);
    writeFileSync(log + ".meta.json", JSON.stringify({ ...job, run: job.name, exit: 0, wallS: 100 }));
    writeFileSync(log + ".jsonl", JSON.stringify({ elapsed: 90, history: [], jobs: ["serve"],
      portions: { soup: 25, pasta: 25 }, staffedHours: { cooks: i % 2 ? 2 : i === 0 ? 1 : 3, robots: 2 },
      workHours: { cooks: 1, robots: 1 } }));
  }
  const run = screen("analyze", "--runs", dir);
  expect(run.status, run.stderr).toBe(0);
  const curve = read(join(dir, "analysis.json")).curve;
  expect(curve.points.map((p: { y: number | null }) => p.y)).toEqual([50, null, -50, null]);
  expect(curve.flip).toBeNull();
  expect(run.stdout).toContain("incomplete");
  expect(run.stdout).not.toContain("does not change sign");
}, 180_000);

test("the labour report lists every crossing and marks missing endpoints even with a measured flip", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  expect(screen("pairs", "--kind", "curve", "--out", out).status).toBe(0);
  const jobs: ShiftJob[] = read(out);
  const analyze = () => screen("analyze", "--runs", dir);
  const result = () => read(join(dir, "analysis.json")).curve;
  // Fixed observations alternate between +50% and -50% of one cook's rate.
  function record(i: number, labour = [0.75, 1, 1.25, 1.5][Math.floor(i / 2)]) {
    const job = jobs[i]!, paths = shiftPaths(dir, job.name);
    writeFileSync(paths.meta, JSON.stringify({ ...job, run: job.name, exit: 0, wallS: 100 }));
    writeFileSync(paths.log, JSON.stringify({ elapsed: 90, history: [], jobs: ["serve"],
      portions: { soup: 25, pasta: 25 }, factors: { seed: 1, values: { labour } },
      staffedHours: { cooks: i % 2 ? 2 : i % 4 === 0 ? 1 : 3, robots: i % 2 ? 0 : 2 },
      workHours: { cooks: 1, robots: 0 } }));
  }
  for (let i = 1; i < jobs.length; i++) record(i);
  const partial = analyze();
  expect(partial.status, partial.stderr).toBe(0);
  expect(partial.stdout).toContain("incomplete");
  expect(result()).toMatchObject({ flip: 1.125, crossings: [1.125, 1.375], measured: 3 });
  record(0);
  const full = analyze();
  expect(full.status, full.stderr).toBe(0);
  expect(full.stdout).toContain("0.875, 1.125, 1.375");
  expect(result()).toMatchObject({ flip: 0.875, crossings: [0.875, 1.125, 1.375], measured: 4 });
  record(0, 1);
  record(1, 1);
  expect(analyze().stderr).toContain("recorded labour");
  expect(result().measured).toBe(4);
}, 300_000);

test("an interrupted curve shift exposes the last pickup and stays out of the comparison", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  expect(screen("pairs", "--kind", "curve", "--out", out).status).toBe(0);
  const jobs: ShiftJob[] = read(out);
  const job = jobs[0]!, paths = shiftPaths(dir, job.name);
  writeFileSync(paths.meta, JSON.stringify({ ...job, run: job.name, exit: 124, wallS: 1720 }));
  writeFileSync(paths.log, JSON.stringify({ t: 1446, assign: [{ id: "load-veg", worker: "chef-prep", phase: "collect" }],
    contacts: [{ a: { agent: "chef-prep", link: "index_01_R" }, b: { fixture: "prep-table" } }] }) + '\n{"t":');
  const run = screen("analyze", "--runs", dir);
  expect(run.status, run.stderr).toBe(0);
  const result = read(join(dir, "analysis.json"));
  expect(result.unserved).toMatchObject([{ name: job.name, kind: "timeout", lastSampleS: 1446, atS: null }]);
  expect(result.curve.points[0].y).toBeNull();
  expect(run.stdout).toContain("wall timeout");
  expect(run.stdout).toContain("chef-prep load-veg/collect");
  expect(run.stdout).toContain("index_01_R against prep-table");
  expect(run.stdout).not.toContain("ended at 1446");
  writeFileSync(paths.meta, JSON.stringify({ ...job, run: job.name, exit: 137, wallS: 1720 }));
  const signal = screen("analyze", "--runs", dir);
  expect(signal.status, signal.stderr).toBe(0);
  expect(read(join(dir, "analysis.json")).unserved[0].kind).toBe("interrupted");
  writeFileSync(paths.err, JSON.stringify({schema: "frob.e2elog/1", script: "envelope", event: "assert",
    name: "envelope:memory", status: "fail"}));
  const limited = screen("analyze", "--runs", dir);
  expect(limited.status, limited.stderr).toBe(0);
  expect(limited.stdout).toContain("memory limit, last sample at 1446 s");
  expect(limited.stdout).toContain("chef-prep load-veg/collect");
  const stopped = read(join(dir, "analysis.json"));
  expect(stopped.unserved).toMatchObject([{name: job.name, kind: "memory", atS: null}]);
  expect(stopped.curve.points[0].y).toBeNull();
}, 180_000);

test("crew comparisons reject a self-pair and repeated observations in a saved plan", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  const pairs = (...args: string[]) => screen("pairs", "--kind", "sign", "--n", "1", "--out", out, ...args);
  expect(pairs("--mixed", "human", "--control", "human").stderr).toContain("distinct crews");
  expect(pairs().status).toBe(0);
  const path = join(dir, "plan.json"), plan = read(path);
  plan.jobs.push(...plan.jobs);
  writeFileSync(path, JSON.stringify(plan));
  const run = screen("analyze", "--runs", dir);
  expect(run.status).not.toBe(0);
  expect(run.stderr).toContain("duplicate run");
}, 240_000);

test("a renamed pair cannot turn four independent ensemble seeds into five panel observations", () => {
  const dir = scratch(), out = join(dir, "jobs.json"), path = join(dir, "plan.json"), panel = join(dir, "bands.json");
  expect(screen("pairs", "--kind", "ensemble", "--top", "labour", "--n", "4", "--out", out).status).toBe(0);
  const plan = read(path);
  // Even when both new file names and their metadata agree, these are still the draws for seed 1.
  for (const job of plan.jobs.slice(0, 2)) plan.jobs.push({ ...job, name: job.name.replace("-s1-", "-s5-") });
  writeFileSync(path, JSON.stringify(plan));
  const result = screen("analyze", "--runs", dir, "--bands-out", panel);
  expect(result.status).not.toBe(0);
  expect(result.stderr).toContain("ensemble-s5-hybrid: inconsistent seed or crew");
  expect(existsSync(panel)).toBe(false);
}, 120_000);

test("the bracket table compares distinct crews from one build and preserves the last valid table", () => {
  const dir = scratch(), out = join(dir, "jobs.json"), table = join(dir, "bracket-table.json");
  expect(brackets("jobs", "--out", out).status).toBe(0);
  const jobs: ShiftJob[] = read(out);
  const source = { commit: "1".repeat(40), runnerBlob: "2".repeat(40) };
  const record = (job: ShiftJob, commit: string) => {
    const paths = shiftPaths(dir, job.name);
    writeFileSync(paths.meta, JSON.stringify({ ...job, ...source, commit, run: job.name, exit: 0, wallS: 3 }));
    writeFileSync(paths.log, JSON.stringify({ elapsed: 10, history: [], jobs: ["pasta-in"],
      staffedHours: { cooks: 1, robots: 2 }, workHours: { cooks: 1 } }));
  };
  for (const job of jobs.slice(0, 2)) record(job, source.commit);
  const run = brackets("table", "--runs", dir);
  expect(run.status, run.stderr).toBe(0);
  const original = read(table), markdown = join(dir, "bracket-table.md"), originalText = readFileSync(markdown, "utf8");
  expect(original.rows[0]).toMatchObject({ mixed: { durationS: 10 }, control: { durationS: 10 } });
  record(jobs[1]!, "3".repeat(40));
  const mixed = brackets("table", "--runs", dir);
  expect(mixed.status).not.toBe(0);
  expect(mixed.stderr).toContain("recorded commit differs");
  const same = brackets("table", "--runs", dir, "--control", "hybrid");
  expect(same.status).not.toBe(0);
  expect(same.stderr).toContain("distinct crews");
  expect(read(table)).toEqual(original);
  expect(readFileSync(markdown, "utf8")).toBe(originalText);
  expect(original.source).toEqual(source);
}, 300_000);

test("a bracket milestone printed just before a failed check supplies no comparison", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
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

test("panel ranges use at least five matching, checked pairs and exclude unpaired extremes", () => {
  const dir = scratch(), out = join(dir, "jobs.json"), panel = join(dir, "bands.json");
  expect(screen("pairs", "--kind", "ensemble", "--top", "labour,step-rate", "--n", "7", "--out", out).status).toBe(0);
  const jobs: ShiftJob[] = read(out);
  const add = (seed: number, mode: "human" | "hybrid", elapsed: number, observedSeed = seed,
    labour: number | null = 0.75 + seed / 10, clock = seed > 5 ? 32 : 30) => {
    const job = jobs.find(j => j.name === `ensemble-s${seed}-${mode}`)!;
    const log = join(dir, job.name);
    writeFileSync(log + ".meta.json", JSON.stringify({ ...job, run: job.name, exit: 0, wallS: 50 }));
    writeFileSync(log + ".jsonl", JSON.stringify({
      elapsed, history: [{ id: "base", atS: mode === "hybrid" ? seed * 2 : 12, worker: "chef-prep" }],
      jobs: ["base", "serve"], portions: { soup: 25, pasta: 25 },
      factors: { seed: observedSeed, values: { labour, "step-rate": seed > 5 ? 32 : 30 } }, mechanicsStepS: 1 / clock,
      mode, menu: "minestrone", physics: "planar", opening: "storage",
      safety: mode === "human" ? { contactPoints: 30, byRobot: {} } :
        { contactPoints: seed * 10, byRobot: { dog: { collisionEvents: seed }, arm: { collisionEvents: 2 } } },
      carriedSoupSpilledKg: mode === "human" ? seed / 1000 : 0,
      staffedHours: { cooks: elapsed / 1800, robots: mode === "human" ? 0 : elapsed / 1200 },
      workHours: { cooks: 0.01, robots: 0 },
    }));
  };
  const analyze = () => screen("analyze", "--runs", dir, "--bands-out", panel);
  for (let i = 1; i <= 4; i++) {
    add(i, "hybrid", 97 + i);
    add(i, "human", 100);
  }
  // Both crews have five observations, only four matched seeds.
  add(6, "hybrid", 900);
  add(7, "human", 600);
  expect(analyze().status).toBe(0);
  expect(read(panel).bands).toEqual([]);
  add(5, "hybrid", 102);
  add(5, "human", 100);
  const run = analyze();
  expect(run.status, run.stderr).toBe(0);
  const exported = read(panel);
  expect(exported.bands).toContainEqual(expect.objectContaining({
    metric: "duration", crew: "mixed", n: 5, p10: 98.4, p50: 100, p90: 101.6, boundary: 100,
  }));
  expect(exported.bands).toContainEqual(expect.objectContaining({ metric: "breakEven", n: 5, boundary: 0 }));
  expect(exported.bands).toContainEqual(expect.objectContaining({
    metric: "contactPoints", crew: "mixed", n: 5, p10: 14, p50: 30, p90: 46, boundary: 30,
  }));
  expect(exported.bands).toContainEqual(expect.objectContaining({
    metric: "collisionEvents", crew: "mixed", n: 5, p50: 5,
  }));
  expect(exported.bands).toContainEqual(expect.objectContaining({
    metric: "spilledKg", crew: "control", n: 5, p50: 0.003,
  }));
  expect(exported.bands.some((b: { metric: string }) => b.metric === "falls")).toBe(false);
  expect(exported.bands.every((b: { n: number }) => b.n === 5)).toBe(true);
  const report = read(join(dir, "analysis.json"));
  expect(report.bands["mixed:durationS"].n).toBe(6);
  // The physics comparison needs absolute job times from each crew, even
  // when a run's partner is absent. It must not pool the two crews.
  const log = read(join(dir, "ensemble-s1-hybrid.jsonl"));
  const planar = divergenceInputs(JSON.stringify(log));
  const world = divergenceInputs(JSON.stringify({ ...log, physics: "world", history: [{ ...log.history[0], atS: 8 }] }));
  const bands = comparisonBands(planar, world, report);
  const rows = divergenceTable(planar, world, bands);
  expect(rows.find(r => r.output === "job base done at [s]")).toMatchObject({
    gap: 6, basis: "band", threshold: 8, flagged: false,
  });
  expect(rows.find(r => r.output === "dog collision events")).toMatchObject({ basis: "band", threshold: 4 });
  expect(bands.duration).toEqual(report.bands["mixed:durationS"]);
  expect(bands.contactPoints).toEqual(report.bands["mixed:contactPoints"]);
  expect(comparisonBands({ ...planar, mode: "human" }, { ...world, mode: "human" }, report)["job:base"])
    .toMatchObject({ p10: 12, p90: 12 });
  expect(report.matchedFactors).toEqual({
    labour: { distinct: 5, min: 0.85, max: 1.25 }, "step-rate": { distinct: 1, min: 30, max: 30 },
  });
  expect(run.stdout).toContain("step-rate stayed at 30");
  expect(exported.study.rates).toEqual([30]);
  expect(run.stdout).toContain("5 of 7 matching pairs");
  // A partial safety receipt cannot turn an unknown collision count into zero.
  const partial = join(dir, "ensemble-s5-hybrid.jsonl");
  const receipt = read(partial);
  receipt.safety.byRobot.arm.collisionEvents = null;
  writeFileSync(partial, JSON.stringify(receipt));
  expect(analyze().status).toBe(0);
  expect(read(panel).bands).toEqual(exported.bands.filter((b: { metric: string }) => b.metric !== "collisionEvents"));
  add(5, "hybrid", 102);
  expect(analyze().status).toBe(0);
  add(5, "human", 100, 2);
  expect(analyze().stderr).toContain("recorded seed 2 differs from planned seed 5");
  add(5, "human", 100, 5, 1.5);
  expect(analyze().stderr).toContain("factor values differ");
  // Two agreeing receipts can still omit the input under study or use the wrong clock.
  for (const mode of ["hybrid", "human"] as const) add(5, mode, 100, 5, 1, 32);
  expect(analyze().stderr).toContain("recorded clock");
  for (const mode of ["hybrid", "human"] as const) add(5, mode, 100, 5, null);
  expect(analyze().stderr).toContain("labour");
  expect(read(panel)).toEqual(exported);
}, 420_000);

function pairSettings(job: ShiftJob) {
  const seed = Number(job.args[job.args.indexOf("--seed") + 1]);
  const pins = parsePins(job.args.flatMap((arg, i) => arg === "--at" ? [job.args[i + 1]!] : []));
  return resolveFactors(parseFactorFile(shipped), seed, pins);
}

test("the default sign budget covers both clocks and a chunk reproduces the same pairs", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  const plan = (...args: string[]) => screen("pairs", "--kind", "sign", "--out", out, ...args);
  expect(plan().status).toBe(0);
  const jobs: ShiftJob[] = read(out);
  expect(jobs).toHaveLength(20);
  const rates: number[] = [];
  for (let i = 0; i < jobs.length; i += 2) {
    const mixed = pairSettings(jobs[i]!);
    expect(mixed).toEqual(pairSettings(jobs[i + 1]!));
    expect(mixed.how["start-offset"]).toBe("drawn");
    expect(mixed.how["start-jitter"]).toBe("drawn");
    rates.push(mixed.values["step-rate"]!);
  }
  expect(rates.filter(rate => rate === 30)).toHaveLength(5);
  expect(rates.filter(rate => rate === 32)).toHaveLength(5);
  expect(plan("--first-seed", "4", "--n", "3").status).toBe(0);
  expect(read(out)).toEqual(jobs.slice(6, 12));
}, 180_000);

test("six wins at one clock cannot stand in for missing shifts at the other clock", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  expect(screen("pairs", "--kind", "sign", "--n", "12", "--out", out).status).toBe(0);
  const jobs: ShiftJob[] = read(out);
  const analyze = () => screen("analyze", "--runs", dir);
  const result = () => read(join(dir, "analysis.json")).signTest;
  // Synthetic completed receipts deliberately reverse the difference at 32 Hz.
  const add = (job: ShiftJob, wrongClock = false) => {
    const mode = job.args[job.args.indexOf("--mode") + 1];
    const factors = pairSettings(job);
    const rate = factors.values["step-rate"]!;
    const elapsed = mode === "human" ? 100 : rate === 30 ? 95 : 105;
    const log = join(dir, job.name);
    writeFileSync(log + ".meta.json", JSON.stringify({ ...job, run: job.name, exit: 0, wallS: 50 }));
    writeFileSync(log + ".jsonl", JSON.stringify({
      elapsed, history: [], jobs: ["serve"], portions: { soup: 25, pasta: 25 },
      factors, mode, menu: "minestrone", physics: "planar", mechanicsStepS: 1 / (wrongClock ? 31 : rate),
      staffedHours: { cooks: elapsed / 1800, robots: mode === "human" ? 0 : elapsed / 1200 },
      workHours: { cooks: 0.01, robots: 0 },
    }));
  };
  const missing = jobs.filter(j => j.args.includes("step-rate=32") && j.name.endsWith("-human"));
  for (const job of jobs) if (!missing.includes(job)) add(job);
  const partial = analyze();
  expect(partial.status, partial.stderr).toBe(0);
  expect(result()).toMatchObject({ duration: null, staffed: null, missingRates: [32] });
  expect(result().byRate[0]).toMatchObject({ rate: 30, planned: 6, completed: 6, duration: { verdict: "negative" } });
  expect(result().byRate[1]).toMatchObject({ rate: 32, planned: 6, completed: 0, duration: null });
  expect(partial.stdout).toContain("32 Hz");
  for (const job of missing.slice(0, 5)) add(job);
  const small = analyze();
  expect(small.status, small.stderr).toBe(0);
  expect(small.stdout).toContain("too few non-tied pairs (5 of 6 needed");
  expect(result().byRate[1].staffed).toMatchObject({ positive: 5, minimumNonTies: 6, verdict: "too few non-tied pairs" });
  add(missing[5]!);
  const full = analyze();
  expect(full.status, full.stderr).toBe(0);
  expect(result().byRate[1].staffed.verdict).toBe("positive");
  expect(result().duration).toMatchObject({ positive: 6, negative: 6, p: 1 });
  expect(result().differences[0]).toMatchObject({ seed: 1, rate: 30, offset: 11 });
  add(jobs[0]!, true);
  expect(analyze().stderr).toContain("recorded clock");
}, 300_000);

test("no sign verdict without a matched result, even when the planner produced jobs", () => {
  const dir = scratch(), out = join(dir, "jobs.json");
  expect(screen("pairs", "--kind", "sign", "--n", "2", "--out", out).status).toBe(0);
  const run = screen("analyze", "--runs", dir);
  expect(run.status, run.stderr).toBe(0);
  expect(run.stdout).toContain("No completed pairs");
  expect(run.stdout).not.toContain("inside the spread");
  expect(read(join(dir, "analysis.json")).signTest).toMatchObject({ duration: null, staffed: null });
}, 180_000);

test("a scheduled sign study exports measured clock ranges without turning them into a crew verdict", () => {
  const dir = scratch(), path = join(dir, "jobs.json"), panel = join(dir, "bands.json");
  expect(screen("pairs", "--kind", "sign", "--n", "6", "--out", path).status).toBe(0);
  const jobs: ShiftJob[] = read(path);
  const analyze = () => screen("analyze", "--runs", dir, "--bands-out", panel);
  // Fixed test observations. Both crews are paid for the full shift.
  const source = { commit: "1".repeat(40), runnerBlob: "2".repeat(40) };
  const record = (job: ShiftJob, opening = "storage", missingWork = false) => {
    const factors = pairSettings(job), mode = job.args[job.args.indexOf("--mode") + 1];
    const elapsed = mode === "human" ? 100 : factors.values["step-rate"] === 30 ? 96 : 104;
    const paths = shiftPaths(dir, job.name);
    writeFileSync(paths.meta, JSON.stringify({ ...job, ...source, run: job.name, exit: 0, wallS: 2 }));
    writeFileSync(paths.log, JSON.stringify({
      elapsed, history: [], jobs: ["serve"], portions: { soup: 25, pasta: 25 }, opening, factors,
      mode, menu: "minestrone", physics: "planar", mechanicsStepS: 1 / factors.values["step-rate"]!,
      staffedHours: { cooks: elapsed / 1800, robots: mode === "human" ? 0 : elapsed / 1200 },
      workHours: { cooks: missingWork ? null : 0.01, robots: 0 },
    }));
  };
  for (const job of jobs.slice(0, -1)) record(job);
  expect(analyze().stderr).toContain("complete sign schedule");
  expect(existsSync(panel)).toBe(false);
  const last = jobs.at(-1)!;
  record(last);
  const full = analyze();
  expect(full.status, full.stderr).toBe(0);
  const exported = read(panel);
  expect(exported.study).toMatchObject({ ...source, kind: "sign", rates: [30, 32], seeds: [1, 2, 3, 4, 5, 6],
    factorSha256: last.factorSha256 });
  expect(exported.bands).toContainEqual(expect.objectContaining({
    metric: "duration", crew: "mixed", n: 6, p10: 96, p50: 100, p90: 104, boundary: 100,
  }));
  expect(exported.bands).toContainEqual(expect.objectContaining({ metric: "breakEven", n: 6, boundary: 0 }));
  expect(read(join(dir, "analysis.json")).signTest.duration).toMatchObject({ positive: 3, negative: 3, p: 1 });
  record(last, "pass");
  expect(analyze().stderr).toContain("storage");
  record(last, "storage", true);
  expect(analyze().stderr).toContain("measured times");
  expect(read(panel)).toEqual(exported);
}, 360_000);

test("balanced ensembles exercise every clock across seed chunks and reject a shared wrong clock", () => {
  const file = parseFactorFile(shipped);
  const plan = (seed: number, count: number, top = "labour,step-rate") => {
    const dir = scratch(), out = join(dir, "jobs.json");
    const run = screen("pairs", "--kind", "ensemble", "--top", top, "--balance-clocks", "--first-seed", String(seed),
      "--n", String(count), "--out", out);
    return { dir, out, run };
  };
  const { dir, out, run } = plan(0, 10);
  expect(run.status, run.stderr).toBe(0);
  const jobs: ShiftJob[] = read(out);
  expect(jobs).toHaveLength(20);
  expect([...read(plan(0, 3).out), ...read(plan(3, 7).out)]).toEqual(jobs);
  const record = (job: ShiftJob, wrong: boolean) => {
    const args = job.args, seed = Number(args[args.indexOf("--seed") + 1]), mode = args[args.indexOf("--mode") + 1];
    const factors = pairSettings(job);
    expect(factors.values["step-rate"]).toBe(seed % 2 ? 30 : 32);
    expect(factors.values.labour).toBe(resolveFactors(file, seed).values.labour);
    expect(factors.values["start-jitter"]).toBe(0);
    if (wrong) factors.values["step-rate"] = 30;
    const paths = shiftPaths(dir, job.name);
    writeFileSync(paths.meta, JSON.stringify({ ...job, run: job.name, exit: 0, wallS: 2 }));
    writeFileSync(paths.log, JSON.stringify({ mode, menu: "minestrone", physics: "planar", opening: "storage",
      jobs: ["serve"], portions: { soup: 25, pasta: 25 }, history: [], factors, mechanicsStepS: 1 / factors.values["step-rate"]!,
      elapsed: 100 + seed, staffedHours: { cooks: 1, robots: mode === "hybrid" ? 1 : 0 }, workHours: { cooks: 0.1 } }));
  };
  const panel = join(dir, "bands.json");
  const analyze = () => screen("analyze", "--runs", dir, "--bands-out", panel);
  // A balanced plan can still lose every control on one clock. Its surviving
  // pairs clear the five-pair panel threshold but cannot represent both rates.
  for (const job of jobs.filter(j => j.args.includes("step-rate=30"))) record(job, false);
  const partial = screen("analyze", "--runs", dir);
  expect(partial.status, partial.stderr).toBe(0);
  expect(read(join(dir, "analysis.json")).clockCoverage).toEqual([
    { rate: 30, planned: 5, matched: 5 }, { rate: 32, planned: 5, matched: 0 },
  ]);
  expect(analyze().stderr).toContain("complete balanced");
  expect(existsSync(panel)).toBe(false);
  for (const job of jobs.filter(j => j.args.includes("step-rate=32"))) record(job, job.name.startsWith("ensemble-s0-"));
  expect(analyze().stderr).toContain("balanced clock");
  expect(existsSync(panel)).toBe(false);
  for (const job of jobs.slice(0, 2)) record(job, false);
  const ok = analyze();
  expect(ok.status, ok.stderr).toBe(0);
  expect(ok.stdout).toContain("| falls | mixed | 0.000 | 0.000 | 0.000 | 10 | – |");
  expect(ok.stdout).toContain("| scene contact points | mixed | – | – | – | 0 | – |");
  expect(ok.stdout).not.toMatch(/NaN|Infinity/);
  expect(read(panel).study.rates).toEqual([30, 32]);
  expect(read(panel).study.balancedRates).toEqual([30, 32]);
  expect(read(join(dir, "analysis.json")).matchedFactors["step-rate"].distinct).toBe(2);
  expect(plan(1, 2, "labour").run.stderr).toContain("step-rate");
}, 120_000);

test("a measured Morris screen drives runnable pairs for the requested output without hand-picked pins", () => {
  const dir = scratch(), out = join(dir, "jobs.json"), path = join(dir, "factors.json");
  const file = parseFactorFile({ ...shipped, factors: shipped.factors.filter(f =>
    ["labour", "tare", "step-rate", "read-delay"].includes(f.id)) });
  writeFileSync(path, JSON.stringify(file));
  const plan = screen("morris", "--factors", path, "--r", "2", "--seed", "5", "--menu", "soup-and-broccoli", "--out", out);
  expect(plan.status, plan.stderr).toBe(0);
  const jobs: ShiftJob[] = read(out), originalPlan = read(join(dir, "plan.json"));
  expect(jobs).toHaveLength(8);
  const settings = (job: ShiftJob) => resolveFactors(file, Number(job.args[job.args.indexOf("--seed") + 1]),
    parsePins(job.args.flatMap((arg, i) => arg === "--at" ? [job.args[i + 1]!] : [])));
  // Fixed response surface. The full labour bracket moves duration by 12 s, the clock by 10 s.
  // Only the clock moves staffed time. Work is constant. No live service is implied.
  const record = (job: ShiftJob, fault?: "tare" | "clock" | "side") => {
    const paths = shiftPaths(dir, job.name), factors = settings(job), v = factors.values;
    const rate = Number(v["step-rate"]), elapsed = 100 + 16 * (Number(v.labour) - 0.75) + 5 * (rate - 30);
    if (fault === "tare") v.tare = 99;
    writeFileSync(paths.meta, JSON.stringify({ ...job, run: job.name, exit: 0, wallS: 5 }));
    writeFileSync(paths.log, JSON.stringify({ menu: "soup-and-broccoli", mode: "hybrid", physics: "planar",
      jobs: fault === "side" ? ["serve"] : ["serve", "broccoli-serve"], history: [],
      portions: { soup: 25, pasta: 25, broccoli: fault === "side" ? 0 : 25 }, elapsed, factors,
      mechanicsStepS: 1 / (fault === "clock" ? 31 : rate),
      staffedHours: { cooks: (400 + 10 * (rate - 30)) / 3600, robots: 1 }, workHours: { cooks: 0.02 } }));
  };
  const next = (output: string, target: string) => screen("analyze", "--runs", dir, "--factors", path,
    "--ensemble-out", target, "--rank-by", output, "--take", "1", "--first-seed", "9", "--n", "2");
  const followOn = join(dir, "paired", "duration"), target = join(followOn, "jobs.json");
  for (const job of jobs.slice(1)) record(job);
  expect(next("durationS", target).stderr).toContain("incomplete");
  const first = jobs[0]!;
  expect(screen("analyze", "--runs", dir).status).toBe(0);
  expect(read(join(dir, "analysis.json")).morris.durationS.variance.shares).toBeNull();
  record(first, "tare");
  expect(next("durationS", target).stderr).toContain("tare");
  record(first, "clock");
  expect(next("durationS", target).stderr).toContain("recorded clock");
  record(first, "side");
  expect(next("durationS", target).stderr).toContain("incomplete");
  expect(existsSync(followOn)).toBe(false);
  record(first);
  const duration = next("durationS", target);
  expect(duration.status, duration.stderr).toBe(0);
  const analysis = read(join(dir, "analysis.json"));
  expect(analysis.morris.durationS.shares.labour).toBeCloseTo(144 / 244, 10);
  expect(analysis.morris.durationS.variance.shares.tare).toBe(0);
  expect(analysis.morris.staffedCookS.variance.shares.labour).toBe(0);
  expect(analysis.morris.cookWorkS.variance).toMatchObject({ total: 0, shares: null });
  expect(duration.stdout).toContain("variance %");
  const balanced = join(scratch(), "jobs.json");
  const scheduled = screen("analyze", "--runs", dir, "--factors", path, "--ensemble-out", balanced, "--balance-clocks");
  expect(scheduled.status, scheduled.stderr).toBe(0);
  expect(read(balanced).map((job: ShiftJob) => settings(job).values["step-rate"])).toEqual(
    Array.from({ length: 20 }, (_, i) => i % 4 < 2 ? 30 : 32));
  expect(analysis.morris.durationS.insensitive).toEqual(["tare"]);
  const pairs: ShiftJob[] = read(target);
  expect(read(join(followOn, "plan.json")).jobs).toEqual(pairs);
  expect(pairs.map(j => j.name)).toEqual(["ensemble-s9-hybrid", "ensemble-s9-human", "ensemble-s10-hybrid", "ensemble-s10-human"]);
  expect(settings(pairs[0]!)).toEqual(settings(pairs[1]!));
  for (const job of pairs) {
    expect(settings(job).how).toEqual({ labour: "drawn", tare: "pinned", "step-rate": "pinned", "read-delay": "pinned" });
    expect(job.args).toContain("soup-and-broccoli");
    expect(currentInputs(job).factorSha256).toBe(first.factorSha256);
  }
  const other = join(scratch(), "jobs.json");
  const staffed = next("staffedCookS", other);
  expect(staffed.status, staffed.stderr).toBe(0);
  expect(settings(read(other)[0]).how["step-rate"]).toBe("drawn");
  expect(next("cookWorkS", target).stderr).toContain("no sensitive factors");
  expect(next("staffedCookS", target).stderr).toContain("unused destination");
  expect(read(target)).toEqual(pairs);
  expect(next("durationS", out).stderr).toContain("separate");
  expect(read(out)).toEqual(jobs);
  expect(read(join(dir, "plan.json"))).toEqual(originalPlan);
  const damaged = structuredClone(originalPlan);
  damaged.design.trajectories[0].moved.reverse();
  writeFileSync(join(dir, "plan.json"), JSON.stringify(damaged));
  expect(screen("analyze", "--runs", dir).stderr).toContain("Morris design");
  writeFileSync(join(dir, "plan.json"), JSON.stringify(originalPlan));
  const log = shiftPaths(dir, first.name).log, incomplete = read(log);
  incomplete.staffedHours.cooks = null;
  writeFileSync(log, JSON.stringify(incomplete));
  expect(screen("analyze", "--runs", dir).status).toBe(0);
  expect(read(join(dir, "analysis.json")).morris.staffedCookS.variance.total).toBeNull();
  record(first);
  writeFileSync(path, JSON.stringify(file, null, 2));
  expect(next("durationS", join(scratch(), "jobs.json")).stderr).toContain("factor file");
}, 660_000);
