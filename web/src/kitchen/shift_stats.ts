/**
 * Designs and statistics for meal-shift factor studies over the headless runner (`kitchen_service_mechanics.ts
 * --factors`): the one-at-a-time bracket check, Morris elementary-effects screening, percentile bands, the
 * break-even curve over labour multiples, and the crew-difference sign test. Pure arithmetic over run receipts.
 */
import type { FactorFile, Pin } from "./shift_factors";

/** What one run reports for the studies, read from its final receipt. */
export interface RunOutputs {
  /** Meal time at the end of the run (the milestone, or the served menu) [s]. */
  durationS: number;
  /** Staffed cook time, summed across cooks [s]. */
  staffedCookS: number;
  robotOnShiftS: number;
  cookWorkS: number;
  finished: boolean;
}

/** The outputs of one run's final receipt (`kitchen_service_mechanics.ts` last JSON line with a history). */
export function runOutputs(final: Record<string, unknown>): RunOutputs {
  const staffed = final.staffedHours as { cooks: number; robots: number }, work = final.workHours as { cooks: number };
  const portions = final.portions as Record<string, number> | undefined;
  return {
    durationS: final.elapsed as number,
    staffedCookS: staffed.cooks * 3600,
    robotOnShiftS: staffed.robots * 3600,
    cookWorkS: work.cooks * 3600,
    finished: (final.jobs as string[]).includes("serve") && portions?.soup === 25 && portions.pasta === 25,
  };
}

/**
 * The break-even hourly robot cost as a share of one cook's loaded hourly cost [%], as the meal panel states it:
 * the staffed cook time the mixed crew saved over its cooks-only control, per robot hour on shift.
 */
export function breakEvenPercent(mixed: RunOutputs, control: RunOutputs): number {
  return mixed.robotOnShiftS > 0 ? 100 * (control.staffedCookS - mixed.staffedCookS) / mixed.robotOnShiftS : Number.NaN;
}

export interface BatchJob {
  name: string;
  args: string[];
}

export interface BracketPlan {
  menu: string;
  mixed: string;
  control: string;
  /** The milestone job each planar run ends at (`--job`). */
  job: string;
  /** World physics runs for factors that act only there (`read-delay`), and their milestone. */
  worldJob: string;
  /** Meal-time limits of the planar and the world runs [s] (the runner's own default is 120 s). */
  limitS: number;
  worldLimitS: number;
  seed: number;
  factorsPath: string;
}

/**
 * The one-at-a-time bracket check: a nominal mixed and control run, then for each factor its low and high end, every
 * other factor nominal, for both crews. A factor that acts only in world physics (`read-delay`) runs the mixed crew in
 * world physics at both ends (its cooks-only control has no world robots).
 */
export function bracketJobs(file: FactorFile, plan: BracketPlan): BatchJob[] {
  const base = ["--menu", plan.menu, "--factors", plan.factorsPath, "--seed", String(plan.seed), "--record", "--interval", "600"];
  const jobs: BatchJob[] = [];
  const pinsFor = (id: string | null, end: Pin) => file.factors.flatMap((f) => ["--at", `${f.id}=${f.id === id ? end : "nominal"}`]);
  for (const crew of [plan.mixed, plan.control]) {
    jobs.push({ name: `nominal-${crew}`, args: [...base, "--mode", crew, "--job", plan.job, "--seconds", String(plan.limitS), ...pinsFor(null, "nominal")] });
  }
  for (const f of file.factors) {
    for (const end of ["low", "high"] as const) {
      if (f.id === "read-delay") {
        jobs.push({ name: `${f.id}-${end}-${plan.mixed}`, args: [...base, "--mode", plan.mixed, "--job", plan.worldJob, "--seconds", String(plan.worldLimitS),
          "--physics", "world", "--stall-s", "600", ...pinsFor(f.id, end)] });
        continue;
      }
      for (const crew of [plan.mixed, plan.control]) {
        jobs.push({ name: `${f.id}-${end}-${crew}`, args: [...base, "--mode", crew, "--job", plan.job, "--seconds", String(plan.limitS), ...pinsFor(f.id, end)] });
      }
    }
  }
  return jobs;
}

export interface BracketRow {
  factor: string;
  end: "low" | "high" | "nominal";
  value: number;
  provenance: string;
  seed: number;
  mixed: RunOutputs | null;
  control: RunOutputs | null;
  breakEvenPct: number | null;
  /** Change of the mixed crew's duration from the nominal run's [%]. */
  durationChangePct: number | null;
  note: string;
}

/**
 * The bracket table from the runs' outputs, keyed by job name (absent or failed runs give null outputs and a note).
 * The `read-delay` rows compare against the factor's own low end, the nominal run being planar.
 */
export function bracketRows(file: FactorFile, plan: BracketPlan, runs: ReadonlyMap<string, { outputs: RunOutputs | null; note: string; values: Record<string, number> }>): BracketRow[] {
  const nominalMixed = runs.get(`nominal-${plan.mixed}`)?.outputs ?? null, nominalControl = runs.get(`nominal-${plan.control}`)?.outputs ?? null;
  const rows: BracketRow[] = [{
    factor: "(all nominal)", end: "nominal", value: Number.NaN, provenance: "", seed: plan.seed, mixed: nominalMixed, control: nominalControl,
    breakEvenPct: nominalMixed && nominalControl ? breakEvenPercent(nominalMixed, nominalControl) : null, durationChangePct: 0,
    note: [runs.get(`nominal-${plan.mixed}`)?.note, runs.get(`nominal-${plan.control}`)?.note].filter(Boolean).join("; "),
  }];
  for (const f of file.factors) {
    for (const end of ["low", "high"] as const) {
      const m = runs.get(`${f.id}-${end}-${plan.mixed}`);
      const worldOnly = f.id === "read-delay";
      const c = worldOnly ? undefined : runs.get(`${f.id}-${end}-${plan.control}`);
      const mixed = m?.outputs ?? null, control = worldOnly ? null : c?.outputs ?? null;
      const reference = worldOnly ? runs.get(`${f.id}-low-${plan.mixed}`)?.outputs ?? null : nominalMixed;
      rows.push({
        factor: f.id, end, value: end === "low" ? f.low : f.high, provenance: f.provenance, seed: plan.seed, mixed, control,
        breakEvenPct: mixed && control ? breakEvenPercent(mixed, control) : null,
        durationChangePct: mixed && reference ? 100 * (mixed.durationS - reference.durationS) / reference.durationS : null,
        note: [m?.note ?? "not run", worldOnly ? `world physics, ${plan.worldJob}; compared with read-delay=${f.low}` : c?.note ?? "not run"]
          .filter(Boolean).join("; "),
      });
    }
  }
  return rows;
}

const fmt = (x: number | null | undefined, d = 1) => (x === null || x === undefined || !Number.isFinite(x) ? "–" : x.toFixed(d));

export function bracketMarkdown(rows: readonly BracketRow[], plan: BracketPlan): string {
  const out = [`One-at-a-time bracket check: ${plan.menu}, ${plan.mixed} against ${plan.control}, to the "${plan.job}" milestone, seed ${plan.seed}`, "",
    "| factor | end | value | provenance | mixed duration s | change % | control duration s | mixed staffed cook s | control staffed cook s | break-even % | note |",
    "|---|---|---|---|---|---|---|---|---|---|---|"];
  for (const r of rows) {
    out.push(`| ${r.factor} | ${r.end} | ${fmt(r.value, 3)} | ${r.provenance || "–"} | ${fmt(r.mixed?.durationS)} | ${fmt(r.durationChangePct, 2)} | ` +
      `${fmt(r.control?.durationS)} | ${fmt(r.mixed?.staffedCookS)} | ${fmt(r.control?.staffedCookS)} | ${fmt(r.breakEvenPct, 2)} | ${r.note} |`);
  }
  return out.join("\n") + "\n";
}
