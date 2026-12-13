/**
 * Run a batch of headless meal shifts (web/src/kitchen_service_mechanics.ts), a few at a time, each under the machine
 * envelope (scripts/lib/envelope.sh, E0, explicit wall limit), and keep every run's receipts in one directory:
 * `<name>.jsonl` (the runner's lines), `<name>.stderr.log`, and `<name>.meta.json` (arguments, start and end wall
 * times, exit status, commit and runner blob). Resume skips matching runs. Use a fresh output directory for a changed
 * job, revision or factor file so results from different studies stay separate. A failed worker does not prevent
 * later jobs from running. The command exits nonzero if any newly launched worker failed.
 *
 *   bun tools/kitchen_demo/shift_batch.ts --jobs jobs.json --out DIR [--parallel 3] [--wall-s 3600] [--cores 2] [--mem-gib 5]
 *     [--approval ROW]
 *
 * `jobs.json`: `[{ "name": "labour-low-hybrid", "args": ["--mode", "hybrid", ...] }, ...]`. A wall limit above the E0 hour
 * needs `--approval`, an approved row of registries/compute_envelope.toml (e.g. R-E0-LONG-KITCHEN-2026-12-11), which
 * envelope.sh checks. Never deletes files.
 */
import { spawn, spawnSync } from "node:child_process";
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { checkInputs, currentInputs, shiftPaths, type ShiftJob } from "./shift_inputs";

const { values } = parseArgs({
  options: {
    jobs: { type: "string" },
    out: { type: "string" },
    parallel: { type: "string", default: "3" },
    "wall-s": { type: "string", default: "3600" },
    cores: { type: "string", default: "2" },
    "mem-gib": { type: "string", default: "5" },
    approval: { type: "string" },
  },
});
if (!values.jobs || !values.out) {
  console.error("usage: bun tools/kitchen_demo/shift_batch.ts --jobs jobs.json --out DIR [--parallel N] [--wall-s S] [--cores C] [--mem-gib G] [--approval ROW]");
  process.exit(2);
}
const parallel = Number(values.parallel), wallS = Number(values["wall-s"]);
if (!(Number.isInteger(parallel) && parallel >= 1 && parallel <= 4)) throw new Error("--parallel is 1 to 4");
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
let unversioned = false, previousFailures = 0;
// Check the entire list before launching any workers or opening a previous run for writing.
const pending = jobs.map(currentInputs).filter(job => {
  const paths = shiftPaths(out, job.name);
  if (!existsSync(paths.meta)) {
    // An interrupted batch, or a worker still running, may already have written observations.
    if (existsSync(paths.log) || existsSync(paths.err)) {
      throw new Error(`${job.name}: shift log without final metadata. Check the worker before retrying in a fresh directory`);
    }
    return true;
  }
  const meta = JSON.parse(readFileSync(paths.meta, "utf8"));
  const legacy = meta.commit === undefined && meta.runnerBlob === undefined;
  checkInputs(job, meta, legacy ? undefined : { commit, runnerBlob: blob });
  if (legacy) unversioned = true;
  if (meta.exit !== 0) previousFailures++;
  if (!existsSync(paths.log)) throw new Error(`${job.name}: missing shift log`);
  return false;
});
if (pending.length && unversioned) throw new Error("cannot extend unversioned runs with a new runner. Use a fresh output directory");
console.log(`${jobs.length} runs, ${jobs.length - pending.length} already done, ${parallel} at a time, wall limit ${wallS} s each`);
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
      "--mem-gib", values["mem-gib"]!, "--wall-s", String(wallS), ...(values.approval ? ["--approval", values.approval] : []),
      "--", "bun", runner,
      ...job.args, ...(job.factorSha256 ? ["--factor-sha256", job.factorSha256] : [])], { stdio: ["ignore", log, err] });
    child.on("close", (code, signal) => {
      closeSync(log);
      closeSync(err);
      const meta = { run: job.name, args: job.args, factorSha256: job.factorSha256, started: started.toISOString(), ended: new Date().toISOString(),
        wallS: (performance.now() - t0) / 1000, exit: code, signal, commit, runnerBlob: blob, approval: values.approval ?? null };
      writeFileSync(paths.meta, JSON.stringify(meta) + "\n", { flag: "wx" });
      console.log(`${meta.ended} ${job.name}: exit ${code}${signal ? " " + signal : ""} after ${meta.wallS.toFixed(0)} s`);
      if (code !== 0) failures.push(job.name);
      done();
    });
  });
}

const queue = [...pending];
const results = await Promise.allSettled(Array.from({ length: Math.min(parallel, queue.length) }, async () => {
  for (let job = queue.shift(); job; job = queue.shift()) await run(job);
}));
for (const result of results) if (result.status === "rejected") throw result.reason;
if (failures.length) {
  console.error(`${failures.length} of ${pending.length} new runs failed: ${failures.join(", ")}`);
  process.exitCode = 1;
} else console.log("batch done");
