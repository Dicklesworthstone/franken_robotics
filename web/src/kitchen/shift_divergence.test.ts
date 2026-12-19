import { expect, test } from "bun:test";
import { comparisonBands, comparisonLabels, divergenceInputs, divergenceMarkdown, divergenceRow, divergenceTable, type DivergenceInputs } from "./shift_divergence";

const robot = (impulse: number, events: number, clearance: number) =>
  ({ contactImpulseNs: impulse, collisionEvents: events, nearMissTicks: 0, ttcUnder1sTicks: 2, minClearanceM: clearance });
const planar: DivergenceInputs = {
  digest: "aaaa", elapsedS: 1500, finished: false, staffedCookS: 3000, cookWorkS: 240, robotWorkS: 1000, spilledKg: 0,
  contactPoints: 400, contactTicks: 120,
  jobs: [{ id: "board-setup", atS: 25.4, worker: "chef-prep" }, { id: "produce", atS: 46.4, worker: "optimus-01" },
    { id: "base", atS: 33.4, worker: "quad-arm-01" }],
  robots: { "optimus-01": robot(10, 1, 0.05), "quad-arm-01": robot(0, 0, 0.1) },
};
const world: DivergenceInputs = {
  digest: "bbbb", elapsedS: 1500, finished: false, staffedCookS: 3000, cookWorkS: 134, robotWorkS: 2348, spilledKg: 0.002,
  contactPoints: 410, contactTicks: 119,
  jobs: [{ id: "board-setup", atS: 25.4, worker: "chef-prep" }, { id: "base", atS: 124.2, worker: "quad-arm-01" },
    { id: "beans", atS: 276.3, worker: "chef-line" }],
  robots: { "optimus-01": robot(10.2, 1, 0.05), "quad-arm-01": robot(0, 3, 0.1) },
};

test("each output is flagged past its band, or past 5 % of the planar value without one, or when missing", () => {
  expect(divergenceRow("x", 100, 104)).toMatchObject({ gap: 4, gapPct: 4, threshold: 5, basis: "5%", flagged: false });
  expect(divergenceRow("x", 100, 106)).toMatchObject({ flagged: true });
  expect(divergenceRow("x", -100, -106)).toMatchObject({ gapPct: -6, flagged: true });
  expect(divergenceRow("x", 100, 106, { p10: 95, p90: 103 })).toMatchObject({ threshold: 8, basis: "band", flagged: false });
  expect(divergenceRow("x", 100, 110, { p10: 95, p90: 103 })).toMatchObject({ flagged: true });
  expect(divergenceRow("x", 0, 0)).toMatchObject({ gapPct: null, flagged: false });
  expect(divergenceRow("x", 0, 0.001)).toMatchObject({ flagged: true });
  expect(divergenceRow("x", 46.4, null)).toMatchObject({ basis: "missing", flagged: true });
  expect(divergenceRow("x", null, null)).toMatchObject({ basis: "missing", flagged: false });
});

test("the table compares every job either run did, the shift's outputs and each robot's, and lists the flagged", () => {
  const rows = divergenceTable(planar, world, { "job:base": { p10: 30, p90: 40 } });
  const by = Object.fromEntries(rows.map((r) => [r.output, r]));
  expect(rows.slice(0, 4).map((r) => r.output)).toEqual(["job board-setup done at [s]", "job produce done at [s]", "job base done at [s]", "job beans done at [s]"]);
  expect(by["job board-setup done at [s]"]).toMatchObject({ gap: 0, flagged: false });
  expect(by["job produce done at [s]"]).toMatchObject({ planar: 46.4, world: null, flagged: true });
  expect(by["job beans done at [s]"]).toMatchObject({ planar: null, world: 276.3, flagged: true });
  expect(by["job base done at [s]"]).toMatchObject({ basis: "band", threshold: 10, flagged: true });
  expect(by["job base done at [s]"]!.gap).toBeCloseTo(90.8, 9);
  expect(by["shift duration [s]"]).toBeUndefined(); // Neither run served the menu.
  expect(by["staffed cook time [s]"]!.flagged).toBe(false);
  expect(by["cook work [s]"]!.flagged).toBe(true);
  expect(by["spilled mass [kg]"]!.flagged).toBe(true);
  expect(by["scene contact points"]!.flagged).toBe(false);
  expect(by["optimus-01 contact impulse [N s]"]).toMatchObject({ flagged: false });
  expect(by["quad-arm-01 collision events"]).toMatchObject({ planar: 0, world: 3, flagged: true });
  const md = divergenceMarkdown("stage 1", planar, world, rows);
  expect(md).toContain("planar digest `aaaa`");
  expect(md).toContain("world digest `bbbb`");
  expect(md).toContain(`${rows.filter((r) => r.flagged).length} of ${rows.length} outputs diverge`);
  expect(md).toContain("| job produce done at [s] | 46.40 | – | – | – | – | missing |");
  expect(md).not.toContain("different meal times");
  expect(() => divergenceMarkdown("t", planar, { ...world, digest: "" }, rows)).toThrow(/digest/);
  expect(divergenceMarkdown("t", planar, { ...world, elapsedS: 1178 }, rows)).toContain("totals cover 1500.0 s and 1178.0 s");
});

test("a comparison cannot borrow the last complete receipt from a broken or concatenated log", () => {
  const served = JSON.stringify({
    physics: "world", mode: "hybrid", menu: "minestrone", digest: world.digest, elapsed: world.elapsedS,
    history: world.jobs, jobs: ["serve"], portions: { soup: 25, pasta: 25, broccoli: 0 },
    safety: { contactPoints: 410, contactTicks: 119, byRobot: world.robots },
  });
  expect(divergenceInputs(`{"t":10,"label":"history"}\n${served}\n`).digest).toBe(world.digest);
  expect(() => divergenceInputs(`${served}\n{"aborted":{"tick":48000,"finalChecks":tr`)).toThrow(/incomplete|truncated/);
  expect(() => divergenceInputs(`${served}\n{"t":1}\n`)).toThrow(/after|last/);
  expect(() => divergenceInputs(`${served}\n${served}\n`)).toThrow(/concatenated/);
});

test("a run's inputs are read from its log and need the safety record", () => {
  const final = { mode: "hybrid", menu: "minestrone", elapsed: 1500, jobs: ["board-setup"], history: planar.jobs, portions: { soup: 0, pasta: 0, broccoli: 0 },
    staffedHours: { cooks: 3000 / 3600, robots: 0.5 }, workHours: { cooks: 240 / 3600, robots: 1000 / 3600 }, physics: "planar",
    readDelayTicks: 0, ticks: 45000, digest: "aaaa", stall: null, safety: { contactPoints: 400, contactTicks: 120, byRobot: planar.robots } };
  const inputs = divergenceInputs(JSON.stringify(final) + "\n");
  expect(inputs).toMatchObject({ digest: "aaaa", elapsedS: 1500, finished: false, contactPoints: 400, robots: planar.robots });
  expect(inputs.staffedCookS).toBeCloseTo(3000, 9);
  // The runner prints the full receipt before it checks every physical carry.
  const served = { ...final, jobs: ["serve"], portions: { soup: 25, pasta: 25, broccoli: 0 } };
  expect(divergenceInputs(JSON.stringify(served)).finished).toBe(true);
  const failure = { aborted: { t: 1500, tick: 45000, finalChecks: true, error: "lost tray grip" } };
  expect(() => divergenceInputs([served, failure].map(row => JSON.stringify(row)).join("\n"))).toThrow(/lost tray grip/);
  const { safety: _s, ...bare } = final;
  expect(() => divergenceInputs(JSON.stringify(bare) + "\n")).toThrow(/--record/);
});

test("incomplete shifts use measured job times without borrowing whole-shift totals", () => {
  const scenario = { menu: "minestrone", mode: "hybrid", opening: "storage" };
  const p = { ...planar, ...scenario, physics: "planar", finished: true };
  const w = { ...world, ...scenario, physics: "world" };
  const sample = { p10: 30, p90: 40, n: 8 };
  const report = { plan: { kind: "ensemble", menu: p.menu, mixed: p.mode, control: "human" },
    bands: { "mixed:job:base": sample, "mixed:job:dry": { p10: null, p90: null, n: 0 },
      "mixed:contactPoints": sample, "mixed:durationS": sample, "control:job:base": { ...sample, p90: 90 } } };
  const bands = comparisonBands(p, w, report);
  expect(bands).toEqual({ "job:base": sample });
  expect(divergenceTable(p, w, bands).find(row => row.output === "scene contact points")?.basis).toBe("5%");
  expect(comparisonBands(p, { ...w, finished: true }, report)).toMatchObject({ duration: sample, contactPoints: sample });
  expect(comparisonBands(p, w, { "job:base": sample })).toEqual({ "job:base": sample });
  expect(() => comparisonBands(w, p, report)).toThrow(/planar/);
  expect(() => comparisonBands(p, { ...w, mode: "human" }, report)).toThrow(/crew/);
  expect(() => comparisonBands(p, { ...w, opening: "pass" }, report)).toThrow(/opening/);
  expect(() => comparisonBands(p, w, { ...report, plan: { ...report.plan, menu: "soup-and-broccoli" } })).toThrow(/menu/);
  expect(() => comparisonBands(p, w, { duration: { p10: 20, p90: 10 } })).toThrow(/duration/);
  expect(() => comparisonBands(p, w, { ...report, bands: { "mixed:job:base": { p10: 30, p90: 40 } } })).toThrow(/sample/);
  expect(() => comparisonBands(p, w, { ...report, bands: [] })).toThrow(/bands/);
});

test("the physics comparison holds the clock and draw fixed, allowing world read delay", () => {
  const run = (physics: string, labour = 1, seed = 1, rate = 32) => divergenceInputs(JSON.stringify({
    mode: "hybrid", menu: "minestrone", opening: "storage", physics, elapsed: 1500,
    history: planar.jobs, jobs: ["board-setup"], mechanicsStepS: 1 / rate,
    factors: { seed, values: { labour, "read-delay": physics === "world" ? 2 : 0 } },
    safety: { contactPoints: 400, contactTicks: 120, byRobot: planar.robots },
  }));
  const p = run("planar");
  expect(comparisonBands(p, run("world"))).toEqual({});
  expect(comparisonLabels(p, run("world"))).toEqual(["planar", "world"]);
  expect(() => comparisonBands(p, run("world", 1, 1, 30))).toThrow(/clock/);
  expect(() => comparisonBands(p, run("world", 1, 2))).toThrow(/seed/);
  expect(() => comparisonBands(p, run("world", 1.2))).toThrow(/labour/);
});

test("same-physics comparison compares two world variants and renders custom labels", () => {
  const run = (digest: string, armDogBody?: string) => divergenceInputs(JSON.stringify({
    mode: "hybrid", menu: "minestrone", opening: "storage", physics: "world", elapsed: 600,
    history: planar.jobs, jobs: ["board-setup"], mechanicsStepS: 1 / 30, digest, armDogBody,
    factors: { seed: 101, values: { labour: 1, "read-delay": 0 } },
    safety: { contactPoints: 400, contactTicks: 120, byRobot: planar.robots },
  }));
  const authored = run("old1"), spot = run("new2", "spot");
  expect(comparisonLabels(authored, spot)).toEqual(["authored", "spot"]);
  expect(comparisonLabels(spot, authored)).toEqual(["spot", "authored"]);
  expect(comparisonLabels(authored, run("new2", "authored"))).toEqual(["world baseline", "world candidate"]);
  expect(() => run("bad", "unknown")).toThrow(/arm-dog/);
  expect(() => comparisonBands(authored, spot)).toThrow(/planar/);
  expect(comparisonBands(authored, spot, {}, { samePhysics: true })).toEqual({});
  const rows = divergenceTable(authored, spot);
  const md = divergenceMarkdown("Spot vs authored", authored, spot, rows);
  expect(md).toContain("- authored digest `old1`");
  expect(md).toContain("- spot digest `new2`");
  expect(md).toContain("| output | authored | spot | gap |");
  expect(divergenceMarkdown("Body", authored, spot, rows, ["32 kg", "40.5 kg"])).toContain("- 40.5 kg digest `new2`");
});

test("Spot and authored world runs must hold sensing delay and the drivetrain setting fixed", () => {
  const run = (settings: object) => divergenceInputs(JSON.stringify({
    physics: "world", mode: "hybrid", menu: "minestrone", elapsed: 600, history: planar.jobs,
    safety: { contactPoints: 400, contactTicks: 120, byRobot: planar.robots }, ...settings,
  }));
  const compare = (a: object, b: object) => comparisonBands(run(a), run(b), {}, { samePhysics: true });
  const spot = { armDogBody: "spot", readDelayTicks: 2 };
  expect(() => compare({}, spot)).toThrow(/read delay/);
  expect(() => compare({ readDelayTicks: 2, drivetrains: { robots: [] } }, spot)).toThrow(/drivetrain/);
  expect(compare({ factors: { values: { "read-delay": 2 } } }, spot)).toEqual({});
  expect(compare({ readDelayTicks: 2 }, spot)).toEqual({});
  expect(compare({}, { readDelayTicks: 2 })).toEqual({});
});

test("an earlier dry delivery by a cook stays distinct from a faster robot carry", () => {
  const base = { ...world, jobs: [{ id: "dry", atS: 233.7, worker: "quad-arm-01" }] };
  const spot = { ...world, jobs: [{ id: "dry", atS: 184.4, worker: "chef-line" }] };
  const rows = divergenceTable(base, spot);
  expect(rows[0]?.job).toEqual({ id: "dry", planarWorker: "quad-arm-01", worldWorker: "chef-line" });
  expect(rows[0]?.gap).toBeCloseTo(-49.3, 8);
  expect(divergenceMarkdown("Carry", base, spot, rows, ["authored", "spot"]))
    .toContain("dry completed by quad-arm-01 (authored) and chef-line (spot)");
  expect(divergenceMarkdown("Carry", base, base, divergenceTable(base, base))).not.toContain("dry completed by");
});
