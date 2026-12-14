import { expect, test } from "bun:test";
import { CrewJobComparison, measuredBand, recordedStudies, type MeasuredBand } from "./meal_panel";
import shipped from "./shift_labour_bands.json";
import timing from "./shift_bands.json";

test("the panel finds a measured band by menu, crew pair, output and crew", () => {
  const bands: MeasuredBand[] = [
    { menu: "minestrone", mixed: "hybrid", control: "human", metric: "breakEven", crew: "pair", p10: -0.1, p50: 0.05, p90: 0.2, n: 8 },
    { menu: "minestrone", mixed: "hybrid", control: "human", metric: "duration", crew: "mixed", p10: 5800, p50: 5830, p90: 5870, n: 8 },
  ];
  expect(measuredBand(bands, "minestrone", "hybrid", "human", "breakEven", "pair")?.p90).toBe(0.2);
  const pair = bands[0]!;
  for (const invalid of [{ n: 4 }, { p50: 2 }, { p90: Infinity }, { p10: Number.NaN }]) {
    expect(measuredBand([{ ...pair, ...invalid }], "minestrone", "hybrid", "human", "breakEven", "pair")).toBeUndefined();
  }
  expect(measuredBand(bands, "minestrone", "hybrid", "human", "duration", "control")).toBeUndefined();
  expect(measuredBand(bands, "soup-and-broccoli", "hybrid", "human", "breakEven", "pair")).toBeUndefined();
  expect(measuredBand(bands, "minestrone", "prep-relief-supply", "prep-relief", "breakEven", "pair")).toBeUndefined();
  const crews = new CrewJobComparison();
  expect(crews.crews({ mode: "hybrid", menu: "minestrone" })).toEqual({ mixed: "hybrid", control: "human" });
  expect(crews.crews({ mode: "human", menu: "minestrone" })).toEqual({ mixed: "hybrid", control: "human" });
  expect(crews.crews({ mode: "prep-relief", menu: "minestrone" })).toEqual({ mixed: "prep-relief-supply", control: "prep-relief" });
});

test("recorded ranges are available during a storage shift without replacing live crew totals", () => {
  const crews = new CrewJobComparison();
  const batch = { mode: "hybrid", menu: "minestrone", startAt: "storage" } as const;
  const data = { study: { rates: [30, 32] }, bands: [
    { ...batch, mixed: "hybrid", control: "human", metric: "duration", crew: "mixed", p10: 97, p50: 100, p90: 103, n: 6 },
    { ...batch, mixed: "hybrid", control: "human", metric: "spilledKg", crew: "control", p10: 0, p50: 0.001, p90: 0.0025, n: 6 },
    { ...batch, mixed: "hybrid", control: "human", metric: "falls", crew: "mixed", p10: 0, p50: 0, p90: 2, n: 6 },
    { ...batch, mixed: "hybrid", control: "human", metric: "breakEven", crew: "pair", p10: -0.12, p50: 0, p90: 0.74, n: 6 },
  ] as MeasuredBand[] };
  const rows = crews.recordedRanges(batch, data);
  expect(rows).toEqual([
    ["Recorded planar shifts", "6 pairs · 30 & 32 Hz · p10–p90"],
    ["Shift duration", "Cooks and robots 1m 37s–1m 43s"],
    ["Spilled mass", "Cooks only 0–2.5 g"],
    ["Falls", "Cooks and robots 0–2"],
    ["Break-even robot rate", "-0.12 to 0.74% of one cook’s hourly cost"],
  ]);
  expect(crews.recordedRanges({ ...batch, mode: "human" }, data)).toEqual(rows);
  expect(crews.recordedRanges({ ...batch, startAt: "pass" }, data)).toEqual([]);
  expect(crews.recordedRanges({ ...batch, menu: "soup-and-broccoli" }, data)).toEqual([]);
  expect(crews.recordedRanges(batch, { bands: data.bands.map(b => ({ ...b, n: 4 })) })).toEqual([]);
  expect(crews.recordedRanges({ ...batch, mode: "optimus-dog" }, data)).toEqual([]);
  expect(crews.recordedRanges({ ...batch, mode: "human" }, data)).toEqual([]);
  const totals = { ...batch, finished: true, elapsedS: 500, humanWorkS: 180, humanOnShiftS: 1000, robotOnShiftS: 1500 };
  expect(crews.completedShifts(totals)).toBeUndefined();
  const live = crews.completedShifts({ ...totals, mode: "human", elapsedS: 550, robotOnShiftS: 0 });
  expect(live?.mixed.elapsedS).toBe(500);
  expect(live?.cooksOnly.elapsedS).toBe(550);
  expect(crews.recordedRanges(batch, data)).toEqual(rows);
});

test("the default kitchen opens with the measured minestrone comparison", () => {
  const crews = new CrewJobComparison();
  const batch = { menu: "minestrone", mode: "hybrid", startAt: "storage" } as const;
  const rows = crews.recordedRanges(batch);
  expect(rows.length).toBeGreaterThan(1);
  const { seeds, rates } = shipped.study;
  expect(rows[0]).toEqual(["Recorded planar shifts", `${seeds.length} pairs · ${rates.join(" & ")} Hz · p10–p90`]);
  expect(shipped.study.balancedRates).toEqual([30, 32]);
  expect(seeds).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
  expect(rows.slice(1)).toEqual([
    ["Shift duration", "Cooks and robots 95m 00s–96m 53s · Cooks only 95m 31s–97m 41s"],
    ["Staffed cook time", "Cooks and robots 190m 00s–193m 46s · Cooks only 191m 03s–195m 22s"],
    ["Scene contact points", "Cooks and robots 1,685.6–3,599.7 · Cooks only 1,963.3–3,301.2"],
    ["Robot collision events", "Cooks and robots 4–8.7"],
    ["Break-even robot rate", "0.05 to 0.56% of one cook’s hourly cost"],
  ]);
  expect(rows.some(([name]) => name === "Spilled mass" || name === "Falls")).toBe(false);
  expect(crews.recordedRanges({ ...batch, mode: "human" })).toEqual(rows);
  expect(crews.recordedRanges({ ...batch, startAt: "pass" })).toEqual([]);
  expect(crews.recordedRanges({ ...batch, menu: "soup-and-broccoli" })).toEqual([]);
});

test("start timing keeps its own collision, contact and break-even ranges", () => {
  const crews = new CrewJobComparison();
  const batch = { menu: "minestrone", mode: "hybrid", startAt: "storage" } as const;
  const rows = crews.recordedRanges(batch, recordedStudies.timing);
  expect(rows).toEqual([
    ["Recorded planar shifts", "10 pairs · 30 & 32 Hz · p10–p90"],
    ["Scene contact points", "Cooks and robots 1,799.5–2,573.9 · Cooks only 2,122.9–2,302"],
    ["Robot collision events", "Cooks and robots 5.9–10.5"],
    ["Break-even robot rate", "-0.14 to 0.74% of one cook’s hourly cost"],
  ]);
  expect(crews.recordedRanges({ ...batch, mode: "human" }, recordedStudies.timing)).toEqual(rows);
  expect(crews.recordedRanges({ ...batch, startAt: "pass" }, recordedStudies.timing)).toEqual([]);
  expect(crews.recordedRanges({ ...batch, menu: "soup-and-broccoli" }, recordedStudies.timing)).toEqual([]);
  expect(crews.recordedRanges(batch)).not.toEqual(rows);
});

test.each([shipped, timing])("every shipped band is one the screening rule shows as a range", data => {
  expect(data.schema).toBe("frob.shift-bands/1");
  const { seeds, commit, runnerBlob, factorSha256 } = data.study;
  expect(new Set(seeds).size).toBe(seeds.length);
  expect(commit).toMatch(/^[0-9a-f]{40}$/);
  expect(runnerBlob).toMatch(/^[0-9a-f]{40}$/);
  expect(factorSha256).toMatch(/^[0-9a-f]{64}$/);
  for (const b of data.bands as MeasuredBand[]) {
    expect(b.n).toBe(seeds.length);
    expect(b.p10).toBeLessThanOrEqual(b.p50);
    expect(b.p50).toBeLessThanOrEqual(b.p90);
    expect(b.n).toBeGreaterThanOrEqual(5);
    const wide = (b.p90 - b.p10) / Math.abs(b.p50) > 0.2;
    const crosses = b.boundary !== undefined && b.p10 < b.boundary && b.boundary < b.p90;
    expect(wide || crosses).toBe(true);
  }
});
