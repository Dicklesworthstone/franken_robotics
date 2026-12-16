/**
 * Screening, bands, the break-even curve and the crew sign test of the headless meal shift
 * (frob-kitchen-shift-screen-bands-signtest-3td5l). Each subcommand writes a batch for tools/kitchen_demo/shift_batch.ts
 * (and its plan beside it), or analyses a finished batch:
 *
 *   bun tools/kitchen_demo/shift_screen.ts morris --out DIR/jobs.json [--r 6] [--levels 4] [--seed 1] [--mode hybrid] [--menu minestrone]
 *   bun tools/kitchen_demo/shift_screen.ts pairs  --out DIR/jobs.json --kind ensemble|curve|sign [--n 10] [--first-seed 1] [--top a,b] [--mixed hybrid] [--control human]
 *   bun tools/kitchen_demo/shift_screen.ts world  --out DIR/jobs.json [--n 8] [--first-seed 1] [--seconds 1500] [--mode hybrid] [--menu minestrone]
 *                                                  [--floor-zones shift|none|ZONES]
 *   bun tools/kitchen_demo/shift_screen.ts analyze --runs DIR [--bands-out FILE]
 *   bun tools/kitchen_demo/shift_screen.ts analyze --runs MORRIS --ensemble-out NEXT/jobs.json --rank-by durationS --take 3 [--balance-clocks]
 *
 * For a complete Morris screen, --ensemble-out writes paired jobs in a separate directory. Rank by one
 * output's measured mu* (durationS by default) and omit factors below 2% on every full-bracket estimate.
 * Without --take, keep all sensitive factors.
 * Use the original --factors file. --control, --first-seed and --n work as for pairs.
 * In pairs --kind ensemble or a follow-on ensemble, --balance-clocks cycles through the file's rates
 * by seed when step-rate is among the selected factors. Other draws keep their usual seed streams.
 * Balanced panel exports require a completed pair for every seed and coverage of every rate.
 * --bands-out exports matched ranges from an ensemble or a complete scheduled sign study. The latter
 * measures variation across clocks and starting conditions with all other inputs held nominal.
 *
 * Every screening run is a complete planar service (`--complete`) with the factor file (`--factors`), each factor
 * pinned or drawn from the stream keyed by (seed, factor). Sign pairs rotate through the factor file's step rates,
 * with both crews on the same clock and the same offset and jitter draws. `world` is the fall-rate ensemble
 * (frob-kitchen-world-fall-rate-ensemble-xkzkj): one world-physics segment of `--seconds` per seed, every factor drawn
 * but the step rate (held at its nominal value, default 30 Hz), no stall stop before the horizon, each member ended at its first fall.
 * Members stand on the shift's wet floor by default (`--floor-zones shift`: the sink, the dish table and the range of
 * web/src/kitchen/floor_zones.ts). At the sink's friction, the friction sweep changed 48.5 % of crossing outcomes
 * (frob-kitchen-world-friction-sweep-killfilm-4vu1v). `--floor-zones none` keeps the floor dry, and any other value
 * is a zone list as the runner takes it (`sink=0.14,dish=0.24`).
 * `analyze` reads the receipts and the plan, and writes `analysis.md` and `analysis.json` into DIR; for `world` it lists
 * every fall with the member's seed and factor values, counts the first falls by robot, job and first sign, and bounds
 * the per-segment probability of a fall (Clopper-Pearson).
 */
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { isDeepStrictEqual, parseArgs } from "node:util";
import { keyedUniform, resolveFactors, type FactorFile } from "../../web/src/kitchen/shift_factors";
import { checkInputs, shiftPaths, studyFactors, type ShiftJob, type ShiftSource } from "./shift_inputs";
import {
  band, bandNeedsRange, clockAtSeed, clockRates, crewSigns, insensitiveFactors, MIN_PANEL_PAIRS,
  morrisDesign, morrisEffects, morrisFactors, morrisRuns, morrisVariance, screeningShares, signSchedule,
  zeroCrossings, type MorrisDesign, type MorrisEffects, type MorrisFactor,
} from "../../web/src/kitchen/shift_screening";
import { breakEvenPercent, clopperPearson, runOutputs, tallyFirstFalls, unservedNote, unservedRun, worldSegmentObserved, type BatchJob, type RunOutputs, type UnservedRun } from "../../web/src/kitchen/shift_stats";
import { fallSignsNote } from "../../web/src/kitchen/shift_record";
import { envelopeStop, summarizeShift } from "../../web/src/kitchen/shift_report";
import { parseFloorZones } from "../../web/src/kitchen/floor_zones";
import { robotOutputs, type DivergenceInputs } from "../../web/src/kitchen/shift_divergence";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    out: { type: "string" }, runs: { type: "string" }, kind: { type: "string" }, "bands-out": { type: "string" },
    "ensemble-out": { type: "string" }, "rank-by": { type: "string" }, take: { type: "string" },
    "balance-clocks": { type: "boolean" },
    r: { type: "string", default: "6" }, levels: { type: "string", default: "4" }, seed: { type: "string", default: "1" },
    n: { type: "string", default: "10" }, top: { type: "string" }, "first-seed": { type: "string", default: "1" },
    seconds: { type: "string", default: "1500" }, "floor-zones": { type: "string", default: "shift" },
    mode: { type: "string", default: "hybrid" }, mixed: { type: "string", default: "hybrid" }, control: { type: "string", default: "human" },
    menu: { type: "string", default: "minestrone" },
    factors: { type: "string", default: resolve(import.meta.dir, "../../web/src/kitchen/shift_factors.json") },
  },
});
const factorsPath = resolve(values.factors!);
const base = (menu: string, mode: string, seed: number) =>
  // A shift that makes no progress for 900 s of meal time ends with a stall report instead of running to its limit.
  ["--menu", menu, "--mode", mode, "--complete", "--factors", factorsPath, "--seed", String(seed), "--record", "--interval", "900",
    "--stall-s", "900"];
const pin = (id: string, v: number | "nominal") => ["--at", `${id}=${v}`];
const labourMultipliers = [0.75, 1, 1.25, 1.5];

interface Plan {
  kind: "morris" | "ensemble" | "curve" | "sign" | "world";
  menu: string;
  mixed?: string;
  control?: string;
  mode?: string;
  seed?: number;
  r?: number;
  levels?: number;
  top?: string[];
  screen?: { metric: string; seed: number; trajectories: number; source?: ShiftSource };
  schedule?: ReturnType<typeof signSchedule>;
  balancedRates?: number[];
  /** world: the segment length [s]. */
  seconds?: number;
  design?: MorrisDesign;
  factors?: MorrisFactor[];
  jobs: ShiftJob[];
}

function checkRuns(plan: Plan) {
  if (plan.kind !== "morris" && plan.kind !== "world" &&
      (!plan.mixed || !plan.control || plan.mixed === plan.control)) {
    throw new Error("pairs: --mixed and --control must name distinct crews");
  }
  // Each name resolves to exactly one receipt on disk. Reading it twice would
  // inflate both the sample size of a range and the evidence for a sign.
  const seen = new Set<string>();
  for (const job of plan.jobs) {
    if (seen.has(job.name)) throw new Error(`duplicate run ${job.name}`);
    seen.add(job.name);
    if (plan.kind === "ensemble" || plan.kind === "sign" || plan.schedule || plan.balancedRates) {
      const seed = Number(job.args[job.args.indexOf("--seed") + 1]);
      const crew = job.args[job.args.indexOf("--mode") + 1];
      // Pairs are joined by name. Bind that name to the actual draw even
      // without a clock schedule so a renamed copy cannot count twice.
      if (!Number.isSafeInteger(seed) || seed < 0 || (crew !== plan.mixed && crew !== plan.control) ||
          job.name !== `${plan.kind}-s${seed}-${crew}`) {
        throw new Error(`${job.name}: inconsistent seed or crew`);
      }
      if (!plan.schedule && !plan.balancedRates) continue;
      const rate = plan.balancedRates ? clockAtSeed(plan.balancedRates, seed) : plan.schedule?.samples[seed]?.rate;
      const validKind = plan.balancedRates ? plan.kind === "ensemble" && !plan.schedule && plan.top?.includes("step-rate")
        : plan.kind === "sign";
      if (!validKind || !Number.isFinite(rate) || !job.args.includes(`step-rate=${rate}`)) {
        throw new Error(`${job.name}: inconsistent ${plan.balancedRates ? "balanced clock" : "sign schedule"}`);
      }
    }
  }
}

function seededDesign(k: number, r: number, levels: number, seed: number) {
  return morrisDesign(k, r, levels, (t, key) => keyedUniform(seed, `morris:${t}:${key}`));
}

function write(plan: Plan, factorSha256: string, out = values.out!) {
  checkRuns(plan);
  plan.jobs = plan.jobs.map(job => ({ ...job, factorSha256 }));
  const path = join(dirname(out), "plan.json");
  if (resolve(out) === resolve(path)) throw new Error("jobs and plan.json need separate paths");
  // A follow-on ensemble must not replace the screen or another batch awaiting analysis.
  if (plan.screen && (existsSync(path) || existsSync(out))) throw new Error("--ensemble-out needs a separate, unused destination");
  const flag = plan.screen ? "wx" : "w";
  mkdirSync(dirname(out), { recursive: true });
  writeFileSync(out, JSON.stringify(plan.jobs, null, 1) + "\n", { flag });
  writeFileSync(path, JSON.stringify(plan) + "\n", { flag });
  console.log(`${plan.kind}: ${plan.jobs.length} runs written to ${out}`);
}

function pairedPlan(file: FactorFile, kind: "sign" | "ensemble" | "curve", menu: string, mixed: string, top: string[]): Plan {
  const control = values.control!, crews = [mixed, control];
  const jobs: BatchJob[] = [];
  let schedule: Plan["schedule"];
  let balancedRates: number[] | undefined;
  for (const id of top) if (!file.factors.some(f => f.id === id)) throw new Error(`--top ${id}: no such factor`);
  if (kind === "ensemble" && !top.length) throw new Error("--top names the factors the ensemble draws");
  if (kind === "curve") {
    for (const m of labourMultipliers) {
      // The reported abscissa must be an actual, runnable labour pin, even for a partial factor file.
      resolveFactors(file, null, { labour: m });
      for (const crew of crews) {
        jobs.push({ name: `curve-labour${m}-${crew}`, args: [...base(menu, crew, 1),
          ...file.factors.flatMap(f => pin(f.id, f.id === "labour" ? m : "nominal"))] });
      }
    }
  } else {
    const first = Number(values["first-seed"]), n = Number(values.n);
    if (!Number.isSafeInteger(n) || n < 1 || !Number.isSafeInteger(first) || first < 0 ||
        !Number.isSafeInteger(first + (n - 1))) throw new Error("pairs: invalid --n or --first-seed");
    if (kind === "sign") schedule = signSchedule(file, first, n);
    if (values["balance-clocks"]) {
      if (!top.includes("step-rate")) throw new Error("--balance-clocks needs step-rate among the selected factors");
      balancedRates = clockRates(file);
    }
    const nominal = file.factors.filter(f => !top.includes(f.id)).flatMap(f => pin(f.id, "nominal"));
    for (let i = 0; i < n; i++) for (const crew of crews) {
      const seed = first + i, rate = balancedRates ? clockAtSeed(balancedRates, seed) : schedule?.samples[seed]?.rate;
      jobs.push({ name: `${kind}-s${seed}-${crew}`, args: [...base(menu, crew, seed),
        ...(rate === undefined ? [] : pin("step-rate", rate)), ...nominal] });
    }
  }
  return { kind, menu, mixed, control, top, schedule, balancedRates, jobs };
}

const saved: Plan | undefined = positionals[0] === "analyze" && values.runs
  ? JSON.parse(readFileSync(join(values.runs, "plan.json"), "utf8")) : undefined;
if (saved) checkRuns(saved);
if (values["bands-out"] && saved?.kind !== "ensemble" && saved?.kind !== "sign") {
  throw new Error("--bands-out needs an ensemble or scheduled sign analysis");
}
const ensembleOut = values["ensemble-out"];
if (ensembleOut && saved?.kind !== "morris") throw new Error("--ensemble-out needs a Morris analysis");
if (values["balance-clocks"] && !ensembleOut && !(positionals[0] === "pairs" && values.kind === "ensemble")) {
  throw new Error("--balance-clocks needs pairs --kind ensemble or --ensemble-out");
}
if (!ensembleOut && (values["rank-by"] !== undefined || values.take !== undefined)) {
  throw new Error("--rank-by and --take require --ensemble-out");
}
let source: ShiftSource | undefined;

if (positionals[0] === "morris" && values.out) {
  const { file, factorSha256 } = studyFactors(factorsPath);
  const skip = file.factors.some(f => f.id === "read-delay") ? ["read-delay"] : [];
  const seed = Number(values.seed), r = Number(values.r), levels = Number(values.levels);
  const factors = morrisFactors(file, skip);
  const design = seededDesign(factors.length, r, levels, seed);
  const jobs = morrisRuns(design, factors).map(({ t, j, values: v }) => ({
    name: `morris-t${t}-p${j}`,
    args: [...base(values.menu!, values.mode!, seed), ...Object.entries(v).flatMap(([id, x]) => pin(id, x)),
      ...skip.flatMap((id) => pin(id, "nominal"))],
  }));
  write({ kind: "morris", menu: values.menu!, mode: values.mode!, seed, r, levels, design, factors, jobs }, factorSha256);
} else if (positionals[0] === "pairs" && values.out && ["ensemble", "curve", "sign"].includes(values.kind ?? "")) {
  const { file, factorSha256 } = studyFactors(factorsPath);
  const kind = values.kind as "ensemble" | "curve" | "sign";
  const top = kind === "ensemble" ? (values.top ?? "").split(",").filter(Boolean)
    : kind === "sign" ? ["step-rate", "start-offset", "start-jitter"] : [];
  write(pairedPlan(file, kind, values.menu!, values.mixed!, top), factorSha256);
} else if (positionals[0] === "world" && values.out) {
  const { file, factorSha256 } = studyFactors(factorsPath);
  const n = Number(values.n), first = Number(values["first-seed"]), seconds = Number(values.seconds);
  if (!(Number.isSafeInteger(n) && n >= 1 && Number.isSafeInteger(first) && first >= 0 &&
    Number.isSafeInteger(first + (n - 1)) && Number.isFinite(seconds) && seconds > 0)) throw new Error("world: --n, --first-seed, --seconds");
  const clock = file.factors.some(f => f.id === "step-rate") ? pin("step-rate", "nominal") : [];
  // A zone list the runner would refuse fails here, before any member starts.
  const zones = values["floor-zones"]!, wet = zones === "none" ? [] : (parseFloorZones(zones), ["--floor-zones", zones]);
  const jobs: BatchJob[] = [];
  for (let seed = first; seed < first + n; seed++) {
    // Each member draws every factor from (seed, factor) but the step rate; the stall limit lies past the horizon so
    // every member is exposed for the whole segment unless it ends otherwise. The bound counts members that fell, so a
    // member ends at its first fall: ticks with a robot lying on the floor take many times longer.
    jobs.push({ name: `world-s${seed}`, args: ["--menu", values.menu!, "--mode", values.mode!, "--physics", "world",
      "--seconds", String(seconds), "--factors", factorsPath, "--seed", String(seed), "--record", "--interval", "60",
      "--stall-s", String(seconds + 1), "--stop-at-fall", ...clock, ...wet] });
  }
  write({ kind: "world", menu: values.menu!, mode: values.mode!, seed: first, seconds, jobs }, factorSha256);
} else if (values.runs && saved?.kind === "world") {
  const dir = values.runs, plan = saved;
  type Member = { name: string; seed: number; exit: number | null; wallS: number; outcome: string; reachedS: number; ticks: number;
    mechanicsStepS?: number; readDelayTicks?: number;
    digest: string; exposed: boolean; falls: ReturnType<typeof summarizeShift>["falls"]; values: Record<string, number>; qpFailures: number | null };
  const members: Member[] = [];
  for (const job of plan.jobs) {
    const paths = shiftPaths(dir, job.name), seed = Number(job.args[job.args.indexOf("--seed") + 1]);
    if (!existsSync(paths.meta)) continue;
    const meta = JSON.parse(readFileSync(paths.meta, "utf8"));
    source = checkInputs(job, meta, source);
    const text = readFileSync(paths.log, "utf8");
    let s: ReturnType<typeof summarizeShift> | null = null;
    const stderr = existsSync(paths.err) ? readFileSync(paths.err, "utf8") : "";
    try { s = summarizeShift(text, stderr); } catch { /* no receipt at all: counted as not run */ }
    if (!s) { members.push({ name: job.name, seed, exit: meta.exit, wallS: meta.wallS, outcome: envelopeStop(stderr) ?? "no receipt", reachedS: 0, ticks: 0, digest: "",
      exposed: false, falls: [], values: {}, qpFailures: null }); continue; }
    if (s.factors && s.factors.seed !== seed) throw new Error(`${job.name}: recorded seed ${s.factors.seed} differs from planned seed ${seed}`);
    if (s.physics === "planar" || (s.mode && s.mode !== plan.mode) || (s.menu && s.menu !== plan.menu)) {
      throw new Error(`${job.name}: recorded physics, crew or menu differs from the world plan`);
    }
    const exposed = worldSegmentObserved(s, plan.seconds!);
    members.push({ name: job.name, seed, exit: meta.exit, wallS: meta.wallS, outcome: s.outcome, reachedS: s.elapsedS, ticks: s.ticks,
      mechanicsStepS: s.mechanicsStepS, readDelayTicks: s.readDelayTicks,
      digest: s.digest, exposed, falls: s.falls, values: s.factors?.values ?? {}, qpFailures: s.qpFailures });
  }
  const counted = members.filter((m) => m.exposed), fell = counted.filter((m) => m.falls.length > 0);
  const bound = counted.length ? clopperPearson(fell.length, counted.length) : null;
  const first = tallyFirstFalls(fell.map((m) => m.falls[0]!));
  // Plans written before wet floors were the default carry no --floor-zones: their members stood on a dry floor.
  const zoneArg = plan.jobs[0]?.args.indexOf("--floor-zones") ?? -1;
  const floor = zoneArg < 0 ? "dry floor" : `floor zones ${plan.jobs[0]!.args[zoneArg + 1]}`;
  const md: string[] = [`# World-physics fall-rate ensemble: ${plan.menu}, ${plan.mode} crew, ${plan.seconds} s segments, ${floor}`, "",
    `${members.length} of ${plan.jobs.length} members run; N = ${counted.length} counted (whole segment, or a fall before the end); ` +
    `${fell.length} with at least one fall; ${counted.reduce((a, m) => a + m.falls.length, 0)} falls in all.`, ""];
  if (bound) {
    md.push(`Per-segment probability of at least one fall (Clopper-Pearson, 95 %): ${(100 * fell.length / counted.length).toFixed(1)} % observed, ` +
      `two-sided interval ${(100 * bound.lower).toFixed(1)}-${(100 * bound.upper).toFixed(1)} %, one-sided upper bound ${(100 * bound.upperOneSided).toFixed(1)} %.`, "");
  }
  if (fell.length) {
    const line = (by: Record<string, number>) => Object.entries(by).map(([k, n]) => `${k} ${n}`).join(", ");
    md.push(`First falls by robot: ${line(first.robot)}.`, "", `By job: ${line(first.job)}.`, "", `By first sign before the fall: ${line(first.firstSign)}.`, "");
  }
  md.push("| member | seed | outcome | reached s | exit | wall s | digest | falls | QP failures | factor values |", "|---|---|---|---|---|---|---|---|---|---|");
  for (const m of members) {
    md.push(`| ${m.name} | ${m.seed} | ${m.outcome}${m.exposed ? "" : " (censored)"} | ${m.reachedS.toFixed(1)} | ${m.exit} | ${Math.round(m.wallS)} | ` +
      `${m.digest} | ${m.falls.length} | ${m.qpFailures ?? "–"} | ${JSON.stringify(Object.fromEntries(Object.entries(m.values).map(([k, v]) => [k, Number(v.toFixed(4))])))} |`);
  }
  md.push("", "## Every fall", "", "| member | tick | t s | robot | job | leg | link (z m) | bumper | tilt ° | stood again | signs before |", "|---|---|---|---|---|---|---|---|---|---|---|");
  for (const m of members) for (const f of m.falls) {
    md.push(`| ${m.name} | ${f.tick} | ${f.t.toFixed(1)} | ${f.robot} | ${f.job ?? "–"} | ${f.leg} | ${f.link ?? "–"} (${f.linkZ?.toFixed(3) ?? "–"}) | ` +
      `${Math.round(f.bumper.forceN)} N ${f.bumper.link ?? ""} ${f.bumper.with ?? ""} | ${f.tiltDeg.toFixed(1)} | ${f.recoveredTick ?? "no"} | ${fallSignsNote(f)} |`);
  }
  writeFileSync(join(dir, "analysis.md"), md.join("\n") + "\n");
  writeFileSync(join(dir, "analysis.json"), JSON.stringify({ plan: { ...plan, jobs: plan.jobs.length }, source, bound, firstFalls: first,
    members: members.map(({ falls, ...m }) => ({ ...m, falls: falls.map(({ before: _b, ...f }) => f) })) }, null, 1) + "\n");
  console.log(md.join("\n"));
} else if (values.runs && saved) {
  const dir = values.runs, plan = saved;
  type Out = RunOutputs & { spilledKg: number; contactPoints: number; collisionEvents: number; falls: number };
  const outputs = new Map<string, Out | null>(), notes = new Map<string, string>(), drawn = new Map<string, Record<string, number>>();
  // Additional outputs used by kitchen_shift_divergence.ts --bands DIR/analysis.json.
  const measurements = new Map<string, number[]>();
  const unserved: ({ name: string } & UnservedRun)[] = [];
  const failedChecks: { name: string; reason: string }[] = [];
  for (const job of plan.jobs) {
    const paths = shiftPaths(dir, job.name);
    if (!existsSync(paths.meta)) { outputs.set(job.name, null); notes.set(job.name, "not run"); continue; }
    const meta = JSON.parse(readFileSync(paths.meta, "utf8"));
    source = checkInputs(job, meta, source);
    const text = readFileSync(paths.log, "utf8");
    const receipts: Record<string, unknown>[] = text.split("\n").filter((l) => l.startsWith("{")).flatMap((l) => {
      try { return [JSON.parse(l)]; } catch { return []; }
    });
    const final = receipts.findLast((r) => r.history !== undefined);
    if (!final || !runOutputs(final).finished) {
      const stop = !final && existsSync(paths.err) ? envelopeStop(readFileSync(paths.err, "utf8")) : undefined;
      unserved.push({ name: job.name, ...unservedRun(receipts, meta.exit, stop) });
    }
    if (!final) {
      outputs.set(job.name, null);
      notes.set(job.name, `exit ${meta.exit}, no final receipt, ${unservedNote(unserved.at(-1)!)}`);
      continue;
    }
    const s = summarizeShift(text), o = runOutputs(final);
    const seed = Number(job.args[job.args.indexOf("--seed") + 1]);
    if (s.factors && s.factors.seed !== seed) throw new Error(`${job.name}: recorded seed ${s.factors.seed} differs from planned seed ${seed}`);
    if (plan.kind === "curve" && s.factors) {
      const labour = s.factors.values.labour;
      if (labour === undefined || !labourMultipliers.includes(labour) || !job.args.includes(`labour=${labour}`) ||
          !job.name.startsWith(`curve-labour${labour}-`)) throw new Error(`${job.name}: recorded labour differs from the planned multiple`);
    }
    if (s.physics !== "planar" || (s.menu && s.menu !== plan.menu) || (s.mode && s.mode !== job.args[job.args.indexOf("--mode") + 1])) {
      throw new Error(`${job.name}: recorded physics, crew or menu differs from the planar plan`);
    }
    // The runner writes its final receipt before checking the physical evidence for the meal.
    if (o.finished && (meta.exit !== 0 || s.aborted)) {
      const reason = `exit ${meta.exit}, ${s.aborted?.error ?? "run failed after the final receipt"}`;
      failedChecks.push({ name: job.name, reason });
      outputs.set(job.name, null);
      notes.set(job.name, reason);
      continue;
    }
    // A missing time must not become a measured zero in a variance, band or paired comparison.
    const staffed = final.staffedHours as { cooks: number; robots: number };
    const work = final.workHours as { cooks: number };
    if (!Number.isFinite(staffed.cooks)) o.staffedCookS = Number.NaN;
    if (!Number.isFinite(staffed.robots)) o.robotOnShiftS = Number.NaN;
    if (!Number.isFinite(work.cooks)) o.cookWorkS = Number.NaN;
    if (o.finished && values["bands-out"]) {
      if (![final.elapsed, staffed.cooks, staffed.robots, work.cooks].every(Number.isFinite) ||
          o.durationS <= 0 || o.staffedCookS <= 0 || o.cookWorkS < 0 || o.robotOnShiftS < 0 ||
          (s.mode === plan.mixed && o.robotOnShiftS === 0)) throw new Error(`${job.name}: panel ranges need measured times`);
      if (final.opening !== "storage" || final.physics !== "planar" || !job.args.includes("--complete") ||
          !s.mode || !s.menu || s.stall) throw new Error(`${job.name}: panel ranges need full shifts from storage`);
    }
    if (o.finished && plan.schedule) {
      const expected = plan.schedule.samples[seed], actual = s.factors?.values;
      if (!expected || s.mechanicsStepS !== 1 / expected.rate || actual?.["step-rate"] !== expected.rate ||
          actual["start-offset"] !== expected.offset || actual["start-jitter"] !== expected.jitter) {
        throw new Error(`${job.name}: recorded clock, offset or start jitter differs from the sign schedule`);
      }
    }
    if (o.finished && plan.kind === "ensemble") {
      // Agreement between crews alone cannot detect a missing draw in both runs.
      for (const id of plan.top ?? []) {
        if (!Number.isFinite(s.factors?.values[id])) throw new Error(`${job.name}: missing measured ${id} for ensemble`);
      }
      if (plan.balancedRates && s.factors?.values["step-rate"] !== clockAtSeed(plan.balancedRates, seed)) {
        throw new Error(`${job.name}: recorded step-rate differs from the balanced clock`);
      }
    }
    if (o.finished && !plan.schedule) {
      const rate = s.factors?.values["step-rate"];
      if (rate !== undefined && (!Number.isFinite(rate) || rate <= 0 || s.mechanicsStepS !== 1 / rate)) {
        throw new Error(`${job.name}: recorded clock differs from step-rate`);
      }
    }
    // A receipt without the safety record (a runner older than it) leaves those outputs unmeasured.
    const safety = final.safety as { contactPoints?: number; contactTicks?: number; byRobot?: DivergenceInputs["robots"] } | undefined;
    if (o.finished && (plan.kind === "ensemble" || plan.kind === "sign")) {
      if (final.opening !== undefined && final.opening !== "storage") throw new Error(`${job.name}: expected storage opening`);
      const crew = s.mode === plan.mixed ? "mixed" : s.mode === plan.control ? "control" : undefined;
      const measure = (key: string, x: number | null | undefined) => {
        if (!crew || typeof x !== "number" || !Number.isFinite(x)) return;
        const name = `${crew}:${key}`;
        const samples = measurements.get(name) ?? [];
        samples.push(x);
        measurements.set(name, samples);
      };
      // Use the first completion, as the comparison does. A repeated
      // history entry must never give a shift extra weight.
      const seen = new Set<string>();
      for (const job of s.jobs) if (!seen.has(job.id)) {
        measure(`job:${job.id}`, job.atS);
        seen.add(job.id);
      }
      measure("robotWorkS", s.robotWorkS);
      measure("contactTicks", safety?.contactTicks);
      for (const [id, row] of Object.entries(safety?.byRobot ?? {})) {
        for (const [key] of robotOutputs) measure(`${id}:${key}`, row[key]);
      }
    }
    outputs.set(job.name, o.finished ? { ...o, spilledKg: s.spilledKg ?? Number.NaN, contactPoints: safety?.contactPoints ?? Number.NaN,
      collisionEvents: safety?.byRobot
        ? Object.values(safety.byRobot).reduce((a, r) => a + (r.collisionEvents ?? Number.NaN), 0) : Number.NaN,
      falls: s.falls.length } : null);
    notes.set(job.name, `exit ${meta.exit}, ${Math.round(meta.wallS)} s wall${o.finished ? "" : `, ${unservedNote(unserved.at(-1)!)}`}`);
    drawn.set(job.name, s.factors?.values ?? {});
  }
  // Use the same outputs for the report and the matched-pair panel.
  const metrics = [
    ["durationS", "shift duration [s]", "duration"],
    ["staffedCookS", "staffed cook time [s]", "staffedCook"],
    ["cookWorkS", "cook work [s]", "cookWork"],
    ["spilledKg", "spilled mass [kg]", "spilledKg"],
    ["contactPoints", "scene contact points", "contactPoints"],
    ["collisionEvents", "robot collision events", "collisionEvents"],
    ["falls", "falls", "falls"],
  ] as const;
  const md: string[] = [], json: Record<string, unknown> = { plan: { ...plan, jobs: plan.jobs.length }, source };
  const done = [...outputs.values()].filter(Boolean).length;
  md.push(`# ${plan.kind} batch: ${done} of ${plan.jobs.length} runs served the menu and passed checks`, "");
  json.failedChecks = failedChecks;
  if (failedChecks.length) {
    md.push("Runs excluded after the final receipt:", "", ...failedChecks.map(r => `- ${r.name}: ${r.reason}`), "");
  }
  // A run that did not serve has no completed-shift outputs. It is an outcome of the batch, so say what stopped it.
  json.unserved = unserved;
  if (unserved.length) {
    md.push("Runs that did not serve, left out of every band, effect and test below:", "",
      ...unserved.map((u) => `- ${u.name}: ${unservedNote(u)}`), "");
  }
  const format = (x: number | undefined, digits: number) =>
    typeof x === "number" && Number.isFinite(x) ? x.toFixed(digits) : "–";
  if (plan.kind === "morris") {
    const d = plan.design!, factors = plan.factors!;
    // A damaged move order can leave every saved input point intact while
    // assigning its change to another factor. Check against the original seed.
    if (plan.r !== d.trajectories.length || !isDeepStrictEqual(d, seededDesign(factors.length, plan.r, plan.levels!, plan.seed!))) {
      throw new Error("Morris design differs from its seed, levels or trajectory count");
    }
    const points = morrisRuns(d, factors);
    for (const point of points) {
      const name = `morris-t${point.t}-p${point.j}`;
      if (!outputs.get(name)) continue;
      const actual = drawn.get(name);
      for (const [id, value] of Object.entries(point.values)) {
        if (actual?.[id] !== value) throw new Error(`${name}: recorded ${id} differs from the Morris point`);
      }
    }
    md.push(`Morris screening: ${plan.menu}, ${plan.mode} crew, k = ${factors.length}, r = ${plan.r}, ${plan.levels} levels, delta ${d.delta.toFixed(3)}, seed ${plan.seed}.`,
      "Effects use the actual change in each input, scaled to its full bracket. Screening shares normalise mu*² across factors. A missing factor leaves the shares unknown.",
      "Variance shares split the observed spread along each trajectory by step covariance. Negative shares offset other steps. Differences between trajectory means stay separate.",
      "Calibration has lower priority when every measured effect is below 2% of both endpoint values and no step is missing.", "");
    const result: Record<string, { effects: MorrisEffects[]; shares: Record<string, number>; insensitive: string[];
      variance: ReturnType<typeof morrisVariance> }> = {};
    for (const [key, label] of metrics) {
      const ys = d.trajectories.map((tr, t) => tr.points.map((_, j) => outputs.get(`morris-t${t}-p${j}`)?.[key] as number | undefined ?? null));
      const effects = morrisEffects(d, factors, ys), shares = screeningShares(effects), inert = insensitiveFactors(d, factors, ys);
      const variance = morrisVariance(d, factors, ys);
      result[key] = { effects, shares, insensitive: inert, variance };
      md.push(`## ${label} (\`${key}\`)`, "",
        variance.total === null ? "Incomplete output. Variance shares withheld." :
          variance.total === 0 ? "Constant output. Variance shares undefined." :
            `Observed variance ${variance.total.toPrecision(6)} in squared output units. Between trajectories ${format(100 * variance.betweenShare!, 1)}%.`,
        "", "| factor | mu | mu* | sigma | n | screening % | variance % | insensitive (< 2 % per bracket) |",
        "|---|---|---|---|---|---|---|---|");
      for (const e of effects.toSorted((a, b) => (b.muStar || 0) - (a.muStar || 0))) {
        const share = variance.shares ? format(100 * variance.shares[e.id]!, 1) : "–";
        md.push(`| ${e.id} | ${format(e.mu, 3)} | ${format(e.muStar, 3)} | ${format(e.sigma, 3)} | ${e.n} | ${format(100 * shares[e.id]!, 1)} | ${share} | ${inert.includes(e.id) ? "yes" : ""} |`);
      }
      md.push("");
    }
    json.morris = result;
    if (ensembleOut) {
      const metric = values["rank-by"] ?? "durationS", take = Number(values.take ?? factors.length);
      if (!Number.isSafeInteger(take) || take < 1) throw new Error("--take needs a positive whole number");
      const row = result[metric];
      if (!Object.hasOwn(result, metric) || !row) throw new Error(`--rank-by needs one of ${Object.keys(result).join(", ")}`);
      if (done !== points.length || plan.jobs.length !== points.length ||
          row.effects.some(e => e.n !== d.trajectories.length || !Number.isFinite(e.muStar))) {
        throw new Error(`incomplete Morris screen for ${metric}. Every factor needs all its measured steps`);
      }
      const top = row.effects.filter(e => !row.insensitive.includes(e.id))
        .sort((a, b) => b.muStar - a.muStar).slice(0, take).map(e => e.id);
      if (!top.length) throw new Error(`no sensitive factors for ${metric}`);
      const { file, factorSha256 } = studyFactors(factorsPath);
      if (plan.jobs.some(job => job.factorSha256 !== factorSha256)) throw new Error("factor file differs from the Morris screen");
      const next = pairedPlan(file, "ensemble", plan.menu, plan.mode!, top);
      next.screen = { metric, seed: plan.seed!, trajectories: d.trajectories.length, source };
      write(next, factorSha256, ensembleOut);
      md.push(`Ensemble for ${metric} varies ${top.join(", ")}. All other factors stay nominal.`, "");
    }
  } else {
    const pairs = plan.jobs.filter((j) => j.name.endsWith(`-${plan.mixed}`)).map((j) => {
      const stem = j.name.slice(0, -plan.mixed!.length - 1);
      const other = `${stem}-${plan.control}`;
      const mixed = outputs.get(j.name) ?? null, control = outputs.get(other) ?? null;
      const a = drawn.get(j.name) ?? {}, b = drawn.get(other) ?? {};
      if (mixed && control && (Object.keys(a).length !== Object.keys(b).length || Object.keys(a).some(id => a[id] !== b[id]))) {
        throw new Error(`${stem}: mixed and control factor values differ`);
      }
      const seed = Number(j.args[j.args.indexOf("--seed") + 1]);
      const sample = plan.schedule?.samples[seed];
      return { stem, mixed, control, seed, rate: sample?.rate ?? a["step-rate"], offset: sample?.offset ?? a["start-offset"] };
    });
    const rows = pairs.map((p) => ({ ...p, breakEven: p.mixed && p.control ? breakEvenPercent(p.mixed, p.control) : Number.NaN,
      durationDiff: p.mixed && p.control ? p.mixed.durationS - p.control.durationS : Number.NaN,
      staffedDiff: p.mixed && p.control ? p.mixed.staffedCookS - p.control.staffedCookS : Number.NaN }));
    md.push(`${plan.kind}: ${plan.menu}, ${plan.mixed} against ${plan.control}${plan.top?.length ? `, studying ${plan.top.join(", ")}` : ""}.`, "",
      "| run | mixed duration s | control duration s | mixed staffed cook s | control staffed cook s | break-even % | values |", "|---|---|---|---|---|---|---|");
    for (const r of rows) {
      const inputs = Object.entries(drawn.get(`${r.stem}-${plan.mixed}`) ?? {})
        .filter(([id]) => plan.top?.includes(id) || plan.kind === "curve" && id === "labour");
      md.push(`| ${r.stem} | ${format(r.mixed?.durationS, 1)} | ${format(r.control?.durationS, 1)} | ` +
        `${format(r.mixed?.staffedCookS, 1)} | ${format(r.control?.staffedCookS, 1)} | ${format(r.breakEven, 3)} | ${JSON.stringify(Object.fromEntries(inputs))} |`);
    }
    md.push("");
    const sign = plan.kind === "sign" ? crewSigns(rows.map(({ stem, seed, rate, offset, durationDiff, staffedDiff }) =>
      ({ stem, seed, rate, offset, durationDiff, staffedDiff })), plan.schedule?.rates) : undefined;
    const matched = rows.filter(r => r.mixed && r.control);
    const rates = plan.balancedRates;
    if (rates) {
      const coverage = rates.map(rate => ({
        rate, planned: rows.filter(r => clockAtSeed(rates, r.seed) === rate).length,
        matched: matched.filter(r => r.rate === rate).length,
      }));
      json.clockCoverage = coverage;
      md.push("Balanced clock coverage", "", ...coverage.map(c => `- ${c.rate} Hz, ${c.matched} of ${c.planned} matched pairs`), "");
      if (values["bands-out"] && (matched.length < MIN_PANEL_PAIRS || matched.length * 2 !== plan.jobs.length ||
          coverage.some(c => !c.matched || c.matched !== c.planned))) {
        throw new Error(`panel ranges need a complete balanced ensemble with every clock and at least ${MIN_PANEL_PAIRS} pairs`);
      }
    }
    // A short seeded ensemble can draw the same clock every time. Count only
    // inputs that reached both crews, just as we do for the paired break-even.
    if (plan.kind === "ensemble" && matched.length) {
      md.push(`Inputs across ${matched.length} matched pairs`, "");
      json.matchedFactors = Object.fromEntries((plan.top ?? []).map(id => {
        const values = matched.map(r => drawn.get(`${r.stem}-${plan.mixed}`)![id]!);
        const levels = [...new Set(values)].sort((a, b) => a - b);
        const min = levels[0]!, max = levels[levels.length - 1]!;
        md.push(levels.length === 1 ? `- ${id} stayed at ${min}` : `- ${id} ranged from ${min} to ${max} (${levels.length} values)`);
        return [id, { distinct: levels.length, min, max }];
      }));
      md.push("");
    }
    // A partial clock schedule can bias both endpoints. Keep reporting its individual
    // signs, but never replace the panel's recorded ranges with that partial sample.
    const completeSign = sign?.duration && plan.schedule && matched.length >= MIN_PANEL_PAIRS &&
      matched.length === Object.keys(plan.schedule.samples).length && matched.length * 2 === plan.jobs.length;
    const factorSha256 = plan.jobs[0]?.factorSha256;
    if (sign && values["bands-out"]) {
      if (!completeSign) throw new Error(`panel ranges need a complete sign schedule with at least ${MIN_PANEL_PAIRS} matched pairs`);
      if (!source?.commit || !source.runnerBlob || !factorSha256 || plan.jobs.some(j => j.factorSha256 !== factorSha256)) {
        throw new Error("scheduled ranges need one recorded simulator and factor file");
      }
    }
    if (plan.kind === "ensemble" || completeSign) {
      const bands: Record<string, unknown> = {};
      md.push("All completed shifts for each crew, including shifts whose partner failed. Break-even uses matched pairs.", "",
        "| output | crew | p10 | p50 | p90 | n | width / p50 |", "|---|---|---|---|---|---|---|");
      const bandRow = (label: string, crew: string, b: ReturnType<typeof band>) =>
        `| ${label} | ${crew} | ${format(b.p10, 3)} | ${format(b.p50, 3)} | ${format(b.p90, 3)} | ${b.n} | ${format(b.relativeWidth, 3)} |`;
      for (const [key, label] of metrics) for (const crew of ["mixed", "control"] as const) {
        const b = band(rows.map((r) => (r[crew]?.[key] as number | undefined) ?? Number.NaN));
        bands[`${crew}:${key}`] = b;
        md.push(bandRow(label, crew, b));
      }
      const be = band(rows.map((r) => r.breakEven));
      bands.breakEven = be;
      for (const [key, samples] of measurements) bands[key] = band(samples);
      md.push(bandRow("break-even %", "pair", be), "");
      json.bands = bands;
      // Compare the two crews over the same seeds. The marginal samples above can differ after stalls.
      const shown: Record<string, unknown>[] = [];
      const show = (metric: string, crew: string, b: ReturnType<typeof band>, boundary: number) => {
        if (b.n < MIN_PANEL_PAIRS || !bandNeedsRange(b, [boundary])) return;
        shown.push({ menu: plan.menu, mixed: plan.mixed, control: plan.control, metric, crew, p10: b.p10, p50: b.p50,
          p90: b.p90, n: b.n, ...(b.p10 < boundary && boundary < b.p90 ? { boundary } : {}) });
        md.push(`- ${metric} (${crew}): ${b.p10.toFixed(3)}–${b.p90.toFixed(3)}, n = ${b.n}`);
      };
      md.push(`Meal panel: ${matched.length} of ${rows.length} matching pairs. Ranges need at least ${MIN_PANEL_PAIRS} pairs.`, "");
      for (const [key, , metric] of metrics) {
        const samples = matched.filter(r => Number.isFinite(r.mixed![key]) && Number.isFinite(r.control![key]));
        const mixed = band(samples.map(r => r.mixed![key])), control = band(samples.map(r => r.control![key]));
        show(metric, "mixed", mixed, control.p50);
        show(metric, "control", control, mixed.p50);
      }
      show("breakEven", "pair", be, 0);
      json.panelBands = shown;
      json.matchedPairs = matched.map(r => r.stem);
      if (values["bands-out"]) {
        const clocks = matched.map(r => r.rate);
        const rates = clocks.length && clocks.every((hz): hz is number => Number.isFinite(hz))
          ? [...new Set(clocks)].sort((a, b) => a - b) : undefined;
        writeFileSync(values["bands-out"], JSON.stringify({ schema: "frob.shift-bands/1",
          source: `tools/kitchen_demo/shift_screen.ts ${plan.kind} over ${plan.top?.join(", ")}, ${matched.length} seeded pairs`,
          study: { kind: plan.kind, ...source, factorSha256,
            seeds: matched.map(r => r.seed), rates, balancedRates: plan.balancedRates }, bands: shown }, null, 1) + "\n");
        md.push(`${shown.length} band(s) written for the meal panel to ${values["bands-out"]}.`, "");
      }
    }
    if (plan.kind === "curve") {
      // Keep holes even if the saved job list itself was split into batches.
      const points = labourMultipliers.map(x => ({
        x, y: rows.find(r => r.stem === `curve-labour${x}`)?.breakEven ?? Number.NaN,
      }));
      const crossings = zeroCrossings(points);
      const measured = points.filter(p => Number.isFinite(p.y)).length;
      json.curve = { points, flip: crossings[0] ?? null, crossings, measured };
      const samples = points.map(p => `${p.x}× ${Number.isFinite(p.y) ? p.y.toFixed(3) + "%" : "unmeasured"}`);
      const zeros = crossings.map(x => x.toFixed(3)).join(", ");
      md.push(`Break-even by labour setting (% of one cook's rate) — ${samples.join(", ")}.`);
      if (measured < points.length) md.push(`The curve is incomplete (${measured} of ${points.length} pairs).`);
      md.push(crossings.length ? `The piecewise-linear curve reaches zero at ${zeros} × nominal labour.` :
        measured < 2 ? "Too few completed pairs to check for a sign change." :
        measured < points.length ? "No adjacent measured pair brackets zero." :
        "The break-even does not change sign between the measured multiples.", "");
    }
    if (sign) {
      json.signTest = sign;
      const { duration, staffed, byRate, offsets, missingRates } = sign;
      const summary = (test: typeof duration) => {
        if (!test) return "–";
        const sample = test.verdict === "too few non-tied pairs"
          ? `${test.positive + test.negative} of ${test.minimumNonTies} needed, ` : "";
        return `${test.verdict} (${sample}p = ${test.p.toFixed(4)})`;
      };
      md.push("## Crew-difference sign test (mixed minus control)", "",
        "| Clock | Matched pairs | Shift duration | Staffed cook time |", "|---|---|---|---|");
      for (const row of byRate) {
        const count = row.planned === null ? row.completed : `${row.completed} of ${row.planned}`;
        md.push(`| ${row.rate} Hz | ${count} | ${summary(row.duration)} | ${summary(row.staffed)} |`);
      }
      md.push("", `Measured start offsets in ticks: ${offsets.join(", ") || "–"}.`);
      if (duration && staffed) {
        md.push(plan.schedule ? "Combined matched pairs" : "Recorded pairs only (no scheduled clock coverage)",
          `- Shift duration: ${duration.positive} longer, ${duration.negative} shorter, ${duration.ties} equal. ${summary(duration)}`,
          `- Staffed cook time: ${staffed.positive} more, ${staffed.negative} less, ${staffed.ties} equal. ${summary(staffed)}`);
      } else if (missingRates.length) {
        md.push(`No completed pairs at ${missingRates.join(", ")} Hz. Combined verdict withheld.`);
      } else {
        md.push(offsets.length ? "Only one measured start offset. Combined verdict withheld." : "No completed pairs.");
      }
      md.push("");
    }
  }
  md.push("## Runs", "");
  for (const job of plan.jobs) md.push(`- ${job.name}: ${notes.get(job.name) ?? "?"}`);
  writeFileSync(join(dir, "analysis.md"), md.join("\n") + "\n");
  writeFileSync(join(dir, "analysis.json"), JSON.stringify(json, null, 1) + "\n");
  console.log(md.join("\n"));
} else {
  console.error("usage: shift_screen.ts morris --out DIR/jobs.json | pairs --out DIR/jobs.json --kind ensemble|curve|sign | world --out DIR/jobs.json | analyze --runs DIR");
  process.exit(2);
}
