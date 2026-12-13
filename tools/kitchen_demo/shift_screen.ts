/**
 * Screening, bands, the break-even curve and the crew sign test of the headless meal shift
 * (frob-kitchen-shift-screen-bands-signtest-3td5l). Each subcommand writes a batch for tools/kitchen_demo/shift_batch.ts
 * (and its plan beside it), or analyses a finished batch:
 *
 *   bun tools/kitchen_demo/shift_screen.ts morris --out DIR/jobs.json [--r 6] [--levels 4] [--seed 1] [--mode hybrid] [--menu minestrone]
 *   bun tools/kitchen_demo/shift_screen.ts pairs  --out DIR/jobs.json --kind ensemble|curve|sign [--n 10] [--first-seed 1] [--top a,b] [--mixed hybrid] [--control human]
 *   bun tools/kitchen_demo/shift_screen.ts world  --out DIR/jobs.json [--n 8] [--first-seed 1] [--seconds 1500] [--mode hybrid] [--menu minestrone]
 *   bun tools/kitchen_demo/shift_screen.ts analyze --runs DIR [--boundaries breakEven=0]
 *
 * Every screening run is a complete planar service (`--complete`) with the factor file (`--factors`), each factor
 * pinned or drawn from the stream keyed by (seed, factor). Sign pairs rotate through the factor file's step rates,
 * with both crews on the same clock and the same offset and jitter draws. `world` is the fall-rate ensemble
 * (frob-kitchen-world-fall-rate-ensemble-xkzkj): one world-physics segment of `--seconds` per seed, every factor drawn
 * but the step rate (held at its nominal value, default 30 Hz), no stall stop before the horizon, each member ended at its first fall.
 * `analyze` reads the receipts and the plan, and writes `analysis.md` and `analysis.json` into DIR; for `world` it lists
 * every fall with the member's seed and factor values, counts the first falls by robot, job and first sign, and bounds
 * the per-segment probability of a fall (Clopper-Pearson).
 */
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { keyedUniform, resolveFactors } from "../../web/src/kitchen/shift_factors";
import { checkInputs, shiftPaths, studyFactors, type ShiftJob, type ShiftSource } from "./shift_inputs";
import {
  band, bandNeedsRange, crewSigns, insensitiveFactors, MIN_PANEL_PAIRS, morrisDesign, morrisEffects, morrisFactors, morrisRuns, screeningShares, signSchedule,
  zeroCrossing, type MorrisDesign, type MorrisFactor,
} from "../../web/src/kitchen/shift_screening";
import { breakEvenPercent, clopperPearson, runOutputs, tallyFirstFalls, unservedNote, unservedRun, worldSegmentObserved, type BatchJob, type RunOutputs, type UnservedRun } from "../../web/src/kitchen/shift_stats";
import { fallSignsNote } from "../../web/src/kitchen/shift_record";
import { summarizeShift } from "../../web/src/kitchen/shift_report";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    out: { type: "string" }, runs: { type: "string" }, kind: { type: "string" }, "bands-out": { type: "string" },
    r: { type: "string", default: "6" }, levels: { type: "string", default: "4" }, seed: { type: "string", default: "1" },
    n: { type: "string", default: "10" }, top: { type: "string" }, "first-seed": { type: "string", default: "1" },
    seconds: { type: "string", default: "1500" },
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
  schedule?: ReturnType<typeof signSchedule>;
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
    if (plan.schedule) {
      const seed = Number(job.args[job.args.indexOf("--seed") + 1]);
      const crew = job.args[job.args.indexOf("--mode") + 1], sample = plan.schedule.samples[seed];
      if (!sample || job.name !== `sign-s${seed}-${crew}` || (crew !== plan.mixed && crew !== plan.control) ||
          !job.args.includes(`step-rate=${sample.rate}`)) throw new Error(`${job.name}: inconsistent sign schedule`);
    }
  }
}

function write(plan: Plan, factorSha256: string) {
  checkRuns(plan);
  plan.jobs = plan.jobs.map(job => ({ ...job, factorSha256 }));
  writeFileSync(values.out!, JSON.stringify(plan.jobs, null, 1) + "\n");
  writeFileSync(join(dirname(values.out!), "plan.json"), JSON.stringify(plan) + "\n");
  console.log(`${plan.kind}: ${plan.jobs.length} runs written to ${values.out}`);
}

const saved: Plan | undefined = positionals[0] === "analyze" && values.runs
  ? JSON.parse(readFileSync(join(values.runs, "plan.json"), "utf8")) : undefined;
if (saved) checkRuns(saved);
let source: ShiftSource | undefined;

if (positionals[0] === "morris" && values.out) {
  const { file, factorSha256 } = studyFactors(factorsPath);
  const skip = file.factors.some(f => f.id === "read-delay") ? ["read-delay"] : [];
  const seed = Number(values.seed), r = Number(values.r), levels = Number(values.levels);
  const factors = morrisFactors(file, skip);
  const design = morrisDesign(factors.length, r, levels, (t, key) => keyedUniform(seed, `morris:${t}:${key}`));
  const jobs = morrisRuns(design, factors).map(({ t, j, values: v }) => ({
    name: `morris-t${t}-p${j}`,
    args: [...base(values.menu!, values.mode!, seed), ...Object.entries(v).flatMap(([id, x]) => pin(id, x)),
      ...skip.flatMap((id) => pin(id, "nominal"))],
  }));
  write({ kind: "morris", menu: values.menu!, mode: values.mode!, seed, r, levels, design, factors, jobs }, factorSha256);
} else if (positionals[0] === "pairs" && values.out && ["ensemble", "curve", "sign"].includes(values.kind ?? "")) {
  const { file, factorSha256 } = studyFactors(factorsPath);
  const kind = values.kind as "ensemble" | "curve" | "sign", n = Number(values.n);
  const top = kind === "ensemble" ? (values.top ?? "").split(",").filter(Boolean)
    : kind === "sign" ? ["step-rate", "start-offset", "start-jitter"] : [];
  for (const id of top) if (!file.factors.some((f) => f.id === id)) throw new Error(`--top ${id}: no such factor`);
  if (kind === "ensemble" && !top.length) throw new Error("--top names the factors the ensemble draws");
  const jobs: BatchJob[] = [];
  const crews = [values.mixed!, values.control!];
  let schedule: Plan["schedule"];
  if (kind === "curve") {
    for (const m of [0.75, 1, 1.25, 1.5]) {
      // The reported abscissa must be an actual, runnable labour pin, even for a partial factor file.
      resolveFactors(file, null, { labour: m });
      for (const crew of crews) {
        jobs.push({ name: `curve-labour${m}-${crew}`, args: [...base(values.menu!, crew, 1),
          ...file.factors.flatMap((f) => pin(f.id, f.id === "labour" ? m : "nominal"))] });
      }
    }
  } else {
    const first = Number(values["first-seed"]);
    if (!Number.isSafeInteger(n) || n < 1 || !Number.isSafeInteger(first) || first < 0 ||
        !Number.isSafeInteger(first + (n - 1))) throw new Error("pairs: invalid --n or --first-seed");
    if (kind === "sign") schedule = signSchedule(file, first, n);
    for (let i = 0; i < n; i++) for (const crew of crews) {
      const seed = first + i, sample = schedule?.samples[seed];
      // The drawn factors come from (seed, factor); the rest stay nominal.
      jobs.push({ name: `${kind}-s${seed}-${crew}`, args: [...base(values.menu!, crew, seed),
        ...(sample ? pin("step-rate", sample.rate) : []),
        ...file.factors.filter((f) => !top.includes(f.id)).flatMap((f) => pin(f.id, "nominal"))] });
    }
  }
  write({ kind, menu: values.menu!, mixed: values.mixed!, control: values.control!, top, schedule, jobs }, factorSha256);
} else if (positionals[0] === "world" && values.out) {
  const { file, factorSha256 } = studyFactors(factorsPath);
  const n = Number(values.n), first = Number(values["first-seed"]), seconds = Number(values.seconds);
  if (!(Number.isSafeInteger(n) && n >= 1 && Number.isSafeInteger(first) && first >= 0 &&
    Number.isSafeInteger(first + (n - 1)) && Number.isFinite(seconds) && seconds > 0)) throw new Error("world: --n, --first-seed, --seconds");
  const clock = file.factors.some(f => f.id === "step-rate") ? pin("step-rate", "nominal") : [];
  const jobs: BatchJob[] = [];
  for (let seed = first; seed < first + n; seed++) {
    // Each member draws every factor from (seed, factor) but the step rate; the stall limit lies past the horizon so
    // every member is exposed for the whole segment unless it ends otherwise. The bound counts members that fell, so a
    // member ends at its first fall: ticks with a robot lying on the floor take many times longer.
    jobs.push({ name: `world-s${seed}`, args: ["--menu", values.menu!, "--mode", values.mode!, "--physics", "world",
      "--seconds", String(seconds), "--factors", factorsPath, "--seed", String(seed), "--record", "--interval", "60",
      "--stall-s", String(seconds + 1), "--stop-at-fall", ...clock] });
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
    try { s = summarizeShift(text); } catch { /* no receipt at all: counted as not run */ }
    if (!s) { members.push({ name: job.name, seed, exit: meta.exit, wallS: meta.wallS, outcome: "no receipt", reachedS: 0, ticks: 0, digest: "",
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
  const md: string[] = [`# World-physics fall-rate ensemble: ${plan.menu}, ${plan.mode} crew, ${plan.seconds} s segments`, "",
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
    if (!final || !runOutputs(final).finished) unserved.push({ name: job.name, ...unservedRun(receipts) });
    if (!final) {
      outputs.set(job.name, null);
      notes.set(job.name, `exit ${meta.exit}, no final receipt, ${unservedNote(unserved.at(-1)!)}`);
      continue;
    }
    const s = summarizeShift(text), o = runOutputs(final);
    const seed = Number(job.args[job.args.indexOf("--seed") + 1]);
    if (s.factors && s.factors.seed !== seed) throw new Error(`${job.name}: recorded seed ${s.factors.seed} differs from planned seed ${seed}`);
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
    if (o.finished && plan.schedule) {
      const expected = plan.schedule.samples[seed], actual = s.factors?.values;
      if (!expected || s.mechanicsStepS !== 1 / expected.rate || actual?.["step-rate"] !== expected.rate ||
          actual["start-offset"] !== expected.offset || actual["start-jitter"] !== expected.jitter) {
        throw new Error(`${job.name}: recorded clock, offset or start jitter differs from the sign schedule`);
      }
    }
    // A receipt without the safety record (a runner older than it) leaves those outputs unmeasured.
    const safety = final.safety as { contactPoints: number; byRobot: Record<string, { collisionEvents: number }> } | undefined;
    outputs.set(job.name, o.finished ? { ...o, spilledKg: s.spilledKg ?? Number.NaN, contactPoints: safety?.contactPoints ?? Number.NaN,
      collisionEvents: safety ? Object.values(safety.byRobot).reduce((a, r) => a + r.collisionEvents, 0) : Number.NaN,
      falls: s.falls.length } : null);
    notes.set(job.name, `exit ${meta.exit}, ${Math.round(meta.wallS)} s wall${o.finished ? "" : `, ${unservedNote(unserved.at(-1)!)}`}`);
    drawn.set(job.name, s.factors?.values ?? {});
  }
  const metrics: [keyof Out, string][] = [["durationS", "shift duration [s]"], ["staffedCookS", "staffed cook time [s]"],
    ["cookWorkS", "cook work [s]"], ["spilledKg", "spilled mass [kg]"], ["contactPoints", "scene contact points"],
    ["collisionEvents", "robot collision events"], ["falls", "falls"]];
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
  if (plan.kind === "morris") {
    const d = plan.design!, factors = plan.factors!;
    md.push(`Morris screening: ${plan.menu}, ${plan.mode} crew, k = ${factors.length}, r = ${plan.r}, ${plan.levels} levels, delta ${d.delta.toFixed(3)}, seed ${plan.seed}.`,
      "Effects are per full bracket (output change over a step, divided by the step's share of the bracket). The share is mu*² normalised over the factors. Shares require a measured effect for every factor.", "");
    const format = (x: number, digits: number) => Number.isFinite(x) ? x.toFixed(digits) : "–";
    const result: Record<string, unknown> = {};
    for (const [key, label] of metrics) {
      const ys = d.trajectories.map((tr, t) => tr.points.map((_, j) => outputs.get(`morris-t${t}-p${j}`)?.[key] as number | undefined ?? null));
      const effects = morrisEffects(d, factors, ys), shares = screeningShares(effects), inert = insensitiveFactors(d, factors, ys);
      result[key] = { effects, shares, insensitive: inert };
      md.push(`## ${label}`, "", "| factor | mu | mu* | sigma | n | share % | insensitive (< 2 % per step) |", "|---|---|---|---|---|---|---|");
      for (const e of effects.toSorted((a, b) => (b.muStar || 0) - (a.muStar || 0))) {
        md.push(`| ${e.id} | ${format(e.mu, 3)} | ${format(e.muStar, 3)} | ${format(e.sigma, 3)} | ${e.n} | ${format(100 * shares[e.id]!, 1)} | ${inert.includes(e.id) ? "yes" : ""} |`);
      }
      md.push("");
    }
    json.morris = result;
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
    md.push(`${plan.kind}: ${plan.menu}, ${plan.mixed} against ${plan.control}${plan.top?.length ? `, varying ${plan.top.join(", ")}` : ""}.`, "",
      "| run | mixed duration s | control duration s | mixed staffed cook s | control staffed cook s | break-even % | values |", "|---|---|---|---|---|---|---|");
    for (const r of rows) {
      md.push(`| ${r.stem} | ${r.mixed?.durationS.toFixed(1) ?? "–"} | ${r.control?.durationS.toFixed(1) ?? "–"} | ${r.mixed?.staffedCookS.toFixed(1) ?? "–"} | ` +
        `${r.control?.staffedCookS.toFixed(1) ?? "–"} | ${Number.isFinite(r.breakEven) ? r.breakEven.toFixed(3) : "–"} | ${JSON.stringify(Object.fromEntries(Object.entries(drawn.get(`${r.stem}-${plan.mixed}`) ?? {}).filter(([id]) => plan.top?.includes(id) || plan.kind === "curve" && id === "labour")))} |`);
    }
    md.push("");
    if (plan.kind === "ensemble") {
      const bands: Record<string, unknown> = {};
      md.push("All completed shifts for each crew, including shifts whose partner failed. Break-even uses matched pairs.", "",
        "| output | crew | p10 | p50 | p90 | n | width / p50 |", "|---|---|---|---|---|---|---|");
      for (const [key, label] of metrics) for (const crew of ["mixed", "control"] as const) {
        const b = band(rows.map((r) => (r[crew]?.[key] as number | undefined) ?? Number.NaN));
        bands[`${crew}:${key}`] = b;
        md.push(`| ${label} | ${crew} | ${b.p10.toFixed(3)} | ${b.p50.toFixed(3)} | ${b.p90.toFixed(3)} | ${b.n} | ${b.relativeWidth.toFixed(3)} |`);
      }
      const be = band(rows.map((r) => r.breakEven));
      bands.breakEven = be;
      md.push(`| break-even % | pair | ${be.p10.toFixed(3)} | ${be.p50.toFixed(3)} | ${be.p90.toFixed(3)} | ${be.n} | ${be.relativeWidth.toFixed(3)} |`, "");
      json.bands = bands;
      // Compare the two crews over the same seeds. The marginal samples above can differ after stalls.
      const matched = rows.filter(r => r.mixed && r.control);
      const shown: Record<string, unknown>[] = [];
      const show = (metric: string, crew: string, b: ReturnType<typeof band>, boundary: number) => {
        if (b.n < MIN_PANEL_PAIRS || !bandNeedsRange(b, [boundary])) return;
        shown.push({ menu: plan.menu, mixed: plan.mixed, control: plan.control, metric, crew, p10: b.p10, p50: b.p50,
          p90: b.p90, n: b.n, ...(b.p10 < boundary && boundary < b.p90 ? { boundary } : {}) });
        md.push(`- ${metric} (${crew}): ${b.p10.toFixed(3)}–${b.p90.toFixed(3)}, n = ${b.n}`);
      };
      md.push(`Meal panel: ${matched.length} of ${rows.length} matching pairs. Ranges need at least ${MIN_PANEL_PAIRS} pairs.`, "");
      for (const [key, metric] of [["durationS", "duration"], ["cookWorkS", "cookWork"], ["staffedCookS", "staffedCook"]] as const) {
        const samples = matched.filter(r => Number.isFinite(r.mixed![key]) && Number.isFinite(r.control![key]));
        const mixed = band(samples.map(r => r.mixed![key])), control = band(samples.map(r => r.control![key]));
        show(metric, "mixed", mixed, control.p50);
        show(metric, "control", control, mixed.p50);
      }
      show("breakEven", "pair", be, 0);
      json.panelBands = shown;
      json.matchedPairs = matched.map(r => r.stem);
      if (values["bands-out"]) {
        writeFileSync(values["bands-out"], JSON.stringify({ schema: "frob.shift-bands/1",
          source: `tools/kitchen_demo/shift_screen.ts ensemble over ${plan.top?.join(", ")}, ${be.n} seeded pairs`, bands: shown }, null, 1) + "\n");
        md.push(`${shown.length} band(s) written for the meal panel to ${values["bands-out"]}.`, "");
      }
    }
    if (plan.kind === "curve") {
      const points = rows.map((r) => ({ x: Number(/labour([0-9.]+)/.exec(r.stem)![1]), y: r.breakEven }));
      const flip = zeroCrossing(points);
      const measured = points.filter(p => Number.isFinite(p.y)).length;
      json.curve = { points, flip };
      md.push(`Break-even over the labour multiple: ${points.map((p) => `${p.x}: ${Number.isFinite(p.y) ? p.y.toFixed(3) : "–"} %`).join(", ")}.`,
        flip !== null ? `The break-even reaches zero at a labour multiple of ${flip.toFixed(3)}.` :
          measured < 2 ? "Too few completed pairs to check for a sign change." :
          measured < points.length ? "The curve is incomplete. No adjacent measured pair brackets zero." :
          "The break-even does not change sign between the measured multiples.", "");
    }
    if (plan.kind === "sign") {
      const differences = rows.map(({ stem, seed, rate, offset, durationDiff, staffedDiff }) =>
        ({ stem, seed, rate, offset, durationDiff, staffedDiff }));
      const result = crewSigns(differences, plan.schedule?.rates);
      json.signTest = result;
      const { duration, staffed, byRate, offsets, missingRates } = result;
      const summary = (test: typeof duration) => test ? `${test.verdict} (p = ${test.p.toFixed(4)})` : "–";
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
