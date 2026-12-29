import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { minestroneIngredients } from "./kitchen/meal_service";
import { GRASP_SURFACE_TOLERANCE_M, PAD_GIVE_M } from "./kitchen/meal_grasp_contacts";
import { shiftReportMarkdown, summarizeShift } from "./kitchen/shift_report";
import { activeJobNote } from "./kitchen/shift_stats";
import { figureJointName } from "./kitchen/world_fleet";
import { readDuty, dutyMarkdown } from "./kitchen/actuator_duty";

const script = new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname;
// Match world_shift.sh for direct children. JavaScriptCore reads this at startup.
const shiftEnv = process.platform === "linux" && process.env.BUN_JSC_useWasmFastMemory === undefined
  ? { ...process.env, BUN_JSC_useWasmFastMemory: "false" } : process.env;

function result(stdout: string, stderr: string, status: number | null) {
  const lines = stdout.split("\n").filter((l) => l.startsWith("{"));
  const final = JSON.parse(lines.at(-1) ?? "{}");
  // An early failure can precede even the first sample. A missed job
  // appends the abort after the receipt, which has the contact details.
  const active = final.aborted ? summarizeShift(stdout).active ?? [] : [];
  const diagnostic = [...active.map(activeJobNote), stderr].join("\n");
  return { status, stdout, stderr, lines, final, diagnostic };
}

/** Run the headless shift runner; its JSON lines and exit status. */
function runner(...args: string[]) {
  const run = spawnSync(process.execPath, [script, ...args],
    { env: shiftEnv, encoding: "utf8", timeout: 600_000, maxBuffer: 1 << 28 });
  return result(run.stdout, run.stderr, run.status);
}

/** The runner's output without the contact solver's wall-clock `ms`, the one value it prints that no run repeats. */
const exact = (stdout: string) => stdout.replace(/,"ms":[0-9.e+-]+/g, "");

function expectPassWithdrawal(run: ReturnType<typeof runner>, food: "pasta" | "soup") {
  const deposit = run.lines.map(line => JSON.parse(line)).find(row =>
    row.newlyCompleted?.some((job: { id: string }) => job.id === food + "-pass"));
  expect(deposit.releases).toContainEqual(expect.objectContaining({ id: "chef-prep", object: food + "-pan" }));
  expect(deposit.passPanClear).toBe(false);
  expect(run.final.passPanClear).toBe(true);
}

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
    if (extra) {
      // --extra-arm-dog must stage quad-arm-02 via cell.addStandbyRobot (stationary at spawn, not patrolling).
      const sample = JSON.parse(run.lines[0]!);
      const quadPose = sample.robots.find(([id]: [string, unknown]) => id === "quad-arm-02")?.[1] as { x: number; y: number };
      const quadDrive = sample.drives.find((d: { id: string }) => d.id === "quad-arm-02") as { subgoal?: { x: number; y: number } };
      expect(quadPose).toBeDefined();
      if (quadDrive?.subgoal) {
        expect(Math.hypot(quadDrive.subgoal.x - quadPose.x, quadDrive.subgoal.y - quadPose.y)).toBeLessThan(0.05);
      }
    }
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
    expect(summarizeShift(run.stdout)).toMatchObject({outcome: "milestone", witnessedJob: "board-setup"});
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
    expectPassWithdrawal(run, "pasta");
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

  test.each(clock === "camera" ? ["P05", "P50"] : ["P05"])(`the %s cook probes the soup and returns the stockpot to its grate on the ${clock} clock`, (preset) => {
    const run = runner("--mode", "one-cook", "--opening", "storage", "--menu", "minestrone",
      "--prep-preset", preset.toLowerCase(), "--clock", clock, "--job", "probe", "--seconds", "6200",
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
    expectPassWithdrawal(run, "soup");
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
  // Job history advances before the fingers have withdrawn. The browser
  // must distinguish that interval from the supported, unheld tray.
  const deposit = run.lines.map(line => JSON.parse(line)).find(row =>
    row.newlyCompleted?.some((job: { id: string }) => job.id === "board"));
  expect(deposit.releases).toContainEqual(expect.objectContaining({id: "optimus-01", object: "produce"}));
  expect(deposit.boardTrayClear).toBe(false);
  expect(run.final.boardTrayClear).toBe(true);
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
  expect(summary.aborted?.error).toContain("Washed tray did not reach the board");
  expect(run.diagnostic).toContain("chef-line produce/collect at cooler");
  expect(run.diagnostic).toContain(run.stderr);
  expect(summary.boardTrip).toMatchObject({ carriedTicks: 0, opposedTicks: 0, support: null });
  expect(shiftReportMarkdown("short", summary)).not.toContain("carried the washed tray");
}, 60_000);

test("an abort before the first sample preserves the assignments at the failing tick", () => {
  const dir = mkdtempSync(`${process.env.BIG_SCRATCH ?? process.env.TMPDIR ?? "/tmp"}/frob-abort-`);
  const run = runner("--mode", "hybrid", "--menu", "minestrone", "--seconds", "0.1", "--record",
    "--body-models", `${dir}/missing/readings.jsonl`);
  expect(run.status).toBe(1);
  expect(run.lines).toHaveLength(1);
  expect(run.final.aborted).toMatchObject({tick: 1, finalChecks: false, error: expect.stringContaining("ENOENT")});
  expect(run.diagnostic).toContain("optimus-01 produce/collect at cooler");
  expect(run.diagnostic).toContain(run.stderr);
  const summary = summarizeShift(run.stdout);
  expect(summary.outcome).toBe("aborted");
  expect(summary.jobs).toEqual([]);
  expect(summary.active).toHaveLength(4);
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
  const duty = await readDuty(dir, summary);
  expect(duty).toHaveLength(102);
  expect(duty.every(j => j.rows === 60 && Math.abs(j.timeS - 2) < .005)).toBe(true);
  expect(duty.filter(j => j.demand)).toHaveLength(74);
  expect(duty.find(j => j.name === "left.knee" && j.id === "g1-01")?.demand?.motor.ratio).toBe(22.5);
  // The nominal 14.3:1 train has two stages. Rounding before computing its rating breaks native replay.
  expect(duty.find(j => j.name === "left.hip.pitch" && j.id === "g1-01")?.continuousNm).toBeCloseTo(23.30, 2);
  const table = dutyMarkdown(summary, duty);
  expect(table).toContain("28 joints have no motor class");
  expect(table).toContain("unitree_g1_7520_22_class");
  expect(table).not.toContain("NaN");
  expect(summary.torques).toEqual(measured.final.world.torques);
  expect(summary.torqueModels).toEqual(measured.final.world.torqueModels);
  const partial = summarizeShift(logged.lines[0]! + '\n{"unfinished":');
  expect(partial).toMatchObject({ outcome: "interrupted", physics: "world", ticks: 1, readDelayTicks: 3, mechanicsStepS: 1 / 30 });
  expect(partial.torques?.["g1-01"]?.["left.knee"]?.peakAt?.tick).toBe(0);
  expect(partial.torqueModels).toEqual(Object.fromEntries(Object.entries(summary.torqueModels ?? {})
    .map(([id, model]) => [id, { ...model, sampledTicks: 1 }])));
  expect(md).toContain("Unloaded model mass 33.34 kg");
  expect(md).toContain("of 102 measured joints exceeded");
  expect(md).not.toContain("low priority");
  expect(md).toContain("left.knee peak");
  expect(summarizeShift(plain.stdout).torques).toBeUndefined();
  expect(md).toContain("| left.knee | 139.00 |");
  for (const [id, count] of [["g1-01", 29], ["optimus-01", 54], ["quad-arm-01", 19]] as const) {
    const model = summary.torqueModels?.[id];
    expect(model).toMatchObject({ sampledTicks: 60, jointCount: count });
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
  expect(run.status, run.diagnostic).toBe(0);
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
    expect(run.final.temperaturesC).toMatchObject({ soup: expect.any(Number), pasta: expect.any(Number) });
    expect(summarizeShift(run.lines.at(-1)!).temperaturesC).toEqual(run.final.temperaturesC);
    const first = summarizeShift(run.lines[0]! + '\n{"unfinished":');
    expect(first).toMatchObject({ outcome: "interrupted", physics: "world", menu: "minestrone", mode: "hybrid",
      readDelayTicks: 3, mechanicsStepS: 1 / 30, ticks: 1 });
    expect(first.factors).toEqual(run.final.factors);
  }
  expect(measured.final.digest).toBe(plain.final.digest);
  expect(measured.final.safety).toEqual(plain.final.safety);
  expect(measured.final.world).toEqual(plain.final.world);
  const partial = summarizeShift(measured.lines[0]! + '\n{"unfinished":');
  expect(partial.factors).toMatchObject({ seed: 0, values: { labour: 1 } });
  expect(shiftReportMarkdown("partial", partial)).toContain("Seed 0 · 30 Hz · labour=1");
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

test("the fourth Optimus joins the hybrid roster before the first tick and counts toward staffed hours", () => {
  const args = ["--opening", "storage", "--menu", "minestrone", "--seconds", "0.1"];
  const run = runner(...args, "--mode", "hybrid", "--extra-optimus");
  expect(run.status, run.stderr).toBe(0);
  const ids = JSON.parse(run.lines[0]!).robots.map(([id]: [string, unknown]) => id);
  expect(ids).toHaveLength(4);
  expect(ids.includes("optimus-02")).toBe(true);
  expect(run.final.extraOptimus).toEqual({ id: "optimus-02", jobs: [] });
  expect(run.final.staffedHours.robots * 3600).toBeCloseTo(ids.length * run.final.elapsed, 8);
  const invalidMode = runner(...args, "--mode", "human", "--extra-optimus");
  expect(invalidMode.status).not.toBe(0);
  expect(invalidMode.stderr).toContain("--extra-optimus requires --mode hybrid");
  expect(invalidMode.lines).toHaveLength(0);
  const both = runner(...args, "--mode", "hybrid", "--extra-arm-dog", "--extra-optimus");
  expect(both.status).not.toBe(0);
  expect(both.stderr).toContain("Choose at most one extra robot flag");
}, 60_000);

test("replaying the b5ba5439 unaligned Optimus approach rejects zero-reduction accepted steps, reports the blocked joint, and preserves a genuinely held load", async () => {
  const [{ Quaternion, Scene, Vector3 }, { GLTFLoader }, { MeshoptDecoder }, { addPack }, { initKitchenWasm },
    { KitchenCadFleet }, { CommissaryFleetController, manifestFromKitchenFiles }, { ServiceContacts },
    { MealProps }, { KitchenMealService, mealStations }, { measureKitchenLab, withColdChain, withRangeBurners },
    thermal, { MealWorkcell }, { parseStaffManifest }] = await Promise.all([
    import("three"),
    import("three/addons/loaders/GLTFLoader.js"),
    import("three/addons/libs/meshopt_decoder.module.js"),
    import("./figures/three-kit"),
    import("./kitchen/badas_edge"),
    import("./kitchen/body_mesh"),
    import("./kitchen/lie_fleet"),
    import("./kitchen/meal_contacts"),
    import("./kitchen/meal_props"),
    import("./kitchen/meal_service"),
    import("./kitchen/meal_thermal"),
    import("../static/kitchen/thermal/fs_kitchen_engine.js"),
    import("./kitchen/meal_workcell"),
    import("./kitchen/kitchen_staff"),
  ]);
  const read = (name: string) => Bun.file(new URL("../static/kitchen/" + name, import.meta.url));
  await MeshoptDecoder.ready;
  addPack(
    "g1",
    new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()),
    MeshoptDecoder,
  );
  const loader = new GLTFLoader();
  const modelBytes = await read("assets/commissary_catering_3200.glb").arrayBuffer();
  const hardwareBytes = await read("fixtures/equipment_contacts.glb").arrayBuffer();
  const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
  const metadata = await read("assets/commissary_catering_3200.site_metadata.json").json();
  const { installEquipmentContacts } = await import(new URL("../static/kitchen/equipment.mjs", import.meta.url).href);
  const { createKitchenMovers, addRichKitchenProps } = await import(new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href);
  expect(await initKitchenWasm()).not.toBeNull();
  thermal.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
  const twin = await import(new URL("../static/kitchen/twin/frob_kitchen_twin.js", import.meta.url).href);
  twin.initSync({ module: await read("twin/frob_kitchen_twin_bg.wasm").arrayBuffer() });
  const cold = await import(new URL("../static/kitchen/twin/frob_kitchen_cold.js", import.meta.url).href);
  cold.initSync({ module: await read("twin/frob_kitchen_cold_bg.wasm").arrayBuffer() });
  const rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());

  // Verify the recorded b5ba5439 render-frame delta (~144.36 mm) from its actual target and wrist frames.
  const recordedTarget = new Vector3(10.8095, 0.8140, -2.3210);
  const recordedWrist = new Vector3(10.6703, 0.8516, -2.3151);
  expect(recordedWrist.distanceTo(recordedTarget) * 1000).toBeCloseTo(144.31, 1);

  const buildCell = async () => {
    const model = (await loader.parseAsync(modelBytes.slice(0), "")).scene;
    const hardware = await loader.parseAsync(hardwareBytes.slice(0), "");
    installEquipmentContacts(model, manifest, hardware.scene);
    const lab = withColdChain(withRangeBurners(measureKitchenLab(thermal), twin, {}), cold);
    const stations = mealStations(manifest.fixtures);
    const scene = new Scene();
    scene.add(model);
    const movers = createKitchenMovers(model, manifest);
    scene.add(movers.rack);
    const room = manifest.room_shell;
    const equipment = addRichKitchenProps(scene, room.width_m, room.depth_m, room.ceiling_height_m);
    const contacts = new ServiceContacts(model, movers, equipment, manifest.fixtures);
    const cadFleet = new KitchenCadFleet();
    scene.add(cadFleet.group);
    const controller = new CommissaryFleetController(manifestFromKitchenFiles(metadata, manifest), "service");
    const props = await MealProps.load(
      stations,
      async (id) => (await loader.parseAsync(await read("meal/" + id + ".glb").arrayBuffer(), "")).scene,
    );
    const cell = new MealWorkcell({ scene, controller, cadFleet, contacts, manifest }, stations, rigs, lab, props);
    const batch = new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage");
    cell.start("hybrid", "minestrone", batch);
    const opt2 = cell.addStandbyRobot("optimus");
    for (const id of ["board-setup", "produce", "base", "water", "beans"] as const) batch.completed.add(id);
    batch.lots.base.at = "soup";
    batch.lots.beans.at = "soup";
    batch.lots.produce.at = "sink";
    batch.assignments.clear();
    batch.assignments.set(opt2, { id: "dry", worker: opt2, phase: "collect", progress: 0, station: "pantry" });
    for (const r of controller.robots) {
      if (r.id === opt2) continue;
      r.pose = { t: [7.16, r.id === "quad-arm-01" ? 1.53 : r.id === "optimus-01" ? 5.5 : 8.5, 0], q: [0, 0, 0, 1] };
      r.yaw_rad = 0;
      controller.setTaskPath(r.id, [r.pose.t], "Hold");
    }
    return { cell, batch, controller, cadFleet, contacts, props, opt2 };
  };

  const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 };
  const dt = 1 / 30;

  // Part 1: Replay the b5ba5439 unaligned chassis (34.03 mm from (10.8095, 1.9310), zero shoulder offset, zero waist lean).
  {
    const { cell, batch, controller, cadFleet, opt2 } = await buildCell();
    const b5baDock: [number, number] = [10.8095, 1.9310];
    const b5baBase: [number, number] = [10.8095, 1.9310 - 0.03403];
    const r2 = controller.robots.find((r) => r.id === opt2)!;
    r2.pose = { t: [b5baBase[0], b5baBase[1], 0], q: [0, 0, Math.SQRT1_2, Math.SQRT1_2] };
    r2.yaw_rad = Math.PI / 2;
    const origSetTaskPath = controller.setTaskPath.bind(controller);
    controller.setTaskPath = (id, waypoints, label, docking) => {
      if (id === opt2 && batch.assignments.get(opt2)?.id === "dry" && batch.assignments.get(opt2)?.phase === "collect") {
        (cell as unknown as { docks: Map<string, [number, number]> }).docks.set(opt2, b5baDock);
        return origSetTaskPath(id, [[b5baDock[0], b5baDock[1], 0]], label, { yaw: Math.PI / 2, toleranceM: 0.035 });
      }
      return origSetTaskPath(id, waypoints, label, docking);
    };
    const origSetWorkTarget = cadFleet.setWorkTarget.bind(cadFleet);
    cadFleet.setWorkTarget = (id, target, opening, stepS, pitch, opts) => {
      if (id === opt2) return origSetWorkTarget(id, target, opening, stepS, 0, { ...opts, precision: undefined, attitude: undefined });
      return origSetWorkTarget(id, target, opening, stepS, pitch, opts);
    };

    let pkt = controller.snapshot();
    let acceptedOneNoReductionTicks = 0;
    let blockedJointTicks = 0;
    let limitingJoint = "";
    let peakRenderErrMm = 0;
    const hand = new Vector3();
    for (let k = 0; k < 420; k++) {
      cell.beforeStep(dt, pkt);
      pkt = controller.step(dt, idle);
      cell.afterStep(pkt);
      const snap = cell.snapshot()!;
      const a = snap.assignments.find((x) => x.id === "dry");
      if (a?.worker === opt2 && a.approachStage === 2) {
        expect(a.handReady).toBe(false);
        expect(batch.lots["dry-pasta"].holder).toBeNull();
        expect(batch.completed.has("dry")).toBe(false);
        if (cadFleet.readToolFrame(opt2, hand, new Quaternion())) {
          const errMm = hand.distanceTo(recordedTarget) * 1000;
          peakRenderErrMm = Math.max(peakRenderErrMm, errMm);
          if (a.accepted === 1 && a.blocking === null && errMm > 125) acceptedOneNoReductionTicks++;
        }
        if (a.jointMargins && a.jointMargins.minMarginRad <= 0.05) {
          blockedJointTicks++;
          limitingJoint = a.jointMargins.limitingJoint;
        }
      }
      if (batch.pickupHandoffs.length > 0) break;
    }
    expect(peakRenderErrMm).toBeGreaterThan(125);
    expect(peakRenderErrMm).toBeLessThan(165);
    expect(acceptedOneNoReductionTicks).toBeGreaterThan(30);
    expect(blockedJointTicks).toBeGreaterThan(30);
    expect(limitingJoint).toBe("left.shoulder.yaw");
    expect(batch.lots["dry-pasta"].holder).toBeNull();
    expect(batch.completed.has("dry")).toBe(false);
    expect(batch.pickupHandoffs).toContainEqual(expect.objectContaining({
      job: "dry",
      worker: opt2,
      fixture: "kinematic:shelving-pack-1:left.shoulder.yaw",
    }));
  }

  // Part 2: Positive aligned pickup + genuinely held load negative (a stationary held tray is never refused or dropped).
  {
    const { cell, batch, controller, cadFleet, contacts, props, opt2 } = await buildCell();
    const alignedDock: [number, number] = [10.9995, 1.871];
    const r2 = controller.robots.find((r) => r.id === opt2)!;
    r2.pose = { t: [alignedDock[0], alignedDock[1], 0], q: [0, 0, Math.SQRT1_2, Math.SQRT1_2] };
    r2.yaw_rad = Math.PI / 2;
    let pkt = controller.snapshot();
    let heldAtTick = -1;
    for (let k = 0; k < 360; k++) {
      cell.beforeStep(dt, pkt);
      pkt = controller.step(dt, idle);
      cell.afterStep(pkt);
      if (batch.lots["dry-pasta"].holder === opt2 && batch.assignments.get(opt2)?.phase === "deliver") {
        heldAtTick = k;
        break;
      }
    }
    expect(heldAtTick).toBeGreaterThan(0);
    expect(batch.pickupHandoffs).toEqual([]);
    expect(contacts.grasp.opposedPinch(opt2, "dry-pasta", cadFleet)).toBe(true);
    expect(props.loadFor(batch, opt2)).not.toBeNull();

    // Keep the carrier stationary for > 8 s while genuinely holding dry-pasta: custody must remain intact.
    const holdPose = { t: [...r2.pose.t] as [number, number, number], q: [...r2.pose.q] as [number, number, number, number] };
    const holdYaw = r2.yaw_rad;
    for (let k = 0; k < 270; k++) {
      r2.pose = { t: [...holdPose.t], q: [...holdPose.q] };
      r2.yaw_rad = holdYaw;
      controller.setTaskPath(opt2, [holdPose.t], "Hold under load", { yaw: holdYaw, toleranceM: 0.035 });
      cell.beforeStep(dt, pkt);
      pkt = controller.step(dt, idle);
      cell.afterStep(pkt);
      expect(batch.lots["dry-pasta"].holder).toBe(opt2);
      expect(props.loadFor(batch, opt2)).not.toBeNull();
    }
    expect(batch.pickupHandoffs).toEqual([]);
    expect(contacts.grasp.opposedPinch(opt2, "dry-pasta", cadFleet)).toBe(true);
  }
}, 240_000);

test("the cold four-robot hybrid roster delivers dry pasta via Optimus-02 after P95 beans and retains the three-robot quad-arm positive control", () => {
  const fourRobot = runner("--mode", "hybrid", "--opening", "storage", "--menu", "minestrone",
    "--extra-optimus", "--clock", "camera", "--job", "dry", "--seconds", "240", "--interval", "60");
  expect(fourRobot.status, fourRobot.stderr).toBe(0);
  expect(fourRobot.final.extraOptimus).toEqual({ id: "optimus-02", jobs: ["dry"] });
  expect(fourRobot.final.history).toContainEqual(expect.objectContaining({ id: "beans", worker: "chef-line" }));
  expect(fourRobot.final.history).toContainEqual(expect.objectContaining({ id: "dry", worker: "optimus-02" }));
  const optTrip = fourRobot.final.dryPastaTrayTrip;
  expect(optTrip).toMatchObject({ worker: "optimus-02", prop: "dry-pasta", station: "pasta", handClear: true, neighborContacts: 0 });
  expect(optTrip.heldTicks).toBeGreaterThan(30);
  expect(optTrip.opposedTicks).toBe(optTrip.heldTicks);
  expect(optTrip.support.normalZ).toBeGreaterThan(0.88);
  expect(Math.abs(optTrip.support.gapM)).toBeLessThanOrEqual(0.002);

  const quadControl = runner("--mode", "hybrid", "--opening", "storage", "--menu", "minestrone",
    "--clock", "camera", "--job", "dry", "--seconds", "240", "--interval", "60");
  expect(quadControl.status, quadControl.stderr).toBe(0);
  expect(quadControl.final.history).toContainEqual(expect.objectContaining({ id: "dry", worker: "quad-arm-01" }));
  const quadTrip = quadControl.final.dryPastaTrayTrip;
  expect(quadTrip).toMatchObject({ worker: "quad-arm-01", prop: "dry-pasta", station: "pasta", neighborContacts: 0 });
  expect(quadTrip.heldTicks).toBeGreaterThan(30);
  expect(quadTrip.opposedTicks).toBe(quadTrip.heldTicks);
  expect(quadTrip.support.normalZ).toBeGreaterThan(0.88);
  expect(Math.abs(quadTrip.support.gapM)).toBeLessThanOrEqual(0.002);
  expect(quadControl.final.pickupHandoffs.filter((h: { job: string }) => h.job === "dry")).toEqual([]);
}, 600_000);

test("the runner refuses physics and delay flags it cannot honour", () => {
  for (const args of [["--physics", "rigid"], ["--read-delay", "2"], ["--physics", "world", "--read-delay", "1.5"],
    ["--physics", "world", "--read-delay", "-1"], ["--stall-s", "0"], ["--torque-readback"], ["--duty-log-dir", ""]]) {
    const run = runner(...args, "--seconds", "1");
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain(args.includes("--read-delay") ? "--read-delay" : args[0]!);
  }
}, 120_000);

test("MealWorkcell.start clears active robot workGrip poses, work contacts, and acceptedTool across shift restarts", async () => {
  const { Scene, Vector3 } = await import("three");
  const { GLTFLoader } = await import("three/addons/loaders/GLTFLoader.js");
  const { KitchenCadFleet } = await import("./kitchen/body_mesh");
  const { CommissaryFleetController, manifestFromKitchenFiles } = await import("./kitchen/lie_fleet");
  const { parseStaffManifest } = await import("./kitchen/kitchen_staff");
  const { MealWorkcell } = await import("./kitchen/meal_workcell");
  const { ServiceContacts } = await import("./kitchen/meal_contacts");
  const { MealProps } = await import("./kitchen/meal_props");
  const { KitchenMealService, mealStations } = await import("./kitchen/meal_service");
  const { measureKitchenLab } = await import("./kitchen/meal_thermal");
  const thermal = await import("../static/kitchen/thermal/fs_kitchen_engine.js");

  const dir = new URL("../static/kitchen/", import.meta.url);
  const read = (p: string) => Bun.file(new URL(p, dir));
  const loader = new GLTFLoader();
  const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
  const metadata = await read("assets/commissary_catering_3200.site_metadata.json").json();
  const rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
  thermal.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
  const lab = measureKitchenLab(thermal);
  const stations = mealStations(manifest.fixtures);
  const scene = new Scene();
  const cadFleet = new KitchenCadFleet();
  scene.add(cadFleet.group);
  const controller = new CommissaryFleetController(manifestFromKitchenFiles(metadata, manifest), "service");
  const props = await MealProps.load(
    stations,
    async (id) => (await loader.parseAsync(await read("meal/" + id + ".glb").arrayBuffer(), "")).scene,
  );
  const contacts = new ServiceContacts(scene);
  const cell = new MealWorkcell({ scene, controller, cadFleet, contacts, manifest }, stations, rigs, lab, props);
  try {
    cell.start("hybrid", "minestrone", "storage");
    const syncCad = () => {
      const pkt = controller.snapshot();
      cadFleet.sync(pkt.robots, pkt.focal_robot, null, false);
      cadFleet.group.updateMatrixWorld(true);
    };
    syncCad();
    const opt = controller.robots.find((r) => r.id === "optimus-01")!;
    const vis = cadFleet.visuals.get(opt.id)!;
    const target = vis.container.localToWorld(new Vector3(0.42, 1.0, -0.22));
    for (let k = 0; k < 30; k++) cadFleet.setWorkTarget(opt.id, target, 0.024, 1 / 30, -0.2);
    cadFleet.observeWorkContacts(opt.id, [{
      a: { agent: opt.id, link: "right.forearm", shape: 0 },
      b: { agent: opt.id, link: "torso", shape: 0 },
      toi: 0,
      pass: 0,
      gap_m: -0.002,
      point: [0, 0, 0],
      normal: [1, 0, 0],
    }]);
    (cell as unknown as { acceptedTool: Map<string, InstanceType<typeof Vector3>> }).acceptedTool.set(opt.id, target.clone());
    expect(cadFleet.workArmAngles(opt.id)).not.toBeNull();
    expect(cadFleet.visuals.get(opt.id)!.selfContacts?.length).toBeGreaterThan(0);

    // Restart directly via start() (as the UI "Restart service" button does, without calling stop()).
    cell.start("hybrid", "minestrone", new KitchenMealService(stations, lab, "hybrid", "minestrone", "storage"));
    syncCad();
    expect(cadFleet.workArmAngles(opt.id)).toBeNull();
    expect(cadFleet.saveWorkGrip(opt.id)?.activeMask).toBe(0);
    expect(cadFleet.visuals.get(opt.id)!.selfContacts ?? []).toEqual([]);
    expect(cadFleet.visuals.get(opt.id)!.fixtureContacts ?? []).toEqual([]);
    expect((cell as unknown as { acceptedTool: Map<string, InstanceType<typeof Vector3>> }).acceptedTool.size).toBe(0);

    // Adding an extra quad-arm via addStandbyRobot stages it in Service staging and registers its waiting bay.
    const extraId = cell.addStandbyRobot("quad-arm");
    const extraRobot = controller.snapshot().robots.find((r) => r.id === extraId)!;
    expect(extraRobot.mission_leg).toBe("Service staging");
    expect(extraRobot.planned_path_m).toHaveLength(1);
    expect(extraRobot.planned_path_m[0]![0]).toBeCloseTo(extraRobot.pose_blender_m.x, 6);
    expect(extraRobot.planned_path_m[0]![1]).toBeCloseTo(extraRobot.pose_blender_m.y, 6);
    expect((cell as unknown as { waiting: Map<string, [number, number]> }).waiting.has(extraId)).toBe(true);
  } finally {
    cell.dispose();
  }
}, 60_000);

test("MealWorkcell.stop clears acceptedStaff and contact-world agents, and dispose frees an owned range twin", async () => {
  const { Scene } = await import("three");
  const { GLTFLoader } = await import("three/addons/loaders/GLTFLoader.js");
  const { KitchenCadFleet } = await import("./kitchen/body_mesh");
  const { CommissaryFleetController, manifestFromKitchenFiles } = await import("./kitchen/lie_fleet");
  const { parseStaffManifest } = await import("./kitchen/kitchen_staff");
  const { MealWorkcell } = await import("./kitchen/meal_workcell");
  const { ServiceContacts } = await import("./kitchen/meal_contacts");
  const { MealProps } = await import("./kitchen/meal_props");
  const { mealStations } = await import("./kitchen/meal_service");
  const { measureKitchenLab, withRangeBurners } = await import("./kitchen/meal_thermal");
  const thermal = await import("../static/kitchen/thermal/fs_kitchen_engine.js");

  const dir = new URL("../static/kitchen/", import.meta.url);
  const read = (p: string) => Bun.file(new URL(p, dir));
  const loader = new GLTFLoader();
  const manifest = await read("assets/commissary_catering_3200.scene3d.v1.json").json();
  const metadata = await read("assets/commissary_catering_3200.site_metadata.json").json();
  const rigs = parseStaffManifest(await read("staff/staff_rig_manifest.json").json());
  thermal.initSync({ module: await read("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer() });
  const baseLab = measureKitchenLab(thermal);
  const stations = mealStations(manifest.fixtures);
  const makeTrackedLab = () => {
    let freeCalls = 0;
    const fakeBindings = {
      KitchenTwin: class {
        add_burner() { return 0; }
        step_burner() { return new Float64Array(9); }
        free() { freeCalls++; }
      },
    } as unknown as Parameters<typeof withRangeBurners>[1];
    const tracked = withRangeBurners(baseLab, fakeBindings);
    return { lab: tracked, freeCalls: () => freeCalls };
  };

  const idle = { source: "idle", frame_seq: 0, latency_ms: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0 };
  const owned = makeTrackedLab();
  const scene = new Scene();
  const cadFleet = new KitchenCadFleet();
  scene.add(cadFleet.group);
  const controller = new CommissaryFleetController(manifestFromKitchenFiles(metadata, manifest), "service");
  const props = await MealProps.load(
    stations,
    async (id) => (await loader.parseAsync(await read("meal/" + id + ".glb").arrayBuffer(), "")).scene,
  );
  const contacts = new ServiceContacts(scene);
  const cell = new MealWorkcell({ scene, controller, cadFleet, contacts, manifest }, stations, rigs, owned.lab, props, undefined, true);
  cell.start("hybrid", "minestrone", "storage");
  let pkt = controller.snapshot();
  for (let i = 0; i < 2; i++) {
    cell.beforeStep(1 / 30, pkt);
    pkt = controller.step(1 / 30, idle);
    cell.afterStep(pkt);
  }
  expect(cell.acceptedStaff.length).toBeGreaterThan(0);
  const staffIds = cell.acceptedStaff.map((s) => s.staff_id);
  for (const sid of staffIds) expect(contacts.world.hasAgent(sid)).toBe(true);
  expect(contacts.world.hasAgent("produce")).toBe(true);

  cell.stop();
  expect(cell.acceptedStaff).toEqual([]);
  for (const sid of staffIds) expect(contacts.world.hasAgent(sid)).toBe(false);
  expect(contacts.world.hasAgent("produce")).toBe(false);
  expect(owned.freeCalls()).toBe(0);

  cell.dispose();
  expect(owned.freeCalls()).toBe(1);
  expect(() => owned.lab.range!["20qt"].step({ temperatureC: 22, waterKg: 1, solidsJK: 500 }, 1, 1))
    .toThrow("finished kitchen shift");

  // Caller-owned lab (default ownsLab = false) must NOT be disposed when a workcell is disposed.
  const shared = makeTrackedLab();
  const cellShared = new MealWorkcell({ scene: new Scene(), controller, cadFleet, contacts: new ServiceContacts(new Scene()), manifest },
    stations, rigs, shared.lab, props);
  cellShared.dispose();
  expect(shared.freeCalls()).toBe(0);
  shared.lab.disposeRange?.();
  expect(shared.freeCalls()).toBe(1);
}, 60_000);

test("kitchen_service_mechanics and kitchen_shift_divergence CLI reject empty/non-finite flags and omit blank body-models lines", async () => {
  const { mkdtempSync, existsSync, readFileSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const mech = new URL("./kitchen_service_mechanics.ts", import.meta.url).pathname;
  const div = new URL("./kitchen_shift_divergence.ts", import.meta.url).pathname;

  const run = async (script: string, args: string[]) => {
    const proc = Bun.spawn([process.execPath, script, ...args], { stdout: "pipe", stderr: "pipe" });
    return await proc.exited;
  };

  // 1) Empty string flags & non-finite --stall-s must fail loudly rather than silently degrading.
  const mechCases = [
    ["--job", ""],
    ["--physics", "world", "--world-module", ""],
    ["--physics", "world", "--stance-log", ""],
    ["--factors", ""],
    ["--body-models", ""],
    ["--factors", "missing.json", "--seed", ""],
    ["--factors", "missing.json", "--seed", "   "],
    ["--stall-s", "Infinity"],
  ];
  const divCases = [
    ["a.jsonl", "b.jsonl", "--bands", ""],
    ["a.jsonl", "b.jsonl", "--out", ""],
    ["a.jsonl", "b.jsonl", "--labels", ""],
  ];

  // 3) Zero-robot --mode human with --body-models must not emit blank "\n" lines.
  const dir = mkdtempSync(join(tmpdir(), "frob-body-models-"));
  try {
    const bm = join(dir, "body_models.jsonl");
    const [mechExits, divExits, humanExit] = await Promise.all([
      Promise.all(mechCases.map((args) => run(mech, args))),
      Promise.all(divCases.map((args) => run(div, args))),
      run(mech, ["--mode", "human", "--seconds", "0.5", "--body-models", bm]),
    ]);
    for (const code of mechExits) expect(code).not.toBe(0);
    for (const code of divExits) expect(code).toBe(2);
    expect(humanExit).toBe(0);
    if (existsSync(bm)) {
      const content = readFileSync(bm, "utf8");
      expect(content).toBe("");
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}, 60_000);
