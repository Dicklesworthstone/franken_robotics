import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { minestroneIngredients } from "./kitchen/meal_service";
import { GRASP_SURFACE_TOLERANCE_M, PAD_GIVE_M } from "./kitchen/meal_grasp_contacts";
import { shiftReportMarkdown, summarizeShift } from "./kitchen/shift_report";
import { figureJointName } from "./kitchen/world_fleet";

const script = new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname;
// Match world_shift.sh for direct children. JavaScriptCore reads this at startup.
const shiftEnv = process.platform === "linux" && process.env.BUN_JSC_useWasmFastMemory === undefined
  ? { ...process.env, BUN_JSC_useWasmFastMemory: "false" } : process.env;

function result(stdout: string, stderr: string, status: number | null) {
  const lines = stdout.split("\n").filter((l) => l.startsWith("{"));
  return { status, stdout, stderr, lines, final: JSON.parse(lines.at(-1) ?? "{}") };
}

/** Run the headless shift runner; its JSON lines and exit status. */
function runner(...args: string[]) {
  const run = spawnSync(process.execPath, [script, ...args],
    { env: shiftEnv, encoding: "utf8", timeout: 400_000, maxBuffer: 1 << 28 });
  return result(run.stdout, run.stderr, run.status);
}

/** The runner's output without the contact solver's wall-clock `ms`, the one value it prints that no run repeats. */
const exact = (stdout: string) => stdout.replace(/,"ms":[0-9.e+-]+/g, "");

test("the fourth arm-dog joins the hybrid roster before the first tick and counts toward staffed hours", () => {
  const args = ["--opening", "storage", "--menu", "minestrone", "--seconds", "0.1"];
  for (const extra of [false, true]) {
    const run = runner(...args, "--mode", "hybrid", ...(extra ? ["--extra-arm-dog"] : []));
    expect(run.status, run.stderr).toBe(0);
    const ids = JSON.parse(run.lines[0]!).robots.map(([id]: [string, unknown]) => id);
    expect(ids).toHaveLength(extra ? 4 : 3);
    expect(ids.includes("quad-arm-02")).toBe(extra);
    expect(run.final.extraArmDog).toEqual(extra ? {id: "quad-arm-02", jobs: []} : undefined);
    expect(run.final.staffedHours.robots * 3600).toBeCloseTo(ids.length * run.final.elapsed, 8);
  }
  const invalid = runner(...args, "--mode", "human", "--extra-arm-dog");
  expect(invalid.status).not.toBe(0);
  expect(invalid.stderr).toContain("--extra-arm-dog requires --mode hybrid");
  expect(invalid.lines).toHaveLength(0);
}, 60_000);

test("cold shifts use the requested prep rig in the workcell and balance audit", () => {
  const args = ["--mode", "one-cook", "--opening", "storage", "--menu", "minestrone", "--seconds", "0.1"];
  for (const preset of [undefined, "p05", "p50", "p95"]) {
    const run = runner(...args, ...(preset ? ["--prep-preset", preset] : []));
    expect(run.status, run.stderr).toBe(0);
    const first = JSON.parse(run.lines[0]!);
    expect(first.people).toMatchObject([{ id: "chef-prep", preset: preset ?? "p50" }]);
    expect(run.final.staffBalance["chef-prep"]).toMatchObject({ preset: preset ?? "p50", samples: 3 });
  }
  const invalid = runner(...args, "--prep-preset", "p99");
  expect(invalid.status).not.toBe(0);
  expect(invalid.stderr).toContain("--prep-preset is p05, p50 or p95");
  expect(invalid.lines).toHaveLength(0);
  const lineOnly = runner("--mode", "prep-relief", "--opening", "pass", "--prep-preset", "p05", "--seconds", "0.1");
  expect(lineOnly.status).not.toBe(0);
  expect(lineOnly.stderr).toContain("--prep-preset needs a prep cook on shift");
  expect(lineOnly.lines).toHaveLength(0);
}, 120_000);

function expectPrepTorsoClearance(run: ReturnType<typeof runner>, ...props: string[]) {
  const held = run.final.staffBalance["chef-prep"].heldProps;
  for (const id of props) {
    expect(held[id].heldTicks).toBeGreaterThan(0);
    expect(held[id].overlappingTicks).toBe(0);
    expect(held[id].closest.gapM).toBeGreaterThan(0);
  }
}

function expectSupportedPourAndStir(run: ReturnType<typeof runner>, dose: "broth" | "beans") {
  expect(run.status, run.stderr).toBe(0);
  const { soupAdditions, stoveTools } = run.final;
  const pour = soupAdditions[dose];
  const zero = { waterKg: 0, pasteKg: 0, seasoningKg: 0, beansKg: 0 };
  expect(pour).toMatchObject({
    complete: true, phase: "done", spilled: zero, airborne: zero, remainingDose: zero, flowKgS: 0,
  });
  expect(pour.bearingContacts).toBeGreaterThan(0);
  expect(pour.peakStaticBearingVerticalN).toBeGreaterThan(0);
  expect(pour.peakStaticGripTangentialN).toBeGreaterThan(0);
  expect(pour.peakLinerCompressionM).toBeGreaterThan(0);
  expect(pour.peakLinerCompressionM).toBeLessThanOrEqual(0.000451);
  expect(stoveTools.soup).toMatchObject({ worker: "chef-prep", step: "done" });
  expect(stoveTools.soup.turns).toBeGreaterThanOrEqual(1);
  const vessel = dose === "broth" ? "soup-addition-base" : "soup-addition-beans";
  expectPrepTorsoClearance(run, vessel, "stove-ladle-soup");
}

for (const clock of ["service", "camera"]) {
  test(`the P05 cook presses and releases the board brush on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "board-setup", "--seconds", "60");
    expect(run.status, run.stderr).toBe(0);
    expect(run.final.jobs).toContain("board-setup");
    const [brush] = run.final.fixedControls;
    expect(brush).toMatchObject({ prop: "board-brush", worker: "chef-prep", released: true });
    expect(brush.workS).toBeCloseTo(22, 6);
    expect(brush.deepestM).toBeLessThan(0);
    expect(brush.clearTicks).toBeGreaterThan(0);
  }, 120_000);

  test(`the P05 cook takes the cooler tray to the sink after brushing on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "produce", "--seconds", "120", "--check-torso-clearance");
    expect(run.status, run.stderr).toBe(0);
    expect(run.final.jobs).toEqual(["board-setup", "produce"]);
    const trip = run.final.humanProduceTrip;
    expect(trip).toMatchObject({ worker: "chef-prep", coolerOpenAtPickup: true, handClear: true });
    expect(trip.heldTicks).toBeGreaterThan(30);
    expect(trip.opposedTicks).toBe(trip.heldTicks);
    expect(trip.support.normalZ).toBeGreaterThan(.88);
  }, 240_000);

  test(`the P05 cook meters the pasta water and releases the filler on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "water", "--seconds", "300", "--interval", "30");
    expect(run.status, run.stderr).toBe(0);
    expect(run.final.jobs).toEqual(["board-setup", "produce", "base", "dry", "water"]);
    const [control] = run.final.fixedControls;
    expect(control).toMatchObject({ prop: "pasta-filler", worker: "chef-prep", released: true });
    expect(control.deepestM).toBeLessThan(0);
    expect(control.workTicks).toBeGreaterThan(30);
    expect(control.clearTicks).toBeGreaterThan(0);
    expect(control.waterKg).toBeCloseTo(minestroneIngredients.pastaWaterKg, 6);
    const fill = run.final.pastaFill;
    expect(fill.peakValveTravelM).toBeGreaterThan(0);
    expect(fill.drawnKg).toBeCloseTo(minestroneIngredients.pastaWaterKg, 6);
    expect(fill.receivedKg).toBeCloseTo(fill.drawnKg, 8);
    expect(fill).toMatchObject({ spilledKg: 0, airborneKg: 0, valveTravelM: 0, flowKgS: 0 });
  }, 400_000);

  test.each(["P05", "P50"])(`the %s cook tips the diced tray and clears the rack on the ${clock} clock`, (preset) => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", preset.toLowerCase(), "--clock", clock, "--job", "load-veg", "--seconds", "1050",
      "--stall-s", "120", "--interval", "90", "--check-torso-clearance");
    expect(run.status, run.stderr).toBe(0);
    const { jobs, soupAdditions, dicedTrip: trip, vegetableTransfer: pour, trayReleaseM } = run.final;
    expect(jobs.slice(-3)).toEqual(["knife", "soup-water", "load-veg"]);
    expect(soupAdditions.firstWater).toMatchObject({
      complete: true, valveTravelM: 0, flowKgS: 0, spilled: { waterKg: 0 }, airborne: { waterKg: 0 },
    });
    expect(soupAdditions.firstWater.received.waterKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 9);
    expect(trip.worker).toBe("chef-prep");
    expect(trip.heldTicks).toBeGreaterThan(30);
    expect(trip.opposedTicks).toBe(trip.heldTicks);
    expect(trip.peakPadCompressionM).toBeGreaterThan(0);
    expect(trip.peakPadCompressionM).toBeLessThanOrEqual(PAD_GIVE_M + GRASP_SURFACE_TOLERANCE_M);
    expect(trip.support.b.fixture).toBe("vessel:soup-tipping-rest");
    expect(trip.support.normal[2]).toBeGreaterThan(.88);
    expect(Math.abs(trip.support.gap_m)).toBeLessThanOrEqual(.002);
    expect(trayReleaseM).toBeGreaterThan(.20);
    const { onionKg, carrotKg, cabbageKg, celeryKg, spinachKg, zucchiniKg } = minestroneIngredients;
    expect(pour.receivedKg).toBeCloseTo(onionKg + carrotKg + cabbageKg + celeryKg + spinachKg + zucchiniKg, 9);
    expect(pour.complete).toBe(true);
    expect(pour.spilledTotalKg).toBe(0);
    expect(pour.remainingKg).toBeLessThan(1e-9);
    expect(pour.wrench).toMatchObject({
      warmStart: false, mode: "two-hand", feasible: true, slippedSteps: 0, capacity: { calibration: "modeled" },
    });
    expect(pour.wrench.twoHandSteps).toBeGreaterThan(50);
    expect(pour.wrench.minRollerNormalN).toBeGreaterThanOrEqual(0);
    for (const side of ["R", "L"]) {
      const pinch = pour.wrench[`peakPinch${side}N`], wrist = pour.wrench[`peakWrist${side}Nm`];
      expect(pinch).toBeGreaterThan(0);
      expect(pinch).toBeLessThanOrEqual(pour.wrench.capacity.maxPinchN);
      expect(wrist).toBeGreaterThan(0);
      expect(wrist).toBeLessThanOrEqual(pour.wrench.capacity.maxWristTorqueNm);
    }
    expect(pour.wrench.maxSaturation).toBeLessThan(1);
    expect(pour.wrench.peakForceResidualN).toBeLessThan(1e-9);
    expect(pour.wrench.peakMomentResidualNm).toBeLessThan(1e-9);
  }, 600_000);

  test(`the P05 cook carries the beans past the pasta pan on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "beans", "--seconds", "1200",
      "--stall-s", "120", "--interval", "90", "--check-torso-clearance");
    expect(run.status, run.stderr).toBe(0);
    const { jobs, beanTrayTrip: trip } = run.final;
    expect(jobs.slice(-2)).toEqual(["return-veg-tray", "beans"]);
    expect(trip).toMatchObject({
      worker: "chef-prep", prop: "beans", station: "soup", neighborContacts: 0, handClear: true,
    });
    expect(trip.pickupGapM).toBeLessThan(.001);
    expect(trip.travelM).toBeGreaterThan(6);
    expect(trip.heldTicks).toBeGreaterThan(30);
    expect(trip.opposedTicks).toBe(trip.heldTicks);
    expect(trip.support.normalZ).toBeGreaterThan(.88);
    expect(Math.abs(trip.support.gapM)).toBeLessThanOrEqual(.002);
  }, 600_000);

  test(`the P05 cook pours the macaroni past the tray handle on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "pasta-in", "--seconds", "1600",
      "--stall-s", "120", "--interval", "90", "--check-torso-clearance");
    expect(run.status, run.stderr).toBe(0);
    const { jobs, pastaTransfer: pour, staffBalance, stoveTools } = run.final;
    expect(jobs.slice(-3)).toEqual(["return-veg-tray", "beans", "pasta-in"]);
    const held = staffBalance["chef-prep"].heldProps;
    for (const prop of ["dry-pasta", "beans", "macaroni-carton"]) {
      expect(held[prop].heldTicks).toBeGreaterThan(30);
      expect(held[prop].closest.gapM).toBeGreaterThan(0);
    }
    expect(pour.receivedKg).toBeCloseTo(minestroneIngredients.macaroniDryKg, 10);
    expect(pour.spilledTotalKg).toBe(0);
    expect(pour.onCartonKg).toBe(0);
    expect(pour.airborneKg).toBe(0);
    expect(pour.complete).toBe(true);
    expect(stoveTools.pasta.worker).toBe("chef-prep");
    expect(stoveTools.pasta.turns).toBeGreaterThanOrEqual(1);
    expect(stoveTools.pasta.step).toBe("done");
  }, 600_000);

  test(`the P05 cook empties and returns the pasta basket before oiling on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "drain", "--seconds", "2300",
      "--stall-s", "120", "--interval", "90", "--check-torso-clearance");
    expect(run.status, run.stderr).toBe(0);
    const { jobs, pastaTransfer, pastaDrain: drain, staffBalance, stoveTools } = run.final;
    expect(jobs.slice(-2)).toEqual(["pasta-in", "drain"]);
    expect(pastaTransfer.complete).toBe(true);
    expect(stoveTools.pasta.step).toBe("done");
    const held = staffBalance["chef-prep"].heldProps;
    for (const prop of ["pasta-drain-basket", "pasta-oil-bottle"]) {
      expect(held[prop].heldTicks).toBeGreaterThan(30);
      expect(held[prop].closest.gapM).toBeGreaterThan(0);
    }
    expect(drain).toMatchObject({
      phase: "done", complete: true, spilledKg: 0, airborneWaterKg: 0, freeWaterInBasketKg: 0, basketFoodKg: 0,
    });
    expect(drain.runoffKg).toBeGreaterThan(0.5);
    expect(drain.drainedWaterKg + drain.retainedWaterKg).toBeCloseTo(drain.sourceWaterKg, 8);
    expect(drain.retainedWaterKg).toBeCloseTo(minestroneIngredients.macaroniDryKg * 1.45, 8);
    expect(drain.pastaInPanKg).toBeCloseTo(minestroneIngredients.macaroniDryKg + drain.retainedWaterKg, 8);
    expect(drain.oilInPanKg).toBeCloseTo(minestroneIngredients.oilKg, 9);
  }, 600_000);

  test(`the P05 cook turns the loaded pasta pan onto the pass on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "pasta-pass", "--seconds", "2300",
      "--stall-s", "120", "--interval", "90", "--check-torso-clearance");
    expect(run.status, run.stderr).toBe(0);
    const { jobs, pastaDrain: drain, hotPanTrips, staffBalance } = run.final;
    expect(jobs.slice(-2)).toEqual(["drain", "pasta-pass"]);
    expect(drain).toMatchObject({ complete: true, spilledKg: 0 });
    const [trip] = hotPanTrips;
    expect(trip).toMatchObject({ pan: "pasta-pan", carrier: "chef-prep" });
    expect(trip.loadedKg).toBeCloseTo(drain.pastaInPanKg + drain.oilInPanKg, 8);
    expect(trip.heldTicks).toBeGreaterThan(30);
    expect(trip.travelM).toBeGreaterThan(8);
    expect(trip.maxTiltRad).toBeLessThan(8 * Math.PI / 180);
    const carried = staffBalance["chef-prep"].heldProps["pasta-pan"];
    expect(carried.overlappingTicks).toBe(0);
    expect(carried.closest.gapM).toBeGreaterThan(0);
    expect(trip.support.normalZ).toBeGreaterThan(0.88);
    expect(Math.abs(trip.support.gapM)).toBeLessThanOrEqual(0.002);
  }, 600_000);

  test(`the P05 cook meters and tips the broth, stirs and returns the ladle on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "broth", "--seconds", "2400",
      "--stall-s", "120", "--interval", "90", "--check-torso-clearance");
    expectSupportedPourAndStir(run, "broth");
    const { jobs, soupAdditions: { broth } } = run.final;
    expect(jobs.slice(-2)).toEqual(["pasta-pass", "broth"]);
    expect(broth.received.waterKg).toBeCloseTo(minestroneIngredients.brothWaterKg, 9);
    expect(broth.received.pasteKg).toBeCloseTo(minestroneIngredients.tomatoPasteKg, 9);
    expect(broth.received.seasoningKg).toBeCloseTo(minestroneIngredients.beefBaseAndSeasoningKg, 9);
    expect(broth.received.beansKg).toBe(0);
  }, 600_000);

  test(`the P05 cook tips the beans and returns the ladle on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "beans-in", "--seconds", "4600",
      "--stall-s", "120", "--interval", "90", "--check-torso-clearance");
    expectSupportedPourAndStir(run, "beans");
    const { jobs, soupAdditions: { beans } } = run.final;
    expect(jobs.slice(-2)).toEqual(["broth", "beans-in"]);
    expect(beans.received.beansKg).toBeCloseTo(minestroneIngredients.beansDrainedKg, 9);
    expect(beans.received.waterKg + beans.received.pasteKg + beans.received.seasoningKg).toBe(0);
  }, 600_000);

  test(`the P05 cook probes the soup and returns the stockpot to its grate on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "probe", "--seconds", "6200",
      "--stall-s", "120", "--interval", "90", "--check-torso-clearance");
    expect(run.status, run.stderr).toBe(0);
    const { jobs, soupTransfer: soup } = run.final;
    expect(jobs.slice(-2)).toEqual(["beans-in", "probe"]);
    expectPrepTorsoClearance(run, "deep-stockpot-ladle", "stockpot-soup");
    expect(soup).toMatchObject({
      complete: true, phase: "done", kettleOnRing: true, spilledKg: 0, tippedSpilledKg: 0,
    });
    expect(soup.probeC).toBeGreaterThanOrEqual((165 - 32) * 5 / 9);
    expect(soup.strokes).toBeGreaterThanOrEqual(7);
    expect(soup.kettleGripSamples).toBeGreaterThan(100);
    expect(soup.peakKettleGripErrorM).toBeLessThan(0.022);
    expect(soup.peakKettleTiltRad).toBeGreaterThan(1.53);
    expect(soup.tippedDepositedKg).toBeGreaterThan(3.5);
    expect(soup.depositedKg).toBeCloseTo(soup.scoopedKg, 8);
    expect(soup.tippedDepositedKg).toBeCloseTo(soup.tippedKg, 8);
    expect(soup.airborneKg + soup.carriedKg + soup.returnedKg).toBeLessThan(1e-8);
    expect(soup.remainingKg).toBeGreaterThan(0);
    expect(soup.remainingKg).toBeLessThan(0.060);
    expect(soup.heelBottomClearanceM).toBeLessThan(0.012);
  }, 600_000);

  test(`the P05 cook carries the full soup pan by both flanges and seats it on the pass on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", "p05", "--clock", clock, "--job", "soup-pass", "--seconds", "6200",
      "--stall-s", "120", "--interval", "90", "--check-torso-clearance");
    expect(run.status, run.stderr).toBe(0);
    const { jobs, hotPanTrips, soupTransfer, maxSoupGripErrorM, minSoupFreeboardKg, carriedSoupSpilledKg } = run.final;
    expect(jobs.slice(-2)).toEqual(["probe", "soup-pass"]);
    expect(soupTransfer).toMatchObject({ complete: true, spilledKg: 0, kettleOnRing: true });
    expect(soupTransfer.depositedKg).toBeGreaterThan(5);
    const [trip] = hotPanTrips;
    expect(trip).toMatchObject({ pan: "soup-pan", carrier: "chef-prep" });
    expect(trip.loadedKg).toBeCloseTo(soupTransfer.depositedKg, 8);
    expect(trip.heldTicks).toBeGreaterThan(30);
    expect(trip.travelM).toBeGreaterThan(8);
    expect(maxSoupGripErrorM).toBeLessThanOrEqual(0.015);
    expect(trip.maxTiltRad).toBeLessThan(8 * Math.PI / 180);
    expect(minSoupFreeboardKg).toBeGreaterThanOrEqual(0);
    expect(carriedSoupSpilledKg).toBe(0);
    expectPrepTorsoClearance(run, "soup-pan");
    expect(trip.support.normalZ).toBeGreaterThan(0.88);
    expect(Math.abs(trip.support.gapM)).toBeLessThanOrEqual(0.002);
  }, 600_000);
}

for (const clock of ["service", "camera"]) {
  test(`the P95 cook lifts the rinsed tray and releases it at the board on the ${clock} clock`, () => {
    const run = runner("--mode", "one-cook", "--prep-preset", "p95", "--menu", "minestrone", "--opening", "storage",
      "--clock", clock, "--job", "board", "--seconds", "600", "--interval", "90", "--check-torso-clearance");
    expect(run.status, run.stderr).toBe(0);
    const { jobs, rinse, boardTrip: trip } = run.final;
    expect(jobs).toEqual(["board-setup", "produce", "base", "dry", "water", "wash", "board"]);
    expect(rinse).toMatchObject({ worker: "chef-prep", supported: true, returned: true });
    expect(rinse.exposureS).toBeCloseTo(90, 6);
    expect(trip).toMatchObject({
      worker: "chef-prep", opposedAtSink: true, cook: { preset: "p95" },
      grasp: { enforced: true, overlapTicks: { forbidden: 0, "past-give": 0 } },
    });
    expect(trip.carriedTicks).toBeGreaterThan(30);
    expect(trip.opposedTicks).toBe(trip.carriedTicks);
    expect(trip.peakPadCompressionM).toBeGreaterThan(0);
    expect(trip.peakPadCompressionM).toBeLessThanOrEqual(PAD_GIVE_M + GRASP_SURFACE_TOLERANCE_M);
    expect(trip.cook.torsoTicks).toBe(trip.carriedTicks);
    expect(trip.cook.minTorsoGapM).toBeGreaterThan(0);
    expect(trip.minKnifeGapM).toBeGreaterThan(.0015);
    expect(trip.minKnifeStandGapM).toBeGreaterThan(.0015);
    expect(trip.travelM).toBeGreaterThan(2);
    expect(trip.support).toMatchObject({ b: { fixture: "fx_board_prep_1" } });
    expect(trip.support.normal[2]).toBeGreaterThan(.88);
    expect(trip.departureGapM).toBeGreaterThanOrEqual(.055 / 2);
  }, 420_000);
}

test("a cold hybrid shift records the opposed carry from the sink through release at the board", () => {
  const args = ["--mode", "hybrid", "--menu", "minestrone", "--record", "--interval", "300"];
  const run = runner(...args, "--job", "board", "--seconds", "300");
  expect(run.status, run.stderr).toBe(0);
  const trip = run.final.boardTrip;
  expect(trip).toMatchObject({ worker: "optimus-01", opposedAtSink: true,
    grasp: { enforced: true, overlapTicks: { forbidden: 0, "past-give": 0 } } });
  expect(trip.carriedTicks).toBeGreaterThan(30);
  expect(trip.cook).toBeNull();
  expect(trip.opposedTicks).toBe(trip.carriedTicks);
  expect(trip.travelM).toBeGreaterThan(2);
  expect(trip.support.normal[2]).toBeGreaterThan(.88);
  expect(trip.departureGapM).toBeGreaterThanOrEqual(.055 / 2);
  const md = shiftReportMarkdown("hybrid", summarizeShift(run.stdout));
  expect(md).toContain(`board gap ${(1000 * trip.support.gap_m).toFixed(1)} mm`);
  expect(md).toContain(`opposed grip on ${trip.carriedTicks}/${trip.carriedTicks} ticks`);
}, 420_000);

test("a complete cold service tracks the tray from startup without claiming an unobserved carry", () => {
  const run = runner("--mode", "human", "--menu", "minestrone", "--complete", "--record", "--seconds", "0.1");
  expect(run.status).toBe(1);
  const summary = summarizeShift(run.stdout);
  expect(summary.aborted?.finalChecks).toBe(true);
  expect(summary.boardTrip).toMatchObject({ carriedTicks: 0, opposedTicks: 0, support: null });
  expect(shiftReportMarkdown("short", summary)).not.toContain("carried the washed tray");
}, 60_000);

test("a camera-clock shift emits whole JSON lines through a shared stdout and stderr pipe", () => {
  // A real shell pipe matters here. The two independent streams from spawnSync do not exercise 2>&1.
  const run = spawnSync("bash", ["-o", "pipefail", "-c", '"$@" 2>&1 | cat', "shift", process.execPath,
    "--smol", script, "--menu", "minestrone", "--clock", "camera", "--seconds", "2", "--interval", "1", "--record"],
    { env: shiftEnv, encoding: "utf8", timeout: 60_000 });
  expect(run.status, run.stderr + run.stdout.slice(-500)).toBe(0);
  expect(run.stdout.endsWith("\n")).toBe(true);
  const rows = run.stdout.trimEnd().split("\n").map((line, i) => {
    try {
      return JSON.parse(line);
    } catch (cause) {
      throw new Error(`Invalid shift record ${i + 1} (${line.length} characters)`, { cause });
    }
  });
  expect(rows).toHaveLength(4);
  expect(rows[0]).toMatchObject({ t: 1 / 32, jobs: [] });
  expect(rows[1]).toMatchObject({ t: 1 + 1 / 32 });
  expect(rows[2]).toMatchObject({ mode: "hybrid", menu: "minestrone", opening: "storage", mechanicsStepS: 1 / 32 });
  expect(rows[3]).toMatchObject({ ticks: 64, wallS: expect.any(Number) });
}, 90_000);

test("world physics runs the shift deterministically, records it, and a reading delay changes it", () => {
  const args = ["--physics", "world", "--seconds", "6", "--interval", "3"];
  const a = runner(...args), b = runner(...args), late = runner(...args, "--read-delay", "2");
  for (const run of [a, b, late]) expect(run.status, run.stderr).toBe(0);
  expect(a.final.digest).toMatch(/^[0-9a-f]{16}$/);
  expect(b.final.digest).toBe(a.final.digest);
  expect(exact(b.stdout)).toBe(exact(a.stdout));
  expect(late.final.digest).not.toBe(a.final.digest);
  expect(a.final).toMatchObject({ physics: "world", readDelayTicks: 0, ticks: 180, stall: null });
  expect(late.final.readDelayTicks).toBe(2);
  const world = a.final.world;
  expect(world.falls).toEqual([]);
  expect(world.builds).toBeGreaterThanOrEqual(1);
  // The hybrid crew's G1, Optimus and arm-dog each stand in the world on every tick.
  expect(world.coverage.worldRobotTicks).toBe(3 * 180);
  expect(Object.keys(world.coverage.byRobot).sort()).toEqual(["g1-01", "optimus-01", "quad-arm-01"]);
  expect(Object.keys(world.qpFailures.byRobot).sort()).toEqual(["g1-01", "optimus-01", "quad-arm-01"]);
  for (const key of ["splitSubsteps", "contactsCulled", "narrowphaseErrors"]) expect(world[key].total).toBeGreaterThanOrEqual(0);
  // Each periodic report carries the digest so far.
  const periodic = a.lines.map((l) => JSON.parse(l)).filter((l) => "t" in l && "digest" in l);
  expect(periodic.length).toBeGreaterThanOrEqual(2);
}, 900_000);

test("a delayed shift reports physical joint peaks and energy matching the raw duty traces without changing motion", async () => {
  const args = ["--physics", "world", "--read-delay", "3", "--seconds", "2"];
  const dir = mkdtempSync(`${process.env.TMPDIR ?? "/tmp"}/frob-duty-`);
  // Independent worlds can start together. Only the third writes traces. Drain both pipes while they run.
  async function shift(...flags: string[]) {
    const child = Bun.spawn([process.execPath, script, ...args, ...flags],
      { env: shiftEnv, stdout: "pipe", stderr: "pipe", signal: AbortSignal.timeout(290_000) });
    const [out, err, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    return result(out, err, code);
  }
  const [plain, measured, logged] = await Promise.all([shift(), shift("--torque-readback"), shift("--duty-log-dir", dir)]);
  for (const run of [plain, measured, logged]) expect(run.status, run.stderr).toBe(0);
  expect(plain.final.world.torques).toBeUndefined();
  expect(plain.final.world.torqueModels).toBeUndefined();
  for (const run of [measured, logged]) {
    expect(run.final.digest).toBe(plain.final.digest);
    expect(run.final.safety).toEqual(plain.final.safety);
    const { torques: _, torqueModels, ...rest } = run.final.world;
    expect(torqueModels["g1-01"].archetype).toBe("g1");
    expect(torqueModels["g1-01"].massKg).toBeCloseTo(33.34, 2);
    expect(rest).toEqual(plain.final.world);
  }
  const summary = summarizeShift(logged.stdout), md = shiftReportMarkdown("delayed", summary);
  expect(summary.torques).toEqual(measured.final.world.torques);
  expect(summary.torqueModels).toEqual(measured.final.world.torqueModels);
  const partial = summarizeShift(logged.lines[0]! + '\n{"unfinished":');
  expect(partial).toMatchObject({ outcome: "wall", physics: "world", ticks: 1, readDelayTicks: 3 });
  expect(partial.torques?.["g1-01"]?.["left.knee"]?.peakAt?.tick).toBe(0);
  expect(partial.torqueModels).toEqual(summary.torqueModels);
  expect(md).toContain("Unloaded model mass 33.34 kg");
  expect(md).toContain("left.knee peak");
  expect(summarizeShift(plain.stdout).torques).toBeUndefined();
  expect(md).toContain("| left.knee | 139.00 |");
  for (const [id, count] of [["g1-01", 29], ["optimus-01", 54], ["quad-arm-01", 19]] as const) {
    const totals = summary.torques?.[id];
    if (!totals) throw Error(`No torque summary for ${id}`);
    expect(Object.keys(totals)).toHaveLength(count);
    const base = `${dir}/${id}.1`;
    const meta = await Bun.file(base + ".json").json();
    const rows = new Float32Array(await Bun.file(base + ".f32").arrayBuffer());
    const stride = 2 + 5 * count;
    expect(meta.rows).toBe(60);
    expect(rows.length).toBe(meta.rows * stride);
    for (let k = 0; k < count; ++k) {
      const name = figureJointName(meta.archetype, meta.joints[k]), j = totals[name];
      if (!j) throw Error(`No torque summary for ${id}/${name}`);
      let peak = 0, energy = 0;
      for (let i = 0; i < meta.rows; ++i) {
        const offset = i * stride + 2 + 5 * k;
        peak = Math.max(peak, rows[offset + 3]!);
        energy += rows[offset + 4]!;
      }
      expect(j.effortNm).toBe(meta.effortNm[k]);
      expect(peak).toBe(Math.fround(j.peakNm));
      if (!j.peakAt) throw Error(`No peak tick for ${id}/${name}`);
      expect(rows[j.peakAt.tick * stride + 2 + 5 * k + 3]).toBe(peak);
      expect(Boolean(j.firstOver)).toBe(j.overS > 0);
      expect(Math.abs(energy - j.energyJ)).toBeLessThanOrEqual(1e-7 * j.energyJ);
      expect(j.overS > 0).toBe(j.peakRatio > 1);
    }
  }
  expect(summary.torques?.["g1-01"]?.["left.knee"]?.energyJ).toBeGreaterThan(0);
}, 300_000);

test("recording a planar shift leaves its receipt unchanged and repeats its digest", () => {
  const args = ["--seconds", "5", "--interval", "5"];
  const plain = runner(...args), recorded = runner(...args, "--record"), again = runner(...args, "--record");
  for (const run of [plain, recorded, again]) expect(run.status).toBe(0);
  expect(plain.final.digest).toBeUndefined();
  expect(recorded.final).toMatchObject({ physics: "planar", readDelayTicks: 0, ticks: 150, stall: null });
  expect(recorded.final.world).toBeUndefined();
  expect(again.final.digest).toBe(recorded.final.digest);
  // The safety labels of every robot from its packets, and the scene's contact counts, repeat with the digest.
  expect(Object.keys(recorded.final.safety.byRobot).sort()).toEqual(["g1-01", "optimus-01", "quad-arm-01"]);
  for (const row of Object.values(recorded.final.safety.byRobot) as { ticks: number; minClearanceM: number }[]) {
    expect(row.ticks).toBe(150);
    expect(Number.isFinite(row.minClearanceM)).toBe(true);
  }
  expect(again.final.safety).toEqual(recorded.final.safety);
  // Without the record's own fields, the recorded run prints exactly the plain run's lines.
  const strip = (stdout: string) => stdout.split("\n").filter(Boolean).map((line) => {
    const { digest: _d, falls: _f, fallen: _n, physics: _p, readDelayTicks: _r, ticks: _t, stall: _s, safety: _y, world: _w, ...rest } =
      JSON.parse(exact(line));
    return JSON.stringify(rest);
  });
  expect(strip(recorded.stdout)).toEqual(strip(plain.stdout));
}, 900_000);

const factorFile = new URL("./kitchen/shift_factors.json", import.meta.url).pathname;

test.each([30, 32])("G1 clears the line cook and leaves the soup range open for the tray at %i Hz (seed 9)", hz => {
  // In the matched labour ensemble the 30 Hz cook stopped short of the bay.
  // G1's right ankle and the cook's shoe then blocked every step to the valve.
  const pinned = ["tare", "cook-walk-speed", "robot-speed-cap", "read-delay", "start-jitter",
    "burner-power", "pot-heat-loss", "start-offset"].flatMap(id => ["--at", id + "=nominal"]);
  const run = runner("--mode", "hybrid", "--menu", "minestrone", "--job", "load-veg",
    "--seconds", "550", "--interval", "60", "--record", "--factors", factorFile, "--seed", "9",
    "--at", "step-rate=" + hz, ...pinned);
  expect(run.status, run.stderr).toBe(0);
  const { mechanicsStepS, history, soupAdditions, g1ValveDrawS, g1ValveInBandS, vegetableTransfer } = run.final;
  expect(mechanicsStepS * hz).toBe(1);
  expect(history).toContainEqual(expect.objectContaining({ id: "soup-water", worker: "g1-01" }));
  expect(g1ValveDrawS).toBeGreaterThan(0);
  expect(g1ValveInBandS).toBeGreaterThanOrEqual(.85 * g1ValveDrawS);
  expect(g1ValveInBandS).toBeLessThanOrEqual(g1ValveDrawS + 1e-9);
  expect(g1ValveInBandS * hz).toBeCloseTo(Math.round(g1ValveInBandS * hz), 6);
  const { firstWater } = soupAdditions;
  expect(firstWater).toMatchObject({
    complete: true, valveTravelM: 0, flowKgS: 0, spilled: { waterKg: 0 }, airborne: { waterKg: 0 },
  });
  expect(firstWater.received.waterKg).toBeCloseTo(minestroneIngredients.firstWaterKg, 9);
  // A bay north of the valve can clear G1 but pin the tray against the idle cook's arm.
  expect(history).toContainEqual(expect.objectContaining({ id: "load-veg", worker: "chef-prep" }));
  expect(vegetableTransfer).toMatchObject({ complete: true, spilledTotalKg: 0, remainingKg: 0 });
  const { onionKg, carrotKg, cabbageKg, celeryKg, spinachKg, zucchiniKg } = minestroneIngredients;
  expect(vegetableTransfer.receivedKg).toBeCloseTo(onionKg + carrotKg + cabbageKg + celeryKg + spinachKg + zucchiniKg, 9);
}, 400_000);

test("a labour-only world run preserves the requested delay and the motion of the plain delayed run", async () => {
  const dir = mkdtempSync(`${process.env.TMPDIR ?? "/tmp"}/frob-partial-`);
  const { schema, factors } = await Bun.file(factorFile).json();
  const file = `${dir}/labour.json`;
  await Bun.write(file, JSON.stringify({ schema, factors: factors.filter((f: { id: string }) => f.id === "labour") }));
  const args = ["--physics", "world", "--menu", "minestrone", "--seconds", "0.5", "--read-delay", "3"];
  const plain = runner(...args);
  const measured = runner(...args, "--factors", file, "--seed", "0", "--at", "labour=nominal");
  for (const run of [plain, measured]) {
    expect(run.status, run.stderr).toBe(0);
    expect(run.final).toMatchObject({ ticks: 15, readDelayTicks: 3 });
  }
  expect(measured.final.digest).toBe(plain.final.digest);
  expect(measured.final.safety).toEqual(plain.final.safety);
  expect(measured.final.world).toEqual(plain.final.world);
  const wall = summarizeShift(measured.lines[0]! + '\n{"unfinished":');
  expect(wall).toMatchObject({ outcome: "wall", physics: "world", readDelayTicks: 3, mechanicsStepS: 1 / 30,
    ticks: 1, factors: { seed: 0, values: { labour: 1 } } });
  expect(wall.factors).toEqual(measured.final.factors);
  expect(shiftReportMarkdown("partial", wall)).toContain("Seed 0 · 30 Hz · labour=1");
}, 300_000);

test("factor brackets: nominal factors leave the receipt unchanged, a seed repeats exactly, and seeds differ", () => {
  const args = ["--seconds", "5", "--interval", "5", "--record"];
  const plain = runner(...args), nominal = runner(...args, "--factors", factorFile);
  const seeded = runner(...args, "--factors", factorFile, "--seed", "3"), again = runner(...args, "--factors", factorFile, "--seed", "3");
  const other = runner(...args, "--factors", factorFile, "--seed", "4");
  for (const run of [plain, nominal, seeded, again, other]) expect(run.status).toBe(0);
  // Every factor at its nominal value is the shift as written: the same lines, digest included, plus the factors.
  const { factors, ...rest } = JSON.parse(exact(nominal.lines.at(-1)!));
  expect(JSON.stringify(rest)).toBe(exact(plain.lines.at(-1)!));
  expect(exact(nominal.stdout.slice(0, nominal.stdout.lastIndexOf(nominal.lines.at(-1)!)))).toBe(
    exact(plain.stdout.slice(0, plain.stdout.lastIndexOf(plain.lines.at(-1)!))));
  expect(Object.values(factors.how).every((h) => h === "nominal")).toBe(true);
  expect(factors.inactive).toEqual([]);
  expect(seeded.final.factors.seed).toBe(3);
  expect(Object.values(seeded.final.factors.how).every((h) => h === "drawn")).toBe(true);
  expect(again.final.factors).toEqual(seeded.final.factors);
  expect(again.final.digest).toBe(seeded.final.digest);
  expect(exact(again.stdout)).toBe(exact(seeded.stdout));
  expect(other.final.factors.values).not.toEqual(seeded.final.factors.values);
  expect(other.final.digest).not.toBe(seeded.final.digest);
  expect(seeded.final.digest).not.toBe(plain.final.digest);
  // A planar run draws the world-only reading delay but has nothing for it to act on, and says so.
  if (seeded.final.factors.values["read-delay"] !== 0) expect(seeded.final.factors.inactive).toEqual(["read-delay"]);
  // Pinned bracket ends: labour at its high end lengthens every job's labour, recorded as pinned.
  const pinned = runner(...args, "--factors", factorFile, "--at", "labour=high", "--at", "step-rate=32");
  expect(pinned.status).toBe(0);
  expect(pinned.final.factors.values).toMatchObject({ labour: 1.5, "step-rate": 32, tare: 1 });
  expect(pinned.final.mechanicsStepS).toBe(1 / 32);
  expect(pinned.final.ticks).toBe(160);
}, 900_000);

test("labour at its high end lengthens labour but leaves the metered pasta-kettle fill to its flow", () => {
  // Scaled as labour, the fill's 28 s became 42 s, longer than the measured flow runs (~41 s): it never ended.
  const run = runner("--job", "water", "--seconds", "300", "--interval", "300", "--factors", factorFile, "--at", "labour=high");
  expect(run.status).toBe(0);
  expect(run.final.history).toContainEqual(expect.objectContaining({ id: "water" }));
  expect(run.final.pastaFill.receivedKg).toBeGreaterThan(0);
  expect(run.final.factors.values.labour).toBe(1.5);
}, 300_000);

test("the runner refuses malformed factor files and factor flags without a file", () => {
  const dir = process.env.TMPDIR ?? "/tmp", bad = `${dir}/frob-bad-factors-${process.pid}.json`;
  Bun.write(bad, JSON.stringify({ schema: "frob.shift-factors/1", factors: [{ id: "humidity", low: 0, high: 1, nominal: 0,
    provenance: "assumed", source: "not a factor of this shift" }] }));
  for (const [args, why] of [[["--factors", bad], /unknown factor "humidity"/], [["--seed", "3"], /need a --factors file/],
    [["--factors", factorFile, "--at", "labour=9"], /outside \[0.75, 1.5\]/],
    [["--factors", factorFile, "--seed", "-2"], /--seed/]] as const) {
    const run = runner(...args, "--seconds", "1");
    expect(run.status).not.toBe(0);
    expect(run.stderr).toMatch(why);
  }
}, 300_000);

test("the runner refuses physics and delay flags it cannot honour", () => {
  for (const args of [["--physics", "rigid"], ["--read-delay", "2"], ["--physics", "world", "--read-delay", "1.5"],
    ["--physics", "world", "--read-delay", "-1"], ["--stall-s", "0"], ["--torque-readback"], ["--duty-log-dir", ""]]) {
    const run = runner(...args, "--seconds", "1");
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain(args.includes("--read-delay") ? "--read-delay" : args[0]!);
  }
}, 120_000);
