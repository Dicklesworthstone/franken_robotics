import { expect, test } from "bun:test";
import { CrewJobComparison, measuredBand, type MeasuredBand } from "./meal_panel";
import shipped from "./shift_bands.json";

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

test("every shipped band is one the screening rule shows as a range", () => {
  expect(shipped.schema).toBe("frob.shift-bands/1");
  for (const b of shipped.bands as MeasuredBand[]) {
    expect(b.p10).toBeLessThanOrEqual(b.p50);
    expect(b.p50).toBeLessThanOrEqual(b.p90);
    expect(b.n).toBeGreaterThanOrEqual(5);
    const wide = (b.p90 - b.p10) / Math.abs(b.p50) > 0.2;
    const crosses = b.boundary !== undefined && b.p10 < b.boundary && b.boundary < b.p90;
    expect(wide || crosses).toBe(true);
  }
});
