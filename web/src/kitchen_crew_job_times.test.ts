import { expect, test } from "bun:test";
import { CrewJobComparison } from "./kitchen/meal_panel";
import type { KitchenMealService, MealMenu, MealStart } from "./kitchen/meal_service";

type Job = KitchenMealService["history"][number]["id"];

test("a prep handoff compares only to the same raw cook schedule", () => {
  const timing = new CrewJobComparison();
  const totals = {elapsedS: 100, humanWorkS: 60, humanOnShiftS: 150, robotOnShiftS: 200, finished: true};
  const fixed = {...run("human", [["serve", 105]]), ...totals};
  const mixed = {...run("prep-relief-supply", [["serve", 100]]), ...totals};
  const cooks = {...run("prep-relief", [["serve", 103]]), ...totals, robotOnShiftS: 0};
  timing.observe(fixed);
  timing.completedShifts(fixed);
  expect(timing.observe(mixed)).toBeUndefined();
  expect(timing.completedShifts(mixed)).toBeUndefined();
  expect(timing.completedShifts({...cooks, startAt: "pass"})).toBeUndefined();
  expect(timing.observe(cooks)).toEqual({id: "serve", humanS: 103, hybridS: 100});
  expect(timing.completedShifts(cooks)?.mixed.robotOnShiftS).toBe(200);
  expect(timing.completedShifts(fixed)).toBeUndefined();
});

function run(
  mode: KitchenMealService["mode"],
  steps: [Job, number][],
  menu: MealMenu = "soup-and-broccoli",
  startAt: MealStart = "storage",
) {
  return { mode, menu, startAt, history: steps.map(([id, atS]) => ({ id, atS, worker: "chef-prep" })) };
}

test("the latest shared job follows the active crew's measured completion order", () => {
  const timings = new CrewJobComparison();
  const human = run("human", [["produce", 65.3], ["wash", 181.8], ["board", 203.6]]);
  const hybrid = run("hybrid", [["dry", 33.1], ["board-setup", 39.2], ["base", 72]]);
  expect(timings.observe(human)).toBeUndefined();
  expect(timings.observe(hybrid)).toBeUndefined(); // Same number of jobs, entirely different work.
  hybrid.history.push(
    { id: "produce", atS: 75.2, worker: "g1-01" },
    { id: "wash", atS: 157.8, worker: "chef-prep" },
    { id: "board", atS: 168.1, worker: "chef-prep" },
    { id: "knife", atS: 450, worker: "chef-prep" },
  );
  expect(timings.observe(hybrid)).toEqual({ id: "board", humanS: 203.6, hybridS: 168.1 });
  human.history.push({ id: "base", atS: 461.5, worker: "chef-line" });
  expect(timings.observe(human)).toEqual({ id: "base", humanS: 461.5, hybridS: 72 });
  expect(timings.observe(hybrid)).toEqual({ id: "board", humanS: 203.6, hybridS: 168.1 });
});

test("a raw restart replaces the previous run, including the other crew's view of it", () => {
  const timings = new CrewJobComparison();
  const human = run("human", [["board-setup", 22.9], ["base", 39.5]]);
  const hybrid = run("hybrid", [["board-setup", 28.1], ["base", 42]]);
  timings.observe(human);
  expect(timings.observe(hybrid)).toEqual({ id: "base", humanS: 39.5, hybridS: 42 });
  const restarted = run("human", []);
  expect(timings.observe(restarted)).toBeUndefined();
  expect(timings.observe(hybrid)).toBeUndefined();
  // The last job can finish after a panel refresh and before the operator switches crews.
  restarted.history.push({ id: "board-setup", atS: 31.3, worker: "chef-prep" });
  expect(timings.observe(hybrid)).toEqual({ id: "board-setup", humanS: 31.3, hybridS: 28.1 });
  expect(timings.observe(run("hybrid", []))).toBeUndefined();
  expect(timings.observe(restarted)).toBeUndefined();
});

test("the two-robot shift compares only its own raw times with the cooks", () => {
  const timings = new CrewJobComparison();
  const cooks = run("human", [["base", 35]]);
  const three = run("hybrid", [["base", 20]]);
  const two = run("optimus-dog", [["base", 24]]);
  timings.observe(cooks);
  timings.observe(three);
  expect(timings.observe(two)).toEqual({id:"base", humanS:35, hybridS:24});
  expect(timings.observe(cooks)).toEqual({id:"base", humanS:35, hybridS:24});
  const summary = {elapsedS:30, humanWorkS:10, humanOnShiftS:60, robotOnShiftS:90, finished:true};
  timings.completedShifts({...three, ...summary});
  timings.completedShifts({...cooks, ...summary, robotOnShiftS:0});
  expect(timings.completedShifts({...two, ...summary, finished:false})).toBeUndefined();
  expect(timings.completedShifts({...two, ...summary, robotOnShiftS:60})?.mixed.robotOnShiftS).toBe(60);
});

test("each raw menu keeps its own last pair and cooked-pass receipts never enter it", () => {
  const timings = new CrewJobComparison();
  const human = run("human", [["serve", 6755.1]]);
  const hybrid = run("hybrid", [["serve", 6338.7]]);
  const otherMenu = run("hybrid", [["serve", 5902.3]], "minestrone");
  timings.observe(human);
  expect(timings.observe(otherMenu)).toBeUndefined();
  expect(timings.observe(run("human", [["serve", 855]], "minestrone", "pass"))).toBeUndefined();
  expect(timings.observe(otherMenu)).toBeUndefined();
  expect(timings.observe(hybrid)).toEqual({ id: "serve", humanS: 6755.1, hybridS: 6338.7 });
  expect(timings.observe(run("hybrid", [["serve", 909.7]], "soup-and-broccoli", "pass"))).toBeUndefined();
  expect(timings.observe(human)).toEqual({ id: "serve", humanS: 6755.1, hybridS: 6338.7 });
  expect(timings.observe(run("human", [["serve", 5994.2]], "minestrone")))
    .toEqual({ id: "serve", humanS: 5994.2, hybridS: 5902.3 });
});

test("matched raw minestrone shifts save assigned time while using more staffed cook time", () => {
  // 30 Hz complete service runs for 25 guests. Times are seconds, summed across workers for labour.
  const mixed = { mode: "hybrid", menu: "minestrone", startAt: "storage", finished: true,
    elapsedS: 5830.8667, humanWorkS: 1549.3667, humanOnShiftS: 11661.7333, robotOnShiftS: 17492.6 } as const;
  const cooks = { ...mixed, mode: "human", elapsedS: 5822.1667, humanWorkS: 1825.4,
    humanOnShiftS: 11644.3333, robotOnShiftS: 0 } as const;
  const timings = new CrewJobComparison();
  expect(timings.completedShifts(mixed)).toBeUndefined();
  expect(timings.completedShifts({ ...cooks, startAt: "pass" })).toBeUndefined();
  expect(timings.completedShifts({ ...cooks, menu: "soup-and-broccoli" })).toBeUndefined();
  expect(timings.completedShifts({ ...cooks, finished: false })).toBeUndefined();
  const pair = timings.completedShifts(cooks)!;
  expect(pair.cooksOnly.humanWorkS - pair.mixed.humanWorkS).toBeCloseTo(276.0333, 3);
  expect(pair.mixed.elapsedS - pair.cooksOnly.elapsedS).toBeCloseTo(8.7, 3);
  expect(pair.mixed.humanOnShiftS - pair.cooksOnly.humanOnShiftS).toBeCloseTo(17.4, 3);
  expect(pair.mixed.robotOnShiftS).toBeCloseTo(3 * pair.mixed.elapsedS, 3);
  const restart = { ...mixed, elapsedS: 1, humanWorkS: 1, finished: false };
  expect(timings.completedShifts(restart)).toEqual(pair);
  expect(timings.completedShifts({ ...restart, startAt: "pass" })).toBeUndefined();
});

test("single-cook labor and job times compare with an equally staffed control after switching presets", () => {
  const times = new CrewJobComparison();
  const shift = (mode: KitchenMealService["mode"], atS: number) => ({
    ...run(mode, [["serve", atS]], "minestrone"), elapsedS: atS, humanWorkS: atS,
    humanOnShiftS: atS, robotOnShiftS: mode === "one-cook-supply" ? atS * 2 : mode === "one-cook-dog" || mode === "one-cook-g1" ? atS : 0, finished: true,
  });
  const two = shift("human", 5000), one = shift("one-cook", 5956),
    supply = shift("one-cook-supply", 5796.4), larger = shift("optimus-dog", 5774);
  for (const batch of [two, supply]) {
    expect(times.observe(batch)).toBeUndefined();
    expect(times.completedShifts(batch)).toBeUndefined();
  }
  expect(times.observe(one)).toEqual({id: "serve", humanS: 5956, hybridS: 5796.4});
  expect(times.completedShifts(one)?.mixed.robotOnShiftS).toBe(5796.4 * 2);
  expect(times.observe(larger)).toEqual({id: "serve", humanS: 5000, hybridS: 5774});
  expect(times.completedShifts(larger)?.cooksOnly.elapsedS).toBe(5000);
  expect(times.observe(one)?.hybridS).toBe(5796.4);
  const dog = shift("one-cook-dog", 5867.1);
  expect(times.observe(dog)).toEqual({id: "serve", humanS: 5956, hybridS: 5867.1});
  expect(times.completedShifts(dog)?.mixed.robotOnShiftS).toBe(5867.1);
  expect(times.mixedLabel(one)).toBe("One cook + arm-dog");
  expect(times.observe(one)?.hybridS).toBe(5867.1);
  const valves = shift("one-cook-g1", one.elapsedS - 12);
  expect(times.observe(valves)).toEqual({id: "serve", humanS: one.elapsedS, hybridS: valves.elapsedS});
  expect(times.completedShifts(valves)?.mixed.robotOnShiftS).toBe(valves.elapsedS);
  expect(times.mixedLabel(one)).toBe("One cook + G1");
  expect(times.observe(one)?.hybridS).toBe(valves.elapsedS);
  const three = {...shift("one-cook-supply-g1", 5780), robotOnShiftS: 3 * 5780};
  expect(times.observe(three)).toEqual({id: "serve", humanS: one.elapsedS, hybridS: three.elapsedS});
  expect(times.completedShifts(three)?.mixed.robotOnShiftS).toBe(3 * three.elapsedS);
  expect(times.mixedLabel(one)).toBe("One cook + three robots on supplies, hot pasta and water");
  expect(times.observe(two)?.hybridS).toBe(5774);
  expect(times.observe(supply)?.humanS).toBe(5956);
  expect(times.mixedLabel(one)).toBe("One cook + supply robots");
});
