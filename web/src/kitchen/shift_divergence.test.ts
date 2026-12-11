import { expect, test } from "bun:test";
import { divergenceInputs, divergenceMarkdown, divergenceRow, divergenceTable, type DivergenceInputs } from "./shift_divergence";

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
  expect(divergenceMarkdown("t", planar, { ...world, elapsedS: 1178 }, rows)).toContain("totals cover 1500.0 s and 1178.0 s");
});

test("a run's inputs are read from its log and need the safety record", () => {
  const final = { mode: "hybrid", menu: "minestrone", elapsed: 1500, jobs: ["board-setup"], history: planar.jobs, portions: { soup: 0, pasta: 0, broccoli: 0 },
    staffedHours: { cooks: 3000 / 3600, robots: 0.5 }, workHours: { cooks: 240 / 3600, robots: 1000 / 3600 }, physics: "planar",
    readDelayTicks: 0, ticks: 45000, digest: "aaaa", stall: null, safety: { contactPoints: 400, contactTicks: 120, byRobot: planar.robots } };
  const inputs = divergenceInputs(JSON.stringify(final) + "\n");
  expect(inputs).toMatchObject({ digest: "aaaa", elapsedS: 1500, finished: false, contactPoints: 400, robots: planar.robots });
  expect(inputs.staffedCookS).toBeCloseTo(3000, 9);
  const { safety: _s, ...bare } = final;
  expect(() => divergenceInputs(JSON.stringify(bare) + "\n")).toThrow(/--record/);
});
