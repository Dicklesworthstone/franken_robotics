/**
 * Run a batch of headless meal shifts (web/src/kitchen_service_mechanics.ts), a few at a time, each under the machine
 * envelope (scripts/lib/envelope.sh, E0, explicit wall limit), and keep every run's receipts in one directory:
 * `<name>.jsonl` (the runner's lines), `<name>.stderr.log`, and `<name>.meta.json` (arguments, start and end wall
 * times, exit status, commit and runner blob). Resume skips matching runs. Use a fresh output directory for a changed
 * job or factor file so results from different studies stay separate.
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
import { checkInputs, currentInputs, type ShiftJob } from "./shift_inputs";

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
  if (!/^[A-Za-z0-9._-]+$/.test(job.name) || names.has(job.name)) throw new Error(`bad or repeated job name ${job.name}`);
  if (!Array.isArray(job.args) || job.args.some((a) => typeof a !== "string")) throw new Error(`job ${job.name}: args must be strings`);
  names.add(job.name);
}
const out = resolve(values.out);
mkdirSync(out, { recursive: true });
const git = (...args: string[]) => spawnSync("git", ["-C", repo, ...args], { encoding: "utf8" }).stdout.trim();
// A frozen export of a commit (FROZEN_COMMIT at its root, no .git) names its commit; a checkout asks git.
const frozen = join(repo, "FROZEN_COMMIT");
const commit = existsSync(frozen) ? readFileSync(frozen, "utf8").trim() : git("rev-parse", "HEAD");
const blob = git("hash-object", join(repo, "web/src/kitchen_service_mechanics.ts"));
// Check the entire list before launching any workers or opening a previous run for writing.
const pending = jobs.map(currentInputs).filter(job => {
  const path = join(out, job.name + ".meta.json");
  if (!existsSync(path)) return true;
  const meta = JSON.parse(readFileSync(path, "utf8"));
  checkInputs(job, meta);
  if (!existsSync(join(out, job.name + ".jsonl"))) throw new Error(`${job.name}: missing shift log`);
  return false;
});
console.log(`${jobs.length} runs, ${jobs.length - pending.length} already done, ${parallel} at a time, wall limit ${wallS} s each`);

function run(job: ShiftJob): Promise<void> {
  return new Promise((done) => {
    // A long batch may wait hours between planning and this worker's turn.
    currentInputs(job);
    const log = openSync(join(out, job.name + ".jsonl"), "w"), err = openSync(join(out, job.name + ".stderr.log"), "w");
    const started = new Date(), t0 = performance.now();
    const child = spawn("sh", [join(repo, "scripts/lib/envelope.sh"), "run", "--class", "E0", "--cores", values.cores!,
      "--mem-gib", values["mem-gib"]!, "--wall-s", String(wallS), ...(values.approval ? ["--approval", values.approval] : []),
      "--", "bun", join(repo, "web/src/kitchen_service_mechanics.ts"),
      ...job.args, ...(job.factorSha256 ? ["--factor-sha256", job.factorSha256] : [])], { stdio: ["ignore", log, err] });
    child.on("close", (code, signal) => {
      closeSync(log);
      closeSync(err);
      const meta = { run: job.name, args: job.args, factorSha256: job.factorSha256, started: started.toISOString(), ended: new Date().toISOString(),
        wallS: (performance.now() - t0) / 1000, exit: code, signal, commit, runnerBlob: blob, approval: values.approval ?? null };
      writeFileSync(join(out, job.name + ".meta.json"), JSON.stringify(meta) + "\n");
      console.log(`${meta.ended} ${job.name}: exit ${code}${signal ? " " + signal : ""} after ${meta.wallS.toFixed(0)} s`);
      done();
    });
  });
}

const queue = [...pending];
const results = await Promise.allSettled(Array.from({ length: Math.min(parallel, queue.length) }, async () => {
  for (let job = queue.shift(); job; job = queue.shift()) await run(job);
}));
for (const result of results) if (result.status === "rejected") throw result.reason;
console.log("batch done");
