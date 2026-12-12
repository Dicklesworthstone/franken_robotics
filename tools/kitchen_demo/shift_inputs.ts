/** Keep a resumed shift and its analysis tied to the inputs that produced the run. */
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { parseFactorFile } from "../../web/src/kitchen/shift_factors";
import type { BatchJob } from "../../web/src/kitchen/shift_stats";

export type ShiftJob = BatchJob & { factorSha256?: string };

const sha256 = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");

export function studyFactors(path: string) {
  const bytes = readFileSync(path);
  return { file: parseFactorFile(JSON.parse(bytes.toString("utf8"))), factorSha256: sha256(bytes) };
}

/** Hand-written job lists may lack a planned hash. Record the file actually supplied in either case. */
export function currentInputs(job: ShiftJob): ShiftJob {
  const i = job.args.findLastIndex(a => a === "--factors" || a.startsWith("--factors="));
  const path = i < 0 ? undefined : job.args[i] === "--factors" ? job.args[i + 1] : job.args[i]!.slice("--factors=".length);
  const factorSha256 = path ? sha256(readFileSync(path)) : undefined;
  if (job.factorSha256 !== undefined && job.factorSha256 !== factorSha256) {
    throw new Error(`${job.name}: factor file changed since planning`);
  }
  return { ...job, factorSha256 };
}

/** Historical batches recorded arguments alone. Archived plans need no live factor file for analysis. */
export function checkInputs(job: ShiftJob, meta: { run: string; args: string[]; factorSha256?: string }) {
  if (meta.run !== job.name || !Array.isArray(meta.args) || meta.args.length !== job.args.length ||
      job.args.some((arg, i) => arg !== meta.args[i])) {
    throw new Error(`${job.name}: recorded arguments differ from the planned shift`);
  }
  if (job.factorSha256 !== undefined && job.factorSha256 !== meta.factorSha256) {
    throw new Error(`${job.name}: recorded factor file differs from the planned shift`);
  }
}
