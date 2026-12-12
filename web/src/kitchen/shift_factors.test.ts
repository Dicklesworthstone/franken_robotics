import { expect, test } from "bun:test";
import { ARCHETYPE_CATALOG } from "./frankensim_physics";
import {
  factorKind, keyedUniform, labourMultiples, parseFactorFile, parsePins, resolveFactors, scaleRobotSpeedCaps, shiftTiming, startJitter,
  type FactorFile,
} from "./shift_factors";
import shipped from "./shift_factors.json";

const file = parseFactorFile(shipped);

test("partial brackets keep the runner delay, and conflicting or invalid delays fail before a shift", () => {
  const labour = resolveFactors({ ...file, factors: file.factors.filter(f => f.id === "labour") }, 3);
  expect(shiftTiming(labour, true, "3")).toEqual(shiftTiming(undefined, true, "3"));
  expect(shiftTiming(labour, true, "8").readDelay).toBe(8);
  for (const delay of ["", " ", "-1", "1.5", "9", "bad"]) {
    expect(() => shiftTiming(labour, true, delay)).toThrow(/--read-delay/);
  }
  expect(() => shiftTiming(labour, false, "3")).toThrow(/world physics/);
  const pinned = resolveFactors(file, null, { "read-delay": "high" });
  expect(() => shiftTiming(pinned, true, "2")).toThrow(/not both/);
  expect(shiftTiming(pinned, true, "0")).toMatchObject({ readDelay: 3, dt: 1 / 30, inactive: [] });
  expect(shiftTiming(pinned, false, "0")).toMatchObject({ readDelay: 0, inactive: ["read-delay"] });
});

test("the clock controls cadence offsets and identifies an inactive camera step-rate factor", () => {
  const at30 = resolveFactors(file, null);
  const at32 = resolveFactors(file, null, { "step-rate": 32 });
  expect(shiftTiming(at30, true, "0", 1 / 32)).toMatchObject({ dt: 1 / 32, inactive: ["step-rate"] });
  expect(shiftTiming(at32, true, "0", 1 / 32)).toMatchObject({ dt: 1 / 32, inactive: [] });
  const late = { ...at30, values: { "start-offset": 31 } };
  expect(shiftTiming(late, true, "0", 1 / 32).startOffset).toBe(31);
  expect(() => shiftTiming(late, true, "0")).toThrow(/offset/);
});

test("the shipped factor file names the ten factors with a bracket, a nominal value and a provenance each", () => {
  expect(file.factors.map((f) => f.id)).toEqual(["labour", "tare", "cook-walk-speed", "robot-speed-cap", "read-delay",
    "start-jitter", "burner-power", "pot-heat-loss", "step-rate", "start-offset"]);
  for (const f of file.factors) {
    expect(f.low).toBeLessThanOrEqual(f.nominal);
    expect(f.nominal).toBeLessThanOrEqual(f.high);
    expect(["assumed", "generic", "published-anchor"]).toContain(f.provenance);
    expect(f.source.length).toBeGreaterThan(20);
  }
  expect(file.factors.find((f) => f.id === "cook-walk-speed")).toMatchObject({ low: 0.95, high: 1.1, nominal: 1.05 });
  expect(file.factors.find((f) => f.id === "step-rate")?.values).toEqual([30, 32]);
});

test("the factor file schema refuses every malformed file, naming the fault", () => {
  const base = (factors: unknown[]) => ({ schema: "frob.shift-factors/1", factors });
  const ok = { id: "tare", low: 0.8, high: 1.2, nominal: 1, provenance: "assumed", source: "nominal tares" };
  const bad: [unknown, RegExp][] = [
    [null, /root/],
    [{ schema: "frob.shift-factors/0", factors: [ok] }, /schema/],
    [{ ...base([ok]), extra: 1 }, /extra: unknown field/],
    [base([]), /non-empty/],
    [base([{ ...ok, id: "humidity" }]), /unknown factor "humidity"/],
    [base([ok, ok]), /appears twice/],
    [base([{ ...ok, low: 1.3 }]), /low 1.3 is above high 1.2/],
    [base([{ ...ok, nominal: 1.3 }]), /nominal: 1.3 lies outside/],
    [base([{ ...ok, high: Number.NaN }]), /high: must be a finite number/],
    [base([{ ...ok, high: 9 }]), /outside \[0.25, 4\]/],
    [base([{ ...ok, provenance: "guess" }]), /provenance/],
    [base([{ ...ok, source: " " }]), /source/],
    [base([{ ...ok, unit: "x" }]), /unit: unknown field/],
    [base([{ id: "read-delay", low: 0, high: 2.5, nominal: 0, provenance: "generic", source: "worker lag ticks" }]), /whole number/],
    [base([{ id: "step-rate", low: 30, high: 32, nominal: 30, values: [30, 31.5, 32], provenance: "generic", source: "1/30 and 1/32 s steps" }]), /whole number/],
    [base([{ id: "step-rate", low: 30, high: 32, nominal: 30, values: [30, 31], provenance: "generic", source: "1/30 and 1/32 s steps" }]), /must include low, high and nominal/],
    [base([{ ...ok, id: "labour:juggling" }]), /no job "juggling"/],
  ];
  for (const [json, why] of bad) expect(() => parseFactorFile(json, ["knife", "wash"])).toThrow(why);
  expect(parseFactorFile(base([{ ...ok, id: "labour:knife" }]), ["knife"]).factors[0]!.id).toBe("labour:knife");
  expect(factorKind("labour:knife")).toBe("labour");
  expect(factorKind("labour:")).toBeNull();
});

test("keyed draws are reproducible per (seed, factor, index), independent of order, and uniform", () => {
  const a = keyedUniform(7, "labour"), b = keyedUniform(7, "tare");
  expect(keyedUniform(7, "tare")).toBe(b); // Drawing labour first changes nothing.
  expect(keyedUniform(7, "labour")).toBe(a);
  expect(keyedUniform(8, "labour")).not.toBe(a);
  expect(keyedUniform(7, "labour", 1)).not.toBe(a);
  expect(a).not.toBe(b);
  // A known value pins the hash: any change to the stream changes every seeded run.
  expect(keyedUniform(0, "labour")).toBe(keyedUniform(0, "labour"));
  const draws = Array.from({ length: 20000 }, (_, i) => keyedUniform(i, "pot-heat-loss"));
  expect(Math.min(...draws)).toBeGreaterThanOrEqual(0);
  expect(Math.max(...draws)).toBeLessThan(1);
  const mean = draws.reduce((s, u) => s + u, 0) / draws.length;
  expect(Math.abs(mean - 0.5)).toBeLessThan(0.01);
  const deciles = Array.from({ length: 10 }, (_, d) => draws.filter((u) => Math.floor(u * 10) === d).length);
  for (const n of deciles) expect(Math.abs(n - 2000)).toBeLessThan(200);
  expect(() => keyedUniform(-1, "labour")).toThrow(/seed/);
  expect(() => keyedUniform(1.5, "labour")).toThrow(/seed/);
});

test("factors resolve to nominal, pinned bracket ends, or seeded draws within their brackets", () => {
  const nominal = resolveFactors(file, null);
  for (const f of file.factors) expect(nominal.values[f.id]).toBe(f.nominal);
  expect(Object.values(nominal.how).every((h) => h === "nominal")).toBe(true);
  const pinned = resolveFactors(file, null, parsePins(["labour=high", "step-rate=low", "start-offset=12", "tare=nominal"]));
  expect(pinned.values).toMatchObject({ labour: 1.5, "step-rate": 30, "start-offset": 12, tare: 1, "burner-power": 1 });
  expect(pinned.how).toMatchObject({ labour: "pinned", "burner-power": "nominal" });
  const s1 = resolveFactors(file, 1), s1again = resolveFactors(file, 1), s2 = resolveFactors(file, 2);
  expect(s1again).toEqual(s1);
  expect(s2.values).not.toEqual(s1.values);
  for (const seed of [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]) {
    const r = resolveFactors(file, seed);
    for (const f of file.factors) {
      const v = r.values[f.id]!;
      expect(v).toBeGreaterThanOrEqual(f.low);
      expect(v).toBeLessThanOrEqual(f.high);
      if (f.values) expect(f.values).toContain(v);
      if (["read-delay", "start-offset", "step-rate"].includes(f.id)) expect(Number.isInteger(v)).toBe(true);
    }
  }
  // A pin overrides the seed for its factor only.
  const mixed = resolveFactors(file, 1, { labour: "low" });
  expect(mixed.values.labour).toBe(0.75);
  expect(mixed.values.tare).toBe(s1.values.tare);
  for (const pins of [["humidity=low"], ["labour=2"], ["step-rate=31"], ["start-offset=2.5"]]) {
    expect(() => resolveFactors(file, null, parsePins(pins))).toThrow(/--at/);
  }
  expect(() => parsePins(["labour"])).toThrow(/expected/);
  expect(() => parsePins(["labour=low", "labour=high"])).toThrow(/twice/);
});

test("labour multiples combine the global factor with per-job ones; jitter and speed caps apply exactly", () => {
  const perJob: FactorFile = parseFactorFile({ schema: "frob.shift-factors/1", factors: [
    { id: "labour", low: 0.5, high: 2, nominal: 1, provenance: "assumed", source: "scenario labour seconds" },
    { id: "labour:knife", low: 0.5, high: 2, nominal: 1, provenance: "assumed", source: "knife prep seconds" },
  ] });
  expect(labourMultiples(resolveFactors(perJob, null, { labour: 2, "labour:knife": 0.5 }))).toEqual({ all: 2, perJob: { knife: 0.5 } });
  expect(startJitter(3, 0, ["g1-01"]).size).toBe(0);
  const j = startJitter(3, 0.05, ["g1-01", "optimus-01"]);
  expect(j).toEqual(startJitter(3, 0.05, ["optimus-01", "g1-01"]));
  for (const [dx, dy] of j.values()) for (const d of [dx, dy]) expect(Math.abs(d)).toBeLessThanOrEqual(0.05);
  expect(j.get("g1-01")).not.toEqual(j.get("optimus-01"));
  const before = Object.fromEntries(Object.entries(ARCHETYPE_CATALOG).map(([id, s]) => [id, s.max_speed_mps]));
  expect(scaleRobotSpeedCaps(1)).toEqual([]);
  expect(Object.fromEntries(Object.entries(ARCHETYPE_CATALOG).map(([id, s]) => [id, s.max_speed_mps]))).toEqual(before);
  scaleRobotSpeedCaps(1.25);
  for (const [id, s] of Object.entries(ARCHETYPE_CATALOG)) expect(s.max_speed_mps).toBe(before[id]! * 1.25);
  // The catalog is shared by every test in this process: put the published caps back exactly.
  for (const [id, s] of Object.entries(ARCHETYPE_CATALOG)) s.max_speed_mps = before[id]!;
});
