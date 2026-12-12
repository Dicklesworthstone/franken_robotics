import { expect, test } from "bun:test";
import { addStance, floorZoneRows, noSlip, parseFloorZones, SHIFT_FLOOR_ZONES, SLIP_M } from "./floor_zones";
import { readStances, type KitchenWorldHandle } from "./frankensim_world";
import { surfaceFrictionAt } from "./frankensim_physics";
import { mealStations, type FixtureRow } from "./meal_service";

const inside = ([x, y]: readonly [number, number], [x0, y0, x1, y1]: readonly number[]) => x > x0! && x < x1! && y > y0! && y < y1!;

test("each zone covers where a robot stands at its fixture, and no other meal dock", async () => {
  const manifest = await Bun.file(new URL("../../static/kitchen/assets/commissary_catering_3200.scene3d.v1.json", import.meta.url)).json();
  const docks = mealStations(manifest.fixtures as FixtureRow[]);
  const found = SHIFT_FLOOR_ZONES.map((z) => [z.id, Object.entries(docks).filter(([, d]) => inside(d.approach, z.bounds)).map(([id]) => id)]);
  expect(found).toEqual([["sink", ["sink"]], ["dish", ["dish-return"]], ["range", ["soup", "pasta"]]]);
});

test("the dish zone is the planar drive's dish-pit apron", () => {
  const dish = SHIFT_FLOOR_ZONES.find((z) => z.id === "dish")!, [x0, y0, x1, y1] = dish.bounds;
  expect(surfaceFrictionAt((x0 + x1) / 2, (y0 + y1) / 2, true)).toBe(dish.mu);
  // Its edge: dry where the band begins, half way to the zone's friction in the middle of it, and the zone's at its end.
  expect(surfaceFrictionAt(x1 + dish.outer, 17, true)).toBeCloseTo(0.78, 12);
  expect(surfaceFrictionAt(x1 + dish.outer - dish.width / 2, 17, true)).toBeCloseTo((0.78 + dish.mu) / 2, 12);
  expect(surfaceFrictionAt(x1 + dish.outer - dish.width, 17, true)).toBeCloseTo(dish.mu, 12);
});

test("a run names its zones, and a misspelt one is refused", () => {
  expect(parseFloorZones("shift")).toEqual([...SHIFT_FLOOR_ZONES]);
  const two = parseFloorZones("sink=0.14, dish=0.71");
  expect(two.map((z) => [z.id, z.mu])).toEqual([["sink", 0.14], ["dish", 0.71]]);
  expect(Array.from(floorZoneRows(two))).toEqual([0.95, 17.4, 2.7, 18.4, 0.14, 0.35, 0.55, 0, 8.6, 15.2, 11.2, 18.4, 0.71, 0.35, 0.55, 0]);
  for (const bad of ["", "wet", "sink", "sink=", "sink=-1", "sink=3", "sinks=0.1", "sink=0.1,sink=0.2", "toString=0.1"]) {
    expect(() => parseFloorZones(bad)).toThrow("Floor zones are");
  }
});

test("stances are read in the crate's order and added up", () => {
  const rows = [0, 1, 2, 2.6, 0.5, -0.1, 0.04, 1.2, 0.14, 0.05, 0.3, 0.6, 1, 0, 2.4, 2.7, 0.8, 0.1, 0.001, 0.5, Number.NaN, 0, 0, 0.2];
  const world = (v: number[]) => ({ take_stances: () => Float64Array.from(v) }) as unknown as KitchenWorldHandle;
  const read = readStances(world([0.04, 2, ...rows]), "g1");
  expect(read).toEqual([
    { foot: 0, ended: true, fromS: 2, toS: 2.6, at: [0.5, -0.1], slipM: 0.04, peakUse: 1.2, mu: 0.14, slideM: 0.05, slideS: 0.3, loadedS: 0.6 },
    { foot: 1, ended: false, fromS: 2.4, toS: 2.7, at: [0.8, 0.1], slipM: 0.001, peakUse: 0.5, mu: null, slideM: 0, slideS: 0, loadedS: 0.2 },
  ]);
  expect(SLIP_M).toBe(0.03);
  expect(read.reduce(addStance, noSlip())).toEqual({ stances: 2, slips: 1, maxSlipM: 0.04, slipM: 0.041, slideM: 0.05, slideS: 0.3,
    loadedS: 0.8, peakUse: 1.2, minMu: 0.14 });
  expect(() => readStances(world([0, 2, ...rows.slice(0, 12)]), "g1")).toThrow("stance values");
  expect(() => readStances({} as KitchenWorldHandle, "g1")).toThrow("does not report");
});
