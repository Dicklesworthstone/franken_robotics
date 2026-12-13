/**
 * The one-at-a-time factor bracket check of the headless meal shift (frob-kitchen-shift-seeded-factors-w8uad).
 *
 *   bun tools/kitchen_demo/shift_brackets.ts jobs  --out jobs.json [plan options]
 *   bun tools/kitchen_demo/shift_brackets.ts table --runs DIR       [plan options]
 *
 * `jobs` writes the batch for tools/kitchen_demo/shift_batch.ts; `table` reads the batch's receipts and prints the
 * bracket table (factor, end, value, seed, durations, staffed cook time, break-even) as Markdown and JSON.
 * Plan options: --menu (minestrone) --mixed (hybrid) --control (human) --job (pasta-in) --world-job (base) --seed (1)
 * --limit-s (3000) --world-limit-s (900) --factors (web/src/kitchen/shift_factors.json).
 */
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { checkInputs, shiftPaths, studyFactors, type ShiftSource } from "./shift_inputs";
import { bracketJobs, bracketMarkdown, bracketRows, runOutputs, type BracketPlan, type RunOutputs } from "../../web/src/kitchen/shift_stats";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    out: { type: "string" }, runs: { type: "string" },
    menu: { type: "string", default: "minestrone" }, mixed: { type: "string", default: "hybrid" },
    control: { type: "string", default: "human" }, job: { type: "string", default: "pasta-in" },
    "world-job": { type: "string", default: "base" }, seed: { type: "string", default: "1" },
    "limit-s": { type: "string", default: "3000" }, "world-limit-s": { type: "string", default: "900" },
    factors: { type: "string", default: resolve(import.meta.dir, "../../web/src/kitchen/shift_factors.json") },
  },
});
const plan: BracketPlan = { menu: values.menu!, mixed: values.mixed!, control: values.control!, job: values.job!,
  worldJob: values["world-job"]!, limitS: Number(values["limit-s"]), worldLimitS: Number(values["world-limit-s"]),
  seed: Number(values.seed), factorsPath: resolve(values.factors!) };
if (!plan.mixed || !plan.control || plan.mixed === plan.control) throw new Error("brackets: --mixed and --control must name distinct crews");
const { file, factorSha256 } = studyFactors(plan.factorsPath);
const jobs = bracketJobs(file, plan).map(job => ({ ...job, factorSha256 }));

if (positionals[0] === "jobs" && values.out) {
  writeFileSync(values.out, JSON.stringify(jobs, null, 1) + "\n");
  console.log(`${jobs.length} runs written to ${values.out}`);
} else if (positionals[0] === "table" && values.runs) {
  const runs = new Map<string, { outputs: RunOutputs | null; note: string; values: Record<string, number> }>();
  let source: ShiftSource | undefined;
  for (const job of jobs) {
    const paths = shiftPaths(values.runs, job.name);
    if (!existsSync(paths.meta)) continue;
    const meta = JSON.parse(readFileSync(paths.meta, "utf8"));
    source = checkInputs(job, meta, source);
    const lines = readFileSync(paths.log, "utf8").split("\n").filter((l) => l.startsWith("{")).flatMap((l) => {
      try { return [JSON.parse(l)]; } catch { return []; }
    });
    const final = lines.findLast((l) => "history" in l), aborted = lines.findLast((l) => "aborted" in l);
    const notes = [`exit ${meta.exit}, ${Math.round(meta.wallS)} s wall`];
    if (final?.stall) notes.push(`stalled at ${final.stall.t.toFixed(0)} s (${final.stall.assignments.map((a: { job: string; worker: string }) => a.job + "/" + a.worker).join(", ")})`);
    if (aborted) notes.push(`${aborted.aborted.finalChecks ? "check failed" : "aborted"}: ${aborted.aborted.error.slice(0, 120)}`);
    if (final?.world?.falls?.length) notes.push(`${final.world.falls.length} falls`);
    const reached = final && (final.jobs as string[]).includes(job.args[job.args.indexOf("--job") + 1]!);
    if (final && !reached) notes.push("milestone not reached");
    runs.set(job.name, { outputs: reached && meta.exit === 0 && !aborted ? runOutputs(final) : null,
      note: notes.join("; "), values: final?.factors?.values ?? {} });
  }
  const rows = bracketRows(file, plan, runs);
  const md = bracketMarkdown(rows, plan);
  writeFileSync(join(values.runs, "bracket-table.md"), md);
  writeFileSync(join(values.runs, "bracket-table.json"), JSON.stringify({ plan, source, rows }, null, 1) + "\n");
  console.log(md);
} else {
  console.error("usage: shift_brackets.ts jobs --out jobs.json | table --runs DIR [plan options]");
  process.exit(2);
}
