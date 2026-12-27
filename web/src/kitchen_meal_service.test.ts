import { expect, test } from "bun:test";
import * as lab from "../static/kitchen/thermal/fs_kitchen_engine.js";
import {
  type FloorPoint,
  KitchenMealService,
  mealStations,
  type MealWorker,
  minestroneIngredients,
  type PastaDrainMass,
} from "./kitchen/meal_service";
import { measureKitchenLab, Stockpot } from "./kitchen/meal_thermal";
import { FamilyBowl, familyBowl, familyBowlProfile, hotHoldC, latheSolidM3, roomC } from "./kitchen/family_bowl";
import type { ServingLadleReading } from "./kitchen/serving_ladle";
import { KitchenWalkMap } from "./kitchen/meal_navigation";
import { manifestFromKitchenFiles } from "./kitchen/lie_fleet";

lab.initSync({
  module: await Bun.file(new URL("../static/kitchen/thermal/fs_kitchen_engine_bg.wasm", import.meta.url))
    .arrayBuffer(),
});
const measured = measureKitchenLab(lab);
const assets = "../static/kitchen/assets/commissary_catering_3200.";
const manifest = await Bun.file(new URL(assets + "scene3d.v1.json", import.meta.url)).json();
const metadata = await Bun.file(new URL(assets + "site_metadata.json", import.meta.url)).json();
const room = manifestFromKitchenFiles(metadata, manifest), stations = mealStations(manifest.fixtures);
const walk = new KitchenWalkMap(room.room_width_m, room.room_depth_m, room.static_aabbs, 0.3, 1.74);

test("a cook blocked before docking accrues assigned time while an idle cook accrues only staffed time", () => {
  const batch = new KitchenMealService(stations, measured, "human", "minestrone");
  const blocked: MealWorker = { id: "prep", role: "cook", position: stations.board.approach, atDock: () => false };
  const idle: MealWorker = { ...blocked, id: "line", available: false };
  for (let i = 0; i < 4; i++) batch.advance(0.5, [blocked, idle], "measured");
  expect(batch.assignments.get(blocked.id)?.progress).toBe(0);
  expect(batch.assignments.has(idle.id)).toBe(false);
  expect(batch.history).toHaveLength(0);
  expect(batch.elapsedS).toBe(2);
  expect(batch.humanWorkS).toBe(2);
  expect(batch.humanOnShiftS).toBe(4);
  expect(batch.robotWorkS + batch.robotOnShiftS).toBe(0);
});

test("the staffed meal clock supplies steam only while the combi door seals", () => {
  const batch = new KitchenMealService(stations, measured, "human", "soup-and-broccoli");
  expect(batch.side.pickup("broccoli-stock")).toBe(true);
  expect(batch.side.complete("broccoli-stock")).toBe(true);
  const stepWithSteam = (steamOn: boolean) =>
    batch.advance(1, [], "measured", [], { steamOn, holdingOn: true });
  for (let i = 0; i < 30; i++) stepWithSteam(false);
  expect(batch.side.steamSeconds).toBe(0);
  expect(batch.side.steamHeatJ).toBe(0);
  expect(batch.side.ambientHeatJ).toBeGreaterThan(0);
  for (let i = 0; i < 10; i++) stepWithSteam(true);
  const supplied = batch.side.steamHeatJ;
  expect(batch.side.steamSeconds).toBe(10);
  expect(supplied).toBeGreaterThan(0);
  stepWithSteam(false);
  expect(batch.side.steamHeatJ).toBe(supplied);
});

test("a serving shift opens with weighed hot pans and can count only food physically transferred", () => {
  const batch = new KitchenMealService(stations, measured, "hybrid", "soup-and-broccoli", "pass");
  expect(batch.jobCount).toBe(2);
  expect(batch.history).toEqual([]);
  expect(batch.elapsedS + batch.humanOnShiftS + batch.robotOnShiftS).toBe(0);
  expect(batch.soup.suppliedJ + batch.pasta.suppliedJ + batch.side.passHeatJ).toBe(0);
  expect(batch.soup).toBe(batch.soupHotel);
  expect(batch.pasta).toBe(batch.pastaHotel);
  expect(batch.pastaKettle.contentsKg + batch.soupKettle.contentsKg).toBe(0);
  expect(batch.lots["soup-pan"].kg).toBeCloseTo(batch.soup.contentsKg, 9);
  expect(batch.lots["pasta-pan"].kg).toBeCloseTo(batch.pasta.contentsKg, 9);
  expect(batch.lots["side-pan"].kg).toBeCloseTo(batch.side.panKg, 9);
  const cook: MealWorker = { id: "cook", role: "cook", position: stations.pass.approach };
  for (let i = 0; i < 120; i++) batch.advance(1, [cook], "measured");
  expect(batch.history).toEqual([]);
  expect(batch.dishes).toHaveLength(0);
  for (const c of ["soup", "pasta", "broccoli"] as const) expect(batch.portionsServed(c)).toBe(0);
  for (let i = 0; i < 25; i++) {
    expect(batch.servePortion("soup", i)).toBe(true);
    expect(batch.servePortion("pasta", i)).toBe(true);
  }
  batch.advance(1, [cook], "measured");
  expect(batch.history.map((h) => h.id)).toEqual(["serve"]);
  for (let i = 0; i < 45; i++) batch.advance(1, [cook], "measured");
  expect(batch.finished).toBe(false);
  for (let i = 0; i < 25; i++) expect(batch.servePortion("broccoli", i)).toBe(true);
  batch.advance(1, [cook], "measured");
  expect(batch.history.map((h) => h.id)).toEqual(["serve", "broccoli-serve"]);
  expect(batch.finished).toBe(true);
});

test("swapping a roster body redispatches partial work according to its installed hand", () => {
  const batch = new KitchenMealService(stations, measured, "hybrid");
  const rigid: MealWorker = {
    id: "optimus-01",
    role: "humanoid",
    tool: "palm-support",
    position: stations.cooler.approach,
  };
  const carrier: MealWorker = {
    id: "g1-01",
    role: "humanoid",
    tool: "pinch",
    position: stations.cooler.approach,
  };
  batch.advance(1, [rigid, carrier]);
  expect(batch.assignments.has(rigid.id)).toBe(false);
  expect(batch.assignments.get(carrier.id)?.id).toBe("produce");
  expect(batch.assignments.get(carrier.id)?.progress).toBe(1);
  batch.releaseWorker(carrier.id);
  batch.advance(1, [{ ...rigid, tool: null }, { ...carrier, id: "replacement" }]);
  expect(batch.assignments.has(carrier.id)).toBe(false);
  expect(batch.assignments.get("replacement")?.progress).toBe(2);
  for (let i = 0; i < 2; i++) batch.advance(1, [{ ...carrier, id: "replacement" }]);
  expect(batch.lots.produce.holder).toBe("replacement");
  expect(() => batch.releaseWorker("replacement")).toThrow("Place the carried load");
  expect(batch.assignments.get("replacement")?.phase).toBe("deliver");
});

test("the measured recipe cannot turn elapsed knife work alone into cut produce", () => {
  const batch = new KitchenMealService(stations, measured, "human");
  const cook: MealWorker = {
    id: "prep",
    role: "cook",
    position: stations.board.approach,
    atDock: () => true,
    handReady: () => true,
  };
  batch.assignments.set(cook.id, {
    worker: cook.id,
    id: "knife",
    station: "board",
    phase: "collect",
    progress: 219.9,
  });
  batch.advance(1, [cook], "measured");
  expect(batch.cutting.snapshot().strokes).toBe(0);
  expect(batch.completed.has("knife")).toBe(false);
  expect(batch.history).toHaveLength(0);
  expect(batch.assignments.get(cook.id)?.id).toBe("knife");
});

test("a blocked pickup goes to a free compatible carrier and the ingredient stays on its shelf", () => {
  const batch = new KitchenMealService(stations, measured, "hybrid");
  const robot: MealWorker = {
    id: "optimus-01",
    role: "humanoid",
    tool: "pinch",
    position: stations.board.approach,
  };
  const cook: MealWorker = {
    id: "prep",
    role: "cook",
    position: stations.board.approach,
    handReady: () => false,
  };
  const flatPalm: MealWorker = {
    id: "g1-01",
    role: "humanoid",
    tool: "palm-support",
    position: robot.position,
  };
  const job = { id: "load-veg", worker: robot.id, phase: "collect", station: "board", progress: 1 } as const;
  for (
    const done of [
      "board-setup",
      "water",
      "base",
      "produce",
      "dry",
      "beans",
      "wash",
      "board",
      "knife",
      "soup-water",
    ] as const
  ) batch.completed.add(done);
  batch.lots.produce.at = "board";
  batch.assignments.set(robot.id, job);
  expect(batch.passBlockedPickup(robot.id, "prep table", [robot, flatPalm])).toBe(false);
  batch.lots.produce.holder = robot.id;
  expect(batch.passBlockedPickup(robot.id, "prep table", [robot, cook])).toBe(false);
  batch.lots.produce.holder = null;
  expect(batch.passBlockedPickup(robot.id, "prep table", [robot, cook, flatPalm])).toBe(true);
  batch.advance(0.1, [robot, cook, flatPalm], "measured", ["board"]);
  expect(batch.assignments.has(cook.id)).toBe(false);
  batch.advance(0.1, [robot, cook, flatPalm], "measured");
  expect(batch.assignments.get(cook.id)).toMatchObject({ id: "load-veg", phase: "collect", progress: 0 });
  expect(batch.lots.produce).toMatchObject({ at: "board", holder: null, kg: batch.vegetableLoadKg });
  expect(batch.pickupHandoffs.map((h) => [h.worker, h.job, h.fixture])).toEqual([[
    robot.id,
    "load-veg",
    "prep table",
  ]]);
});

test("only vegetables received through the stockpot mouth add mass to the measured batch", () => {
  const batch = new KitchenMealService(stations, measured, "hybrid");
  const cook: MealWorker = {
    id: "prep",
    role: "cook",
    position: stations.soup.approach,
    atDock: () => true,
    handReady: () => true,
  };
  const total = batch.vegetableLoadKg, tray = batch.lots.produce;
  expect(batch.receiveVegetables(cook.id, total, 0)).toBe(false);
  tray.at = "board";
  tray.holder = cook.id;
  batch.assignments.set(cook.id, {
    worker: cook.id,
    id: "load-veg",
    station: "soup",
    phase: "deliver",
    progress: 7.9,
  });
  expect(batch.receiveVegetables("wrong hand", 0.1, 0)).toBe(false);
  expect(batch.receiveVegetables(cook.id, total + 0.1, 0)).toBe(false);
  expect(batch.receiveVegetables(cook.id, total / 2, 0)).toBe(true);
  expect(batch.receiveVegetables(cook.id, total / 2, 0)).toBe(true);
  expect(batch.soup.foodKg).toBeCloseTo(total / 2, 10);
  expect(batch.receiveVegetables(cook.id, total / 3, 0)).toBe(false);
  batch.advance(1, [cook], "measured");
  expect(batch.completed.has("load-veg")).toBe(false);
  expect(tray.holder).toBe(cook.id);
  expect(batch.soup.waterKg).toBe(0);
  expect(batch.receiveVegetables(cook.id, total, 0)).toBe(true);
  batch.advance(1, [cook], "measured");
  expect(batch.soup.foodKg).toBeCloseTo(total, 10);
  expect(batch.soup.waterKg).toBe(0);
  expect(tray).toMatchObject({ at: "soup", kg: 0, holder: null });
  expect(batch.completed.has("load-veg")).toBe(true);
});

test("spilled vegetables come off the carrier and cannot finish the soup transfer", () => {
  const batch = new KitchenMealService(stations, measured, "human");
  const cook: MealWorker = {
    id: "line",
    role: "cook",
    position: stations.soup.approach,
    atDock: () => true,
    handReady: () => true,
  };
  batch.lots.produce.holder = cook.id;
  batch.assignments.set(cook.id, {
    worker: cook.id,
    id: "load-veg",
    station: "soup",
    phase: "deliver",
    progress: 7.9,
  });
  expect(batch.receiveVegetables(cook.id, batch.vegetableLoadKg - 0.08, 0.08)).toBe(true);
  batch.advance(1, [cook], "measured");
  expect(batch.lots.produce.kg).toBeCloseTo(0, 10);
  expect(batch.soup.foodKg + batch.spilledVegetablesKg).toBeCloseTo(batch.vegetableLoadKg, 10);
  expect(batch.completed.has("load-veg")).toBe(false);
});

test("the pasta pot receives only the weighed macaroni and the staged carrier retains its oil", () => {
  const batch = new KitchenMealService(stations, measured, "human"), dry = batch.dryMacaroniKg;
  const lot = batch.lots["dry-pasta"];
  batch.assignments.set("cook", {
    worker: "cook",
    id: "pasta-in",
    phase: "collect",
    station: "pasta",
    progress: 0,
  });
  expect(batch.receiveMacaroni("cook", dry / 4, 0)).toBe(false);
  lot.at = "pasta";
  expect(batch.receiveMacaroni("other", 0.3, 0)).toBe(false);
  expect(batch.receiveMacaroni("cook", dry / 2, 0.02)).toBe(true);
  expect(batch.receiveMacaroni("cook", dry / 2, 0.02)).toBe(true);
  expect(batch.pasta.foodKg).toBeCloseTo(dry / 2, 10);
  expect(batch.receiveMacaroni("cook", dry, 0.02)).toBe(false);
  expect(batch.receiveMacaroni("cook", dry - 0.02, 0.02)).toBe(true);
  expect(lot.kg).toBeCloseTo(minestroneIngredients.oilKg, 10);
  expect(batch.pasta.foodKg + batch.spilledMacaroniKg).toBeCloseTo(dry, 10);
  const cook: MealWorker = {
    id: "cook",
    role: "cook",
    position: stations.pasta.approach,
    atDock: () => true,
    handReady: () => true,
  };
  for (let i = 0; i < 30; i++) batch.advance(1, [cook], "measured");
  expect(batch.completed.has("pasta-in")).toBe(false);
});

test("the cook can stir the measured macaroni while its water returns to a boil", () => {
  const batch = new KitchenMealService(stations, measured, "human");
  const cook: MealWorker = {
    id: "line",
    role: "cook",
    position: stations.pasta.approach,
    atDock: () => true,
    handReady: () => true,
  };
  batch.lots["dry-pasta"].at = "pasta";
  batch.assignments.set(cook.id, {
    worker: cook.id,
    id: "pasta-in",
    phase: "collect",
    station: "pasta",
    progress: 0,
  });
  batch.pasta.add(0, 4, measured.boilingC);
  expect(batch.receiveMacaroni(cook.id, batch.dryMacaroniKg, 0)).toBe(true);
  expect(batch.pasta.temperatureC).toBeLessThan(measured.boilingC - 0.25);
  for (let i = 0; i < 21; i++) batch.advance(1, [cook], "measured");
  expect(batch.completed.has("pasta-in")).toBe(true);
  expect(batch.pasta.foodKg).toBeCloseTo(batch.dryMacaroniKg, 10);
  expect(batch.completed.has("drain")).toBe(false);
});

test("soup additions weigh the faucet and pantry stock separately and never credit a spill", () => {
  const batch = new KitchenMealService(stations, measured, "human");
  const zero = { waterKg: 0, pasteKg: 0, seasoningKg: 0, beansKg: 0 };
  const dose = { ...zero, waterKg: 1.5, pasteKg: 0.1, seasoningKg: 0.03 }, lost = { ...zero, pasteKg: 0.012 };
  const base = batch.lots.base, startKg = base.kg;
  const job = { id: "broth", worker: "line", phase: "collect", station: "soup", progress: 0 } as const;
  batch.assignments.set("line", job);
  expect(batch.receiveSoupAddition("line", dose, lost)).toBe(false);
  base.at = "soup";
  base.holder = "carrier";
  expect(batch.receiveSoupAddition("line", dose, lost)).toBe(false);
  base.holder = null;
  expect(batch.receiveSoupAddition("another cook", dose, lost)).toBe(false);
  expect(batch.receiveSoupAddition("line", { ...dose, beansKg: 0.1 }, lost)).toBe(false);
  expect(batch.receiveSoupAddition("line", dose, lost)).toBe(true);
  expect(batch.receiveSoupAddition("line", dose, lost)).toBe(true);
  expect(batch.soup.waterKg).toBe(1.5);
  expect(batch.soup.foodKg).toBeCloseTo(0.13, 12);
  expect(base.kg + batch.soup.foodKg + batch.soupSpilled.pasteKg).toBeCloseTo(startKg, 12);
  expect(batch.receiveSoupAddition("line", { ...dose, waterKg: 1 }, lost)).toBe(false);
  expect(batch.receiveSoupAddition("line", { ...dose, seasoningKg: 4 }, lost)).toBe(false);
  batch.assignments.set("line", { ...job, id: "beans-in" });
  batch.lots.beans.at = "soup";
  expect(batch.receiveSoupAddition("line", { ...zero, beansKg: 0.45 }, { ...zero, beansKg: 0.01 })).toBe(
    true,
  );
  expect(batch.soup.waterKg).toBe(1.5);
  expect(batch.soup.foodKg).toBeCloseTo(0.58, 12);
  expect(batch.lots.beans.kg + 0.45 + 0.01).toBeCloseTo(minestroneIngredients.beansDrainedKg, 12);
});

test("the installed G1 palm can operate the kettle filler while a cook covers a missing or busy G1", () => {
  const here = stations.soup.approach;
  const g1: MealWorker = {
    id: "previous-tug",
    archetype: "g1",
    role: "humanoid",
    tool: "palm-support",
    position: here,
  };
  const cook: MealWorker = { id: "line", role: "cook", position: here };
  const renamed: MealWorker = { ...g1, id: "g1-01", archetype: "optimus", tool: "pinch" };
  for (const mode of ["hybrid", "human"] as const) {
    for (const situation of ["available", "occupied", "withdrawing", "absent"] as const) {
      const batch = new KitchenMealService(stations, measured, mode);
      batch.completed.add("board");
      if (situation === "occupied") {
        batch.assignments.set(g1.id, {
          worker: g1.id,
          id: "water",
          station: "pasta",
          phase: "collect",
          progress: 0,
        });
      }
      const crew = situation === "absent"
        ? [renamed, cook]
        : [renamed, { ...g1, available: situation !== "withdrawing" }, cook];
      batch.advance(1 / 30, crew, "measured", ["cooler", "freezer", "pantry", "pasta", "board", "sink"]);
      const operator = mode === "hybrid" && situation === "available" ? g1 : cook;
      expect(batch.assignments.get(operator.id)?.id).toBe("soup-water");
      expect(batch.assignments.has(renamed.id)).toBe(false);
      expect(batch.firstWater.receivedKg).toBe(0);
      expect(batch.completed.has("soup-water")).toBe(false);
    }
  }
});

test("the first half cup reaches the unlit soup kettle before the vegetables and stays separate from broth", () => {
  const batch = new KitchenMealService(stations, measured, "human");
  const cook: MealWorker = {
    id: "line",
    role: "cook",
    position: stations.soup.approach,
    atDock: () => true,
    handReady: () => true,
  };
  const zero = { waterKg: 0, pasteKg: 0, seasoningKg: 0, beansKg: 0 };
  const target = minestroneIngredients.firstWaterKg;
  const dose = { ...zero, waterKg: target };
  batch.assignments.set(cook.id, {
    id: "soup-water",
    worker: cook.id,
    phase: "collect",
    station: "soup",
    progress: 4,
  });
  expect(batch.receiveSoupAddition("other", dose, zero, true)).toBe(false);
  expect(batch.receiveSoupAddition(cook.id, { ...dose, beansKg: 0.01 }, zero, true)).toBe(false);
  expect(batch.receiveSoupAddition(cook.id, dose, { ...zero, waterKg: target / 2 }, true)).toBe(false);
  expect(batch.receiveSoupAddition(cook.id, { ...dose, waterKg: target / 2 }, zero, true)).toBe(true);
  expect(batch.firstWater.complete).toBe(false);
  expect(batch.receiveSoupAddition(cook.id, dose, zero)).toBe(true);
  batch.advance(1, [cook], "measured");
  expect(batch.completed.has("soup-water")).toBe(false);
  expect(batch.soupKettle.suppliedJ).toBe(0);
  expect(batch.soupKettle.waterKg).toBeCloseTo(target, 12);
  expect(batch.soupReceived.waterKg).toBe(0);
  expect(batch.receiveSoupAddition(cook.id, dose, zero, true)).toBe(true);
  batch.advance(1, [cook], "measured");
  expect(batch.completed.has("soup-water")).toBe(true);
  expect(batch.soupKettle.waterKg).toBeCloseTo(target, 12);
});

test("lifting the strainer conserves water and transfers only weighed macaroni and oil to the hotel pan", () => {
  const batch = new KitchenMealService(stations, measured, "human"), dry = batch.dryMacaroniKg;
  const retained = dry * 1.45, wet = dry + retained, oil = minestroneIngredients.oilKg;
  const cook: MealWorker = {
    id: "line",
    role: "cook",
    position: stations.pasta.approach,
    handReady: () => true,
    atDock: () => true,
  };
  batch.macaroniInPotKg = dry;
  batch.lots["dry-pasta"] = { at: "pasta", holder: null, kg: oil };
  batch.pastaKettle.temperatureC = measured.boilingC;
  batch.pastaKettle.add(dry, 4, measured.boilingC);
  batch.completed.add("pasta-in");
  batch.pastaDwellS = 480;
  batch.pastaHotSeconds = 16;
  batch.assignments.set(cook.id, {
    worker: cook.id,
    id: "drain",
    phase: "collect",
    station: "pasta",
    progress: 0,
  });
  batch.advance(0.1, [cook], "measured");
  expect(batch.completed.has("drain")).toBe(false);
  const lifted: PastaDrainMass = {
    sourceWaterKg: 4,
    retainedWaterKg: retained,
    freeWaterInBasketKg: 0.2,
    drainedWaterKg: 4 - retained - 0.2,
    runoffKg: 0.3,
    pastaInPanKg: 0,
    oilInPanKg: 0,
    pastaSpilledKg: 0,
    oilSpilledKg: 0,
    spilledKg: 0,
    basketFoodKg: wet,
    complete: false,
  };
  expect(batch.receivePastaDrain("other", lifted)).toBe(false);
  expect(batch.receivePastaDrain(cook.id, { ...lifted, drainedWaterKg: 4 })).toBe(false);
  expect(batch.pastaKettle.foodKg).toBeCloseTo(dry, 10);
  expect(batch.receivePastaDrain(cook.id, lifted)).toBe(true);
  expect(batch.pastaKettle.foodKg).toBe(0);
  expect(batch.pastaKettle.waterKg).toBeCloseTo(lifted.drainedWaterKg, 9);
  expect(batch.pastaBasket.contentsKg).toBeCloseTo(wet + 0.2, 9);
  const airborne = { ...lifted, freeWaterInBasketKg: 0.1, airborneWaterKg: 0.1 };
  expect(batch.receivePastaDrain(cook.id, airborne)).toBe(true);
  expect(batch.receivePastaDrain(cook.id, airborne)).toBe(true);
  expect(batch.receivePastaDrain(cook.id, lifted)).toBe(false);
  expect(batch.receivePastaDrain(cook.id, { ...airborne, waterSpilledKg: .1 })).toBe(false);
  expect(batch.pastaBasket.contentsKg).toBeCloseTo(wet + .1, 9);
  expect(batch.pastaDrainStream.waterKg).toBeCloseTo(.1, 9);
  expect(batch.pastaKettle.waterKg).toBeCloseTo(lifted.drainedWaterKg, 9);
  expect(batch.spilledDrainHeatJ).toBe(0);
  const poured: PastaDrainMass = {
    ...lifted,
    freeWaterInBasketKg: 0,
    drainedWaterKg: 4 - retained,
    runoffKg: 0.5,
    pastaInPanKg: wet,
    basketFoodKg: 0,
  };
  expect(batch.receivePastaDrain(cook.id, poured)).toBe(true);
  expect(batch.receivePastaDrain(cook.id, poured)).toBe(true);
  expect(batch.pastaDrainStream.waterKg).toBeCloseTo(0, 9);
  expect(batch.pastaBasket.contentsKg).toBeCloseTo(0, 9);
  expect(batch.pastaKettle.waterKg).toBeCloseTo(4 - retained, 9);
  expect(batch.pastaHotel.contentsKg).toBeCloseTo(wet, 9);
  expect(batch.pastaHotel.temperatureC).toBeLessThan(batch.pastaKettle.temperatureC);
  expect(batch.receivePastaDrain(cook.id, lifted)).toBe(false);
  expect(batch.receivePastaDrain(cook.id, { ...poured, complete: true })).toBe(false);
  expect(batch.receivePastaDrain(cook.id, { ...poured, oilInPanKg: oil, complete: true }))
    .toBe(true);
  batch.advance(0.1, [cook], "measured");
  expect(batch.completed.has("drain")).toBe(true);
  expect(batch.pasta).toBe(batch.pastaHotel);
  expect(batch.lots["pasta-pan"].kg).toBeCloseTo(wet + oil, 9);
  expect(batch.pastaHotel.contentsKg + batch.pastaKettle.contentsKg).toBeCloseTo(4 + dry + oil, 9);
});

test("ladled soup retains the measured heel, separates a return from a landing and keeps 25 portions on the pass", () => {
  const batch = new KitchenMealService(stations, measured, "hybrid");
  batch.soupKettle.temperatureC = 90;
  batch.soupKettle.add(1, 3, 90);
  batch.assignments.set("line", {
    worker: "line",
    id: "probe",
    phase: "collect",
    station: "soup",
    progress: 0,
  });
  batch.completed.add("beans-in");
  batch.soupDwellS = 1200;
  const scoop = {
    scoopedKg: 0.2,
    returnedKg: 0,
    depositedKg: 0,
    spilledKg: 0,
    remainingKg: 3.8,
    probeC: 86,
    complete: false,
  };
  expect(batch.receiveSoupLadle("other", scoop)).toBe(false);
  expect(batch.receiveSoupLadle("line", { ...scoop, remainingKg: 3.9 })).toBe(false);
  expect(batch.soupKettle.contentsKg).toBe(4);
  expect(batch.receiveSoupLadle("line", scoop)).toBe(true);
  expect(batch.soupLadle.contentsKg).toBeCloseTo(0.2, 10);
  expect(batch.lots["soup-pan"].kg).toBe(0);
  const tip = { ...scoop, returnedKg: 0.02, depositedKg: 0.18, remainingKg: 3.82 };
  expect(batch.receiveSoupLadle("line", tip)).toBe(true);
  expect(batch.receiveSoupLadle("line", tip)).toBe(true);
  expect(batch.receiveSoupLadle("line", scoop)).toBe(false);
  expect(batch.soupHotel.foodKg).toBeCloseTo(0.045, 10);
  expect(batch.soupLadle.contentsKg).toBeCloseTo(0, 10);
  const full = { ...tip, scoopedKg: 3.96, depositedKg: 3.94, remainingKg: 0.06, complete: true };
  expect(batch.receiveSoupLadle("line", { ...full, probeC: 60 })).toBe(false);
  expect(batch.receiveSoupLadle("line", full)).toBe(true);
  batch.advance(1 / 30, [{
    id: "line",
    role: "cook",
    position: stations.soup.approach,
    atDock: () => true,
    handReady: () => true,
  }], "measured");
  expect(batch.completed.has("probe")).toBe(true);
  expect(batch.soup).toBe(batch.soupHotel);
  expect(batch.soupKettle.contentsKg).toBeCloseTo(0.06, 9);
  expect(batch.soupHotel.temperatureC).toBeLessThan(90);
  batch.lots["soup-pan"].at = "pass";
  for (let i = 0; i < 25; i++) expect(batch.servePortion("soup", i)).toBe(true);
  expect(batch.dishes.reduce((kg, d) => kg + d.soupKg, 0)).toBeCloseTo(3.94, 9);
  expect(batch.soupKettle.contentsKg).toBeCloseTo(0.06, 9);
});

test("spilled soup carries sensible heat out of the ladle exactly once", () => {
  const batch = new KitchenMealService(stations, measured, "human");
  batch.soupKettle.temperatureC = 90;
  batch.soupKettle.add(1, 3, 90);
  batch.completed.add("beans-in");
  batch.assignments.set("cook", {
    worker: "cook",
    id: "probe",
    phase: "collect",
    station: "soup",
    progress: 0,
  });
  const scoop = {
    scoopedKg: 0.2,
    returnedKg: 0,
    depositedKg: 0,
    spilledKg: 0,
    remainingKg: 3.8,
    probeC: 86,
    complete: false,
  };
  expect(batch.receiveSoupLadle("cook", scoop)).toBe(true);
  const hotC = batch.soupLadle.temperatureC;
  expect(hotC).toBeLessThan(90);
  const spill = { ...scoop, spilledKg: 0.05 };
  expect(batch.receiveSoupLadle("cook", spill)).toBe(true);
  expect(batch.receiveSoupLadle("cook", spill)).toBe(true);
  expect(batch.spilledSoupHeatJ).toBeCloseTo((0.0125 * 3600 + 0.0375 * 4184) * hotC, 8);
  expect(batch.soupLadle.contentsKg).toBeCloseTo(0.15, 12);
  expect(batch.soupHotel.contentsKg).toBe(0);
  expect(batch.receiveSoupLadle("cook", { ...spill, depositedKg: 0.15, complete: true })).toBe(false);
});

test("a two-handle kettle pour transports its heat through the air without warming the unused ladle", () => {
  const b = new KitchenMealService(stations, measured, "human");
  b.completed.add("beans-in");
  b.assignments.set("cook", { worker: "cook", id: "probe", station: "soup", phase: "collect", progress: 0 });
  b.soupKettle.temperatureC = 93;
  b.soupKettle.add(1, 3, 93);
  const note = {
    scoopedKg: 1,
    returnedKg: 0,
    depositedKg: 0,
    spilledKg: 0,
    remainingKg: 3,
    probeC: 92,
    complete: false,
    tippedKg: 1,
    tippedDepositedKg: 0,
    tippedSpilledKg: 0,
    tippedAirborneKg: 1,
  };
  expect(b.receiveSoupLadle("cook", { ...note, tippedAirborneKg: 0 })).toBe(false);
  expect(b.receiveSoupLadle("cook", note)).toBe(true);
  expect(b.soupInFlight.temperatureC).toBeCloseTo(93, 10);
  expect(b.soupLadle.temperatureC).toBe(22);
  const landed = {
    ...note,
    depositedKg: 0.9,
    spilledKg: 0.1,
    tippedDepositedKg: 0.9,
    tippedSpilledKg: 0.1,
    tippedAirborneKg: 0,
  };
  expect(b.receiveSoupLadle("cook", { ...landed, tippedDepositedKg: 1.1 })).toBe(false);
  expect(b.receiveSoupLadle("cook", landed)).toBe(true);
  expect(b.receiveSoupLadle("cook", landed)).toBe(true);
  expect(b.soupHotel.foodKg).toBeCloseTo(0.225, 10);
  expect(b.soupKettle.contentsKg + b.soupHotel.contentsKg + b.soupInFlight.contentsKg + 0.1).toBeCloseTo(
    4,
    10,
  );
  expect(b.spilledSoupHeatJ).toBeCloseTo(0.1 * (0.25 * 3600 + 0.75 * 4184) * 93, 7);
  expect(b.soupLadle.contentsKg).toBe(0);
});

test("FrankenSim supplies equipment physics, carrot fracture and pressure-dependent boiling", () => {
  const highAltitude = measureKitchenLab(lab, 83400);
  expect(highAltitude.boilingC).toBeLessThan(measured.boilingC - 3);
  expect(measured.gasEfficiency).toBeGreaterThan(0.1);
  expect(measured.carrotForceN).toBeGreaterThan(1);
  expect(measured.carrotFractureJ).toBeGreaterThan(0);
  expect(measured.carrotPieces).toBe(8);
  expect(measured.cutReceipt).toBe("59e47d4ffe2a0bf5"); // FrankenSim exposes the first eight digest bytes.
  const pot = new Stockpot(measured, 2);
  pot.add(0, 2, 20);
  for (let i = 0; i < 800; i++) pot.advance(1, "off");
  expect(pot.temperatureC).toBeLessThan(23);
  for (let i = 0; i < 1200; i++) pot.advance(1, "boil");
  expect(pot.temperatureC).toBeCloseTo(measured.boilingC, 3);
  expect(pot.evaporatedKg).toBeGreaterThan(0);
  expect(pot.waterKg + pot.evaporatedKg).toBeCloseTo(2, 9);
}, 30000);

test("an immobilized crew cannot acquire food or start a burner from across the room", () => {
  const batch = new KitchenMealService(stations, measured, "hybrid");
  const crew: MealWorker[] = [{ id: "chef", role: "cook", position: [7, 5] }, {
    id: "dog",
    role: "arm-dog",
    position: [7, 6],
  }];
  for (let i = 0; i < 10000; i++) batch.advance(1, crew);
  expect(batch.completed.size).toBe(0);
  expect(batch.lots.produce.at).toBe("cooler");
  expect(batch.lots.produce.holder).toBeNull();
  expect(batch.soup.suppliedJ + batch.pasta.suppliedJ).toBe(0);
});

test("each accepted pour transfers one guest's share once, into five-guest bowls", () => {
  const batch = new KitchenMealService(stations, measured, "hybrid");
  batch.soup.add(1, 7, 94);
  batch.pasta.add(1, 1, 94);
  expect(batch.servePortion("soup", 0)).toBe(false);
  batch.lots["soup-pan"].at = "pass";
  batch.lots["pasta-pan"].at = "pass";
  const start = [batch.soup.contentsKg, batch.pasta.contentsKg];
  expect(batch.servePortion("pasta", 1)).toBe(false);
  expect(batch.servePortion("pasta", -1)).toBe(false);
  expect(batch.servePortion("soup", 0)).toBe(true);
  expect(batch.dishes[0]!.soupKg).toBeCloseTo(start[0]! / 25, 10);
  expect(batch.dishes[0]!.pastaKg).toBe(0);
  expect(batch.servePortion("soup", 0)).toBe(false);
  for (const part of ["soup", "pasta"] as const) {
    for (let i = batch.portionsServed(part); i < 25; i++) expect(batch.servePortion(part, i)).toBe(true);
    expect(batch.servePortion(part, 25)).toBe(false);
    expect(batch[part].contentsKg).toBe(0);
  }
  expect(batch.dishes).toHaveLength(5);
  for (const dish of batch.dishes) {
    expect(dish.soupKg).toBeCloseTo(start[0]! / 5, 10);
    expect(dish.pastaKg).toBeCloseTo(start[1]! / 5, 10);
  }
});

test("a moving soup portion carries its measured solids, water and heat until it lands in the assigned bowl", () => {
  const batch = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  batch.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  const initialKg = batch.soup.contentsKg, initialFoodKg = batch.soup.foodKg, initialWaterKg = batch.soup.waterKg;
  const target = batch.servingTargetKg("soup", 0), temperature = batch.soup.temperatureC;
  const reading: ServingLadleReading = {
    component: "soup", ordinal: 0, withdrawnKg: target, returnedKg: 0, heldKg: target, airborneKg: 0,
    landedKg: 0, spilledKg: 0, settledKgByBowl: [0, 0, 0, 0, 0],
  };
  expect(batch.receiveServingLadle("line", reading)).toBe(true);
  expect(batch.servingLadle.contentsKg).toBeCloseTo(target, 12);
  expect(batch.servingLadle.temperatureC).toBeCloseTo(temperature, 10);
  expect(batch.portionsServed("soup")).toBe(0);
  expect(batch.servePortion("soup", 0)).toBe(false);
  reading.heldKg = 0;
  reading.airborneKg = target;
  expect(batch.receiveServingLadle("line", reading)).toBe(true);
  expect(batch.servingLadle.contentsKg).toBe(0);
  expect(batch.servingStream.contentsKg).toBeCloseTo(target, 12);
  expect(batch.familySoup[0]!.contentsKg).toBe(0);
  reading.airborneKg = 0;
  reading.landedKg = target;
  reading.settledKgByBowl = [target, 0, 0, 0, 0];
  expect(batch.receiveServingLadle("line", reading)).toBe(true);
  expect(batch.receiveServingLadle("line", reading)).toBe(true);
  expect(batch.portionsServed("soup")).toBe(1);
  // The portion is credited on the holding pan's control point: the food left the hotel at the pan's temperature.
  expect(temperature).toBeGreaterThanOrEqual(hotHoldC);
  expect(batch.familySoup[0]!.temperatureC).toBeCloseTo(temperature, 10);
  // The room-temperature porcelain takes its share of that heat, so the dish reports a lower landing temperature.
  const dish = batch.familyBowls[0]!, food = batch.familySoup[0]!;
  const foodJK = food.foodKg * 3600 + food.waterKg * 4184;
  const landedC = (dish.wallJK * roomC + foodJK * temperature) / (dish.wallJK + foodJK);
  expect(dish.temperatureC).toBeCloseTo(landedC, 10);
  expect(landedC).toBeLessThan(hotHoldC);
  expect(batch.portionTemperatures).toHaveLength(1);
  const [record] = batch.portionTemperatures;
  expect([record!.component, record!.ordinal, record!.bowl]).toEqual(["soup", 0, 0]);
  expect(record!.drawnC).toBeCloseTo(temperature, 10);
  expect(record!.landingC).toBeCloseTo(landedC, 10);
  expect(record!.afterDelayC).toBeLessThan(record!.landingC);
  expect(record!.afterDelayC).toBeGreaterThan(roomC);
  expect(batch.portionsLandedBelow()).toBe(1);
  expect(batch.soup.foodKg + batch.familySoup[0]!.foodKg).toBeCloseTo(initialFoodKg, 12);
  expect(batch.soup.waterKg + batch.familySoup[0]!.waterKg).toBeCloseTo(initialWaterKg, 12);
  expect(batch.soup.contentsKg + batch.familySoup[0]!.contentsKg).toBeCloseTo(initialKg, 12);
});

test("the family bowl is the rendered porcelain dish, and a landing conserves its heat with the food's", () => {
  const spec = familyBowl();
  expect(spec.ceramicKg).toBeCloseTo(latheSolidM3(familyBowlProfile) * 2300, 12);
  expect(spec.ceramicKg).toBeGreaterThan(0.7);
  expect(spec.ceramicKg).toBeLessThan(0.8);
  expect(spec.startC).toBe(roomC);
  expect(() => familyBowl(Number.NaN)).toThrow();
  const dish = new FamilyBowl(spec);
  expect(dish.wallJK).toBeCloseTo(spec.ceramicKg * 1085, 12);
  // An empty dish waits at its declared temperature (room air, or a warmer's).
  const warm = new FamilyBowl(familyBowl(70));
  warm.advance(600);
  expect(warm.temperatureC).toBe(70);
  const before = dish.wallJK * dish.temperatureC;
  const food = 0.05, water = 0.17, foodC = 65;
  const landed = dish.receive(food, water, foodC);
  expect(dish.heatCapacityJK * landed).toBeCloseTo(before + (food * 3600 + water * 4184) * foodC, 9);
  // The moved food's heat is the Stockpot's own: the same specific heats.
  const pot = new Stockpot(measured, 0);
  pot.add(food, water, foodC);
  expect(pot.transferMixedKg(null, food + water)).toBeCloseTo((food * 3600 + water * 4184) * foodC, 9);
  // Served, it cools toward the room; the delayed reading is that cooling with no more food.
  expect(dish.after(0)).toBe(landed);
  const projected = dish.after(dish.spec.delayS);
  expect(projected).toBeLessThan(landed);
  expect(projected).toBeGreaterThan(roomC);
  for (let s = 0; s < dish.spec.delayS; s++) dish.advance(1);
  expect(dish.temperatureC).toBeCloseTo(projected, 9);
  expect(() => dish.receive(-1, 0, 60)).toThrow();
});

function serveFromThePass(batch: KitchenMealService) {
  const line: MealWorker = { id: "line", role: "cook", position: stations.pass.approach };
  for (let t = 0; t < 600 && !batch.finished; t++) batch.advance(1, [line]);
  return batch;
}

test("a cold family bowl reports each sub-60 °C landing while the hot pans still serve all 25 guests", () => {
  const batch = serveFromThePass(new KitchenMealService(stations, measured, "human", "minestrone", "pass"));
  expect(batch.finished).toBe(true);
  const temps = batch.portionTemperatures;
  expect(temps).toHaveLength(50);
  expect(temps.filter((p) => p.component === "soup").map((p) => p.ordinal)).toEqual([...Array(25).keys()]);
  expect(temps.every((p) => p.drawnC >= hotHoldC)).toBe(true);
  const first = temps.find((p) => p.component === "soup" && p.ordinal === 0)!;
  expect(first.landingC).toBeLessThan(hotHoldC);
  expect(first.landingC).toBeGreaterThan(roomC);
  expect(temps.every((p) => p.afterDelayC < p.landingC && p.landingC < p.drawnC)).toBe(true);
  const cold = temps.filter((p) => p.landingC < hotHoldC).length;
  expect(batch.portionsLandedBelow()).toBe(cold);
  expect(cold).toBeGreaterThan(0);
  console.info(JSON.stringify({ bowl: "room temperature", landedBelow60C: cold,
    firstSoupLandingC: first.landingC, coldestLandingC: Math.min(...temps.map((p) => p.landingC)) }));
});

test("bowls declared pre-warmed to 70 °C land every portion at or above 60 °C", () => {
  const batch = serveFromThePass(
    new KitchenMealService(stations, measured, "human", "minestrone", "pass", familyBowl(70)));
  expect(batch.finished).toBe(true);
  expect(batch.portionTemperatures).toHaveLength(50);
  expect(batch.portionsLandedBelow()).toBe(0);
  expect(Math.min(...batch.portionTemperatures.map((p) => p.landingC))).toBeGreaterThanOrEqual(hotHoldC);
});

test("a cold bowl neither stalls measured pasta service nor hides its landing temperature", () => {
  const batch = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  batch.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  const request = batch.pastaScoopKg(0), hotC = batch.pasta.temperatureC;
  expect(request).toBeGreaterThan(0);
  expect(hotC).toBeGreaterThanOrEqual(hotHoldC);
  const scoop = { ordinal: 0, withdrawnKg: request, heldKg: request, airborneKg: 0, spilledKg: 0,
    settledKgByBowl: [0, 0, 0, 0, 0] };
  expect(batch.receiveServingPasta("line", scoop)).toBe(true);
  expect(batch.receiveServingPasta("line", { ...scoop, heldKg: 0, settledKgByBowl: [request, 0, 0, 0, 0] })).toBe(true);
  expect(batch.portionsServed("pasta")).toBe(1);
  expect(batch.pastaScoopKg(1)).toBeGreaterThan(0);
  const [record] = batch.portionTemperatures;
  expect(record!.component).toBe("pasta");
  expect(record!.drawnC).toBeCloseTo(hotC, 10);
  expect(record!.landingC).toBeLessThan(hotHoldC);
  expect(batch.familyPasta[0]!.temperatureC).toBeCloseTo(hotC, 10);
});

/** Let a measured hotel cool, off its shelf, until it has lost `dropC`. */
function coolHotel(pan: Stockpot, dropC: number) {
  const startC = pan.temperatureC;
  for (let i = 0; i < 2400 && pan.temperatureC > startC - dropC; i++) pan.advance(0.25, "off");
  expect(pan.temperatureC).toBeLessThanOrEqual(startC - dropC);
  expect(pan.temperatureC).toBeGreaterThan(hotHoldC);
}

test("each measured pasta share records its own hotel temperature, not the bowl's mixed food", () => {
  // CobaltOriole's case: a 65 °C share, the hotel cooled to about 62 °C, then the next share into the same bowl.
  const batch = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  batch.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  let withdrawn = 0;
  const draws: number[] = [];
  for (const ordinal of [0, 1]) {
    if (ordinal === 1) coolHotel(batch.pasta, 3);
    const request = batch.pastaScoopKg(ordinal);
    draws.push(batch.pasta.temperatureC);
    expect(request).toBeGreaterThan(0);
    const scoop = { ordinal, withdrawnKg: withdrawn + request, heldKg: request, airborneKg: 0, spilledKg: 0,
      settledKgByBowl: [withdrawn, 0, 0, 0, 0] };
    expect(batch.receiveServingPasta("line", scoop)).toBe(true);
    withdrawn += request;
    const dish = batch.familyBowls[0]!, before = dish.temperatureC;
    expect(batch.receiveServingPasta("line", { ...scoop, heldKg: 0, settledKgByBowl: [withdrawn, 0, 0, 0, 0] }))
      .toBe(true);
    expect(batch.portionsServed("pasta")).toBe(ordinal + 1);
    const record = batch.portionTemperatures.at(-1)!;
    expect([record.component, record.ordinal, record.bowl]).toEqual(["pasta", ordinal, 0]);
    expect(record.drawnC).toBeCloseTo(draws[ordinal]!, 9);
    // The dish values stay the porcelain's: the landing mixes with the dish's own heat, then cools for the delay.
    expect(record.landingC).toBe(dish.temperatureC);
    expect(record.landingC).not.toBe(before);
    expect(record.afterDelayC).toBeCloseTo(dish.after(dish.spec.delayS), 12);
  }
  expect(draws[0]! - draws[1]!).toBeGreaterThanOrEqual(3);
  // The bowl's elbows mix both shares: the second share's draw is not that mixture.
  const bowlFoodC = batch.familyPasta[0]!.temperatureC;
  expect(bowlFoodC).toBeGreaterThan(draws[1]! + 1);
  expect(bowlFoodC).toBeLessThan(draws[0]!);
  console.info(JSON.stringify({ pasta: "two shares, one bowl", drawsC: draws, bowlFoodC,
    recorded: batch.portionTemperatures.map((p) => [p.ordinal, p.drawnC, p.landingC, p.afterDelayC]) }));
});

test("each measured soup share records its own hotel temperature, not the bowl's mixed soup", () => {
  const batch = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  batch.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  const target = batch.servingTargetKg("soup", 0), draws: number[] = [];
  for (const ordinal of [0, 1]) {
    if (ordinal === 1) coolHotel(batch.soup, 3);
    draws.push(batch.soup.temperatureC);
    const reading: ServingLadleReading = {
      component: "soup", ordinal, withdrawnKg: (ordinal + 1) * target, returnedKg: 0, heldKg: target, airborneKg: 0,
      landedKg: ordinal * target, spilledKg: 0, settledKgByBowl: [ordinal * target, 0, 0, 0, 0],
    };
    expect(batch.receiveServingLadle("line", reading)).toBe(true);
    expect(batch.receiveServingLadle("line", { ...reading, heldKg: 0, landedKg: (ordinal + 1) * target,
      settledKgByBowl: [(ordinal + 1) * target, 0, 0, 0, 0] })).toBe(true);
    expect(batch.portionsServed("soup")).toBe(ordinal + 1);
    const record = batch.portionTemperatures.at(-1)!;
    expect([record.component, record.ordinal, record.bowl]).toEqual(["soup", ordinal, 0]);
    expect(record.drawnC).toBeCloseTo(draws[ordinal]!, 9);
    expect(record.landingC).toBe(batch.familyBowls[0]!.temperatureC);
  }
  expect(batch.familySoup[0]!.temperatureC).toBeGreaterThan(draws[1]! + 1);
});

test("a share drawn in two scoops records the heat-weighted temperature both left the hotel at", () => {
  const batch = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  batch.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  const request = batch.pastaScoopKg(0), firstC = batch.pasta.temperatureC;
  const scoop = { ordinal: 0, withdrawnKg: request / 2, heldKg: request / 2, airborneKg: 0, spilledKg: 0,
    settledKgByBowl: [0, 0, 0, 0, 0] };
  expect(batch.receiveServingPasta("line", scoop)).toBe(true);
  coolHotel(batch.pasta, 2);
  const secondC = batch.pasta.temperatureC;
  expect(batch.receiveServingPasta("line", { ...scoop, withdrawnKg: request, heldKg: request })).toBe(true);
  // The ladle mixes the two scoops as a Stockpot does: the record must agree with that mixture.
  const mixedC = batch.pastaInLadle.temperatureC;
  expect(mixedC).toBeLessThan(firstC);
  expect(mixedC).toBeGreaterThan(secondC);
  expect(batch.receiveServingPasta("line", { ...scoop, withdrawnKg: request, heldKg: 0,
    settledKgByBowl: [request, 0, 0, 0, 0] })).toBe(true);
  expect(batch.portionsServed("pasta")).toBe(1);
  expect(batch.portionTemperatures[0]!.drawnC).toBeCloseTo(mixedC, 9);
});

test("spills, returns and the neighbouring family's bowl cannot serve the assigned guest", () => {
  const batch = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  batch.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  const temperature = batch.soup.temperatureC, foodRatio = batch.soup.foodKg / batch.soup.contentsKg;
  const initialKg = batch.soup.contentsKg, target = batch.servingTargetKg("soup", 0);
  const reading: ServingLadleReading = {
    component: "soup", ordinal: 0, withdrawnKg: target, returnedKg: 0, heldKg: target, airborneKg: 0,
    landedKg: 0, spilledKg: 0, settledKgByBowl: [0, 0, 0, 0, 0],
  };
  expect(batch.receiveServingLadle("other", reading)).toBe(false);
  expect(batch.receiveServingLadle("line", { ...reading, heldKg: NaN })).toBe(false);
  expect(batch.receiveServingLadle("line", { ...reading, withdrawnKg: initialKg + 1, heldKg: initialKg + 1 })).toBe(false);
  batch.soup.temperatureC = 42;
  expect(batch.receiveServingLadle("line", reading)).toBe(false);
  batch.soup.temperatureC = temperature;
  expect(batch.soup.contentsKg).toBe(initialKg);
  expect(batch.receiveServingLadle("line", reading)).toBe(true);
  const back = target / 4, spill = target / 4, other = target - back - spill;
  const settled = { ...reading, heldKg: 0, returnedKg: back, spilledKg: spill, landedKg: other,
    settledKgByBowl: [0, other, 0, 0, 0] };
  expect(batch.receiveServingLadle("line", { ...settled, settledKgByBowl: [target, 0, 0, 0, 0] })).toBe(false);
  expect(batch.receiveServingLadle("line", settled)).toBe(true);
  expect(batch.receiveServingLadle("line", reading)).toBe(false);
  expect(batch.familySoup[1]!.contentsKg).toBeCloseTo(other, 12);
  expect(batch.familySoup[0]!.contentsKg).toBe(0);
  expect(batch.soup.contentsKg + spill + other).toBeCloseTo(initialKg, 12);
  expect(batch.servingSpilledHeatJ).toBeCloseTo(spill * (3600 * foodRatio + 4184 * (1 - foodRatio)) * temperature, 6);
  expect(batch.portionsServed("soup")).toBe(0);
});

test("moving between prepared and measured service preserves the original soup share and all earlier bowl contents", () => {
  const batch = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  const share = batch.soup.contentsKg / 25;
  for (let i = 0; i < 24; i++) expect(batch.servePortion("soup", i)).toBe(true);
  expect(batch.servingTargetKg("soup", 24)).toBeCloseTo(share, 12);
  const prior = batch.dishes.map(d => d.soupKg);
  expect(prior[4]).toBeCloseTo(4 * share, 12);
  batch.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  const amount = batch.soup.contentsKg;
  const reading: ServingLadleReading = { component: "soup", ordinal: 24, withdrawnKg: amount, returnedKg: 0,
    landedKg: 0, spilledKg: 0, heldKg: amount, airborneKg: 0, settledKgByBowl: [0, 0, 0, 0, 0] };
  expect(batch.receiveServingLadle("line", reading)).toBe(true);
  expect(batch.portionsServed("soup")).toBe(24);
  expect(batch.receiveServingLadle("line", { ...reading, heldKg: 0, landedKg: amount, settledKgByBowl: [0, 0, 0, 0, amount] })).toBe(true);
  expect(batch.portionsServed("soup")).toBe(25);
  expect(batch.dishes.slice(0, 4).map(d => d.soupKg)).toEqual(prior.slice(0, 4));
  expect(batch.dishes[4]!.soupKg).toBeCloseTo(5 * share, 12);
  expect(batch.soup.contentsKg).toBe(0);
});

test("a filled hotel cools on its unpowered receiving surface and its own temperature admits the carry to hot holding", () => {
  for (const component of ["pasta", "soup"] as const) {
    const b = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
    const other = component === "pasta" ? "soup" : "pasta";
    b.lots["pasta-pan"].at = "pasta";
    b.lots["soup-pan"].at = "soup";
    b[component].temperatureC = 64;
    b[other].temperatureC = 25;
    for (let i = 0; i < 30; i++) b.advance(1, [], "measured");
    for (const vessel of [b.pastaHotel, b.soupHotel]) {
      expect(vessel.burner().gasJ).toBe(0);
      expect(vessel.suppliedJ).toBe(0);
    }
    expect(b[component].temperatureC).toBeLessThan(64);
    expect(b[component].temperatureC).toBeGreaterThan(60);
    b.completed.delete(`${component}-pass`);
    if (component === "pasta") b.completed.delete("probe");
    const cook: MealWorker = { id: "cook", role: "cook", position: stations[component].approach, atDock: () => false };
    const hotC = b[component].temperatureC;
    b[component].temperatureC = 59;
    b.advance(1, [cook], "measured");
    expect(b.assignments.get(cook.id)).toBeUndefined();
    b[component].temperatureC = hotC;
    b.advance(1, [cook], "measured");
    expect(b.assignments.get(cook.id)?.id).toBe(`${component}-pass`);
    const hotel = b.lots[`${component}-pan`];
    hotel.at = "pass";
    hotel.holder = cook.id;
    b.advance(1, [], "measured");
    expect(b[component].passHeatJ).toBe(0);
    hotel.holder = null;
    b.advance(1, [], "measured");
    expect(b[component].passHeatJ).toBeGreaterThan(0);
    expect(b[component].burner().gasJ).toBe(0);
  }
});

test("a nearby free carrier takes the drained hotel while the cook stays on the line", () => {
  for (const available of [true, false]) {
    const b = new KitchenMealService(stations, measured, "hybrid", "minestrone", "pass");
    b.lots["pasta-pan"].at = "pasta";
    b.completed.delete("pasta-pass");
    b.completed.delete("probe");
    b.history.push({ id: "drain", worker: "line", atS: 0 });
    const [x, y] = stations.pasta.approach;
    const cook: MealWorker = { id: "line", role: "cook", position: [x, y], atDock: () => false };
    const carrier: MealWorker = { id: "optimus-01", archetype: "optimus", role: "humanoid",
      tool: "pinch", position: [x + 1.2, y], available, atDock: () => false };
    b.advance(1, [cook, carrier], "measured");
    expect(b.assignments.get(available ? carrier.id : cook.id)?.id).toBe("pasta-pass");
  }
});

test("a cook clearing a loaded carrier can yield new work to a free cook and remains a fallback", () => {
  for (const [nearClearing, farAvailable, farClearing, expected] of [
    [true, true, false, "far"],
    [true, false, false, "near"],
    [true, true, true, "near"],
    [false, true, false, "near"],
  ] as const) {
    const batch = new KitchenMealService(stations, measured, "hybrid", "minestrone", "pass");
    const [x, y] = stations.pass.approach;
    const crew: MealWorker[] = [
      { id: "near", role: "cook", position: [x, y], clearingLoadedCarrier: nearClearing },
      { id: "far", role: "cook", position: [x + 5, y + 5], clearingLoadedCarrier: farClearing, available: farAvailable },
      { id: "optimus", role: "humanoid", archetype: "optimus", tool: "pinch", position: [x, y] },
    ];
    batch.advance(1 / 30, crew, "measured");
    expect([...batch.assignments.values()].map(a => [a.id, a.worker])).toEqual([["serve", expected]]);
    expect(batch.portionsServed("soup")).toBe(0);
  }
});

test("only a ready carrier with its own measured support can leave the hot pasta on the pass", () => {
  const batch = new KitchenMealService(stations, measured, "hybrid", "minestrone", "pass");
  const pan = batch.lots["pasta-pan"];
  const carrier: MealWorker = { id: "optimus-01", role: "humanoid", archetype: "optimus",
    position: stations.pass.approach, atDock: () => true, handReady: () => true };
  batch.completed.delete("pasta-pass");
  batch.assignments.set(carrier.id, { id: "pasta-pass", worker: carrier.id, station: "pass", phase: "deliver", progress: 0 });
  pan.at = "pasta";
  pan.holder = carrier.id;
  for (const worker of [carrier, { ...carrier, supportedDelivery: "soup-pass" as const },
    { ...carrier, supportedDelivery: "pasta-pass" as const, atDock: undefined },
    { ...carrier, supportedDelivery: "pasta-pass" as const, handReady: undefined },
    { ...carrier, supportedDelivery: "pasta-pass" as const, handReady: () => false },
    { ...carrier, supportedDelivery: "pasta-pass" as const, atDock: () => false }]) {
    for (let i = 0; i < 5 * 30; i++) batch.advance(1 / 30, [worker], "measured");
    expect(pan.holder).toBe(carrier.id);
    expect(batch.completed.has("pasta-pass")).toBe(false);
  }
  carrier.supportedDelivery = "pasta-pass";
  batch.advance(1 / 30, [carrier], "recipe");
  expect(pan.holder).toBe(carrier.id);
  batch.advance(1 / 30, [carrier], "measured");
  expect(pan.holder).toBeNull();
  expect(batch.lots["pasta-pan"].at).toBe("pass");
  expect(batch.completed.has("pasta-pass")).toBe(true);
});

test("a lifted hotel receives no stove power on the pass and chilled steel cannot hold up work on hot pasta", () => {
  const b = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  const worker: MealWorker = { id: "line", role: "cook", position: stations.pass.approach, atDock: () => true, handReady: () => true };
  b.advance(1, [worker], "measured");
  const firstJ = b.soup.suppliedJ, firstC = b.soup.temperatureC;
  b.soupHeldAtPass = true;
  for (let i = 0; i < 10; i++) b.advance(1, [worker], "measured");
  expect(b.soup.suppliedJ).toBe(firstJ);
  expect(b.soup.temperatureC).toBeLessThan(firstC);
  for (let i = 0; i < 25; i++) expect(b.servePortion("soup", i)).toBe(true);
  b.soup.temperatureC = 31;
  b.advance(1, [worker], "measured");
  expect(b.assignments.get(worker.id)!.progress).toBeGreaterThan(0);
  b.pasta.temperatureC = 42;
  b.advance(1, [worker], "measured");
  expect(b.assignments.get(worker.id)!.progress).toBe(0);
});

test("only a measured, supported produce delivery releases the tray as soon as it lands", () => {
  for (const hz of [30, 32]) {
    const batch = new KitchenMealService(stations, measured, "hybrid", "minestrone");
    const robot: MealWorker = {
      id: "optimus-01", role: "humanoid", archetype: "optimus", position: stations.cooler.approach,
      atDock: () => true, handReady: () => true, supportedDelivery: "produce",
    };
    const lot = batch.lots.produce;
    // Even a matching stale delivery reading cannot abbreviate the pickup.
    for (let i = 0; i < 3; i++) batch.advance(1, [robot], "measured");
    expect(batch.assignments.get(robot.id)).toMatchObject({ id: "produce", phase: "collect", progress: 3 });
    expect(lot.holder).toBeNull();
    batch.advance(1, [robot], "measured");
    expect(lot.holder).toBe(robot.id);
    robot.position = stations.sink.approach;
    for (const worker of [
      { ...robot, supportedDelivery: undefined },
      { ...robot, supportedDelivery: "pasta-pass" as const },
      { ...robot, handReady: undefined },
      { ...robot, handReady: () => false },
      { ...robot, atDock: undefined },
      { ...robot, atDock: () => false },
    ]) {
      // Outwait the entire recipe dwell. The clock alone must never
      // detach a measured load from the hand of its carrier.
      for (let i = 0; i < 5 * hz; i++) batch.advance(1 / hz, [worker], "measured");
      expect(lot.holder).toBe(robot.id);
      expect(batch.completed.has("produce")).toBe(false);
    }
    batch.advance(1 / hz, [robot], "recipe");
    expect(lot.holder).toBe(robot.id);
    expect(batch.assignments.get(robot.id)?.progress).toBeCloseTo(1 / hz, 10);
    batch.advance(1 / hz, [robot], "measured");
    expect(lot).toMatchObject({ at: "sink", holder: null });
    expect(batch.history.filter(x => x.id === "produce")).toEqual([
      { id: "produce", worker: robot.id, atS: batch.elapsedS },
    ]);
    expect(batch.completed.has("wash")).toBe(false);
  }
});

test("a worker at the cold-store dock has to secure the handle before taking custody", () => {
  const batch = new KitchenMealService(stations, measured, "hybrid");
  let secured = false;
  const worker: MealWorker = {
    id: "optimus-01",
    role: "humanoid",
    position: stations.cooler.approach,
    atDock: () => true,
    handReady: () => secured,
  };
  for (let i = 0; i < 60; i++) batch.advance(1, [worker]);
  expect(batch.lots.produce.holder).toBeNull();
  expect(batch.assignments.get(worker.id)?.progress).toBe(0);
  secured = true;
  for (let i = 0; i < 4; i++) batch.advance(1, [worker]);
  expect(batch.lots.produce.holder).toBe(worker.id);
  secured = false;
  for (let i = 0; i < 60; i++) batch.advance(1, [worker]);
  expect(batch.assignments.get(worker.id)?.phase).toBe("deliver");
  expect(batch.lots.produce.holder).toBe(worker.id);
  expect(batch.completed.has("produce")).toBe(false);
});

for (const mode of ["human", "hybrid"] as const) {
  for (const menu of ["minestrone", "soup-and-broccoli"] as const) {
    test(`25-portion ${menu} dispatches through the real commissary and conserves its batch in ${mode} mode`, () => {
      const batch = new KitchenMealService(stations, measured, mode, menu);
      const crew: MealWorker[] = [
        { id: "chef-prep", role: "cook", position: [7.4, 12.8] },
        { id: "chef-line", role: "cook", position: [13.5, 7.7] },
        { id: "optimus", role: "humanoid", position: [7.3, 4.2] },
        { id: "dog", role: "arm-dog", position: [7.5, 6.5] },
      ];
      const active = new Map<string, { station: string; path: FloorPoint[] }>();
      for (let t = 0; t < 14000 && !batch.finished; t++) {
        batch.advance(1, crew);
        for (const w of crew) {
          const assignment = batch.assignments.get(w.id);
          if (!assignment) {
            active.delete(w.id);
            continue;
          }
          let route = active.get(w.id);
          if (route?.station !== assignment.station) {
            route = {
              station: assignment.station,
              path: walk.route(w.position, stations[assignment.station].approach),
            };
            expect(route.path.length, assignment.id).toBeGreaterThan(0);
            active.set(w.id, route);
          }
          const next = route.path[0];
          if (!next) {
            continue;
          }
          const dx = next[0] - w.position[0], dy = next[1] - w.position[1], distance = Math.hypot(dx, dy);
          const fraction = distance <= 0.6 ? 1 : 0.6 / distance;
          w.position = [w.position[0] + dx * fraction, w.position[1] + dy * fraction];
          if (fraction === 1) route.path.shift();
        }
      }
      expect(batch.history.map((j) => j.id), JSON.stringify([...batch.assignments.values()])).toContain(
        "serve",
      );
      expect(batch.completed.size).toBe(batch.jobCount);
      expect(new Set(batch.history.map((x) => x.id)).size).toBe(batch.jobCount);
      expect(batch.elapsedS).toBeGreaterThan(65 * 60);
      expect(batch.dishes.length).toBe(5);
      const served = batch.dishes.reduce((sum, d) => sum + d.soupKg + d.pastaKg, 0);
      const supplied = Object.values(minestroneIngredients).reduce((sum, kg) => sum + kg, 0);
      expect(served + batch.drainedKg + batch.pasta.evaporatedKg + batch.soup.evaporatedKg).toBeCloseTo(
        supplied,
        8,
      );
      expect(batch.dishes[0]!.soupKg).toBeGreaterThan(0.9);
      // The holding-pan gate lets the default shift finish with room-temperature bowls; every portion's landing in
      // the porcelain is reported.
      expect(batch.portionTemperatures).toHaveLength(50);
      expect(batch.portionTemperatures.every((p) => p.drawnC >= hotHoldC && p.landingC > roomC)).toBe(true);
      const c2 = (x: number) => Math.round(100 * x) / 100;
      console.info(JSON.stringify({
        shift: `${mode}/${menu}`, elapsedS: batch.elapsedS, landedBelow60C: batch.portionsLandedBelow(),
        portions: batch.portionTemperatures.map((p) =>
          [p.component, p.ordinal, p.bowl, c2(p.drawnC), c2(p.landingC), c2(p.afterDelayC)]),
      }));
      expect(batch.pastaDwellS).toBeGreaterThanOrEqual(8 * 60);
      expect(batch.history.find((j) => j.id === "knife")?.worker).toMatch(/^chef/);
      expect(batch.robotWorkS > 0).toBe(mode === "hybrid");
      if (menu === "soup-and-broccoli") {
        expect(batch.side.finished).toBe(true);
        expect(batch.side.dishes.length).toBe(5);
        expect(batch.side.dishes.reduce((n, d) => n + d.portions, 0)).toBe(25);
        expect(batch.history.find((j) => j.id === "broccoli-stock")!.atS).toBeGreaterThan(
          batch.history.find((j) => j.id === "beans-in")!.atS,
        );
        expect(batch.history.find((j) => j.id === "broccoli-serve")?.worker).toMatch(/^chef/);
      }
    });
  }
}

test("the single-cook supply team dispatches cold stock runs and leaves both loaded hot pans to the cook", () => {
  const staff: MealWorker[] = [
    {id: "optimus-01", role: "humanoid", tool: "pinch", position: stations.cooler.approach},
    {id: "quad-arm-01", role: "arm-dog", tool: "pinch", position: stations.pantry.approach},
  ];
  const cold = new KitchenMealService(stations, measured, "one-cook-supply", "minestrone");
  cold.advance(0.1, staff, "measured");
  expect([...cold.assignments.values()].map(a => a.id).sort()).toEqual(["base", "produce"]);
  const hot = new KitchenMealService(stations, measured, "one-cook-supply", "minestrone", "pass");
  hot.advance(0.1, staff, "measured");
  expect(hot.assignments.size).toBe(0);
  const cook: MealWorker = {id: "chef-prep", role: "cook", position: stations.pasta.approach};
  hot.advance(0.1, [...staff, cook], "measured");
  expect([...hot.assignments.values()].map(a => a.worker)).toEqual(["chef-prep"]);
});

test("the washed drainboard tray waits for a supported reach while the arm-dog can collect pantry stock", () => {
  const dog: MealWorker = {id: "stock-carrier", role: "arm-dog", tool: "pinch", position: stations.sink.approach};
  const cook: MealWorker = {id: "prep", role: "cook", position: stations.sink.approach};
  const robot: MealWorker = {id: "tray-carrier", role: "humanoid", tool: "pinch", position: stations.sink.approach};
  const flatPalm: MealWorker = {...robot, id: "flat-palm", tool: "palm-support"};
  for (const [crew, expected] of [
    [[dog, flatPalm], undefined],
    [[dog, cook], cook.id],
    [[dog, cook, robot], robot.id],
  ] as const) {
    const batch = new KitchenMealService(stations, measured, "one-cook-supply", "minestrone");
    for (const id of ["board-setup", "produce", "wash", "base", "water"] as const) batch.completed.add(id);
    batch.lots.produce.at = "sink";
    batch.advance(.1, [...crew], "measured");
    const board = [...batch.assignments.values()].find(a => a.id === "board");
    expect(board?.worker).toBe(expected);
    expect(batch.assignments.get(dog.id)?.id).toBe("dry");
    expect(batch.lots.produce).toMatchObject({at: "sink", holder: null});
  }
});

test("receiveServingPasta credits a portion after a trailing-piece spill and refuses wrong-bowl landings", () => {
  // 1) Trailing-piece spill after target bowl reaches its quota must still credit the ordinal.
  const batch = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  batch.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  const target = batch.pastaScoopKg(0);
  const firstWithdraw = target * 0.6;
  const firstLand = target * 0.5;
  const trailingAir = target * 0.1;
  expect(batch.receiveServingPasta("line", {
    ordinal: 0, withdrawnKg: firstWithdraw, heldKg: 0, airborneKg: trailingAir, spilledKg: 0,
    settledKgByBowl: [firstLand, 0, 0, 0, 0],
  })).toBe(true);
  expect(batch.portionsServed("pasta")).toBe(0);
  // Second scoop fills bowl 0 to full target while the trailing piece is still airborne.
  const secondWithdraw = batch.pastaScoopKg(0);
  expect(secondWithdraw).toBeCloseTo(target * 0.5, 12);
  expect(batch.receiveServingPasta("line", {
    ordinal: 0, withdrawnKg: firstWithdraw + secondWithdraw, heldKg: 0, airborneKg: trailingAir, spilledKg: 0,
    settledKgByBowl: [target, 0, 0, 0, 0],
  })).toBe(true);
  expect(batch.portionsServed("pasta")).toBe(0);
  // Trailing airborne piece now spills (landed === 0 on this tick): must credit ordinal 0 instead of deadlocking.
  expect(batch.receiveServingPasta("line", {
    ordinal: 0, withdrawnKg: firstWithdraw + secondWithdraw, heldKg: 0, airborneKg: 0, spilledKg: trailingAir,
    settledKgByBowl: [target, 0, 0, 0, 0],
  })).toBe(true);
  expect(batch.portionsServed("pasta")).toBe(1);

  // 2) Landing pasta only in a wrong bowl must NOT credit the assigned family even if its bowl met quota earlier.
  const wrongBowl = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  wrongBowl.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  const share = wrongBowl.pastaScoopKg(0);
  // Two stray scoops during ordinal 0 pre-fill bowl 1 past one full share via normal receiveServingPasta calls.
  let totalWithdrawn = share;
  let bowl0 = 0;
  let bowl1 = share * 0.6;
  expect(wrongBowl.receiveServingPasta("line", {
    ordinal: 0, withdrawnKg: totalWithdrawn, heldKg: 0, airborneKg: 0, spilledKg: share * 0.4,
    settledKgByBowl: [0, bowl1, 0, 0, 0],
  })).toBe(true);
  totalWithdrawn += share;
  bowl1 += share * 0.6;
  expect(wrongBowl.receiveServingPasta("line", {
    ordinal: 0, withdrawnKg: totalWithdrawn, heldKg: 0, airborneKg: 0, spilledKg: share * 0.8,
    settledKgByBowl: [0, bowl1, 0, 0, 0],
  })).toBe(true);
  const spilled = share * 0.8;
  expect(wrongBowl.portionsServed("pasta")).toBe(0);
  // Serve ordinals 0..4 legitimately into bowl 0; then advance to ordinal 5 (bowl 1, already >= share).
  for (let ord = 0; ord < 5; ord++) {
    const req = wrongBowl.pastaScoopKg(ord);
    totalWithdrawn += req;
    bowl0 += req;
    expect(wrongBowl.receiveServingPasta("line", {
      ordinal: ord, withdrawnKg: totalWithdrawn, heldKg: 0, airborneKg: 0, spilledKg: spilled,
      settledKgByBowl: [bowl0, bowl1, 0, 0, 0],
    })).toBe(true);
  }
  expect(wrongBowl.portionsServed("pasta")).toBe(5);
  expect(wrongBowl.pastaScoopKg(5)).toBe(0);
  // A tiny residual landing in bowl 2 (wrong bowl) must NOT credit ordinal 5 for bowl 1.
  const stray = 5e-9;
  totalWithdrawn += stray;
  expect(wrongBowl.receiveServingPasta("line", {
    ordinal: 5, withdrawnKg: totalWithdrawn, heldKg: 0, airborneKg: 0, spilledKg: spilled,
    settledKgByBowl: [bowl0, bowl1, stray, 0, 0],
  })).toBe(true);
  expect(wrongBowl.portionsServed("pasta")).toBe(5);
});

test("final tipped soup portion (ordinal 24) waits for trailing airborne soup before advancing to 25", () => {
  const batch = new KitchenMealService(stations, measured, "human", "minestrone", "pass");
  const share = batch.soup.contentsKg / 25;
  // Earlier tipped portion (ordinal 23 < 24) still credits as soon as bowl quota lands while airborne soup remains.
  for (let i = 0; i < 23; i++) expect(batch.servePortion("soup", i)).toBe(true);
  batch.assignments.set("line", { id: "serve", worker: "line", station: "pass", phase: "collect", progress: 0 });
  const remaining23 = batch.soup.contentsKg;
  const trailing = 0.01;
  expect(batch.receiveServingLadle("line", {
    component: "soup", ordinal: 23, withdrawnKg: share + trailing, tippedKg: share + trailing,
    returnedKg: 0, heldKg: 0, airborneKg: trailing, landedKg: share, spilledKg: 0,
    settledKgByBowl: [0, 0, 0, 0, share],
  })).toBe(true);
  expect(batch.portionsServed("soup")).toBe(24);
  // Final portion (ordinal 24): bowl 4 reaches 5*share with trailing soup still airborne.
  // Must stay at 24 so the drain tick reconciles airborneKg -> 0 instead of freezing soupAtPass.airborneKg > 0.
  const finalDraw = remaining23;
  expect(batch.receiveServingLadle("line", {
    component: "soup", ordinal: 24, withdrawnKg: finalDraw, tippedKg: finalDraw,
    returnedKg: 0, heldKg: 0, airborneKg: trailing, landedKg: finalDraw - trailing, spilledKg: 0,
    settledKgByBowl: [0, 0, 0, 0, finalDraw - trailing],
  })).toBe(true);
  expect(batch.portionsServed("soup")).toBe(24);
  expect(batch.soupAtPass.airborneKg).toBeCloseTo(trailing, 12);
  // Trailing airborne parcel lands (or spills): now airborneKg === 0, ordinal 24 credits to 25 cleanly.
  expect(batch.receiveServingLadle("line", {
    component: "soup", ordinal: 24, withdrawnKg: finalDraw, tippedKg: finalDraw,
    returnedKg: 0, heldKg: 0, airborneKg: 0, landedKg: finalDraw, spilledKg: 0,
    settledKgByBowl: [0, 0, 0, 0, finalDraw],
  })).toBe(true);
  expect(batch.portionsServed("soup")).toBe(25);
  expect(batch.soupAtPass.airborneKg).toBeCloseTo(0, 12);
  expect(batch.soup.contentsKg).toBeCloseTo(0, 12);
});
