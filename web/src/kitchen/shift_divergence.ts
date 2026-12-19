/**
 * World-versus-planar divergence of one meal-shift scenario (frob-kitchen-world-vs-planar-divergence-3yi7z): the same
 * menu, crew and span run with the planar fleet and with the robots in FrankenSim's world, compared output by output —
 * each job's completion time, cook work and staffed time, spilled mass, the scene's contact counts, each robot's
 * contact impulse and safety labels. An output is flagged when its world-planar gap exceeds the ensemble band for
 * that output (the p10-p90 width over seeds) or, where no band exists yet, 5 % of the planar value.
 */
import { summarizeShift, type JobTime } from "./shift_report";
import type { ResolvedFactors } from "./shift_factors";
import type { ArmDogBody } from "./world_models";

/** An ensemble band of one output over seeds (`shift_screening.ts` `band`): its 10th and 90th percentiles. */
export interface Band {
  p10: number;
  p90: number;
}

/** The outputs of one run that the divergence compares (read from its final receipt). */
export interface DivergenceInputs {
  digest: string;
  physics?: string;
  armDogBody?: ArmDogBody;
  readDelayTicks?: number;
  drivetrains?: boolean;
  elapsedS: number;
  finished: boolean;
  jobs: readonly JobTime[];
  staffedCookS: number;
  cookWorkS: number;
  robotWorkS: number;
  spilledKg: number;
  contactPoints: number;
  contactTicks: number;
  /** Per robot: contact impulse [N s], collision events, near-miss ticks, ticks with time to contact under 1 s,
   * least clearance [m]. */
  robots: Readonly<Record<string, { contactImpulseNs: number; collisionEvents: number; nearMissTicks: number; ttcUnder1sTicks: number; minClearanceM: number }>>;
}

export const robotOutputs = [
  ["contactImpulseNs", "contact impulse [N s]"], ["collisionEvents", "collision events"],
  ["nearMissTicks", "near-miss ticks"], ["ttcUnder1sTicks", "ticks with time to contact < 1 s"],
  ["minClearanceM", "least clearance [m]"],
] as const;

interface RecordedRun extends DivergenceInputs {
  physics: string;
  menu: string;
  mode: string;
  opening?: string;
  mechanicsStepS?: number;
  factors?: ResolvedFactors;
}

/** Preserve input order even when Spot is the baseline. */
export function comparisonLabels(base: DivergenceInputs, candidate: DivergenceInputs): [string, string] {
  if (!base.physics || !candidate.physics) return ["planar", "world"];
  if (base.physics !== candidate.physics) return [base.physics, candidate.physics];
  if (base.armDogBody && candidate.armDogBody && base.armDogBody !== candidate.armDogBody) {
    return [base.armDogBody, candidate.armDogBody];
  }
  return [`${base.physics} baseline`, `${candidate.physics} candidate`];
}

/** Select one crew's measured widths from shift_screen's analysis.json.
 * Job completion times remain comparable at shorter horizons. A whole
 * shift's contact count or cook time cannot calibrate a partial run. */
export function comparisonBands(
  planar: RecordedRun,
  world: RecordedRun,
  file: Record<string, unknown> = {},
  options?: { samePhysics?: boolean },
) {
  if (options?.samePhysics) {
    if (planar.physics !== world.physics) throw new Error(`expected matching physics, got ${planar.physics} vs ${world.physics}`);
    // A same-body comparison can study delay or drivetrain effects directly. Keep
    // both fixed when attributing the difference to the arm-dog body.
    if (planar.armDogBody !== world.armDogBody) {
      if (planar.readDelayTicks !== world.readDelayTicks) throw new Error("arm-dog comparison needs the same read delay");
      if (planar.drivetrains !== world.drivetrains) throw new Error("arm-dog comparison needs the same drivetrain setting");
    }
  } else if (planar.physics !== "planar" || world.physics !== "world") {
    throw new Error("expected planar then world physics");
  }
  if (planar.menu !== world.menu || planar.mode !== world.mode || planar.opening !== world.opening) {
    throw new Error("the logs must use the same menu, crew and opening");
  }
  if (planar.mechanicsStepS !== world.mechanicsStepS) throw new Error("the logs use different mechanics clocks");
  if (planar.factors?.seed !== world.factors?.seed) throw new Error("the logs use different seeds");
  // Reading delay has no effect in planar physics. All other settings
  // must match, including any factor present in just one of the runs.
  const a = planar.factors?.values ?? {}, b = world.factors?.values ?? {};
  for (const id of new Set([...Object.keys(a), ...Object.keys(b)])) {
    if (id !== "read-delay" && a[id] !== b[id]) throw new Error(`the logs use different ${id} settings`);
  }
  const selected: Record<string, Band> = {};
  const add = (key: string, b: Band) => {
    if (!Number.isFinite(b?.p10) || !Number.isFinite(b?.p90) || b.p90 < b.p10) throw new Error(`invalid band for ${key}`);
    selected[key] = b;
  };
  if (!("plan" in file)) {
    // Legacy flat files contain only widths supplied for this particular comparison.
    if ("bands" in file) throw new Error("use the full analysis.json for --bands, not the filtered meal panel");
    for (const [key, b] of Object.entries(file)) add(key, b as Band);
    return selected;
  }
  const plan = file.plan as { kind: string; menu: string; mixed: string; control: string };
  if (!file.bands || typeof file.bands !== "object" || Array.isArray(file.bands) ||
      (plan?.kind !== "ensemble" && plan?.kind !== "sign")) throw new Error("expected ensemble or sign analysis bands");
  const crew = planar.mode === plan.mixed ? "mixed" : planar.mode === plan.control ? "control" : undefined;
  if (!crew || plan.menu !== planar.menu || planar.opening !== "storage") {
    throw new Error("screen bands need the recorded crew, menu and storage opening");
  }
  const aliases: Record<string, string> = { durationS: "duration", staffedCookS: "staffedCook", cookWorkS: "cookWork",
    robotWorkS: "robotWork", spilledKg: "spill" };
  for (const [name, b] of Object.entries(file.bands as Record<string, Band & { n: number }>)) {
    if (!name.startsWith(crew + ":")) continue;
    if (!Number.isSafeInteger(b?.n) || b.n < 0) throw new Error(`invalid sample size for ${name}`);
    if (b.n < 2) continue;
    const key = name.slice(crew.length + 1);
    if (!key.startsWith("job:") && !(planar.finished && world.finished)) continue;
    add(aliases[key] ?? key, b);
  }
  return selected;
}

export interface DivergenceRow {
  output: string;
  /** Completion time is a crew result. The same job can go to a different worker in the other run. */
  job?: { id: string; planarWorker: string | null; worldWorker: string | null };
  planar: number | null;
  world: number | null;
  gap: number | null;
  /** Gap as a share of the planar value [%] (null when the planar value is 0 or absent). */
  gapPct: number | null;
  /** The gap beyond which the output is flagged, and what it rests on. */
  threshold: number | null;
  basis: "band" | "5%" | "missing";
  flagged: boolean;
}

export const RELATIVE_THRESHOLD = 0.05;

/**
 * One output's row. With a band, flagged when |gap| exceeds its p10-p90 width; else when |gap| exceeds 5 % of
 * |planar| (an output that is 0 planar and not 0 in the world is flagged). An output present in only one run is
 * flagged as missing.
 */
export function divergenceRow(output: string, planar: number | null, world: number | null, b?: Band): DivergenceRow {
  if (planar === null || world === null || !Number.isFinite(planar) || !Number.isFinite(world)) {
    const both = (planar === null || !Number.isFinite(planar)) && (world === null || !Number.isFinite(world));
    return { output, planar, world, gap: null, gapPct: null, threshold: null, basis: "missing", flagged: !both };
  }
  const gap = world - planar, gapPct = planar !== 0 ? 100 * gap / Math.abs(planar) : null;
  if (b && Number.isFinite(b.p90 - b.p10)) {
    const threshold = b.p90 - b.p10;
    return { output, planar, world, gap, gapPct, threshold, basis: "band", flagged: Math.abs(gap) > threshold };
  }
  const threshold = RELATIVE_THRESHOLD * Math.abs(planar);
  return { output, planar, world, gap, gapPct, threshold, basis: "5%", flagged: planar === 0 ? gap !== 0 : Math.abs(gap) > threshold };
}

/** The divergence table: every job either run completed, then the shift's outputs, then each robot's. */
export function divergenceTable(planar: DivergenceInputs, world: DivergenceInputs, bands: Readonly<Record<string, Band>> = {}): DivergenceRow[] {
  const rows: DivergenceRow[] = [];
  const jobIds = [...planar.jobs.map((j) => j.id), ...world.jobs.map((j) => j.id).filter((id) => !planar.jobs.some((j) => j.id === id))];
  for (const id of jobIds) {
    const a = planar.jobs.find(j => j.id === id), b = world.jobs.find(j => j.id === id);
    rows.push({
      ...divergenceRow(`job ${id} done at [s]`, a?.atS ?? null, b?.atS ?? null, bands[`job:${id}`]),
      job: { id, planarWorker: a?.worker ?? null, worldWorker: b?.worker ?? null },
    });
  }
  const scalar = (output: string, key: keyof DivergenceInputs, band: string) =>
    rows.push(divergenceRow(output, planar[key] as number, world[key] as number, bands[band]));
  if (planar.finished && world.finished) scalar("shift duration [s]", "elapsedS", "duration");
  scalar("staffed cook time [s]", "staffedCookS", "staffedCook");
  scalar("cook work [s]", "cookWorkS", "cookWork");
  scalar("robot work [s]", "robotWorkS", "robotWork");
  scalar("spilled mass [kg]", "spilledKg", "spill");
  scalar("scene contact points", "contactPoints", "contactPoints");
  scalar("ticks with scene contacts", "contactTicks", "contactTicks");
  const ids = [...new Set([...Object.keys(planar.robots), ...Object.keys(world.robots)])].sort();
  for (const id of ids) {
    const p = planar.robots[id], w = world.robots[id];
    for (const [key, label] of robotOutputs) {
      rows.push(divergenceRow(`${id} ${label}`, p ? p[key] : null, w ? w[key] : null, bands[`${id}:${key}`]));
    }
  }
  return rows;
}

/** A run's divergence inputs from its log (`kitchen_service_mechanics.ts --record`, or with world physics). */
export function divergenceInputs(text: string): RecordedRun {
  const s = summarizeShift(text);
  // A late failure leaves the recorded job history available for diagnosis,
  // but the shift cannot be used as a measured physics comparison.
  if (s.aborted) throw new Error(`shift failed at tick ${s.aborted.tick}: ${s.aborted.error}`);
  // summarizeShift can diagnose interrupted runs using the last whole line.
  // For a comparison the receipt must end the run, even if the next record
  // was cut short before its abort reason could be read.
  let final: Record<string, unknown> | undefined;
  for (const line of text.split("\n")) {
    if (!line.startsWith("{")) continue;
    if (final) throw new Error("incomplete or concatenated shift log: record after the final receipt");
    if (!line.includes('"history"')) continue;
    const record = JSON.parse(line) as Record<string, unknown>;
    if ("history" in record) final = record;
  }
  const safety = final?.safety as { contactPoints: number; contactTicks: number; byRobot: DivergenceInputs["robots"] } | undefined;
  if (!safety) throw new Error("the log has no safety record: run the shift with --record");
  // The service omits its default body. Older records can carry delay only as a factor.
  const armDogBody = final?.armDogBody === undefined ? "authored" : final.armDogBody;
  if (armDogBody !== "authored" && armDogBody !== "spot") throw new Error("unknown arm-dog body");
  if (armDogBody === "spot" && s.physics !== "world") throw new Error("Spot requires world physics");
  const delay = final?.readDelayTicks ?? s.factors?.values["read-delay"] ?? 0;
  if (typeof delay !== "number" || !Number.isSafeInteger(delay) || delay < 0) throw new Error("invalid read delay");
  return {
    physics: s.physics, menu: s.menu, mode: s.mode, opening: final?.opening as string | undefined,
    armDogBody, readDelayTicks: s.physics === "world" ? delay : 0, drivetrains: s.drivetrains !== undefined,
    mechanicsStepS: s.mechanicsStepS, factors: s.factors,
    digest: s.digest, elapsedS: s.elapsedS, finished: s.outcome === "finished", jobs: s.jobs,
    staffedCookS: s.staffedCookS ?? Number.NaN, cookWorkS: s.cookWorkS ?? Number.NaN, robotWorkS: s.robotWorkS ?? Number.NaN,
    spilledKg: s.spilledKg ?? Number.NaN, contactPoints: safety.contactPoints, contactTicks: safety.contactTicks, robots: safety.byRobot,
  };
}

const fmt = (x: number | null, d = 2) => (x === null || !Number.isFinite(x) ? "–" : Math.abs(x) >= 1e4 ? x.toExponential(3) : x.toFixed(d));

export function divergenceMarkdown(
  title: string,
  planar: DivergenceInputs,
  world: DivergenceInputs,
  rows: readonly DivergenceRow[],
  labels: readonly [string, string] = comparisonLabels(planar, world),
): string {
  const [baseLabel, candLabel] = labels;
  if (!planar.digest.trim() || !world.digest.trim()) throw new Error("the comparison needs both shift digests");
  const flagged = rows.filter((r) => r.flagged);
  const changes = rows.flatMap(({ job }) => job?.planarWorker && job.worldWorker && job.planarWorker !== job.worldWorker
    ? [`- ${job.id} completed by ${job.planarWorker} (${baseLabel}) and ${job.worldWorker} (${candLabel})`] : []);
  const out = [`# ${title}`, "",
    `- ${baseLabel} digest \`${planar.digest}\`, ${fmt(planar.elapsedS, 1)} s${planar.finished ? " (served)" : ""}`,
    `- ${candLabel} digest \`${world.digest}\`, ${fmt(world.elapsedS, 1)} s${world.finished ? " (served)" : ""}`,
    `- ${flagged.length} of ${rows.length} outputs diverge beyond their band (or 5 % with no band yet)`,
    ...changes,
    ...(Math.abs(planar.elapsedS - world.elapsedS) > 1
      ? [`- the runs end at different meal times, so their totals cover ${fmt(planar.elapsedS, 1)} s and ${fmt(world.elapsedS, 1)} s; each job's completion time compares directly`]
      : []), "",
    "## Flagged", "", `| output | ${baseLabel} | ${candLabel} | gap | gap % | threshold | basis |`, "|---|---|---|---|---|---|---|"];
  for (const r of flagged) out.push(`| ${r.output} | ${fmt(r.planar)} | ${fmt(r.world)} | ${fmt(r.gap)} | ${fmt(r.gapPct, 1)} | ${fmt(r.threshold)} | ${r.basis} |`);
  out.push("", "## All outputs", "", `| output | ${baseLabel} | ${candLabel} | gap | gap % | threshold | basis | flagged |`, "|---|---|---|---|---|---|---|---|");
  for (const r of rows) out.push(`| ${r.output} | ${fmt(r.planar)} | ${fmt(r.world)} | ${fmt(r.gap)} | ${fmt(r.gapPct, 1)} | ${fmt(r.threshold)} | ${r.basis} | ${r.flagged ? "yes" : ""} |`);
  return out.join("\n") + "\n";
}
