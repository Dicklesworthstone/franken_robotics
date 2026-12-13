/** Keep a resumed shift and its analysis tied to the inputs that produced the run. */
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { parseFactorFile } from "../../web/src/kitchen/shift_factors";
import type { BatchJob } from "../../web/src/kitchen/shift_stats";

export type ShiftJob = BatchJob & { factorSha256?: string };
export type ShiftSource = { commit?: string; runnerBlob?: string };

/** Linux also caps virtual address space at twice the RSS budget. JSC fast
 * memory reserves several GiB per Wasm instance and can exhaust that space
 * even at 2 GiB resident. Use explicit Wasm bounds checks on this platform. */
export function shiftWorkerDefaults(platform: string, requestedParallel?: string) {
  const linux = platform === "linux";
  const parallel = Number(requestedParallel ?? (linux ? 1 : 3));
  if (!Number.isInteger(parallel) || parallel < 1 || parallel > 4) throw new Error("--parallel is 1 to 4");
  return { parallel, memGiB: Math.min(linux ? 12 : 5, Math.floor(15 / parallel)), ...(linux ? { wasmFastMemory: "false" } : {}) };
}

/** Both the worker and the analyzer resolve a job to the same three files. */
export function shiftPaths(dir: string, name: string) {
  if (typeof name !== "string" || !/^[A-Za-z0-9._-]+$/.test(name)) throw new Error(`bad job name ${name}`);
  return { meta: join(dir, name + ".meta.json"), log: join(dir, name + ".jsonl"), err: join(dir, name + ".stderr.log") };
}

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

/** Compare archived runs to each other, and resumed runs to the executing code.
 * A historical study can still be analyzed without its checkout or factor file. */
export function checkInputs(job: ShiftJob, meta: ShiftSource & { run: string; args: string[]; factorSha256?: string },
  source?: ShiftSource): ShiftSource {
  if (meta.run !== job.name || !Array.isArray(meta.args) || meta.args.length !== job.args.length ||
      job.args.some((arg, i) => arg !== meta.args[i])) {
    throw new Error(`${job.name}: recorded arguments differ from the planned shift`);
  }
  if (job.factorSha256 !== undefined && job.factorSha256 !== meta.factorSha256) {
    throw new Error(`${job.name}: recorded factor file differs from the planned shift`);
  }
  for (const key of ["commit", "runnerBlob"] as const) {
    if (source && source[key] !== meta[key]) throw new Error(`${job.name}: recorded ${key} differs from the batch`);
  }
  return { commit: meta.commit, runnerBlob: meta.runnerBlob };
}
