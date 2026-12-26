/**
 * Designs and statistics for meal-shift factor studies over the headless runner (`kitchen_service_mechanics.ts
 * --factors`): the one-at-a-time bracket check, Morris elementary-effects screening, percentile bands, the
 * break-even curve over labour multiples, and the crew-difference sign test. Pure arithmetic over run receipts.
 */
import type { FactorFile, Pin } from "./shift_factors";
import type { ShiftSummary } from "./shift_report";

/** Count a witnessed fall even if the run broke off. A negative result needs the whole physical
 * segment at this run's clock. Meal time can advance during heating without a single world tick. */
export function worldSegmentObserved(s: Pick<ShiftSummary, "ticks" | "mechanicsStepS" | "falls">, seconds: number): boolean {
  if (!Number.isFinite(seconds) || seconds <= 0) return false;
  if (s.falls.length) return true;
  const dt = s.mechanicsStepS;
  return Number.isSafeInteger(s.ticks) && dt !== undefined && Number.isFinite(dt) && dt > 0 &&
    s.ticks >= Math.ceil(seconds / dt);
}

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

/** The soup and side serving jobs can finish in either order. A milestone
 * receipt can include all the soup and pasta while the side is still waiting. */
export function menuServed(final: Record<string, unknown>): boolean {
  const portions = final.portions as Record<string, number> | undefined;
  const jobs = final.jobs;
  if (!Array.isArray(jobs) || !jobs.includes("serve") || portions?.soup !== 25 || portions.pasta !== 25) return false;
  return final.menu !== "soup-and-broccoli" || (jobs.includes("broccoli-serve") && portions.broccoli === 25);
}

/** The outputs of one run's final receipt (`kitchen_service_mechanics.ts` last JSON line with a history). */
export function runOutputs(final: Record<string, unknown>): RunOutputs {
  const staffed = final.staffedHours as { cooks: number; robots: number }, work = final.workHours as { cooks: number };
  return {
    durationS: final.elapsed as number,
    staffedCookS: staffed.cooks * 3600,
    robotOnShiftS: staffed.robots * 3600,
    cookWorkS: work.cooks * 3600,
    finished: menuServed(final),
  };
}

/** One assignment as measured by the workcell, without its full pose and cargo trace. */
export interface ActiveJob {
  worker: string;
  job: string;
  phase: string;
  station?: string;
  approachStage?: number;
  goalDistanceM?: number | null;
  gripErrorM?: number | null;
  accepted?: number;
  blocking?: (string | null)[] | null;
}

export function activeJobs(rows: unknown): ActiveJob[] {
  if (!Array.isArray(rows)) return [];
  return rows.filter(a => a && typeof a.id === "string" && typeof a.worker === "string" && typeof a.phase === "string")
    .map(({ id, worker, phase, station, approachStage, goalDistanceM, gripErrorM, accepted, blocking }) =>
    ({ job: id, worker, phase, station, approachStage, goalDistanceM, gripErrorM, accepted, blocking }));
}

export function activeJobNote(a: ActiveJob): string {
  const details = [`${a.worker} ${a.job}/${a.phase}${a.station ? " at " + a.station : ""}`];
  const distance = (m: number) => m >= 1 ? `${m.toFixed(2)} m` : `${(1000 * m).toFixed(2)} mm`;
  if (Number.isInteger(a.approachStage)) details.push(`stage ${a.approachStage}`);
  if (typeof a.goalDistanceM === "number") details.push(`${distance(a.goalDistanceM)} from goal`);
  if (typeof a.gripErrorM === "number") details.push(`grip error ${distance(a.gripErrorM)}`);
  if (typeof a.accepted === "number") details.push(`${Number((100 * a.accepted).toFixed(2))}% motion accepted`);
  if (Array.isArray(a.blocking) && a.blocking[0]) {
    const other = [...new Set(a.blocking.slice(1).filter(Boolean))].join(" ");
    if (other) details.push(`${a.blocking[0]} against ${other}`);
  }
  return details.join(", ");
}

/** Why a run did not serve its menu. */
export interface UnservedRun {
  /** Only a final receipt, stall or abort establishes a simulated end time. */
  kind: "stalled" | "aborted" | "ended" | "timeout" | "memory" | "interrupted";
  /** Meal time of the last progress, for a stall, and at the end of the run [s]. */
  sinceS: number | null;
  atS: number | null;
  /** Last complete periodic sample before an interruption, in simulated seconds. */
  lastSampleS?: number | null;
  /** Active jobs at the stall, final receipt or last sample. */
  jobs: ActiveJob[];
  /** What the last refused steps met, as "solid against solid". */
  contacts: string[];
  fallen: string[];
  error: string | null;
}

/** The outcome of a run that did not serve, from all its receipts (the runner's JSON lines, in order). */
export function unservedRun(receipts: readonly Record<string, unknown>[], exit?: number | null,
    stop?: "memory" | "wall"): UnservedRun {
  const last = <T>(key: string) => receipts.findLast((r) => r[key] !== undefined && r[key] !== null)?.[key] as T | undefined;
  const stall = last<{ t: number; sinceS: number; fallen: string[]; assignments: { worker: string; job: string; phase: string }[] }>("stall");
  const aborted = last<{ t: number; error: string }>("aborted");
  type Side = { agent?: string; link?: string; fixture?: string; node?: string };
  const side = (s: Side) => {
    const body = s.agent ?? s.fixture ?? "?", link = s.link ?? s.node;
    return link && link !== body ? `${body} ${link}` : body;
  };
  type Contact = { a: Side; b: Side };
  const describe = (contacts: Contact[]) => [...new Set(contacts.map(c => `${side(c.a)} against ${side(c.b)}`))];
  const final = receipts.findLast(r => r.history !== undefined);
  if (!final && !stall && !aborted) {
    // Don't splice a previous contact into a newer sample or treat a wall cutoff as a physical stall.
    const sample = receipts.findLast(r => Number.isFinite(r.t));
    return {
      kind: stop === "memory" ? "memory" : stop === "wall" || exit === 124 ? "timeout" : "interrupted",
      sinceS: null, atS: null,
      lastSampleS: typeof sample?.t === "number" ? sample.t : null,
      jobs: activeJobs(sample?.assign),
      contacts: describe((sample?.contacts as Contact[] | undefined) ?? []), fallen: [], error: null,
    };
  }
  const atS = stall?.t ?? aborted?.t ?? last<number>("elapsed") ?? last<number>("t") ?? null;
  // A stall names the workers at that tick. Only enrich them with readings
  // from that same assignment, never the previous job or a periodic sample.
  const active = activeJobs(final?.assignments ?? receipts.findLast(r => r.aborted)?.assignments);
  const jobs = stall?.assignments?.map(({ worker, job, phase }) =>
    active.find(a => a.worker === worker && a.job === job && a.phase === phase) ?? { worker, job, phase }) ?? active;
  const sample = atS == null ? undefined : receipts.findLast(r => r.t === atS);
  return {
    kind: stall ? "stalled" : aborted ? "aborted" : "ended",
    sinceS: stall?.sinceS ?? null, atS, jobs,
    contacts: describe(((final?.contacts ?? sample?.contacts) as Contact[] | undefined) ?? []),
    fallen: stall?.fallen ?? [], error: aborted?.error ?? null,
  };
}

/** One line of `unservedRun` for a table. */
export function unservedNote(u: UnservedRun): string {
  const jobs = u.jobs.map(activeJobNote).join(", ");
  const active = jobs ? `, ${jobs}` : "";
  if (u.kind === "aborted") return `aborted at ${u.atS?.toFixed(0)} s: ${u.error}${active}`;
  if (u.kind === "ended") return `ended at ${u.atS?.toFixed(0) ?? "?"} s unserved${active}`;
  const contacts = u.contacts.length ? `; ${u.contacts.slice(0, 2).join("; ")}` : "";
  if (u.kind === "timeout" || u.kind === "memory" || u.kind === "interrupted") {
    const reason = u.kind === "timeout" ? "wall timeout" : u.kind === "memory" ? "memory limit" : "interrupted";
    if (u.lastSampleS == null) return `${reason}, no sample`;
    return `${reason}, last sample at ${u.lastSampleS.toFixed(0)} s${active}${contacts}`;
  }
  return `stalled since ${u.sinceS?.toFixed(0)} s: ${jobs || "no job under way"}${contacts}` +
    (u.fallen.length ? `; fallen: ${u.fallen.join(", ")}` : "");
}

/**
 * The break-even hourly robot cost as a share of one cook's loaded hourly cost [%], as the meal panel states it:
 * the staffed cook time the mixed crew saved over its cooks-only control, per robot hour on shift.
 */
export function breakEvenPercent(mixed: RunOutputs, control: RunOutputs): number {
  return mixed.robotOnShiftS > 0 ? 100 * (control.staffedCookS - mixed.staffedCookS) / mixed.robotOnShiftS : Number.NaN;
}

/** Who fell first in each ensemble member that had a fall, doing what, and what went wrong first: counts by robot, by
 * the job it held, and by the first sign before the fall (`none` for a plain loss of balance). */
export function tallyFirstFalls(falls: readonly { robot: string; job: string | null; leg: string; signs?: readonly { kind: string }[] }[]) {
  const count = (key: (f: (typeof falls)[number]) => string) => {
    const by = new Map<string, number>();
    for (const f of falls) by.set(key(f), (by.get(key(f)) ?? 0) + 1);
    return Object.fromEntries([...by].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])));
  };
  return {
    robot: count((f) => f.robot),
    // Between jobs a robot still has a leg to walk or a pose to hold; name that instead.
    job: count((f) => f.job ?? `no job (${f.leg})`),
    firstSign: count((f) => (f.signs ? f.signs[0]?.kind ?? "none" : "not recorded")),
  };
}

export interface BatchJob {
  name: string;
  args: string[];
}

const LANCZOS = [
  0.99999999999980993, 676.5203681218851, -1259.1392167224028, 771.32342877765313,
  -176.61502916214059, 12.507343278686905, -0.13857109526572012, 9.9843695780195716e-6,
  1.5056327351493116e-7,
];

/** ln Gamma(z) for z > 0 via 9-term Lanczos approximation (double precision). */
function logGamma(z: number): number {
  const x = z - 1;
  let a = LANCZOS[0]!;
  for (let i = 1; i < LANCZOS.length; i++) a += LANCZOS[i]! / (x + i);
  const t = x + 7.5;
  return 0.5 * Math.log(2 * Math.PI) + (x + 0.5) * Math.log(t) - t + Math.log(a);
}

/** O(1) ln C(n, k). */
function logChoose(n: number, k: number): number {
  return logGamma(n + 1) - logGamma(k + 1) - logGamma(n - k + 1);
}

/** P(X <= k) for X ~ Binomial(n, p), by exact terms in O(k) time. */
export function binomialCdf(k: number, n: number, p: number): number {
  if (!Number.isFinite(k) || !Number.isInteger(n) || n < 0 || !Number.isFinite(p)) {
    throw new RangeError(`binomialCdf: invalid arguments (k=${k}, n=${n}, p=${p})`);
  }
  const floorK = Math.floor(k);
  if (floorK < 0) return 0;
  if (floorK >= n || p <= 0) return 1;
  if (p >= 1) return 0;
  const lp = Math.log(p), lq = Math.log1p(-p);
  let sum = 0;
  for (let i = 0; i <= floorK; i++) sum += Math.exp(logChoose(n, i) + i * lp + (n - i) * lq);
  return Math.min(1, sum);
}

/** The p in [0, 1] where a function decreasing in p meets `target`, by bisection to double precision. */
function solveDecreasing(f: (p: number) => number, target: number): number {
  let lo = 0, hi = 1;
  for (let i = 0; i < 80; i++) {
    const mid = (lo + hi) / 2;
    if (f(mid) > target) lo = mid;
    else hi = mid;
  }
  return (lo + hi) / 2;
}

/** The exact binomial (Clopper-Pearson) bounds on an event probability from `k` events in `n` independent trials. */
export interface ClopperPearson {
  k: number;
  n: number;
  confidence: number;
  /** The two-sided interval at `confidence`. */
  lower: number;
  upper: number;
  /** The one-sided upper bound at `confidence`: with no event, 1 - (1 - confidence)^(1/n). */
  upperOneSided: number;
}

export function clopperPearson(k: number, n: number, confidence = 0.95): ClopperPearson {
  if (!(Number.isInteger(n) && n >= 1 && Number.isInteger(k) && k >= 0 && k <= n)) throw new Error(`clopperPearson: k ${k} of n ${n}`);
  if (!(confidence > 0 && confidence < 1)) throw new Error(`clopperPearson: confidence ${confidence}`);
  const alpha = 1 - confidence;
  // P(X <= k; p) falls as p grows: the upper bound is where it reaches the tail; the lower bound is where P(X >= k; p)
  // reaches the tail, that is P(X <= k - 1; p) = 1 - alpha / 2.
  const upperAt = (tail: number) => (k === n ? 1 : solveDecreasing((p) => binomialCdf(k, n, p), tail));
  const lower = k === 0 ? 0 : solveDecreasing((p) => binomialCdf(k - 1, n, p), 1 - alpha / 2);
  return { k, n, confidence, lower, upper: upperAt(alpha / 2), upperOneSided: upperAt(alpha) };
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
