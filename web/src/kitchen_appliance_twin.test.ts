import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import assembly from "../static/kitchen/assets/commissary_catering_3200.fsim.json";
import {
  addCabinet,
  addPlacedCombi,
  combiSpec,
  type KitchenTwinBindings,
  type PotContents,
  rangeBurnerInputW,
  stepCabinet,
  stepCombi,
  stepDishwasher,
  stepGasFryer,
  stepGasGriddle,
  stepKettle,
  stepMicrowave,
  stepPot,
  stepTiltSkillet,
} from "./kitchen/appliance_twin";

// The shipped wasm-bindgen package, loaded synchronously from its bytes.
const pkg = new URL("../static/kitchen/twin/", import.meta.url);
const bindings = await import(new URL("frob_kitchen_twin.js", pkg).href);
bindings.initSync({ module: readFileSync(new URL("frob_kitchen_twin_bg.wasm", pkg)) });
const { KitchenTwin } = bindings as KitchenTwinBindings;

const roomC = assembly.ambient.t_amb_k - 273.15;
const pressurePa = 101_325;
const soupPot = { diameterM: 0.31, heightM: 0.259, emissivity: 0.3 };

test("a range burner's rated input comes from the assembly", () => {
  const range = assembly.fixtures.find((f) => f.fixture_id === "range-6b-1")!;
  expect(rangeBurnerInputW(range)).toBe(10_250);
});

test("a lidded soup pot on a full burner comes to the boil and boils off steam", () => {
  const twin = new KitchenTwin();
  try {
    const burner = twin.add_burner(10_250, 0, soupPot.diameterM, roomC + 273.15, pressurePa);
    let pot: PotContents = { temperatureC: 15, waterKg: 12, solidsJK: 2.2 * 500 };
    let steamKg = 0, gasJ = 0;
    const t0 = performance.now();
    for (let s = 0; s < 2_400; s++) {
      const r = stepPot(twin, burner, 1, 1, pot, soupPot, roomC, pressurePa);
      pot = { ...pot, temperatureC: r.temperatureC, waterKg: r.waterKg };
      steamKg += r.boiledKg;
      gasJ += r.gasW;
      expect(r.potW).toBeGreaterThan(0);
      expect(r.potW).toBeLessThan(r.gasW);
    }
    const msPerStep = (performance.now() - t0) / 2_400;
    console.log(`wasm stepPot with the flame: ${msPerStep.toFixed(2)} ms per step`);
    expect(pot.temperatureC).toBeCloseTo(99.97, 1);
    expect(steamKg).toBeGreaterThan(0);
    expect(pot.waterKg + steamKg).toBeCloseTo(12, 9);
    // Burned gas over 40 minutes at 10.25 kW (higher heating value).
    expect(gasJ).toBeCloseTo(10_250 * 2_400, -5);
  } finally {
    twin.free();
  }
}, 60_000);

test("a pot carried off the range only loses heat, and a dry pot heats past the boil", () => {
  const twin = new KitchenTwin();
  try {
    const off = stepPot(twin, undefined, 0, 1, { temperatureC: 90, waterKg: 6, solidsJK: 1_100 }, soupPot, roomC, pressurePa);
    expect(off.gasW).toBe(0);
    expect(off.lossW).toBeGreaterThan(0);
    expect(off.temperatureC).toBeLessThan(90);
    const burner = twin.add_burner(10_250, 0, soupPot.diameterM, roomC + 273.15, pressurePa);
    const dry = stepPot(twin, burner, 1, 1, { temperatureC: 100, waterKg: 0, solidsJK: 600 }, soupPot, roomC, pressurePa);
    expect(dry.temperatureC).toBeGreaterThan(100);
    expect(() => stepPot(twin, 7, 1, 1, { temperatureC: 20, waterKg: 1, solidsJK: 600 }, soupPot, roomC, pressurePa))
      .toThrow(/no burner 7/);
  } finally {
    twin.free();
  }
});

test("the fitted combi holds steam within its thermostat band and books door heat apart from food", () => {
  const twin = new KitchenTwin();
  try {
    const combi = twin.add_combi(288.15, roomC + 273.15, pressurePa);
    const spec = combiSpec(twin, combi);
    expect(spec.foodHWM2K).toBe(27.5);
    expect(spec.elementW).toBe(21_600);
    const none = { foodHeatJ: 0, foodCondensedKg: 0, pansJ: 0, doorJ: 0, doorOpen: false };
    let last = stepCombi(twin, combi, "steam", 1, 100, roomC, none);
    for (let s = 1; s < 1_200; s++) last = stepCombi(twin, combi, "steam", 1, 100, roomC, none);
    expect(last.cavityC).toBeLessThanOrEqual(last.saturationC + 1e-6);
    expect(last.cavityC).toBeGreaterThan(last.saturationC - 2.5);
    const door = stepCombi(twin, combi, "steam", 1, 100, roomC, { ...none, doorJ: 2_000 });
    expect(door.doorW).toBe(2_000);
    expect(Math.abs(door.foodW)).toBeLessThan(1e-6);
  } finally {
    twin.free();
  }
});

test("the installed 37.2 kW roll-in combis are built from the assembly and stop heating with the door open", () => {
  const twin = new KitchenTwin();
  try {
    const fixture = assembly.fixtures.find((f) => f.fixture_id === "combi-rollin-1")!;
    const combi = addPlacedCombi(twin, fixture, 15, roomC, pressurePa);
    expect(combiSpec(twin, combi).elementW).toBeCloseTo(37_200 * 21.6 / 22.4, 6);
    const shut = { foodHeatJ: 0, foodCondensedKg: 0, pansJ: 0, doorJ: 0, doorOpen: false };
    for (let s = 0; s < 300; s++) stepCombi(twin, combi, "convection", 1, 180, roomC, shut);
    const open = stepCombi(twin, combi, "convection", 1, 180, roomC, { ...shut, doorJ: 500, doorOpen: true });
    expect(open.electricW).toBe(0);
    expect(open.doorW).toBe(500);
  } finally {
    twin.free();
  }
});

const fixture = (id: string) => assembly.fixtures.find((f) => f.fixture_id === id)!;

test("hot-line twins from the assembly: cabinet, griddle, skillet, kettle, fryer, dishwasher, microwave", () => {
  const twin = new KitchenTwin();
  try {
    const rh = assembly.ambient.rh_amb;
    const cab = addCabinet(twin, fixture("holding-cab-1"), 71.1, roomC, rh, pressurePa);
    let cs = stepCabinet(twin, cab, 1, 71.1, roomC, rh, 0);
    for (let s = 0; s < 600; s++) cs = stepCabinet(twin, cab, 1, 71.1, roomC, rh, 0);
    expect(cs.insideC).toBeGreaterThan(roomC + 10);

    const griddle = twin.add_gas_griddle(fixture("griddle-48-1").rated_power_w, 477.59, roomC + 273.15, pressurePa);
    const g = stepGasGriddle(twin, griddle, 1, 204.4, roomC, [0, 0, 0, 0], [0, 0, 0, 0]);
    expect(g.gasW).toBeGreaterThan(g.plateW);

    const skillet = twin.add_tilt_skillet(fixture("tilt-skillet-40gal-1").rated_power_w, roomC + 273.15, pressurePa);
    const sk = stepTiltSkillet(twin, skillet, 1, 176.7, { temperatureC: 15, waterKg: 20, solidsJK: 7200 }, true, roomC, rh);
    expect(sk.elementW).toBeGreaterThan(0);

    const kettle = twin.add_kettle(fixture("kettle-40gal-1").rated_power_w, 0.1514, roomC + 273.15, pressurePa);
    const k = stepKettle(twin, kettle, 1, 130, { temperatureC: 15, waterKg: 100, solidsJK: 0 }, true, roomC, rh);
    expect(k.elementW).toBe(18_000);

    const fryer = twin.add_gas_fryer(fixture("fryer-twin-1").rated_power_w, 455.37, roomC + 273.15, pressurePa);
    const f = stepGasFryer(twin, fryer, 1, 182.2);
    expect(f.gasW).toBeGreaterThan(f.oilW);

    const dish = twin.add_dishwasher(fixture("dishwasher-conveyor-1").rated_power_w, fixture("booster-36kw-comm").rated_power_w, pressurePa);
    const d = stepDishwasher(twin, dish, 1, 0, roomC, roomC, rh);
    expect(d.tankHeaterW).toBeGreaterThan(0);

    const mw = twin.add_microwave("pasta-semolina-cooked", 1.2, 277.15, 0.325, 0.176, pressurePa);
    const m = stepMicrowave(twin, mw, 1, 1, false, roomC, rh);
    expect(m.absorbedW).toBeGreaterThan(0);
    expect(stepMicrowave(twin, mw, 1, 1, true, roomC, rh).absorbedW).toBe(0);
  } finally {
    twin.free();
  }
}, 60_000);
