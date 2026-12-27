/**
 * Reads the JSON lines of a headless meal shift (`kitchen_service_mechanics.ts --record`, or with world physics) into
 * a summary: how the run ended, its digest, every fall, the world's failures, coverage, per-job completion times,
 * portions and temperatures; and writes it as a Markdown report (`kitchen_shift_report.ts`).
 */
import { fallSignsNote, type CounterRecord, type CoverageTally, type FallRecord, type ShiftFloor, type ShiftTorques, type TorqueModels } from "./shift_record";
import { SLIP_M } from "./floor_zones";
import type { TorqueTick, WorldFleet } from "./world_fleet";
import type { ResolvedFactors } from "./shift_factors";
import type { RestingSupport } from "./spatial_contacts";
import { activeJobNote, activeJobs, menuServed, type ActiveJob } from "./shift_stats";

/** Finish the record before the next sample or diagnostic. When stdout and stderr share
 * a pipe, Bun's console.log can leave only the first pipe buffer of a long shift record. */
export function writeShiftLine(line: string): Promise<void> {
  return new Promise((resolve, reject) => {
    process.stdout.write(line + "\n", (error) => error ? reject(error) : resolve());
  });
}

export interface JobTime {
  id: string;
  atS: number;
  worker: string;
}

export interface ShiftSummary {
  physics: string;
  readDelayTicks: number;
  mechanicsStepS?: number;
  factors?: ResolvedFactors & { inactive: string[] };
  mode: string;
  menu: string;
  /** finished: the menu was served; stalled: the runner's stall report; aborted: a physical check failed before the
   * final receipt; fell: `--stop-at-fall` ended it at its first fall; limit: the simulated time limit came first.
   * A partial log is interrupted unless the envelope identifies a wall or memory limit. */
  outcome: "finished" | "milestone" | "stalled" | "aborted" | "fell" | "limit" | "wall" | "memory" | "interrupted";
  witnessedJob?: string;
  elapsedS: number;
  /** Meal time advanced with the physical world parked. No motor samples exist for it. */
  heatOnlyS?: number;
  ticks: number;
  digest: string;
  jobs: JobTime[];
  active?: ActiveJob[];
  falls: FallRecord[];
  stall: { tick: number; t: number; sinceS: number; fallen: string[]; assignments: { worker: string; job: string; phase: string; progress: number; fallen: boolean }[] } | null;
  aborted: { tick: number; t: number; finalChecks: boolean; error: string } | null;
  qpFailures: number | null;
  splitSubsteps: CounterRecord | null;
  contactsCulled: CounterRecord | null;
  narrowphaseErrors: CounterRecord | null;
  coverage: CoverageTally | null;
  torques?: ShiftTorques;
  torqueModels?: TorqueModels;
  drivetrains?: { mapping: string; includesPlacement: boolean; substepS?: number; wallS: number; robots: ReturnType<WorldFleet["motorDuty"]> };
  floor?: ShiftFloor;
  portions: Record<string, number> | null;
  temperaturesC: Record<string, number> | null;
  probeC: number | null;
  sideC: number | null;
  boardTrip?: {
    worker: string;
    carriedTicks: number;
    opposedTicks: number;
    travelM: number;
    support: Pick<RestingSupport, "gap_m"> | null;
    minKnifeGapM: number | null;
    minKnifeStandGapM: number | null;
  };
  /** Labour and spill outputs, for comparing runs. */
  staffedCookS: number | null;
  cookWorkS: number | null;
  robotWorkS: number | null;
  spilledKg: number | null;
}

type Line = Record<string, unknown>;
type WorldReadback = Partial<Pick<ShiftSummary, "menu" | "mode" | "ticks" | "readDelayTicks" | "mechanicsStepS" |
  "factors" | "torques" | "torqueModels" | "floor" | "drivetrains">>;

function sumSpilled(final: Line): number {
  const fields = (value: unknown): Line => value && typeof value === "object" ? value as Line : {};
  let kg = typeof final.carriedSoupSpilledKg === "number" ? final.carriedSoupSpilledKg : 0;
  for (const key of ["vegetableTransfer", "pastaTransfer", "pastaFill", "pastaDrain",
    "soupTransfer", "broccoliFinish", "servingSoup", "servingPasta"]) {
    const stage = fields(final[key]);
    // Vegetable spill also reports its last increment. Drain and kettle totals
    // already include the individual ingredients and the tipped portion.
    if (typeof stage.spilledTotalKg === "number") kg += stage.spilledTotalKg;
    else if (typeof stage.spilledKg === "number") kg += stage.spilledKg;
    else for (const [name, value] of Object.entries(stage)) {
      if (name.endsWith("SpilledKg") && typeof value === "number") kg += value;
    }
  }
  for (const dose of Object.values(fields(final.soupAdditions))) {
    const spilled = fields(fields(dose).spilled);
    for (const key of ["waterKg", "pasteKg", "seasoningKg", "beansKg"]) {
      const value = spilled[key];
      if (typeof value === "number") kg += value;
    }
  }
  return kg;
}

/** The envelope writes its limit assertion alongside Bun's diagnostics. A signal alone
 * cannot tell a memory stop from a cancelled job. */
export function envelopeStop(stderr: string): "wall" | "memory" | undefined {
  for (const line of stderr.split("\n").reverse()) {
    if (!line.startsWith("{")) continue;
    let row;
    try { row = JSON.parse(line); } catch { continue; }
    if (row.schema !== "frob.e2elog/1" || row.script !== "envelope" || row.event !== "assert" || row.status !== "fail") continue;
    if (row.name === "envelope:wall_time") return "wall";
    if (row.name === "envelope:memory") return "memory";
  }
}

/** Parse a shift log, falling back to the last whole periodic report if the run was interrupted. */
export function summarizeShift(text: string, stderr = ""): ShiftSummary {
  const raw = text.split("\n");
  const last = raw.findLastIndex((l) => l.trim() !== "");
  const lines: Line[] = raw.flatMap((l, i) => {
    if (!l.startsWith("{")) return [];
    try {
      return [JSON.parse(l) as Line];
    } catch (cause) {
      // A run stopped by its wall limit can leave its last line half written.
      if (i === last) return [];
      throw new Error(`shift log line ${i + 1} is not JSON`, { cause });
    }
  });
  const final = [...lines].reverse().find((l) => "history" in l);
  const abortLine = [...lines].reverse().find((l) => "aborted" in l);
  const periodic = [...lines].reverse().find((l) => "temperaturesC" in l && "t" in l);
  const record = (abortLine ?? final) as Line | undefined;
  const history = ((final?.history ?? abortLine?.completedBeforeAbort ??
    lines.flatMap(l => (l.newlyCompleted ?? []) as JobTime[])) as JobTime[])
    .map(({ id, atS, worker }) => ({ id, atS, worker }));
  if (!record) {
    // Keep the periodic snapshot and every recorded fall, including any after that snapshot.
    const falls = lines.filter(l => "fall" in l).map(l => l.fall as FallRecord);
    const stop = envelopeStop(stderr);
    if (!periodic && !falls.length) {
      const reason = stop ? ` (envelope ${stop} limit)` : "";
      throw new Error("the log holds no final receipt, abort record or periodic report" + reason);
    }
    const measured = periodic?.worldReadback as WorldReadback | undefined;
    return {
      physics: measured || falls.length ? "world" : "unknown",
      readDelayTicks: measured?.readDelayTicks ?? Number.NaN, mode: measured?.mode ?? "", menu: measured?.menu ?? "",
      mechanicsStepS: measured?.mechanicsStepS, factors: measured?.factors,
      outcome: stop ?? "interrupted", elapsedS: Number(periodic?.t ?? falls.at(-1)?.t), ticks: measured?.ticks ?? Number.NaN, digest: String(periodic?.digest ?? ""),
      jobs: history,
      active: activeJobs(periodic?.assign),
      ...(measured?.torques && { torques: measured.torques }),
      ...(measured?.torqueModels && { torqueModels: measured.torqueModels }),
      ...(measured?.drivetrains && { drivetrains: measured.drivetrains }),
      ...(measured?.floor && { floor: measured.floor }),
      falls, stall: null, aborted: null,
      qpFailures: null, splitSubsteps: null, contactsCulled: null, narrowphaseErrors: null, coverage: null,
      portions: (periodic?.portions ?? null) as Record<string, number> | null,
      temperaturesC: (periodic?.temperaturesC ?? null) as Record<string, number> | null, probeC: null, sideC: null,
      staffedCookS: null, cookWorkS: null, robotWorkS: null, spilledKg: null,
    };
  }
  const world = (record.world ?? final?.world) as { falls: FallRecord[]; qpFailures: { total: number }; splitSubsteps: CounterRecord;
    contactsCulled: CounterRecord; narrowphaseErrors: CounterRecord; coverage: CoverageTally;
    torques?: ShiftTorques; torqueModels?: TorqueModels; floor?: ShiftFloor } | undefined;
  const falls = world?.falls ?? lines.filter((l) => "fall" in l).map((l) => l.fall as FallRecord);
  const aborted = (abortLine?.aborted ?? null) as ShiftSummary["aborted"];
  const stall = (record.stall ?? final?.stall ?? null) as ShiftSummary["stall"];
  const finished = final && menuServed(final);
  // A completed job may still be waiting for a hand to release. Only the
  // runner can witness the requested stop, and a late check can reject it.
  const job = final?.witnessedJob;
  const witnessedJob = typeof job === "string" && history.some(row => row.id === job) ? job : undefined;
  const outcome: ShiftSummary["outcome"] = aborted && !aborted.finalChecks ? "aborted" : stall ? "stalled" :
    finished ? "finished" : (record.stoppedAtFall ?? final?.stoppedAtFall) ? "fell" : witnessedJob ? (aborted ? "aborted" : "milestone") : "limit";
  const staffed = final?.staffedHours as { cooks: number } | undefined, work = final?.workHours as { cooks: number; robots: number } | undefined;
  const drivetrains = (record.drivetrains ?? final?.drivetrains) as ShiftSummary["drivetrains"] | undefined;
  return {
    physics: String(record.physics ?? final?.physics ?? "planar"),
    readDelayTicks: Number(record.readDelayTicks ?? final?.readDelayTicks ?? 0),
    mechanicsStepS: (record.mechanicsStepS ?? final?.mechanicsStepS) as number | undefined,
    factors: (record.factors ?? final?.factors) as ShiftSummary["factors"],
    mode: String(record.mode ?? final?.mode ?? ""),
    menu: String(record.menu ?? final?.menu ?? ""),
    outcome,
    ...(outcome === "milestone" && { witnessedJob }),
    elapsedS: Number(final?.elapsed ?? aborted?.t ?? NaN),
    ...(typeof final?.heatOnly === "number" && { heatOnlyS: final.heatOnly }),
    ticks: Number(record.ticks ?? final?.ticks ?? 0),
    digest: String(record.digest ?? final?.digest ?? ""),
    jobs: history,
    active: activeJobs(final?.assignments ?? abortLine?.assignments),
    falls,
    stall,
    aborted,
    boardTrip: final?.boardTrip as ShiftSummary["boardTrip"],
    qpFailures: world ? world.qpFailures.total : null,
    splitSubsteps: world?.splitSubsteps ?? null,
    contactsCulled: world?.contactsCulled ?? null,
    narrowphaseErrors: world?.narrowphaseErrors ?? null,
    coverage: world?.coverage ?? null,
    ...(world?.torques && { torques: world.torques }),
    ...(world?.torqueModels && { torqueModels: world.torqueModels }),
    ...(world?.floor && { floor: world.floor }),
    ...(drivetrains !== undefined && { drivetrains }),
    portions: (final?.portions ?? abortLine?.portions ?? null) as Record<string, number> | null,
    temperaturesC: (final?.temperaturesC ?? periodic?.temperaturesC ?? null) as Record<string, number> | null,
    probeC: ((final?.soupTransfer as { probeC?: number | null } | undefined)?.probeC ?? null),
    sideC: ((final?.side as { temperatureC?: number } | undefined)?.temperatureC ?? null),
    staffedCookS: staffed ? staffed.cooks * 3600 : null,
    cookWorkS: work ? work.cooks * 3600 : null,
    robotWorkS: work ? work.robots * 3600 : null,
    spilledKg: final ? sumSpilled(final) : null,
  };
}

const f = (x: number | null | undefined, d = 1) => (x === null || x === undefined || !Number.isFinite(x) ? "–" : x.toFixed(d));
const at = (step?: TorqueTick) => step ? `${step.tick} · ${step.job ?? "unassigned"}${step.phase ? " / " + step.phase : ""}` : "–";
const G1_KNEES = ["left.knee", "right.knee"];
const G1_KNEE_LIMIT_NM = 90;

/** A short run can demonstrate an exceedance. Only a complete one can rule it out for that shift. */
function actuatorFinding(s: ShiftSummary, torques: ShiftTorques, withDuty: boolean): string {
  const robots = Object.keys(torques);
  const covered = s.coverage?.byRobot ?? {};
  let complete = s.outcome === "finished" && !s.aborted && robots.length === Object.keys(covered).length;
  let ticks = 0, measured = 0, over = 0, kneeLimit = false;
  let worst: { robot: string; name: string; joint: ShiftTorques[string][string] } | undefined;
  for (const [robot, joints] of Object.entries(torques)) {
    const model = s.torqueModels?.[robot], expected = covered[robot]?.ticks;
    const entries = Object.entries(joints);
    if (!expected || model?.sampledTicks !== expected || !entries.length || entries.length !== model.jointCount) complete = false;
    ticks += expected ?? 0;
    if (model?.archetype === "g1") for (const name of G1_KNEES) {
      const knee = joints[name];
      if (!knee) complete = false;
      else if (knee.peakNm >= G1_KNEE_LIMIT_NM) kneeLimit = true;
    }
    for (const [name, joint] of entries) {
      const { effortNm, peakNm, peakRatio, overS, energyJ } = joint;
      if (![effortNm, peakNm, peakRatio, overS, energyJ].every(x => Number.isFinite(x) && x >= 0) ||
          !effortNm || peakRatio !== peakNm / effortNm || (peakNm > effortNm) !== (overS > 0)) {
        complete = false;
        continue;
      }
      measured++;
      if (overS > 0) {
        over++;
        if (!worst || peakRatio > worst.joint.peakRatio) worst = { robot, name, joint };
      }
    }
  }
  if (!measured) return "No usable joint torque readings. Actuator modeling priority is unresolved.";
  const result = [`${over} of ${measured} measured joints exceeded their modeled effort in the recorded window.`];
  if (worst) {
    const { robot, name, joint } = worst;
    const location = joint.peakAt ? ` at tick ${at(joint.peakAt)}` : "";
    result.push(`Highest ratio on ${robot} / ${name} (${f(joint.peakRatio, 4)}× rated${location}).`);
  }
  if (kneeLimit) result.push("Review the G1 knee loading against the published limit.");
  if (!over && !kneeLimit && !withDuty) {
    result.push(complete && ticks === s.coverage?.worldRobotTicks
      ? "Actuator modeling stays low priority for this simulation."
      : "A finished shift with full torque coverage is needed to assess actuator modeling priority.");
  }
  return result.join(" ");
}

/** The summary as Markdown: one section per run. */
export function shiftReportMarkdown(name: string, s: ShiftSummary, duty = ""): string {
  const out: string[] = [];
  out.push(`## ${name}`, "");
  const crew = s.menu && s.mode ? `${s.menu}, ${s.mode} crew, ` : "";
  const delay = s.physics === "world" && Number.isFinite(s.readDelayTicks) ? `, reading delay ${s.readDelayTicks} ticks` : "";
  out.push(`- ${crew}${s.physics} physics${delay}`);
  if (s.factors) {
    const rate = s.mechanicsStepS ? ` · ${f(1 / s.mechanicsStepS, 0)} Hz` : "";
    const { values, inactive, seed } = s.factors;
    const draws = Object.entries(values).map(([id, v]) => `${id}=${v}${inactive.includes(id) ? " (inactive)" : ""}`);
    out.push(`- ${seed === null ? "No seed" : "Seed " + seed}${rate} · ${draws.join(", ")}`);
  }
  const partial = s.outcome === "wall" || s.outcome === "memory" || s.outcome === "interrupted";
  out.push(partial
    ? `- outcome: **${s.outcome}** (${s.outcome === "interrupted" ? "" : "stopped from outside, "}no final receipt); last report at ${f(s.elapsedS)} s of meal time, digest there \`${s.digest}\``
    : `- outcome: **${s.outcome}** at ${f(s.elapsedS)} s of meal time, ${s.ticks} ticks; digest \`${s.digest}\``);
  if (partial) out.push(`- falls recorded: ${s.falls.length}`);
  if (s.witnessedJob) out.push(`- Witnessed completion of ${s.witnessedJob}`);
  if (s.stall) {
    out.push(`- stall at tick ${s.stall.tick} (${f(s.stall.t)} s), no progress since ${f(s.stall.sinceS)} s; fallen: ${s.stall.fallen.join(", ") || "none"}`);
    for (const a of s.stall.assignments) out.push(`  - blocking: ${a.job} (${a.phase}) held by ${a.worker}${a.fallen ? " (fallen)" : ""}, progress ${f(a.progress, 2)}`);
  }
  if (s.aborted) out.push(`- ${s.aborted.finalChecks ? "end-of-shift check failed" : "aborted"} at tick ${s.aborted.tick} (${f(s.aborted.t)} s): ${s.aborted.error}`);
  const active = s.active?.map(job => `  - ${activeJobNote(job)}`).join("\n");
  if (active) out.push(`- In progress at ${f(s.elapsedS)} s`, active);
  const trip = s.boardTrip;
  if (trip && trip.carriedTicks > 0) {
    const mm = (m?: number | null) => m == null ? "–" : f(1000 * m);
    out.push(`- ${trip.worker} carried the washed tray ${f(trip.travelM, 2)} m with opposed grip on ${trip.opposedTicks}/${trip.carriedTicks} ticks, ` +
      `board gap ${mm(trip.support?.gap_m)} mm, knife clearance ${mm(trip.minKnifeGapM)} mm, stand clearance ${mm(trip.minKnifeStandGapM)} mm`);
  }
  if (s.portions) out.push(`- portions ${JSON.stringify(s.portions)}; soup probe ${f(s.probeC)} °C; side ${f(s.sideC)} °C; last temperatures ${JSON.stringify(s.temperaturesC && Object.fromEntries(Object.entries(s.temperaturesC).map(([k, v]) => [k, Math.round(v * 10) / 10])))}`);
  if (s.staffedCookS !== null) out.push(`- staffed cook time ${f(s.staffedCookS)} s, cook work ${f(s.cookWorkS)} s, robot work ${f(s.robotWorkS)} s, spilled ${f(s.spilledKg, 4)} kg`);
  if (s.physics === "world") {
    out.push(`- falls: ${s.falls.length}; QP failures ${s.qpFailures ?? "–"}; split substeps ${s.splitSubsteps?.total ?? "–"}; contacts culled ${s.contactsCulled?.total ?? "–"}; narrowphase refusals ${s.narrowphaseErrors?.total ?? "–"}`);
    if (s.coverage) {
      const c = s.coverage;
      out.push(`- coverage: ${c.scaledByNonWorldTicks} of ${c.worldRobotTicks} world-robot ticks (${f(100 * c.fraction, 2)}%) had their accepted motion scaled below 1 by bodies outside the world ${JSON.stringify(c.byBody)}; ${c.scaledTicks} scaled by anything`);
    }
    if (s.drivetrains) {
      const d = s.drivetrains;
      const step = d.substepS === undefined ? "" : ` · ${1000 * d.substepS} ms substep`;
      out.push("", `**Coupled drivetrains** · ${d.mapping}${step} · ${f(d.wallS, 2)} s wall time`,
        d.includesPlacement ? "Each build includes its placement interval." : "",
        "", "| Robot | Build | Motor | Time s | End °C | Peak °C | Derated s | Voltage or current limited s | Clipped s |",
        "|---|---:|---|---:|---:|---:|---:|---:|---:|");
      for (const r of d.robots) for (const m of r.motors) {
        const measures = [m.timeS, m.windingC, m.peakC, m.deratedS, m.voltageLimitedS, m.clippedS];
        out.push(`| ${r.id} | ${r.build} | ${m.motor} | ${measures.map(x => f(x, 3)).join(" | ")} |`);
      }
      if (!d.robots.length) out.push("", "No coupled robots recorded.");
    }
    if (s.floor) {
      const zones = s.floor.zones.map(z => `${z.id} μ=${z.mu}`).join(", ") || "no floor zones";
      const scope = partial ? "ended stances only" : "including stances cut short at the end";
      out.push("", `**Foot slip** · ${zones} · ${scope}. A slip exceeds ${1000 * SLIP_M} mm from the planted position.`, "",
        "| robot | slips / stances | max slip mm | total slip m | sliding path m | sliding s | loaded foot s | peak friction use | min μ |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|");
      for (const [robot, foot] of Object.entries(s.floor.slip)) {
        out.push(`| ${robot} | ${foot.slips} / ${foot.stances} | ${f(1000 * foot.maxSlipM)} | ${f(foot.slipM, 3)} | ${f(foot.slideM, 3)} | ${f(foot.slideS, 3)} | ${f(foot.loadedS, 3)} | ${f(foot.peakUse, 3)} | ${f(foot.minMu, 3)} |`);
      }
      if (!Object.keys(s.floor.slip).length) out.push("", "No stances recorded yet.");
    }
    if (s.torques) {
      out.push("", actuatorFinding(s, s.torques, Boolean(duty)));
      for (const [robot, joints] of Object.entries(s.torques)) {
        const rows = Object.entries(joints).sort((a, b) => b[1].peakRatio - a[1].peakRatio);
        const over = rows.filter(([, j]) => j.overS > 0).length;
        out.push("", `**${robot}** · ${over}/${rows.length} joints exceeded their modeled effort limit`);
        const model = s.torqueModels?.[robot];
        if (model?.archetype === "g1") {
          // The same anchors as apps/kitchen_world_wasm/tests/torque_readback.rs. Compare the actual
          // knee peaks before rounding, independently of the URDF effort used for the table below.
          out.push("", "published-anchor · [Unitree G1 specifications](https://www.unitree.com/g1/) (2026-12-12)");
          if (model.massKg !== undefined) out.push(`- Unloaded model mass ${f(model.massKg, 2)} kg · G1 with battery approximately 35 kg`);
          for (const knee of G1_KNEES) {
            const j = joints[knee];
            if (!j) continue;
            const compare = (limit: number) => j.peakNm >= limit ? "reaches or exceeds" : "below";
            out.push(`- ${knee} peak ${f(j.peakNm, 3)} N·m · ${compare(G1_KNEE_LIMIT_NM)} G1 maximum ${G1_KNEE_LIMIT_NM} N·m · ${compare(120)} G1 EDU maximum 120 N·m`);
          }
        }
        out.push("",
          "| joint | rated N·m | peak N·m | peak / rated | above limit s | energy J | first over (tick · job) | peak (tick · job) |",
          "|---|---:|---:|---:|---:|---:|---|---|");
        for (const [name, j] of rows) {
          out.push(`| ${name} | ${f(j.effortNm, 2)} | ${f(j.peakNm, 2)} | ${f(j.peakRatio, 4)} | ${f(j.overS, 4)} | ${f(j.energyJ, 3)} | ${at(j.firstOver)} | ${at(j.peakAt)} |`);
        }
      }
    }
    if (s.falls.length) {
      out.push("", "| tick | t s | robot | job | leg | link (z m) | bumper | base z m | tilt ° | stood again | signs before |", "|---|---|---|---|---|---|---|---|---|---|---|");
      for (const x of s.falls) {
        out.push(`| ${x.tick} | ${f(x.t)} | ${x.robot} | ${x.job ?? "–"} | ${x.leg} | ${x.link ?? "–"} (${f(x.linkZ, 3)}) | ${f(x.bumper.forceN, 0)} N ${x.bumper.link ?? ""} ${x.bumper.with ?? ""} | ${f(x.baseZ, 3)} | ${f(x.tiltDeg)} | ${x.recoveredTick ?? "no"} | ${fallSignsNote(x)} |`);
      }
    }
  }
  out.push("", "| job | done at s | worker |", "|---|---|---|");
  for (const j of s.jobs) out.push(`| ${j.id} | ${f(j.atS)} | ${j.worker} |`);
  out.push("");
  return out.join("\n") + duty;
}
