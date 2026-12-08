import { expect, test } from "bun:test";
import { CrewJobComparison } from "./kitchen/meal_panel";
import type { KitchenMealService, MealMenu, MealStart } from "./kitchen/meal_service";

type Job = KitchenMealService["history"][number]["id"];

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
