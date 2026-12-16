import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { noSlip } from "../../web/src/kitchen/floor_zones";
import {
  FRICTIONS, frozenPredictions, judgeMeal, killFilm, mealSummary, nearSink, ROBOTS, summarizeCell, ZONES, type Episode, type MealFall, type MealLine,
  type MealRecord,
} from "./friction_sweep";

const episode = (e: Partial<Episode>): Episode => ({ robot: "g1", zone: "sink", mu: 0.78, seed: 1, fell: false, finished: true, phase: "done", endS: 40,
  dockedS: 15, qpFailures: 0, fixtureN: 0, slip: noSlip(), digest: "0", ...e });

test("an outcome is changed when the same seed falls or fails to finish where it did not on the dry floor", () => {
  const seeds = [1, 2, 3, 4], dry = seeds.map((seed) => episode({ seed, fell: seed === 4, finished: seed !== 4 }));
  const wet = [episode({ mu: 0.28, seed: 1, endS: 43 }), episode({ mu: 0.28, seed: 2, fell: true, finished: false, slip: { ...noSlip(), stances: 4, slips: 1, maxSlipM: 0.2, slipM: 0.24 } }),
    episode({ mu: 0.28, seed: 3, finished: false, endS: 90 }), episode({ mu: 0.28, seed: 4, fell: true, finished: false })];
  const s = summarizeCell(wet, dry);
  // Seed 4 fell on both floors: no change.
  expect([s.fell, s.finished, s.changed, s.changedShare]).toEqual([2, 1, 2, 0.5]);
  expect([s.medianDelayS, s.slipEvents, s.maxSlipMm, s.meanStanceSlipMm]).toEqual([3, 1, 200, 60]);
  expect(() => summarizeCell([episode({ mu: 0.28, seed: 9 })], dry)).toThrow("no dry episode");
});

test("KILL-FILM keeps wet zones from 10 % of changed outcomes on, at the cited sink friction alone", () => {
  const run = (changed: number) => killFilm(Array.from({ length: 50 }, (_, i) => [
    episode({ seed: i }), episode({ seed: i, mu: 0.28, fell: i < changed, finished: i >= changed }),
    // Every outcome at 0.14 changes, and counts for nothing.
    episode({ seed: i, mu: 0.14, fell: true, finished: false }),
  ]).flat());
  expect(run(4)).toMatchObject({ friction: 0.28, episodes: 50, changed: 4, wetZonesJoinTheShift: false });
  expect(run(5)).toMatchObject({ changed: 5, changedShare: 0.1, wetZonesJoinTheShift: true });
});

test("the frozen predictions cover every robot at every friction and their own verdict follows from them", () => {
  const { sha256, predictions } = frozenPredictions();
  expect(sha256).toMatch(/^[0-9a-f]{64}$/);
  for (const robot of ROBOTS) for (const mu of FRICTIONS) {
    const p = predictions.predicted_crossings[robot][mu.toFixed(2)];
    for (const share of [p.fall_share, p.finished_share]) expect(share).toBeWithin(0, 1.0001);
    expect(p.fall_share + p.finished_share).toBeLessThanOrEqual(1);
  }
  expect(ZONES.length).toBe(2);
  expect(predictions.predicted_verdict.wet_zones_join_the_shift).toBe(predictions.predicted_verdict["changed_share_at_0.28"] >= 0.1);
});

test("the published verdict reconciles with the frozen file and the six wet cells, excluding pooled rows", () => {
  const report = JSON.parse(readFileSync(join(import.meta.dir, "friction_sweep_results.json"), "utf8"));
  expect(report.predictionsSha256).toBe(frozenPredictions().sha256);
  let changed = 0, episodes = 0;
  for (const robot of ROBOTS) for (const zone of ZONES) {
    const cells = report.table.filter((c: Episode) => c.robot === robot && c.zone === zone && c.mu === 0.28);
    expect(cells).toHaveLength(1);
    expect(cells[0].episodes).toBe(100);
    changed += cells[0].changed;
    episodes += cells[0].episodes;
  }
  expect(report.killFilm).toMatchObject({ episodes, changed, changedShare: changed / episodes, wetZonesJoinTheShift: changed / episodes >= 0.1 });
});

test("KILL-FILM requires a nonempty one-to-one pairing, including the robot and zone", () => {
  const dry = episode({}), wet = episode({ mu: 0.28 });
  expect(() => killFilm([])).toThrow();
  expect(() => killFilm([dry, dry, wet, { ...wet, seed: 2 }])).toThrow();
  expect(() => killFilm([dry, { ...dry, seed: 2 }, wet, wet])).toThrow();
  expect(() => killFilm([dry, wet, { ...dry, zone: "dish" }])).toThrow();
  expect(() => killFilm([dry, { ...wet, robot: "optimus" }])).toThrow();
});

test("analyze refuses incomplete or mixed crossing logs before publishing a verdict", () => {
  const root = mkdtempSync(join(process.env.BIG_SCRATCH ?? process.env.TMPDIR ?? "/tmp", "frob-friction-"));
  const header = { predictionsSha256: frozenPredictions().sha256, module: "a".repeat(64) };
  const first = 7, digest = "0123456789abcdef";
  const repeat = { repeat: { seed: first, digest } };
  for (const robot of ROBOTS) for (const zone of ZONES) for (const mu of FRICTIONS) {
    const name = `${robot}-${zone}-${mu}`;
    const meta = { ...header, name, robot, zone, mu, first, episodes: 2, status: 0 };
    const a = episode({ robot, zone, mu, seed: first, digest });
    writeFileSync(join(root, name + ".meta.json"), JSON.stringify(meta));
    writeFileSync(join(root, name + ".jsonl"), [header, a, { ...a, seed: first + 1 }, repeat].map(v => JSON.stringify(v)).join("\n"));
  }
  const sweep = (...args: string[]) => spawnSync(process.execPath,
    [join(import.meta.dir, "friction_sweep.ts"), ...args], { encoding: "utf8", timeout: 15_000 });
  const analyze = (out: string) => sweep("analyze", "--crossings", root, "--out", out);
  const ok = join(root, "ok.json"), run = analyze(ok);
  expect(run.status, run.stderr).toBe(0);
  expect(JSON.parse(readFileSync(ok, "utf8"))).toMatchObject({ repeatsEqual: true, killFilm: { episodes: 12, changed: 0 } });
  const resume = sweep("crossings", "--out", root, "--first-seed", "8", "--episodes", "2");
  expect(resume.status).toBe(1);
  expect(resume.stderr).toContain("different seed range or world module");
  const a = episode({ mu: 0.28, seed: first, digest }), b = { ...a, seed: first + 1 };
  for (const [reason, lines] of Object.entries({
    missing: [header, a, b],
    mismatch: [header, a, b, { repeat: { seed: first, digest: "f".repeat(16) } }],
    wrongSeed: [header, a, b, { repeat: { seed: b.seed, digest } }],
    truncated: [header, a, repeat],
    duplicate: [header, a, a, repeat],
    swapped: [header, a, { ...b, zone: "dish" }, repeat],
    incomplete: [header, a, { ...b, slip: {} }, repeat],
    mixed: [{ ...header, module: "b".repeat(64) }, a, b, repeat],
  })) {
    writeFileSync(join(root, "g1-sink-0.28.jsonl"), lines.map(v => JSON.stringify(v)).join("\n"));
    const path = join(root, reason + ".json"), bad = analyze(path);
    expect(bad.status, reason).toBe(1);
    expect(bad.stderr).toContain("g1-sink-0.28");
    expect(existsSync(path)).toBe(false);
  }
}, 30_000);

// Meal segment records, in the shapes `kitchen_service_mechanics.ts --record` writes them.
const fall = (robot: string, t: number, xy: [number, number]): MealFall => ({ robot, t, job: "produce", before: [{ xy: [0, 0] }, { xy }] });
const interval = (t: number, jobs: string[], produceAt?: number): MealLine =>
  ({ t, jobs, newlyCompleted: produceAt === undefined ? [] : [{ id: "produce", atS: produceAt }] });
const finished = (jobs: string[], falls: MealFall[]): MealLine => ({ elapsed: 300, jobs, stall: null, digest: "d", world: { falls, qpFailures: { total: 2 },
  floor: { slip: { "optimus-01": { stances: 10, slips: 1, maxSlipM: 0.05, minMu: 0.28 }, "g1-01": { stances: 5, slips: 0, maxSlipM: 0.001, minMu: 0.78 } } } } });
const record = (exit: number | null, lines: MealLine[]): MealRecord => ({ meta: { exit, wallS: 600.4, commit: "c" }, lines });

test("a meal segment counts from its summary when it exited 0, and not at all when it was killed", () => {
  const done = mealSummary(record(0, [interval(30, ["water"]), finished(["water", "produce"], [])]));
  expect(done).toMatchObject({ jobs: ["water", "produce"], digest: "d", world: { qpFailures: { total: 2 } } });
  expect(done!.censoredAtS).toBeUndefined();
  // The memory cap's kill (137), or an exit 0 with no summary line, leaves no outcome.
  expect(mealSummary(record(137, [interval(30, ["water"])]))).toBeNull();
  expect(mealSummary(record(0, [interval(30, ["water"])]))).toBeNull();
  expect(mealSummary(record(0, [finished(["produce"], []), interval(30, [])]))).toBeNull();
  expect(mealSummary(record(0, [{ ...finished([], []), jobs: undefined }]))).toBeNull();
  expect(mealSummary(record(0, [{ ...finished([], []), digest: undefined }]))).toBeNull();
});

test("a rerun stopped at its wall limit is censored at its last interval, its falls standing", () => {
  const cut = mealSummary(record(124, [interval(30, ["water"]), { fall: fall("optimus-01", 153.27, [2.16, 17.81]) }, interval(266.43, ["water", "base"])]));
  expect(cut).toMatchObject({ censoredAtS: 266.4, jobs: ["water", "base"], digest: null, world: { qpFailures: { total: 0 }, floor: null } });
  expect(cut!.world.falls.map((f) => f.t)).toEqual([153.27]);
});

test("a timed-out batch uses the rerun, and a shorter observation alone never proves a changed outcome", () => {
  const batch = (name: string) => name === "meal-mu0.78-s1" ? record(0, [finished(["produce"], [])]) : record(124, [interval(30, [])]);
  const rerun = (name: string) => name === "meal-mu0.71-s1" ? record(0, [finished(["produce"], [])]) :
    record(124, [interval(60, []), { fall: fall("optimus-01", 67, [2, 18]) }]);
  const m = judgeMeal(batch, rerun, 1);
  expect(m.rows["0.71"]).toMatchObject({ produceDelivered: 1, rerun: [1] });
  expect(m.rows["0.28"]).toMatchObject({ optimusFallsAtSink: 0, censored: [{ seed: 1, atS: 60 }] });
  expect(m.paired["0.71"]).toEqual({ pairs: 1, changed: [] });
  expect(m.paired["0.28"]).toEqual({ pairs: 1, changed: [], unknown: [1] });
});

test("meal comparisons use the same first seed as meal-jobs", () => {
  const m = judgeMeal(name => name.endsWith("-s7") ? record(0, [finished(["wash"], [])]) : null, null, 2, 7);
  expect(m.rows["0.28"]).toMatchObject({ segments: 1, washDone: 1, missing: [8] });
  expect(m.bySeed["7"]?.["0.28"]).toBe("-W");
  expect(m.paired["0.28"]).toEqual({ pairs: 1, changed: [] });
});

test("a fall is at the sink within the zone grown by 0.9 m, and only Optimus's falls are Optimus's", () => {
  // The sink zone is x 0.95..2.7, y 17.4..18.4.
  expect([nearSink([2.44, 18.76]), nearSink([3.59, 18]), nearSink([3.7, 18]), nearSink([0.06, 17.4]), nearSink([0.04, 17.4])])
    .toEqual([true, true, false, true, false]);
  const batch = (name: string): MealRecord | null => ({
    "meal-mu0.78-s1": record(0, [interval(150, ["produce"], 150.04), finished(["produce", "wash"], [])]),
    "meal-mu0.78-s2": record(0, [interval(160, ["produce"], 160.0), finished(["produce"], [])]),
    "meal-mu0.28-s1": record(0, [finished(["produce"], [fall("optimus-01", 140, [2.44, 18.76]), fall("g1-01", 141, [5, 5])])]),
    "meal-mu0.28-s2": record(137, []),
  })[name] ?? null;
  const rerun = (name: string) => (name === "meal-mu0.28-s2" ? record(124, [{ fall: fall("optimus-01", 150, [3.7, 18]) }, interval(266.43, ["water"])]) : null);
  const m = judgeMeal(batch, rerun, 2);
  expect(m.rows["0.78"]).toMatchObject({ segments: 2, produceDelivered: 2, produceAtS: [150, 160], washDone: 1, qpFailures: 4, rerun: [],
    slips: { "optimus-01": { stances: 20, slips: 2, maxSlipMm: 50, minMu: 0.28 } } });
  expect(m.rows["0.28"]).toMatchObject({ segments: 2, optimusFallsAtSink: 1, optimusFallsElsewhere: 1, otherFalls: 1, qpFailures: 2, rerun: [2],
    censored: [{ seed: 2, atS: 266.4 }] });
  expect(m.rows["0.71"]!.missing).toEqual([1, 2]);
  expect(m.bySeed).toEqual({ "1": { "0.78": "DW", "0.71": null, "0.28": "D-Fo", "0.14": null }, "2": { "0.78": "D-", "0.71": null, "0.28": "??f(c266)", "0.14": null } });
  expect(m.paired).toEqual({ "0.71": { pairs: 0, changed: [] }, "0.28": { pairs: 2, changed: [1, 2] }, "0.14": { pairs: 0, changed: [] } });
  expect(m.segments.find((s) => s.name === "meal-mu0.28-s2")).toMatchObject({ rerun: true, censoredAtS: 266.4, wallS: 600, digest: null });
});
