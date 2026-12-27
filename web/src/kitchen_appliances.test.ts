import { expect, test } from "bun:test";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { KitchenAppliances } from "./kitchen/appliances";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { LemonBroccoliSide } from "./kitchen/meal_side";
import { KitchenMealService, mealStations } from "./kitchen/meal_service";
import { measureKitchenLab, Stockpot, withColdChain, withRangeBurners } from "./kitchen/meal_thermal";
import type { ColdTwinBindings } from "./kitchen/cold_twin";
import assembly from "../static/kitchen/assets/commissary_catering_3200.fsim.json";

engine.initSync({
  module: await Bun.file(new URL("../static/kitchen/thermal/fs_kitchen_engine_bg.wasm", import.meta.url))
    .arrayBuffer(),
});
const cold = await import(new URL("../static/kitchen/twin/frob_kitchen_cold.js", import.meta.url).href);
cold.initSync({ module: await Bun.file(new URL("../static/kitchen/twin/frob_kitchen_cold_bg.wasm", import.meta.url)).arrayBuffer() });
const lab = withColdChain(measureKitchenLab(engine), cold as ColdTwinBindings);
const native = await initKitchenWasm();
const closed = { cooler: 0, freezer: 0, combi: 0, holding: 0 };

test("installed native range heads keep the same heat, water and firing at service and camera frame rates", async () => {
  const bindings = await import(new URL("../static/kitchen/twin/frob_kitchen_twin.js", import.meta.url).href);
  bindings.initSync({ module: await Bun.file(new URL("../static/kitchen/twin/frob_kitchen_twin_bg.wasm", import.meta.url)).arrayBuffer() });
  const measured = withRangeBurners(lab, bindings);
  expect(() => new Stockpot(measured, 0, "20qt")).toThrow();
  for (const size of ["20qt", "8qt"] as const) {
    const head = measured.range![size], tare = size === "20qt" ? 2.2 : 1.2;
    expect(head.fullInputW).toBe(10250);
    const direct = head.step({ temperatureC: 22, waterKg: 1, solidsJK: tare * 500 }, 1, 1);
    const pots = [30, 32].map(hz => {
      const pot = new Stockpot(measured, tare, size);
      pot.add(0, 1, 22);
      for (let i = 0; i < hz; i++) {
        pot.advance(1 / hz, "boil");
        // An empty ladle passes this kettle every frame before it actually scoops.
        pot.transferMixedKg(null, 0);
        pot.transferMass(null, 0, 0);
        if (i + 1 < hz) expect(pot.burner().gasJ).toBe(0);
      }
      expect(pot.temperatureC).toBeCloseTo(direct.temperatureC, 9);
      expect(pot.suppliedJ).toBeCloseTo(direct.potW, 7);
      expect(pot.burner().gasJ).toBeCloseTo(direct.gasW, 7);
      expect(pot.burner().gasW).toBeGreaterThan(pot.burner().panW);
      const before = pot.burner().gasJ;
      const quarter = head.step({temperatureC: pot.temperatureC, waterKg: pot.waterKg, solidsJK: tare * 500}, 1, 0.25);
      pot.advance(0.25, "boil");
      expect(() => pot.transferMass(pot, 0, 0.01)).toThrow();
      expect(() => pot.transferMixedKg(null, Number.NaN)).toThrow();
      expect(pot.burner().gasJ).toBe(before);
      pot.advance(0.75, "off");
      expect(pot.burner().gasW).toBe(0);
      expect(pot.burner().gasJ - before).toBeCloseTo(0.25 * quarter.gasW, 5);
      pot.add(0, 0.2, 4);
      const chilled = pot.temperatureC;
      for (let i = 0; i < hz * 2; i++) pot.advance(1 / hz, "boil");
      expect(pot.temperatureC).toBeGreaterThan(chilled);
      expect(pot.waterKg + pot.evaporatedKg).toBeCloseTo(1.2, 10);
      return pot;
    });
    expect(pots[0]!.temperatureC).toBeCloseTo(pots[1]!.temperatureC, 10);
    expect(pots[0]!.burner().gasJ).toBeCloseTo(pots[1]!.burner().gasJ, 7);
  }
});

test("the commissary walk-ins are FrankenSim's cold rooms: partial, full and sealed doors, and closed books", () => {
  expect(typeof native?.kitchen_door_exchange).toBe("function");
  const doors = { ...closed }, plant = new KitchenAppliances(lab, () => doors);
  // FrankenSim resolves each room from the commissary's own walk-in record and starts it at that set point.
  for (const [room, id] of [[plant.cooler, "walkin-cooler-14x16"], [plant.freezer, "walkin-freezer-10x14"]] as const) {
    const record = assembly.walk_ins.find((w) => w.fixture_id === id)!;
    expect(room.setpointC).toBeCloseTo(record.setpoint_k - 273.15, 9);
    expect(room.airC).toBe(room.setpointC);
  }
  const frozen = new LemonBroccoliSide(lab);
  plant.advance(0.25, frozen, 0);
  expect(plant.freezer.infiltrationW).toBe(0);
  doors.freezer = Math.PI / 6;
  plant.advance(0.25, frozen, 0);
  const half = plant.freezer.infiltrationW;
  doors.freezer = Math.PI / 2;
  plant.advance(0.25, frozen, 0);
  expect(half).toBeGreaterThan(100);
  expect(plant.freezer.infiltrationW / half).toBeCloseTo(2, 2);
  expect(plant.freezer.frostLoadW).toBeGreaterThan(0);
  expect(plant.cooler.infiltrationW).toBe(0);
  for (let t = 0; t < 90; t++) plant.advance(1, frozen, 0);
  expect(frozen.temperatureC).toBeGreaterThan(-18);
  // The doorway's moisture freezes on the freezer's coil; the cooler's stays clear.
  expect(plant.freezer.frostKg).toBeGreaterThan(0);
  expect(plant.cooler.frostKg).toBe(0);
  expect(plant.freezer.airC).toBeGreaterThan(plant.freezer.setpointC);
  expect(plant.freezer.foodJ).toBeCloseTo(frozen.equipmentHeatJ, 8);
  doors.freezer = 0;
  doors.cooler = Math.PI / 2;
  plant.advance(1, frozen, 0);
  expect(plant.freezer.infiltrationW).toBe(0);
  expect(plant.cooler.infiltrationW).toBeGreaterThan(0);
  expect(plant.cooler.frostLoadW).toBe(0);
  for (const r of [plant.cooler.snapshot(), plant.freezer.snapshot()]) {
    expect(r.source).toBe("FrankenSim kitchen_cold");
    // The evaporator's capacity is the refrigeration cycle's at the kitchen air, and it never takes more.
    expect(r.capacityW).toBeGreaterThan(1000);
    expect(r.coolingW).toBeLessThanOrEqual(r.capacityW);
    expect(r.coolingJ).toBeGreaterThan(0);
    expect(r.electricJ).toBeGreaterThan(0);
    // First law over air, structure and stock, as FrankenSim books it.
    expect(r.closure).toBeLessThan(1e-9);
  }
});

test("the ice machine and blast chiller run on FrankenSim's twins: a full bin rests, a scooped one makes ice", () => {
  const plant = new KitchenAppliances(lab, () => closed);
  const kettles = { soupKettle: new Stockpot(lab, 2), pastaKettle: new Stockpot(lab, 2) };
  try {
    const start = plant.snapshot(kettles);
    expect(start.ice.source).toBe("FrankenSim kitchen_cold");
    // The night filled the 250 kg bin; ice melts off it slowly and the cuber waits until it falls below 90 %.
    expect(start.ice.iceKg).toBeCloseTo(250, 3);
    expect(start.ice.running).toBe(false);
    expect(start.blastChiller.source).toBe("FrankenSim kitchen_cooling");
    for (let t = 0; t < 20; t++) plant.advance(1, undefined, 0);
    const resting = plant.snapshot(kettles);
    expect(resting.ice.running).toBe(false);
    expect(resting.ice.electricJ).toBe(0);
    // The pre-chilled, empty chiller drifts toward its hold point with its fans running.
    const hold = resting.blastChiller.setpointC;
    expect(Math.abs(resting.blastChiller.airC - hold)).toBeLessThan(Math.abs(start.blastChiller.airC - hold));
    expect(resting.blastChiller.electricJ).toBeGreaterThan(0);
    plant.coldMachines.scoop(80);
    for (let t = 0; t < 60; t++) plant.advance(1, undefined, 0);
    const making = plant.snapshot(kettles);
    expect(making.ice.running).toBe(true);
    expect(making.ice.harvestKgS).toBeGreaterThan(0);
    expect(making.ice.iceKg).toBeLessThan(resting.ice.iceKg - 79);
    expect(making.ice.iceKg).toBeGreaterThan(resting.ice.iceKg - 80);
    expect(making.ice.electricJ).toBeGreaterThan(0);
  } finally {
    plant.dispose();
  }
});

test("a tray keeps its temperature from cooler to prep and rinse and only debits the cooler while inside", () => {
  const doors = { ...closed, cooler: 1.2 }, plant = new KitchenAppliances(lab, () => doors);
  const tray = { kg: 0.88, inCooler: true, washing: false };
  for (let t = 0; t < 90; t++) plant.advance(1, undefined, 0, tray);
  const chilled = plant.produceC, setpointC = plant.cooler.setpointC;
  expect(chilled).toBeGreaterThan(setpointC);
  expect(plant.cooler.foodJ).toBeCloseTo((chilled - setpointC) * tray.kg * 3600, 7);
  tray.inCooler = false;
  const withdrawn = plant.cooler.foodJ;
  plant.advance(1, undefined, 0, tray);
  const airWarmup = plant.produceC - chilled;
  tray.washing = true;
  plant.advance(1, undefined, 0, tray);
  expect(plant.produceC - chilled).toBeGreaterThan(2 * airWarmup);
  expect(plant.cooler.foodJ).toBe(withdrawn);
  tray.kg = 0;
  const last = plant.produceC;
  plant.advance(1, undefined, 0, tray);
  expect(plant.produceC).toBe(last);
});

test("only the sprayer time accepted at the sink changes the tray's temperature on that step", async () => {
  const manifest = await Bun.file(new URL("../static/kitchen/assets/commissary_catering_3200.scene3d.v1.json", import.meta.url)).json();
  const stations = mealStations(manifest.fixtures), service = new KitchenMealService(stations, lab, "human");
  const plant = new KitchenAppliances(lab, () => closed);
  service.appliances = plant;
  const tray = service.lots.produce;
  tray.at = "sink";
  service.completed.add("produce");
  let ready = false, expectedC = plant.produceC;
  const operator = { id: "chef-prep", role: "cook" as const, position: stations.sink.approach, handReady: () => ready };
  service.assignments.set(operator.id, { id: "wash", worker: operator.id, phase: "collect", progress: 88.625, station: "sink" });
  function expectFilm(wetS: number, dryS: number) {
    for (const [time, source, film] of [[wetS, 18, 140], [dryS, 22, 8]] as const) {
      expectedC = source + (expectedC - source) * Math.exp(-film * 0.30 * 0.22 * time / (3600 * tray.kg));
    }
    expect(plant.produceC).toBeCloseTo(expectedC, 10);
    expect(plant.cooler.foodJ).toBe(0);
  }
  service.advance(0.5, [operator]);
  expect(service.washingProduce).toBe(false);
  expectFilm(0, 0.5);
  ready = true;
  service.advance(0.875, [operator]);
  expect(service.washingProduce).toBe(true);
  expectFilm(0.875, 0);
  service.advance(2, [operator]);
  expect(service.completed.has("wash")).toBe(true);
  expectFilm(0.5, 1.5);
  service.advance(0.75, []);
  expect(service.washingProduce).toBe(false);
  expectFilm(0, 0.75);
  expect(() => plant.advanceSinkTray(1, tray.kg, 1.1)).toThrow();
});

test("cold steel, a door held off its gasket and a real broccoli load all affect the steam cycle", () => {
  const doors = { ...closed, combi: 0.035 }, plant = new KitchenAppliances(lab, () => doors);
  const side = new LemonBroccoliSide(lab);
  const kettles = { soupKettle: new Stockpot(lab, 2), pastaKettle: new Stockpot(lab, 2) };
  const steamW = () => plant.snapshot(kettles).combi.steamCondensationW;
  expect(steamW()).toBe(0);
  expect(side.pickup("broccoli-stock")).toBe(true);
  expect(side.complete("broccoli-stock")).toBe(true);
  for (let i = 0; i < 40; i++) plant.advance(1, side, 0);
  expect(plant.combi.electricJ).toBe(0);
  expect(steamW()).toBe(0);
  expect(side.condensateKg).toBe(0);
  doors.combi = 0;
  plant.advance(0.25, side, 0);
  expect(plant.combi.airC).toBeLessThan(25);
  expect(plant.combi.electricW).toBe(37_200);
  expect(steamW()).toBe(0);
  expect(side.condensateKg).toBe(0);
  for (let i = 0; i < 160; i++) plant.advance(1, side, 0);
  expect(side.condensateKg).toBeGreaterThan(0);
  const steamJ = side.steamHeatJ;
  plant.advance(1.375, side, 0);
  expect(steamW()).toBeGreaterThan(0);
  expect(steamW() * 1.375).toBeCloseTo(side.steamHeatJ - steamJ, 7);
  expect(plant.combi.foodJ).toBeCloseTo(side.equipmentHeatJ, 7);
  const temperature = plant.combi.airC, condensate = side.condensateKg;
  doors.combi = 1.3;
  const initialDoorJ = plant.combi.doorJ;
  const exchange = native!.kitchen_door_exchange!(
    0.689,
    1.680,
    Math.sin(doors.combi),
    1,
    lab.pressurePa,
    295.15,
    0.48,
    temperature + 273.15,
    0.15,
  );
  plant.advance(0.25, side, 0);
  expect(steamW()).toBe(0);
  expect(plant.combi.doorJ - initialDoorJ).toBeCloseTo(exchange[2]! * 0.25, 8);
  plant.advance(1.75, side, 0);
  expect(plant.combi.electricW).toBe(0);
  expect(plant.combi.airC).toBeLessThan(temperature);
  expect(side.condensateKg).toBe(condensate);
  const r = plant.combi.snapshot();
  expect(Math.abs(r.storedJ - (r.electricJ + r.doorJ + r.shellJ - r.foodJ))).toBeLessThan(1e-5);
});

test("the placed native combi meters steam, food and door heat through a complete frozen batch", async () => {
  const assets = new URL("../static/kitchen/twin/", import.meta.url);
  const api = await import(new URL("frob_kitchen_twin.js", assets).href);
  api.initSync({ module: await Bun.file(new URL("frob_kitchen_twin_bg.wasm", assets)).arrayBuffer() });
  const fitted = withRangeBurners(lab, api), doors = { ...closed, combi: .035 };
  const plant = new KitchenAppliances(fitted, () => doors);
  const nextShift = new KitchenAppliances(fitted, () => closed);
  const side = new LemonBroccoliSide(fitted);
  const pots = { soupKettle: new Stockpot(fitted, 2), pastaKettle: new Stockpot(fitted, 2) };
  const meter = () => plant.snapshot(pots).combi;
  try {
    expect(side.pickup("broccoli-stock")).toBe(true);
    expect(side.complete("broccoli-stock")).toBe(true);
    for (let i = 0; i < 20; i++) plant.advance(1, side, 0);
    expect(meter().electricJ).toBe(0);
    expect(meter().feedWaterKg).toBe(0);
    doors.combi = 0;
    let seconds = 0, cycledWhileCooking = false;
    while (seconds < 650 && side.tenderSeconds < 25) {
      const previous = side.steamSeconds;
      plant.advance(1, side, 0);
      cycledWhileCooking ||= side.steamSeconds > previous && plant.combi.airC < fitted.boilingC - .3;
      seconds++;
    }
    const hot = meter();
    expect(hot.source).toBe("FrankenSim Oven");
    expect(side.tenderSeconds).toBe(25);
    expect(side.steamSeconds).toBeGreaterThan(300);
    expect(side.steamSeconds).toBeLessThan(480);
    expect(seconds).toBeGreaterThan(side.steamSeconds);
    expect(cycledWhileCooking).toBe(true);
    expect(hot.feedWaterKg!).toBeGreaterThan(side.condensateKg);
    expect(hot.condensateSensibleJ!).toBeGreaterThan(0);
    expect(hot.steamOutJ!).toBeGreaterThan(0);
    expect(hot.foodJ).toBeCloseTo(side.equipmentHeatJ, 5);
    expect(hot.storedJ).toBeCloseTo(hot.electricJ + hot.doorJ + hot.shellJ -
      hot.foodJ - hot.steamOutJ! - hot.condensateSensibleJ!, 4);
    expect(nextShift.combi.electricJ).toBe(0);
    expect(nextShift.combi.airC).toBeCloseTo(22, 8);
    doors.combi = 1.3;
    plant.advance(.25, side, 0);
    const opened = meter();
    expect(opened.electricW).toBe(0);
    expect(opened.feedWaterKg).toBe(hot.feedWaterKg);
    expect(opened.doorJ).toBeLessThan(hot.doorJ);
    expect(opened.airC).toBeLessThan(hot.airC);
    expect(opened.steamCondensationW).toBe(0);
    plant.dispose();
    expect(meter()).toEqual(opened);
    expect(() => plant.advance(.25, side, 0)).toThrow("finished kitchen shift");
  } finally {
    plant.dispose();
    nextShift.dispose();
  }
});

test("a corrupt accepted hinge leaves every food and equipment energy balance untouched", () => {
  const doors = { ...closed }, plant = new KitchenAppliances(lab, () => doors);
  const frozen = new LemonBroccoliSide(lab), soup = new Stockpot(lab, 2), pasta = new Stockpot(lab, 2);
  const kettles = { soupKettle: soup, pastaKettle: pasta };
  const initial = plant.snapshot(kettles), foodJ = frozen.equipmentHeatJ;
  const warming = { kg: 0.88, inCooler: false, washing: true };
  for (const value of [NaN, -0.01, Infinity]) {
    doors.holding = value;
    expect(() => plant.advance(1, frozen, 0, warming)).toThrow("Invalid appliance door travel");
    expect(plant.snapshot(kettles)).toEqual(initial);
    expect(frozen.equipmentHeatJ).toBe(foodJ);
  }
});

test("a range keeps its fuel reading when the meal moves into different cookware on the pass", async () => {
  const manifest = await Bun.file(new URL("../static/kitchen/assets/commissary_catering_3200.scene3d.v1.json", import.meta.url)).json();
  const batch = new KitchenMealService(mealStations(manifest.fixtures), lab, "human", "minestrone", "pass");
  const plant = new KitchenAppliances(lab, () => closed);
  expect(batch.soup).toBe(batch.soupHotel);
  expect(batch.pasta).toBe(batch.pastaHotel);
  batch.soupKettle.add(0, 1, 22);
  batch.pastaKettle.add(0, 1, 22);
  batch.soupKettle.advance(24, "boil");
  batch.pastaKettle.advance(8, "boil");
  batch.soupKettle.advance(1, "off");
  batch.pastaKettle.advance(1, "off");
  const rings = plant.snapshot(batch).range;
  expect(rings["range-6b-1"].gasJ).toBe(batch.soupKettle.burner().gasJ);
  expect(rings["range-6b-2"].gasJ).toBe(batch.pastaKettle.burner().gasJ);
  expect(rings["range-6b-1"].gasJ).toBeGreaterThan(rings["range-6b-2"].gasJ);
  expect(rings["range-6b-2"].gasJ).toBeGreaterThan(0);
  expect(rings["range-6b-1"].gasW + rings["range-6b-2"].gasW).toBe(0);
  expect(batch.soup.burner().gasJ + batch.pasta.burner().gasJ).toBe(0);
});

test("the gas meter follows the measured valve curve and unloading a pan stops metering", () => {
  const pot = new Stockpot(lab, 2.2);
  pot.add(0, 4, 22);
  pot.advance(1, "boil");
  const full = pot.burner();
  expect(full.gasW).toBe(lab.gasRingW);
  expect(full.panW).toBeCloseTo(full.gasW * lab.gasEfficiency, 6);
  pot.temperatureC = 65;
  pot.advance(1, "hold");
  const low = pot.burner();
  expect(low.gasW).toBeGreaterThan(low.panW);
  expect(low.gasW).toBeLessThan(full.gasW);
  expect(low.panW / low.gasW).toBeGreaterThan(lab.gasEfficiency);
  pot.transferMixedKg(null, pot.contentsKg);
  const emptySteelC = pot.temperatureC;
  pot.advance(1, "off");
  expect(pot.temperatureC).toBeLessThan(emptySteelC);
  expect(pot.burner().gasW).toBe(0);
  expect(pot.burner().gasJ).toBe(low.gasJ);
  const empty = new Stockpot(lab, 0);
  empty.add(0, 0, 10);
  expect(Number.isFinite(empty.temperatureC)).toBe(true);
  expect(() => pot.advance(NaN, "boil")).toThrow();
  expect(() => lab.gasInputFor(NaN)).toThrow();
  expect(() => pot.drainPasta(-1)).toThrow();
  expect(() => pot.transferFraction(Number.NaN)).toThrow(RangeError);
  expect(() => pot.transferFraction(Number.POSITIVE_INFINITY)).toThrow(RangeError);
  const cooling = new Stockpot(lab, 1);
  cooling.add(0, 1, 90);
  cooling.advance(10_000, "off");
  expect(cooling.temperatureC).toBeGreaterThanOrEqual(22);
  expect(cooling.temperatureC).toBeLessThan(22.1);
});

test("Stockpot.flushRange normalizes knob demand against head.fullInputW across burnerPowerScale", async () => {
  const bindings = await import(new URL("../static/kitchen/twin/frob_kitchen_twin.js", import.meta.url).href);
  bindings.initSync({ module: await Bun.file(new URL("../static/kitchen/twin/frob_kitchen_twin_bg.wasm", import.meta.url)).arrayBuffer() });
  const lowLab = withRangeBurners(lab, bindings, { burnerPowerScale: 0.25 });
  const highLab = withRangeBurners(lab, bindings, { burnerPowerScale: 4 });
  try {
    const lowPot = new Stockpot(lowLab, 2.2, "20qt");
    const highPot = new Stockpot(highLab, 2.2, "20qt");
    lowPot.add(1, 3, 90);
    highPot.add(1, 3, 90);
    lowPot.advance(1, "simmer");
    highPot.advance(1, "simmer");
    // At 0.25x (2562.5 W full input), demand (~6550 W gas) must saturate knob to 100%, not starve at 65.5%.
    expect(lowPot.burner().firing).toBeCloseTo(1, 6);
    expect(lowPot.burner().gasW).toBeCloseTo(lowLab.range!["20qt"].fullInputW, 3);
    // At 4x (41 kW full input), the same demand (~6550 W gas) fires ~16%, not 65.5% (26.8 kW).
    expect(highPot.burner().firing).toBeLessThan(0.25);
    expect(highPot.burner().gasW).toBeGreaterThan(5000);
    expect(highPot.burner().gasW).toBeLessThan(8500);
    for (let s = 0; s < 180; s++) {
      lowPot.advance(1, "simmer");
      highPot.advance(1, "simmer");
    }
    const targetC = lab.boilingC - 4;
    expect(Math.abs(lowPot.temperatureC - targetC)).toBeLessThan(1.5);
    expect(Math.abs(highPot.temperatureC - targetC)).toBeLessThan(0.5);
  } finally {
    lowLab.disposeRange?.();
    highLab.disposeRange?.();
  }
});

test("disposing appliances without an oven twin blocks post-dispose advance, and disposeRange frees the range twin once", () => {
  const withoutOven = { ...lab, createApplianceTwin: undefined };
  const plant = new KitchenAppliances(withoutOven, () => closed);
  const chilledC = plant["produceC"];
  plant.advanceSinkTray(0.25, 1.0, 0.1);
  const warmedC = plant["produceC"];
  expect(warmedC).toBeGreaterThan(chilledC);
  plant.dispose();
  expect(() => plant.advance(1, undefined, 0)).toThrow("finished kitchen shift");
  expect(() => plant.advanceSinkTray(0.25, 1.0, 0.1)).toThrow("finished kitchen shift");
  expect(plant["produceC"]).toBe(warmedC);

  let freeCalls = 0;
  const fakeTwin = {
    add_burner() { return 0; },
    step_burner() { return new Float64Array(9); },
    free() { freeCalls++; },
  };
  const fakeBindings = {
    KitchenTwin: class {
      add_burner = fakeTwin.add_burner;
      step_burner = fakeTwin.step_burner;
      free = fakeTwin.free;
    },
  } as unknown as Parameters<typeof withRangeBurners>[1];
  const ranged = withRangeBurners(lab, fakeBindings);
  expect(typeof ranged.disposeRange).toBe("function");
  ranged.disposeRange!();
  ranged.disposeRange!();
  expect(freeCalls).toBe(1);
  expect(() => ranged.range!["20qt"].step({
    temperatureC: 22, waterKg: 1, solidsJK: 500,
  }, 1, 1)).toThrow("finished kitchen shift");
});

test("WASM twin/world loaders clear cached rejection on failure and FpvWorldModel.dispose frees its WASM kernel", async () => {
  const { loadColdTwin } = await import("./kitchen/cold_twin");
  const { loadKitchenTwin } = await import("./kitchen/appliance_twin");
  const { loadPrepTwin } = await import("./kitchen/prep_twin");
  const { loadKitchenWorld } = await import("./kitchen/frankensim_world");
  const { FpvWorldModel } = await import("./kitchen/badas_edge");

  const validStub = "data:text/javascript,export default async function(){};export const ok=true;";
  for (const loader of [loadColdTwin, loadKitchenTwin, loadPrepTwin, loadKitchenWorld]) {
    let failed = false;
    try {
      await loader("/nonexistent/does_not_exist_12345.js");
    } catch {
      failed = true;
    }
    expect(failed).toBe(true);
    const loaded = await loader(validStub) as unknown as { ok?: boolean };
    expect(loaded.ok).toBe(true);
  }

  // FpvWorldModel.dispose() must call wasmKernel.free() once and reject post-dispose infer().
  const wm = new FpvWorldModel();
  const rgb = new Uint8Array(16 * 16 * 3);
  wm.infer(rgb, 16, 16, 1);
  const kernel = (wm as unknown as { wasmKernel: { free?: () => void } | null }).wasmKernel;
  expect(kernel).not.toBeNull();
  let freeCalls = 0;
  const origFree = kernel!.free?.bind(kernel);
  kernel!.free = () => { freeCalls++; origFree?.(); };
  wm.dispose();
  wm.dispose();
  expect(freeCalls).toBe(1);
  expect((wm as unknown as { wasmKernel: unknown }).wasmKernel).toBeNull();
  expect(() => wm.infer(rgb, 16, 16, 2)).toThrow("disposed");
});

test("Stockpot.advance substeps non-range heating and cooling without overshoot and withRangeBurners clears stale potLossScale", () => {
  // Unpowered pass over huge dt must relax monotonically to ambient (never sub-zero).
  const unpoweredPass = new Stockpot(lab, 1);
  unpoweredPass.add(0, 1, 90);
  unpoweredPass.advance(10_000, "pass", { limitW: 0, setpointC: 65 });
  expect(unpoweredPass.temperatureC).toBeGreaterThanOrEqual(22);
  expect(unpoweredPass.temperatureC).toBeLessThan(22.1);

  // Hot pan cooling on a 65 °C heated shelf over 300 s must stay near setpoint, never sub-zero.
  const hotPan = new Stockpot(lab, 0.65);
  hotPan.add(0.2, 0, 95);
  hotPan.advance(300, "pass", { limitW: 752, setpointC: 65 });
  expect(hotPan.temperatureC).toBeGreaterThanOrEqual(64);
  expect(hotPan.temperatureC).toBeLessThanOrEqual(95);

  // Cold pan warming on a 65 °C heated shelf over 300 s must not overshoot to boiling or evaporate water.
  const coldPan = new Stockpot(lab, 0.65);
  coldPan.add(0, 0.2, 22);
  coldPan.advance(300, "pass", { limitW: 752, setpointC: 65 });
  expect(coldPan.temperatureC).toBeGreaterThan(60);
  expect(coldPan.temperatureC).toBeLessThanOrEqual(65 + 1e-6);
  expect(coldPan.evaporatedKg).toBe(0);

  // Small-capacity vessel on simmer with dt = 2.5 s must converge monotonically without oscillating past setpoint.
  const simmerTarget = lab.boilingC - 4;
  const smallWarm = new Stockpot(lab, 0.2);
  smallWarm.add(0.1, 0, simmerTarget - 4);
  const warmStart = smallWarm.temperatureC;
  expect(warmStart).toBeLessThan(simmerTarget);
  smallWarm.advance(2.5, "simmer");
  expect(smallWarm.temperatureC).toBeGreaterThan(warmStart);
  expect(smallWarm.temperatureC).toBeLessThanOrEqual(simmerTarget + 1e-6);

  const smallCool = new Stockpot(lab, 0.2);
  smallCool.add(0.1, 0, simmerTarget + 4);
  smallCool.temperatureC = simmerTarget + 4;
  smallCool.advance(2.5, "simmer");
  expect(smallCool.temperatureC).toBeLessThan(simmerTarget + 4);
  expect(smallCool.temperatureC).toBeGreaterThanOrEqual(simmerTarget - 1e-6);

  // Re-wrapping a scaled KitchenMeasurements with heatLossScale=1 or default must clear potLossScale.
  const fakeBindings = {
    KitchenTwin: class {
      add_burner() { return 0; }
      step_burner() { return new Float64Array(9); }
      free() {}
    },
  } as unknown as Parameters<typeof withRangeBurners>[1];
  const scaled = withRangeBurners(lab, fakeBindings, { heatLossScale: 2 });
  expect(scaled.potLossScale).toBe(2);
  const resetDefault = withRangeBurners(scaled, fakeBindings);
  expect(resetDefault.potLossScale).toBeUndefined();
  const resetUnity = withRangeBurners(scaled, fakeBindings, { heatLossScale: 1 });
  expect(resetUnity.potLossScale).toBeUndefined();
  scaled.disposeRange?.();
  resetDefault.disposeRange?.();
  resetUnity.disposeRange?.();
});
