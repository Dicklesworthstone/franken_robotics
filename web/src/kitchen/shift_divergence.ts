/**
 * World-versus-planar divergence of one meal-shift scenario (frob-kitchen-world-vs-planar-divergence-3yi7z): the same
 * menu, crew and span run with the planar fleet and with the robots in FrankenSim's world, compared output by output —
 * each job's completion time, cook work and staffed time, spilled mass, the scene's contact counts, each robot's
 * contact impulse and safety labels. An output is flagged when its world-planar gap exceeds the ensemble band for
 * that output (the p10-p90 width over seeds) or, where no band exists yet, 5 % of the planar value.
 */
import { summarizeShift, type JobTime } from "./shift_report";

/** An ensemble band of one output over seeds (`shift_screening.ts` `band`): its 10th and 90th percentiles. */
export interface Band {
  p10: number;
  p90: number;
}

/** The outputs of one run that the divergence compares (read from its final receipt). */
export interface DivergenceInputs {
  digest: string;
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

export interface DivergenceRow {
  output: string;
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
  const at = (run: DivergenceInputs, id: string) => run.jobs.find((j) => j.id === id)?.atS ?? null;
  const jobIds = [...planar.jobs.map((j) => j.id), ...world.jobs.map((j) => j.id).filter((id) => !planar.jobs.some((j) => j.id === id))];
  for (const id of jobIds) rows.push(divergenceRow(`job ${id} done at [s]`, at(planar, id), at(world, id), bands[`job:${id}`]));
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
    for (const [key, label] of [["contactImpulseNs", "contact impulse [N s]"], ["collisionEvents", "collision events"],
      ["nearMissTicks", "near-miss ticks"], ["ttcUnder1sTicks", "ticks with time to contact < 1 s"], ["minClearanceM", "least clearance [m]"]] as const) {
      rows.push(divergenceRow(`${id} ${label}`, p ? p[key] : null, w ? w[key] : null, bands[`${id}:${key}`]));
    }
  }
  return rows;
}

/** A run's divergence inputs from its log (`kitchen_service_mechanics.ts --record`, or with world physics). */
export function divergenceInputs(text: string): DivergenceInputs {
  const s = summarizeShift(text);
  const final = text.split("\n").filter((l) => l.startsWith("{") && l.includes('"history"')).map((l) => JSON.parse(l) as Record<string, unknown>).at(-1);
  const safety = final?.safety as { contactPoints: number; contactTicks: number; byRobot: DivergenceInputs["robots"] } | undefined;
  if (!safety) throw new Error("the log has no safety record: run the shift with --record");
  return {
    digest: s.digest, elapsedS: s.elapsedS, finished: s.outcome === "finished", jobs: s.jobs,
    staffedCookS: s.staffedCookS ?? Number.NaN, cookWorkS: s.cookWorkS ?? Number.NaN, robotWorkS: s.robotWorkS ?? Number.NaN,
    spilledKg: s.spilledKg ?? Number.NaN, contactPoints: safety.contactPoints, contactTicks: safety.contactTicks, robots: safety.byRobot,
  };
}

const fmt = (x: number | null, d = 2) => (x === null || !Number.isFinite(x) ? "–" : Math.abs(x) >= 1e4 ? x.toExponential(3) : x.toFixed(d));

export function divergenceMarkdown(title: string, planar: DivergenceInputs, world: DivergenceInputs, rows: readonly DivergenceRow[]): string {
  const flagged = rows.filter((r) => r.flagged);
  const out = [`# ${title}`, "",
    `- planar digest \`${planar.digest}\`, ${fmt(planar.elapsedS, 1)} s${planar.finished ? " (served)" : ""}`,
    `- world digest \`${world.digest}\`, ${fmt(world.elapsedS, 1)} s${world.finished ? " (served)" : ""}`,
    `- ${flagged.length} of ${rows.length} outputs diverge beyond their band (or 5 % with no band yet)`,
    ...(Math.abs(planar.elapsedS - world.elapsedS) > 1
      ? [`- the runs end at different meal times, so their totals cover ${fmt(planar.elapsedS, 1)} s and ${fmt(world.elapsedS, 1)} s; each job's completion time compares directly`]
      : []), "",
    "## Flagged", "", "| output | planar | world | gap | gap % | threshold | basis |", "|---|---|---|---|---|---|---|"];
  for (const r of flagged) out.push(`| ${r.output} | ${fmt(r.planar)} | ${fmt(r.world)} | ${fmt(r.gap)} | ${fmt(r.gapPct, 1)} | ${fmt(r.threshold)} | ${r.basis} |`);
  out.push("", "## All outputs", "", "| output | planar | world | gap | gap % | threshold | basis | flagged |", "|---|---|---|---|---|---|---|---|");
  for (const r of rows) out.push(`| ${r.output} | ${fmt(r.planar)} | ${fmt(r.world)} | ${fmt(r.gap)} | ${fmt(r.gapPct, 1)} | ${fmt(r.threshold)} | ${r.basis} | ${r.flagged ? "yes" : ""} |`);
  return out.join("\n") + "\n";
}
