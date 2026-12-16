/**
 * The frozen floor-friction sweep in world physics, judged by the KILL-FILM rule (frob-kitchen-world-friction-sweep-killfilm-4vu1v):
 * does the friction of a wet floor zone change what the kitchen's robots do?
 *
 *   bun tools/kitchen_demo/friction_sweep.ts crossings --out DIR [--parallel 4] [--cores 1] [--episodes N] [--package DIR]
 *   bun tools/kitchen_demo/friction_sweep.ts cell --robot g1 --zone sink --mu 0.14 --episodes 100 [--package DIR]
 *   bun tools/kitchen_demo/friction_sweep.ts meal-jobs --out DIR/jobs.json     (then shift_batch.ts --jobs ... --out DIR)
 *   bun tools/kitchen_demo/friction_sweep.ts analyze --crossings DIR [--meal DIR [--meal-rerun DIR]] --out results.json
 *
 * Two parts, both predicted in friction_sweep_predictions.json before any of it ran; every run logs that file's SHA-256
 * first and carries it in its receipt:
 *  - crossings: one robot crosses into the zone at a wet dock, stands there for its work, and walks out again, with the
 *    commands the meal's fleet gives a robot in the world. Its start, heading, speed and load come from the seed, the same
 *    for every friction, so an episode at one friction is paired with the same episode on the dry floor.
 *  - meal segments: the meal shift itself, headless, with both wet zones at that friction.
 *
 * An outcome is whether the robot fell and whether it finished. KILL-FILM here: if a zone at the cited sink friction
 * changes at least 10 % of the crossings' outcomes against the dry floor, wet zones join the meal shift; if not, one
 * friction is kept. The controllers plan with one friction whatever the zone: this measures the robots as they are.
 */
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { SHIFT_FLOOR_ZONES, type SlipTotals } from "../../web/src/kitchen/floor_zones";
import type { KitchenWorldBindings } from "../../web/src/kitchen/frankensim_world";
import { WorldFleet, type FixtureTwinAsset } from "../../web/src/kitchen/world_fleet";
import { worldRobotModels } from "../../web/src/kitchen/world_models";
import { ShiftDigest } from "../../web/src/kitchen/shift_record";
import { keyedUniform } from "../../web/src/kitchen/shift_factors";
import { clopperPearson } from "../../web/src/kitchen/shift_stats";

export const ROBOTS = ["g1", "optimus", "quad-arm"] as const;
export const ZONES = ["sink", "dish"] as const;
/** The dry floor, the lowest greasy-area mean, the sink-area mean (Chang et al. 2004) and the patrol's grease. */
export const FRICTIONS = [0.78, 0.71, 0.28, 0.14] as const;
const DRY = 0.78, CITED_WET = 0.28, KILL_SHARE = 0.1;
export type Robot = (typeof ROBOTS)[number];
export type Zone = (typeof ZONES)[number];

/** Each zone's dock (`mealStations`: the vegetable sink and the soiled-dish table, both facing +y) and which way along
 * the aisle the robot comes from: 2.6 m off, on dry floor. */
const DOCKS: Record<Zone, { at: [number, number]; from: number }> = {
  sink: { at: [2.1, 18.295], from: 1 },
  dish: { at: [9.9595, 18.295], from: -1 },
};
/** How far back from the dock's person-sized spot each robot stands [m]: the arm-dog's nose is 0.3 m ahead of its middle. */
const SET_BACK_M: Record<Robot, number> = { g1: 0, optimus: 0, "quad-arm": 0.3 };
/** Docked: within 35 mm and 0.1 rad of the spot for half a second. That is the meal's coarser dock, for clearing points;
 * its precise ones want 8 mm, which is the docking controller's own test (`control.rs`), not this sweep's. */
const DOCKED_M = 0.035, DOCKED_RAD = 0.1;
const DOCK_YAW = Math.PI / 2, AISLE_Y = 17.85, START_M = 2.6;
/** What each robot brings in and sets down at the dock [kg]: nothing, the produce tray, the stock base. */
const LOAD_KG: Record<Robot, number> = { g1: 0, optimus: 2.13, "quad-arm": 0.6 };
const DT = 1 / 30, LIMIT_S = 90, WORK_S = 4;
// The meal fleet's limits for a robot in the world (`lie_fleet.ts`).
const WALK_MPS = 0.3, TURN_RPS = 0.5, SIDE_MPS = 0.1, YAW_GAIN = 1.2, APPROACH_GAIN = 0.9;
const REACH = { biped: { in: 0.15, keep: 0.25, yaw: 0.3 }, quad: { in: 0.3, keep: 0.3, yaw: 0.35 } };

const wrap = (a: number) => Math.atan2(Math.sin(a), Math.cos(a));
const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));
const round = (v: number, d = 4) => Number(v.toFixed(d));

export interface Episode {
  robot: Robot;
  zone: Zone;
  mu: number;
  seed: number;
  fell: boolean;
  /** Docked, worked, and walked back out to dry floor before the limit, without falling. */
  finished: boolean;
  phase: "approach" | "turn" | "dock" | "work" | "leave-turn" | "leave" | "done";
  endS: number;
  dockedS: number | null;
  qpFailures: number;
  /** The hardest it pressed on a fixture or a wall [N]. */
  fixtureN: number;
  slip: SlipTotals;
  digest: string;
}

/** One seeded crossing. */
export function crossing(bindings: KitchenWorldBindings, fixtures: FixtureTwinAsset | null, models: ReturnType<typeof worldRobotModels>,
  robot: Robot, zone: Zone, mu: number, seed: number): Episode {
  // Common random numbers: drawn by the robot, the zone and the seed, never by the friction.
  const draw = (name: string) => keyedUniform(seed, `friction-sweep:${robot}:${zone}:${name}`);
  const { at: spot, from } = DOCKS[zone], at = [spot[0], spot[1] - SET_BACK_M[robot]] as const, speed = WALK_MPS * (0.8 + 0.2 * draw("speed"));
  const start = [at[0] + from * (START_M + 0.4 * draw("along")), AISLE_Y + 0.3 * (draw("across") - 0.5)] as const;
  const inward = from > 0 ? Math.PI : 0;
  const fleet = new WorldFleet(bindings, models, fixtures, {
    floorZones: [{ ...SHIFT_FLOOR_ZONES.find((z) => z.id === zone)!, mu }], slipReadback: true,
  });
  fleet.sync([{ id: robot, archetype: robot, x: start[0], y: start[1], yaw: inward + 0.6 * (draw("yaw") - 0.5) }], []);
  if (LOAD_KG[robot]) fleet.payload(robot, LOAD_KG[robot], robot === "optimus" ? 0.15 : 0);
  const digest = new ShiftDigest(), reach = robot === "quad-arm" ? REACH.quad : REACH.biped;
  let phase: Episode["phase"] = "approach", docking = false, heldS = 0, workS = 0, dockedS: number | null = null, fixtureN = 0, endS = LIMIT_S;
  let fell = false, r = fleet.read(robot)!;
  for (let k = 0; k < Math.round(LIMIT_S / DT); k++) {
    const [x, y] = r.station, c = Math.cos(r.yaw), s = Math.sin(r.yaw);
    const turn = (to: number) => clamp(YAW_GAIN * wrap(to - r.yaw), -TURN_RPS, TURN_RPS);
    // Walk straight for a point, heading for it, slowing as it nears.
    const walk = (px: number, py: number) => {
      const d = Math.hypot(px - x, py - y), err = wrap(Math.atan2(py - y, px - x) - r.yaw);
      fleet.command(robot, Math.abs(err) > 0.8 ? 0 : Math.min(speed, APPROACH_GAIN * d) * Math.cos(err), 0, turn(r.yaw + err));
      return d;
    };
    if (phase === "approach" && walk(at[0], AISLE_Y) < 0.15) phase = "turn";
    if (phase === "turn") {
      fleet.command(robot, 0, 0, turn(DOCK_YAW));
      if (Math.abs(wrap(DOCK_YAW - r.yaw)) < 0.15) phase = "dock";
    }
    if (phase === "dock" || phase === "work") {
      const ex = at[0] - x, ey = at[1] - y, away = Math.hypot(ex, ey), off = Math.abs(wrap(DOCK_YAW - r.yaw));
      docking = docking ? away < reach.keep : away < reach.in && off < reach.yaw;
      fleet.stance(robot, docking ? [at[0], at[1], DOCK_YAW] : null);
      if (docking) fleet.command(robot, 0, 0, 0);
      else {
        const gain = Math.min(APPROACH_GAIN, speed / Math.max(away, 1e-6));
        fleet.command(robot, (c * ex + s * ey) * gain, clamp((c * ey - s * ex) * gain, -SIDE_MPS, SIDE_MPS), turn(DOCK_YAW));
      }
      heldS = away < DOCKED_M && off < DOCKED_RAD ? heldS + DT : 0;
      if (phase === "dock" && heldS > 0.5) {
        phase = "work";
        dockedS = k * DT;
      }
      if (phase === "work") {
        // It sets its load down half way through its work.
        if (workS < WORK_S / 2 && workS + DT >= WORK_S / 2 && LOAD_KG[robot]) fleet.payload(robot, 0);
        workS += DT;
        if (workS >= WORK_S) {
          phase = "leave-turn";
          fleet.stance(robot, null);
        }
      }
    }
    if (phase === "leave-turn") {
      fleet.command(robot, 0, 0, turn(inward + Math.PI));
      if (Math.abs(wrap(inward + Math.PI - r.yaw)) < 0.3) phase = "leave";
    }
    if (phase === "leave" && walk(start[0], start[1]) < 0.3) phase = "done";
    fleet.step(DT);
    r = fleet.read(robot)!;
    if (r.bumper.with === "static") fixtureN = Math.max(fixtureN, r.bumper.forceN);
    for (const v of [...r.t, ...r.q, ...Object.values(r.angles)]) digest.num(v);
    fell = r.fallen;
    if (fell || phase === "done") {
      endS = (k + 1) * DT;
      break;
    }
  }
  const slip = r.slip!;
  for (const v of Object.values(slip)) digest.num(v ?? -1);
  const out: Episode = { robot, zone, mu, seed, fell, finished: phase === "done" && !fell, phase, endS: round(endS), dockedS: dockedS === null ? null : round(dockedS),
    qpFailures: r.controller.qpFailures, fixtureN: round(fixtureN, 1), slip, digest: digest.hex() };
  fleet.dispose();
  return out;
}

/** The predictions, and the SHA-256 their file had when a run read it. */
export function frozenPredictions(path = resolve(import.meta.dir, "friction_sweep_predictions.json")) {
  const bytes = readFileSync(path);
  return { path, sha256: createHash("sha256").update(bytes).digest("hex"), predictions: JSON.parse(bytes.toString("utf8")) };
}

export interface CellSummary {
  episodes: number;
  fell: number;
  fellShare: number;
  fellBounds: readonly [number, number];
  finished: number;
  slipEvents: number;
  slipsPerEpisode: number;
  meanStanceSlipMm: number;
  maxSlipMm: number;
  slidePerEpisodeM: number;
  peakUse: number;
  qpFailures: number;
  /** Episodes whose outcome (fell, finished) is not the one the same seed has on the dry floor, and the median extra time
   * of the ones finished on both [s]. */
  changed: number;
  changedShare: number;
  changedBounds: readonly [number, number];
  medianDelayS: number | null;
}

const median = (v: number[]) => {
  if (!v.length) return null;
  const s = [...v].sort((a, b) => a - b), m = s.length >> 1;
  return s.length % 2 ? s[m]! : (s[m - 1]! + s[m]!) / 2;
};

/** A share's 95 % Clopper-Pearson bounds. */
const bounds = (k: number, n: number): [number, number] => {
  const b = clopperPearson(k, n);
  return [round(b.lower), round(b.upper)];
};

/** A set of episodes against the same seeds' dry ones. */
export function summarizeCell(episodes: readonly Episode[], dry: readonly Episode[]): CellSummary {
  const n = episodes.length, key = (e: Episode) => `${e.robot}/${e.zone}/${e.seed}`;
  if (!n) throw new Error("empty crossing cell");
  const base = new Map(dry.map((e) => [key(e), e]));
  if (base.size !== dry.length) throw new Error("duplicate dry episode");
  const seen = new Set<string>();
  const pairs = episodes.map((e) => {
    const id = key(e), d = base.get(id);
    if (!d) throw new Error(`no dry episode for ${id}`);
    if (seen.has(id)) throw new Error(`duplicate crossing for ${id}`);
    seen.add(id);
    return [e, d] as const;
  });
  const fell = episodes.filter((e) => e.fell).length, changed = pairs.filter(([e, d]) => e.fell !== d.fell || e.finished !== d.finished).length;
  const sum = (f: (e: Episode) => number) => episodes.reduce((a, e) => a + f(e), 0);
  const stances = sum((e) => e.slip.stances);
  const delay = median(pairs.filter(([e, d]) => e.finished && d.finished).map(([e, d]) => e.endS - d.endS));
  return {
    episodes: n, fell, fellShare: round(fell / n), fellBounds: bounds(fell, n),
    finished: episodes.filter((e) => e.finished).length, slipEvents: sum((e) => e.slip.slips), slipsPerEpisode: round(sum((e) => e.slip.slips) / n, 2),
    meanStanceSlipMm: round(1e3 * sum((e) => e.slip.slipM) / Math.max(1, stances), 2),
    maxSlipMm: round(1e3 * Math.max(...episodes.map((e) => e.slip.maxSlipM)), 1), slidePerEpisodeM: round(sum((e) => e.slip.slideM) / n, 3),
    peakUse: round(Math.max(...episodes.map((e) => e.slip.peakUse)), 3), qpFailures: sum((e) => e.qpFailures),
    changed, changedShare: round(changed / n), changedBounds: bounds(changed, n),
    medianDelayS: delay === null ? null : round(delay, 2),
  };
}

/** KILL-FILM on the crossings: the share of outcomes the cited wet friction changes, over every robot and both zones. */
export function killFilm(episodes: readonly Episode[]) {
  const dry = episodes.filter((e) => e.mu === DRY), wet = episodes.filter((e) => e.mu === CITED_WET);
  if (wet.length !== dry.length) throw new Error(`unpaired crossings: ${wet.length} wet, ${dry.length} dry`);
  const all = summarizeCell(wet, dry);
  return { friction: CITED_WET, against: DRY, episodes: all.episodes, changed: all.changed, changedShare: all.changedShare,
    changedBounds: all.changedBounds, threshold: KILL_SHARE, wetZonesJoinTheShift: all.changed >= KILL_SHARE * all.episodes };
}

/** How the meal segments are judged against the frozen meal predictions. Fixed at 2026-12-13T04:10Z, when only dry
 * segments had finished, and carried into every result. */
export const MEAL_DEFINITIONS = [
  "Optimus falls at the sink: a world fall of optimus-01 whose last trail sample before the fall lies within the sink zone's",
  "bounds grown by 0.9 m (the zone's outer 0.35 plus its width 0.55). Falls elsewhere, and other robots' falls, are counted apart.",
  "Produce delivered: the meal job `produce` is among the segment's completed jobs.",
  "A segment the batch lost to an infrastructure kill (no exit-zero receipt) is taken from the rerun directory and marked as rerun.",
  "A rerun stopped at its wall limit (exit 124) is censored at its last interval line: the falls it recorded and the jobs done by",
  "then stand, and a job not done by then is unknown, not failed.",
].join(" ");
export const MEAL_SEEDS = 8;
/** The sink zone's bounds are grown by this much to judge a fall at the sink [m]. As fixed: it reaches 0.55 m past the
 * zone's edge ramp, which leaves the dry floor's friction 0.35 m outside the bounds. */
export const MEAL_SINK_MARGIN_M = 0.9;
const SINK_BOUNDS = SHIFT_FLOOR_ZONES.find((z) => z.id === "sink")!.bounds;

/** A fall as a meal segment's record writes it; where the robot was is the last sample of its trail before the fall. */
export interface MealFall { robot: string; t: number; job: string; before?: readonly { xy: readonly [number, number] }[] }
interface MealSlip { stances: number; slips: number; maxSlipM: number; minMu?: number | null }
interface MealWorld { falls: readonly MealFall[]; qpFailures: { total: number }; floor: { slip?: Record<string, MealSlip> } | null }
/** A line of a meal segment's record: an interval has `t` and `jobs`, a fall `fall`, the summary `world` and `elapsed`. */
export interface MealLine {
  t?: number;
  jobs?: string[];
  newlyCompleted?: { id: string; atS: number }[];
  fall?: MealFall;
  world?: MealWorld;
  elapsed?: number;
  stall?: unknown;
  digest?: string;
}
/** A segment's receipt from `shift_batch.ts`. */
export interface MealMeta { exit: number | null; wallS: number; commit: string }
export interface MealRecord { meta: MealMeta; lines: readonly MealLine[] }
export interface MealSummary { jobs: string[]; stall: unknown; digest: string | null; world: MealWorld; censoredAtS?: number }

export const nearSink = ([x, y]: readonly [number, number]) => x >= SINK_BOUNDS[0] - MEAL_SINK_MARGIN_M && x <= SINK_BOUNDS[2] + MEAL_SINK_MARGIN_M &&
  y >= SINK_BOUNDS[1] - MEAL_SINK_MARGIN_M && y <= SINK_BOUNDS[3] + MEAL_SINK_MARGIN_M;

/** A segment's summary: its last summary line if it exited 0; if it was stopped at its wall limit, what its record shows
 * by its last interval (censored); otherwise nothing. */
export function mealSummary({ meta, lines }: MealRecord): MealSummary | null {
  const summary = lines.at(-1);
  if (meta.exit === 0 && summary?.world && Number.isFinite(summary.elapsed) && Array.isArray(summary.jobs) && summary.digest) {
    return { jobs: summary.jobs, stall: summary.stall ?? null, digest: summary.digest, world: summary.world };
  }
  if (meta.exit === 124) {
    const last = lines.findLast(l => Number.isFinite(l.t) && Array.isArray(l.jobs));
    if (!last?.jobs || last.t === undefined) return null;
    const end = last.t;
    return { censoredAtS: round(end, 1), jobs: last.jobs, stall: null, digest: null,
      world: { falls: lines.flatMap(l => l.fall && l.fall.t <= end ? [l.fall] : []), qpFailures: { total: 0 }, floor: null } };
  }
  return null;
}

export interface MealRow {
  segments: number;
  optimusFallsAtSink: number;
  optimusFallsElsewhere: number;
  otherFalls: number;
  produceDelivered: number;
  produceAtS: number[];
  washDone: number;
  slips: Record<string, { stances: number; slips: number; maxSlipMm: number; minMu: number | null }>;
  qpFailures: number;
  missing: number[];
  rerun: number[];
  censored?: { seed: number; atS: number }[];
}

/**
 * The meal segments at every friction, seed by seed (each seed the same draws at every friction). `batch` reads a
 * segment's record from the batch, `rerun` from the rerun of the segments it lost. An outcome is D (produce delivered),
 * W (wash done), F (Optimus fell at the sink), f (Optimus fell elsewhere), o (another robot fell), S (stall report); in a
 * censored segment a job not done is "?", and "(cN)" says when it was cut off [s].
 */
export function judgeMeal(batch: (name: string) => MealRecord | null, rerun: ((name: string) => MealRecord | null) | null, seeds = MEAL_SEEDS, first = 1) {
  const rows: Record<string, MealRow> = {}, segments = [], outcome = new Map<string, string>();
  const facts = new Map<string, (boolean | null)[]>();
  const ids = Array.from({ length: seeds }, (_, i) => first + i);
  for (const mu of FRICTIONS) {
    const r: MealRow = rows[String(mu)] = { segments: 0, optimusFallsAtSink: 0, optimusFallsElsewhere: 0, otherFalls: 0, produceDelivered: 0,
      produceAtS: [], washDone: 0, slips: {}, qpFailures: 0, missing: [], rerun: [] };
    for (const seed of ids) {
      const name = `meal-mu${mu}-s${seed}`;
      let record = batch(name), summary = record?.meta.exit === 0 ? mealSummary(record) : null;
      if (!summary && rerun) {
        record = rerun(name);
        summary = record && mealSummary(record);
        if (summary) r.rerun.push(seed);
      }
      if (!record || !summary) {
        r.missing.push(seed);
        continue;
      }
      r.segments++;
      const w = summary.world, falls = [];
      let atSink = 0, elsewhere = 0, other = 0;
      for (const f of w.falls) {
        const xy = f.before?.length ? f.before.at(-1)!.xy : null;
        falls.push({ robot: f.robot, t: round(f.t, 1), job: f.job, xy });
        if (f.robot !== "optimus-01") other++;
        else if (xy && nearSink(xy)) atSink++;
        else elsewhere++;
      }
      r.optimusFallsAtSink += atSink > 0 ? 1 : 0;
      r.optimusFallsElsewhere += elsewhere > 0 ? 1 : 0;
      r.otherFalls += other > 0 ? 1 : 0;
      const jobs = summary.jobs, produce = jobs.includes("produce"), wash = jobs.includes("wash");
      if (produce) {
        r.produceDelivered++;
        const at = record.lines.flatMap((l) => (l.newlyCompleted ?? []).filter((j) => j.id === "produce").map((j) => j.atS));
        if (at.length) r.produceAtS.push(round(at[0]!, 1));
      }
      r.washDone += wash ? 1 : 0;
      r.qpFailures += w.qpFailures.total;
      for (const [robot, s] of Object.entries(w.floor?.slip ?? {})) {
        const t = (r.slips[robot] ??= { stances: 0, slips: 0, maxSlipMm: 0, minMu: null });
        t.stances += s.stances;
        t.slips += s.slips;
        t.maxSlipMm = round(Math.max(t.maxSlipMm, 1e3 * s.maxSlipM), 1);
        if (s.minMu !== undefined && s.minMu !== null) t.minMu = t.minMu === null ? s.minMu : Math.min(t.minMu, s.minMu);
      }
      const cut = summary.censoredAtS;
      segments.push({ name, digest: summary.digest, falls, jobs, stall: summary.stall, wallS: Math.round(record.meta.wallS), commit: record.meta.commit,
        rerun: r.rerun.includes(seed), ...(cut === undefined ? {} : { censoredAtS: cut }) });
      if (cut !== undefined) (r.censored ??= []).push({ seed, atS: cut });
      const notDone = cut === undefined ? "-" : "?";
      // Positive events stand at the cutoff. Absence after a timeout is unknown.
      facts.set(`${seed}/${mu}`, [produce, wash, atSink > 0, elsewhere > 0, other > 0, Boolean(summary.stall)]
        .map(observed => observed || cut === undefined ? observed : null));
      outcome.set(`${seed}/${mu}`, (produce ? "D" : notDone) + (wash ? "W" : notDone) + (atSink ? "F" : "") + (elsewhere ? "f" : "") + (other ? "o" : "") +
        (summary.stall ? "S" : "") + (cut === undefined ? "" : `(c${cut.toFixed(0)})`));
    }
  }
  const bySeed = Object.fromEntries(ids.map(seed => [String(seed),
    Object.fromEntries(FRICTIONS.map(mu => [String(mu), outcome.get(`${seed}/${mu}`) ?? null]))]));
  // Compare observed events, never the printed cutoff time or a "?".
  const paired = Object.fromEntries(FRICTIONS.filter((mu) => mu !== DRY).map((mu) => {
    let pairs = 0;
    const changed: number[] = [], unknown: number[] = [];
    for (const seed of ids) {
      const dry = facts.get(`${seed}/${DRY}`), wet = facts.get(`${seed}/${mu}`);
      if (!dry || !wet) continue;
      pairs++;
      if (dry.some((v, i) => v !== null && wet[i] !== null && wet[i] !== v)) changed.push(seed);
      else if (dry.includes(null) || wet.includes(null)) unknown.push(seed);
    }
    return [String(mu), { pairs, changed, ...(unknown.length ? { unknown } : {}) }];
  }));
  return { definitions: MEAL_DEFINITIONS, rows, segments, bySeed, paired };
}

async function loadBindings(dir: string): Promise<KitchenWorldBindings> {
  const b = await import(join(dir, "frob_kitchen_world.js"));
  b.initSync({ module: new WebAssembly.Module(readFileSync(join(dir, "frob_kitchen_world_bg.wasm"))) });
  return b as KitchenWorldBindings;
}

// The cell writer emits one header, the requested contiguous seed range and
// one fresh run of its first seed. A receipt alone cannot establish a repeat.
function readCrossings(dir: string, predictionsSha256: string, resume?: { first: number; count: number; module: string }) {
  const episodes: Episode[] = [], repeats: { cell: string; same: boolean }[] = [];
  const pending = [];
  let range = resume;
  for (const robot of ROBOTS) for (const zone of ZONES) for (const mu of FRICTIONS) {
    const name = `${robot}-${zone}-${mu}`, path = join(dir, name);
    if (resume && !existsSync(path + ".meta.json")) {
      pending.push({ robot, zone, mu, name });
      continue;
    }
    const meta = JSON.parse(readFileSync(path + ".meta.json", "utf8"));
    const { first, episodes: count, module } = meta;
    if (meta.status !== 0 || meta.robot !== robot || meta.zone !== zone || meta.mu !== mu ||
        meta.predictionsSha256 !== predictionsSha256 || typeof module !== "string" || !/^[a-f0-9]{64}$/.test(module) ||
        !Number.isSafeInteger(first) || !Number.isSafeInteger(count) || count < 1 || !Number.isSafeInteger(first + count - 1)) {
      throw new Error(`${name}: invalid receipt or different predictions`);
    }
    range ??= { first, count, module };
    if (range.first !== first || range.count !== count || range.module !== module) {
      throw new Error(`${name}: different seed range or world module`);
    }
    const lines = readFileSync(path + ".jsonl", "utf8").trim().split("\n").map(l => JSON.parse(l));
    const header = lines[0];
    if (header?.module !== module || header.predictionsSha256 !== predictionsSha256 || lines.length !== count + 2) {
      throw new Error(`${name}: log does not match its receipt, expected ${count} episodes and a repeat`);
    }
    const own: Episode[] = lines.slice(1, -1);
    for (const [i, e] of own.entries()) {
      if (e?.robot !== robot || e.zone !== zone || e.mu !== mu || e.seed !== first + i ||
          typeof e.fell !== "boolean" || typeof e.finished !== "boolean" || typeof e.digest !== "string" || !/^[a-f0-9]{16}$/.test(e.digest) ||
          ![e.endS, e.qpFailures, e.slip?.stances, e.slip?.slips, e.slip?.slipM, e.slip?.maxSlipM, e.slip?.slideM, e.slip?.peakUse]
            .every(v => Number.isFinite(v) && v >= 0)) {
        throw new Error(`${name}: invalid episode for seed ${first + i}`);
      }
    }
    const again = lines.at(-1)?.repeat;
    repeats.push({ cell: name, same: again?.seed === first && again.digest === own[0]!.digest });
    episodes.push(...own);
  }
  const failed = repeats.filter(r => !r.same);
  if (failed.length) throw new Error(`missing or unequal first-seed repeat: ${failed.map(r => r.cell).join(", ")}`);
  if (!range) throw new Error("empty crossing plan");
  return { episodes, module: range.module, repeats, pending };
}

async function main() {
  const repo = resolve(import.meta.dir, "../..");
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      out: { type: "string" }, parallel: { type: "string", default: "4" }, cores: { type: "string", default: "1" }, episodes: { type: "string", default: "100" },
      robot: { type: "string" }, zone: { type: "string" }, mu: { type: "string" }, "first-seed": { type: "string", default: "1" },
      package: { type: "string", default: join(repo, "web/static/kitchen/world") }, "wall-s": { type: "string", default: "3600" },
      crossings: { type: "string" }, meal: { type: "string" }, "meal-rerun": { type: "string" }, seeds: { type: "string", default: "8" },
      seconds: { type: "string", default: "300" },
    },
  });
  const frozen = frozenPredictions(), pkg = resolve(values.package!);
  // An archived sweep's module comes from its validated logs, not today's local build.
  const wasm = positionals[0] === "analyze" ? undefined :
    createHash("sha256").update(readFileSync(join(pkg, "frob_kitchen_world_bg.wasm"))).digest("hex");
  console.log(JSON.stringify({ predictions: frozen.path, predictionsSha256: frozen.sha256, module: wasm, at: new Date().toISOString() }));
  const n = Number(values.episodes), first = Number(values["first-seed"]), seeds = Number(values.seeds);
  if (!Number.isSafeInteger(first) || ![n, seeds].every(v => Number.isSafeInteger(v) && v >= 1 && Number.isSafeInteger(first + v - 1))) {
    throw new Error("--episodes and --seeds must be positive integers with a safe integer seed range");
  }

  if (positionals[0] === "cell") {
    const robot = ROBOTS.find((r) => r === values.robot), zone = ZONES.find((z) => z === values.zone), mu = FRICTIONS.find((m) => m === Number(values.mu));
    if (!robot || !zone || mu === undefined) throw new Error(`--robot ${ROBOTS.join("|")} --zone ${ZONES.join("|")} --mu ${FRICTIONS.join("|")}`);
    const bindings = await loadBindings(pkg), models = worldRobotModels();
    const fixtures = JSON.parse(readFileSync(join(repo, "web/static/kitchen/world/fixture_twins.json"), "utf8")) as FixtureTwinAsset;
    for (let i = 0; i < n; i++) {
      const t0 = performance.now(), e = crossing(bindings, fixtures, models, robot, zone, mu, first + i);
      console.log(JSON.stringify({ ...e, wallS: round((performance.now() - t0) / 1e3, 2) }));
    }
    // Deterministic: the first seed again, from a fresh world, to the same digest.
    const again = crossing(bindings, fixtures, models, robot, zone, mu, first);
    console.log(JSON.stringify({ repeat: { seed: first, digest: again.digest } }));
    return;
  }

  if (positionals[0] === "crossings") {
    if (!values.out) throw new Error("crossings needs --out DIR");
    const parallel = Number(values.parallel), cores = Number(values.cores);
    if (![parallel, cores].every(v => Number.isInteger(v) && v > 0) || parallel > 4 || parallel * cores > 8) {
      throw new Error("crossings needs 1 to 4 workers with at most 8 cores in total");
    }
    const out = resolve(values.out);
    mkdirSync(out, { recursive: true });
    const { pending: cells } = readCrossings(out, frozen.sha256, { first, count: n, module: wasm! });
    const failed: string[] = [];
    const next = async (): Promise<void> => {
      const c = cells.shift();
      if (!c) return;
      const log = openSync(join(out, c.name + ".jsonl"), "w"), err = openSync(join(out, c.name + ".stderr.log"), "w"), t0 = performance.now();
      const status = await new Promise<number | null>((done) => {
        spawn("sh", [join(repo, "scripts/lib/envelope.sh"), "run", "--class", "E0", "--cores", values.cores!, "--mem-gib", "4", "--wall-s", values["wall-s"]!, "--",
          "bun", import.meta.path, "cell", "--robot", c.robot, "--zone", c.zone, "--mu", String(c.mu), "--episodes", String(n), "--first-seed", String(first),
          "--package", pkg], { cwd: repo, stdio: ["ignore", log, err] }).on("close", done);
      });
      closeSync(log);
      closeSync(err);
      const wallS = round((performance.now() - t0) / 1e3, 1);
      console.log(JSON.stringify({ cell: c.name, status, wallS }));
      if (status === 0) writeFileSync(join(out, c.name + ".meta.json"), JSON.stringify({ ...c, status, wallS, episodes: n, first, module: wasm, predictionsSha256: frozen.sha256 }) + "\n");
      else failed.push(c.name);
      return next();
    };
    await Promise.all(Array.from({ length: parallel }, next));
    if (failed.length) throw new Error(`failed crossings: ${failed.join(", ")}`);
    return;
  }

  if (positionals[0] === "meal-jobs") {
    if (!values.out) throw new Error("meal-jobs needs --out FILE");
    const jobs = FRICTIONS.flatMap((mu) => Array.from({ length: seeds }, (_, i) => ({
      name: `meal-mu${mu}-s${first + i}`,
      args: ["--menu", "minestrone", "--mode", "hybrid", "--physics", "world", "--seconds", values.seconds!, "--interval", "30", "--record",
        "--stall-s", String(Number(values.seconds) + 1), "--factors", join(repo, "web/src/kitchen/shift_factors.json"), "--seed", String(first + i),
        "--at", "step-rate=nominal", "--floor-zones", `sink=${mu},dish=${mu}`],
    })));
    writeFileSync(values.out, JSON.stringify(jobs, null, 1) + "\n");
    return;
  }

  if (positionals[0] === "analyze") {
    if (!values.crossings || !values.out) throw new Error("analyze needs --crossings DIR and --out FILE");
    const { episodes, module, repeats } = readCrossings(values.crossings, frozen.sha256);
    const dry = episodes.filter((e) => e.mu === DRY);
    const table = ROBOTS.flatMap((robot) => [...ZONES, "both" as const].flatMap((zone) => FRICTIONS.map((mu) => ({
      robot, zone, mu, ...summarizeCell(episodes.filter((e) => e.robot === robot && e.mu === mu && (zone === "both" || e.zone === zone)), dry) }))));
    const readMeal = (dir: string) => (name: string): MealRecord | null => {
      const meta = join(dir, name + ".meta.json");
      if (!existsSync(meta)) return null;
      const lines = readFileSync(join(dir, name + ".jsonl"), "utf8").split("\n").filter((l) => l.trim()).map((l) => JSON.parse(l) as MealLine);
      return { meta: JSON.parse(readFileSync(meta, "utf8")) as MealMeta, lines };
    };
    const meal = values.meal ? { predicted: frozen.predictions.predicted_meal,
      ...judgeMeal(readMeal(values.meal), values["meal-rerun"] ? readMeal(values["meal-rerun"]) : null, seeds, first) } : null;
    const result = { predictionsSha256: frozen.sha256, module, repeatsEqual: repeats.every((r) => r.same), repeats: repeats.filter((r) => !r.same),
      killFilm: killFilm(episodes), table, ...(meal ? { meal } : {}) };
    writeFileSync(values.out, JSON.stringify(result, null, 1) + "\n");
    console.log(`| robot | zone | mu | fell | finished | slips/ep | mean stance slip mm | max slip mm | peak use | QP failures | outcomes changed | median delay s |`);
    console.log("|---|---|---|---|---|---|---|---|---|---|---|---|");
    for (const t of table) {
      console.log(`| ${t.robot} | ${t.zone} | ${t.mu} | ${t.fell}/${t.episodes} | ${t.finished} | ${t.slipsPerEpisode} | ${t.meanStanceSlipMm} | ${t.maxSlipMm} | ` +
        `${t.peakUse} | ${t.qpFailures} | ${(100 * t.changedShare).toFixed(1)} % | ${t.medianDelayS ?? "-"} |`);
    }
    console.log(JSON.stringify({ module, repeatsEqual: result.repeatsEqual, killFilm: result.killFilm }));
    if (meal) {
      const p = meal.predicted;
      console.log("\n| friction | segments | Optimus falls at the sink (predicted) | Optimus falls elsewhere | other robots fell | produce delivered (predicted) | wash done | QP failures |");
      console.log("|---|---|---|---|---|---|---|---|");
      for (const mu of FRICTIONS) {
        const r = meal.rows[String(mu)]!;
        console.log(`| ${mu} | ${r.segments}/${values.seeds} | ${r.optimusFallsAtSink} (${p.optimus_falls_at_the_sink[String(mu)]}) | ${r.optimusFallsElsewhere} | ` +
          `${r.otherFalls} | ${r.produceDelivered} (${p.produce_delivered[String(mu)]}) | ${r.washDone} | ${r.qpFailures} |`);
      }
      console.log(JSON.stringify({ bySeed: meal.bySeed, paired: meal.paired }));
    }
    return;
  }
  throw new Error("friction_sweep.ts crossings | cell | meal-jobs | analyze (see the top of the file)");
}

if (import.meta.main) await main();
