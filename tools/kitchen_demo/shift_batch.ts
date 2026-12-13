/**
 * Run a batch of headless meal shifts (web/src/kitchen_service_mechanics.ts), a few at a time, each under the machine
 * envelope (scripts/lib/envelope.sh, E0, explicit wall limit), and keep every run's receipts in one directory:
 * `<name>.jsonl` (the runner's lines), `<name>.stderr.log`, and `<name>.meta.json` (arguments, start and end wall
 * times, exit status, commit and runner blob). Resume skips matching runs. Use a fresh output directory for a changed
 * job, revision or factor file so results from different studies stay separate. A failed worker does not prevent
 * later jobs from running. The command exits nonzero if any newly launched worker failed.
 *
 *   bun tools/kitchen_demo/shift_batch.ts --jobs jobs.json --out DIR [--parallel N] [--wall-s 3600] [--cores 2] [--mem-gib G]
 *     [--approval ROW] [--retry-from PREVIOUS] [--max-new N]
 *
 * To retry after worker failures, use --retry-from PREVIOUS with a fresh --out directory and the original jobs.
 * Copy matching exit-zero runs (including physical stalls) and the study plan. Run only failed or missing jobs.
 * Keep the previous directory intact. To resume the new batch, omit --retry-from.
 * Linux defaults to one 12 GiB worker with BUN_JSC_useWasmFastMemory=false unless set in the environment.
 * Other platforms use three at 5 GiB each. Use --max-new 2 --wall-s 1720 to run at most two more shifts
 * inside an hour. Repeat with the same jobs and output to advance through a longer study.
 *
 * `jobs.json`: `[{ "name": "labour-low-hybrid", "args": ["--mode", "hybrid", ...] }, ...]`. A wall limit above the E0 hour
 * needs `--approval`, an approved row of registries/compute_envelope.toml (e.g. R-E0-LONG-KITCHEN-2026-12-11), which
 * envelope.sh checks. Never deletes files.
 */
import { spawn, spawnSync } from "node:child_process";
import { closeSync, constants, copyFileSync, existsSync, mkdirSync, openSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { isDeepStrictEqual, parseArgs } from "node:util";
import { checkInputs, currentInputs, shiftPaths, shiftWorkerDefaults, type ShiftJob } from "./shift_inputs";

const { values } = parseArgs({
  options: {
    jobs: { type: "string" },
    out: { type: "string" },
    "retry-from": { type: "string" },
    "max-new": { type: "string" },
    parallel: { type: "string" },
    "wall-s": { type: "string", default: "3600" },
    cores: { type: "string", default: "2" },
    "mem-gib": { type: "string" },
    approval: { type: "string" },
  },
});
if (!values.jobs || !values.out) {
  console.error("usage: bun tools/kitchen_demo/shift_batch.ts --jobs jobs.json --out DIR [--retry-from PREVIOUS] [--max-new N] [--parallel N] [--wall-s S] [--cores C] [--mem-gib G] [--approval ROW]");
  process.exit(2);
}
const maxNew = Number(values["max-new"] ?? Number.MAX_SAFE_INTEGER);
if (!Number.isSafeInteger(maxNew) || maxNew < 1) throw new Error("--max-new needs a positive whole number");
const { parallel, memGiB, wasmFastMemory: defaultFastMemory } = shiftWorkerDefaults(process.platform, values.parallel);
const wasmFastMemory = process.env.BUN_JSC_useWasmFastMemory ?? defaultFastMemory;
const workerEnv = wasmFastMemory === undefined ? process.env : { ...process.env, BUN_JSC_useWasmFastMemory: wasmFastMemory };
const workerMemory = values["mem-gib"] ?? String(memGiB), wallS = Number(values["wall-s"]);
if (!(wallS > 0 && (wallS <= 3600 || values.approval))) throw new Error("--wall-s above the E0 hour needs --approval");
const repo = resolve(import.meta.dir, "../..");
const jobs: ShiftJob[] = await Bun.file(values.jobs).json();
const names = new Set<string>();
for (const job of jobs) {
  if (names.has(job.name)) throw new Error(`repeated job name ${job.name}`);
  if (!Array.isArray(job.args) || job.args.some((a) => typeof a !== "string")) throw new Error(`job ${job.name}: args must be strings`);
  names.add(job.name);
}
const out = resolve(values.out);
mkdirSync(out, { recursive: true });
const git = (...args: string[]) => {
  const result = spawnSync("git", ["-C", repo, ...args], { encoding: "utf8" });
  if (result.status !== 0 || !result.stdout.trim()) throw new Error(`cannot identify shift source: ${result.error ?? result.stderr}`);
  return result.stdout.trim();
};
// A frozen export of a commit (FROZEN_COMMIT at its root, no .git) names its commit; a checkout asks git.
const frozen = join(repo, "FROZEN_COMMIT"), archived = existsSync(frozen);
const runner = join(repo, "web/src/kitchen_service_mechanics.ts");
const commit = archived ? readFileSync(frozen, "utf8").trim() : git("rev-parse", "HEAD");
const blob = git("hash-object", runner);
const source = { commit, runnerBlob: blob };
const retry = values["retry-from"] ? realpathSync(values["retry-from"]) : undefined;
const reuse: [string, string][] = [];
function readBatchRecord(path: string) {
  const text = readFileSync(path, "utf8");
  try {
    return JSON.parse(text);
  } catch (cause) {
    throw new Error(`invalid JSON in ${path}`, { cause });
  }
}

if (retry) {
  const previous = join(retry, "plan.json"), next = join(out, "plan.json");
  if (!statSync(retry).isDirectory()) throw new Error("--retry-from needs a previous batch directory");
  if (retry === realpathSync(out) || existsSync(next)) throw new Error("--retry-from needs a fresh output directory");
  if (existsSync(previous)) {
    if (!isDeepStrictEqual(readBatchRecord(previous).jobs, jobs)) {
      throw new Error("--jobs differs from the previous plan");
    }
    reuse.push([previous, next]);
  }
}
let unversioned = false, previousFailures = 0;
// Check the entire list before launching any workers or opening a previous run for writing.
const pending = jobs.map(currentInputs).filter(job => {
  const paths = shiftPaths(out, job.name);
  if (retry && Object.values(paths).some(p => existsSync(p))) {
    throw new Error(`${job.name}: --retry-from needs a fresh output directory`);
  }
  const prior = retry ? shiftPaths(retry, job.name) : paths;
  if (!existsSync(prior.meta)) {
    // An interrupted batch, or a worker still running, may already have written observations.
    if (existsSync(paths.log) || existsSync(paths.err)) {
      throw new Error(`${job.name}: shift log without final metadata. Check the worker before retrying in a fresh directory`);
    }
    return true;
  }
  const meta = readBatchRecord(prior.meta);
  const legacy = !retry && meta.commit === undefined && meta.runnerBlob === undefined;
  checkInputs(job, meta, legacy ? undefined : source);
  if (retry && meta.exit !== 0) return true;
  if (!existsSync(prior.log)) throw new Error(`${job.name}: missing shift log`);
  if (retry) {
    if (!existsSync(prior.err)) throw new Error(`${job.name}: missing previous stderr log`);
    // Metadata comes last, so an interrupted copy cannot masquerade as a completed run.
    reuse.push([prior.log, paths.log], [prior.err, paths.err], [prior.meta, paths.meta]);
  }
  if (legacy) unversioned = true;
  if (meta.exit !== 0) previousFailures++;
  return false;
});
if (pending.length && unversioned) throw new Error("cannot extend unversioned runs with a new runner. Use a fresh output directory");
for (const [from, to] of reuse) copyFileSync(from, to, constants.COPYFILE_EXCL);
console.log(`${jobs.length} runs, ${jobs.length - pending.length} already done, ${parallel} at a time, ${workerMemory} GiB and ${wallS} s each`);
if (previousFailures) console.warn(`${previousFailures} previous failed runs retained for analysis`);

const failures: string[] = [];
function run(job: ShiftJob): Promise<void> {
  return new Promise((done) => {
    // A long batch may wait hours between planning and this worker's turn.
    currentInputs(job);
    if (!archived && (git("rev-parse", "HEAD") !== commit || git("hash-object", runner) !== blob)) {
      throw new Error(`${job.name}: shift source changed during the batch. Use a frozen export`);
    }
    const paths = shiftPaths(out, job.name);
    const log = openSync(paths.log, "wx");
    let err: number;
    try {
      err = openSync(paths.err, "wx");
    } catch (error) {
      closeSync(log);
      throw error;
    }
    const started = new Date(), t0 = performance.now();
    const child = spawn("sh", [join(repo, "scripts/lib/envelope.sh"), "run", "--class", "E0", "--cores", values.cores!,
      "--mem-gib", workerMemory, "--wall-s", String(wallS), ...(values.approval ? ["--approval", values.approval] : []),
      "--", "bun", runner,
      ...job.args, ...(job.factorSha256 ? ["--factor-sha256", job.factorSha256] : [])], { env: workerEnv, stdio: ["ignore", log, err] });
    child.on("close", (code, signal) => {
      closeSync(log);
      closeSync(err);
      const meta = { run: job.name, args: job.args, factorSha256: job.factorSha256, started: started.toISOString(), ended: new Date().toISOString(),
        wallS: (performance.now() - t0) / 1000, exit: code, signal, commit, runnerBlob: blob, wasmFastMemory, approval: values.approval ?? null };
      writeFileSync(paths.meta, JSON.stringify(meta) + "\n", { flag: "wx" });
      console.log(`${meta.ended} ${job.name}: exit ${code}${signal ? " " + signal : ""} after ${meta.wallS.toFixed(0)} s`);
      if (code !== 0) failures.push(job.name);
      done();
    });
  });
}

const queue = pending.slice(0, maxNew);
const selected = queue.length, deferred = pending.length - selected;
if (deferred) console.log(`${selected} selected, ${deferred} deferred. Resume with the same jobs and output, without --retry-from.`);
const results = await Promise.allSettled(Array.from({ length: Math.min(parallel, queue.length) }, async () => {
  for (let job = queue.shift(); job; job = queue.shift()) await run(job);
}));
for (const result of results) if (result.status === "rejected") throw result.reason;
if (failures.length) {
  console.error(`${failures.length} of ${selected} new runs failed: ${failures.join(", ")}`);
  process.exitCode = 1;
} else console.log(deferred ? "selected runs done" : "batch done");
