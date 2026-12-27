import { expect, test } from "bun:test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { dutyMarkdown, openDutyLog, readDuty, WindingDemand } from "./actuator_duty";
import { shiftReportMarkdown, summarizeShift } from "./shift_report";
import { noSlip, parseFloorZones } from "./floor_zones";
import { decodeMotorDuty } from "./frankensim_world";
import { runOutputs, worldSegmentObserved } from "./shift_stats";

const fall = { tick: 3876, t: 129.2, robot: "optimus-01", archetype: "optimus", job: "produce", leg: "Collect chilled vegetables",
  link: "right.knee", linkZ: 0.27, bumper: { forceN: 0, link: null, with: null }, baseZ: 0.58, tiltDeg: 36.7, payloadKg: 2.2,
  recoveredTick: null, signs: [{ kind: "straight leg" as const, tick: 3816, at: "left.knee", worst: 0.02 }], before: [] };
const counter = { total: 0, firstTick: null, lastTick: null };
const world = { falls: [fall], fallenAtEnd: ["optimus-01"], qpFailures: { total: 2, byRobot: {} }, splitSubsteps: counter,
  contactsCulled: { total: 7, firstTick: 10, lastTick: 90 }, narrowphaseErrors: counter, builds: 1,
  coverage: { worldRobotTicks: 300, scaledTicks: 30, scaledByNonWorldTicks: 3, fraction: 0.01, byRobot: {}, byBody: { "chef-prep": 3 } } };
const periodic = { t: 120, jobs: ["board-setup"], newlyCompleted: [{ id: "board-setup", atS: 25.4, worker: "chef-prep" }], temperaturesC: { soup: 22, pasta: 18 } };
const final = { mode: "hybrid", menu: "minestrone", elapsed: 1500, jobs: ["board-setup"], history: [{ id: "board-setup", atS: 25.4, worker: "chef-prep" }],
  portions: { soup: 0, pasta: 0, broccoli: 0 }, staffedHours: { cooks: 1, robots: 2 }, workHours: { cooks: 0.5, robots: 0.25 },
  carriedSoupSpilledKg: 0.25, soupTransfer: { spilledKg: 0.5, probeC: null }, pastaTransfer: { spilledTotalKg: 1, spilledHeatJ: 9 },
  physics: "world", readDelayTicks: 2, ticks: 9000, digest: "0123456789abcdef", stall: null, world };
const log = (...lines: unknown[]) => lines.map((l) => JSON.stringify(l)).join("\n") + "\n";

test("paired winding reports preserve the two motors, interrupted builds and the final failed job", () => {
  const names = ["left_ankle_pitch_joint+left_ankle_roll_joint/A", "left_ankle_pitch_joint+left_ankle_roll_joint/B"];
  const raw = new Float64Array([5, 42, 48, 0, .1, .004, 5, 97, 107, 1, 2, .02]);
  const motors = decodeMotorDuty(names, raw);
  expect(motors[0]).toEqual({ motor: names[0]!, timeS: 5, windingC: 42, peakC: 48,
    deratedS: 0, voltageLimitedS: .1, clippedS: .004 });
  expect(motors[1]?.deratedS).toBe(1);
  const drivetrains = { mapping: "assumed", includesPlacement: true, wallS: 4.5,
    robots: [{ id: "g1", archetype: "g1", build: 1, motors }] };
  const sample = { ...periodic, worldReadback: { ticks: 150, drivetrains } };
  const stopped = summarizeShift(log(sample));
  expect(stopped.outcome).toBe("interrupted");
  expect(stopped.drivetrains).toEqual(drivetrains);
  const failed = summarizeShift(log(sample, { physics: "world", world, drivetrains, digest: "d2", ticks: 151,
    aborted: { t: 121, tick: 151, error: "contact", finalChecks: false },
    completedBeforeAbort: [...periodic.newlyCompleted, { id: "wash", atS: 120.5, worker: "g1" }],
    portions: { soup: 2 }, assignments: [{ id: "board", worker: "g1", phase: "deliver", progress: .4 }] }));
  expect(failed.outcome).toBe("aborted");
  expect(failed.jobs.map(j => j.id)).toEqual(["board-setup", "wash"]);
  expect(failed.portions).toEqual({ soup: 2 });
  const report = shiftReportMarkdown("D2", failed);
  expect(report).toContain(names[0]! + " | 5.000 | 42.000 | 48.000 | 0.000 | 0.100 | 0.004");
  expect(report).toContain(names[1]! + " | 5.000 | 97.000 | 107.000 | 1.000 | 2.000 | 0.020");
  expect(summarizeShift(log({ ...final, drivetrains })).drivetrains).toEqual(drivetrains);
  expect(shiftReportMarkdown("off", summarizeShift(log(final)))).not.toContain("Coupled drivetrains");
});

test("motor duty rejects missing, repeated, nonfinite and impossible motor data", () => {
  expect(() => decodeMotorDuty([], new Float64Array())).toThrow();
  expect(() => decodeMotorDuty(["hip", "hip"], new Float64Array(12))).toThrow();
  for (const row of [[1, 2], [1, NaN, 0, 0, 0, 0], [1, 25, 24, 0, 0, 0], [1, 25, 25, 2, 0, 0]]) {
    expect(() => decodeMotorDuty(["hip"], new Float64Array(row))).toThrow();
  }
});
const breach = { schema: "frob.e2elog/1", script: "envelope", event: "assert", status: "fail", name: "envelope:wall_time" };

test("winding demand follows the analytic stall lag and signed back-EMF over unequal steps", () => {
  const motor = { name: "analytic", ratio: 2, kt: .5, amps: 3, ohm: 2, busV: 12, thermalKPerW: 4, capacityJPerK: 5, derateC: 75 };
  const winding = new WindingDemand(motor);
  for (let i = 0; i < 1000; i++) winding.step(i % 2 ? .025 : .015, 3, 0);
  // 3 A at stall, 18 W dissipation, thermal time constant 20 s.
  expect(winding.copperJ).toBeCloseTo(360, 9);
  expect(winding.peakC).toBeCloseTo(25 + 72 * (1 - Math.exp(-1)), 9);
  expect(winding.worstWindowNm).toBeCloseTo(3, 9);
  expect(winding.hotS).toBe(0);
  winding.step(10, 3, -10);
  expect(winding.hotS).toBe(10);
  expect(winding.overVoltageS).toBe(0);
  winding.step(.25, 3, 10);
  expect(winding.overVoltageS).toBe(.25);
  winding.step(20, 0, 0);
  expect(winding.temperatureC).toBeCloseTo(25 + (winding.peakC - 25) * Math.exp(-1), 9);

  const intermittent = new WindingDemand(motor);
  intermittent.step(15, 0, 0);
  expect(intermittent.worstWindowNm).toBeUndefined();
  intermittent.step(5, -4, 0);
  expect(intermittent.worstWindowNm).toBe(2);
  intermittent.step(15, 6, 0);
  expect(intermittent.worstWindowNm).toBeCloseTo(Math.sqrt(31), 9);
  for (let i = 0; i < 10000; i++) intermittent.step(.125, 0, 0);
  expect(intermittent.worstWindowNm).toBeCloseTo(Math.sqrt(31), 9);

  // Non-positive dt or non-finite inputs must throw without poisoning accumulated thermal state.
  const tempBefore = intermittent.temperatureC, copperBefore = intermittent.copperJ;
  for (const [badDt, badTau, badVel] of [[0, 1, 0], [-0.1, 1, 0], [NaN, 1, 0], [Infinity, 1, 0], [0.1, NaN, 0], [0.1, 1, Infinity]] as const) {
    expect(() => intermittent.step(badDt, badTau, badVel)).toThrow(RangeError);
  }
  expect(intermittent.temperatureC).toBe(tempBefore);
  expect(intermittent.copperJ).toBe(copperBefore);
});

test("joint duty uses physical spans across rebuilds and refuses partial, reordered or foreign traces", async () => {
  const dir = mkdtempSync(join(tmpdir(), "frob-duty-check-"));
  const model = { archetype: "quad-arm", jointCount: 1, sampledTicks: 4 };
  const joint = { effortNm: 48, peakNm: 11, peakRatio: 11 / 48, overS: 0, energyJ: 4 };
  const coverage = { ...world.coverage, worldRobotTicks: 4, byRobot: { dog: { ticks: 4, scaled: 0, byNonWorld: 0 } } };
  const shift = summarizeShift(log({ ...final, elapsed: 601, heatOnly: 600, ticks: 4,
    world: { ...world, coverage, torqueModels: { dog: model }, torques: { dog: { hip: joint } } } }));
  const meta = { robot: "dog", archetype: "quad-arm", joints: ["hip"], effortNm: [48], rows: 2,
    firstS: .125, lastS: .5, columns: ["t", "span", "hip:q", "hip:qd", "hip:tau", "hip:peak", "hip:energy"] };
  const data = new Float32Array([.125, .125, 0, 1, 6, 11, 1, .5, .375, 0, -2, -10, 10, 1]);
  for (const n of [1, 2]) {
    await Bun.write(join(dir, `dog.${n}.json`), JSON.stringify(meta));
    await Bun.write(join(dir, `dog.${n}.f32`), data);
  }
  expect(() => openDutyLog(dir)).toThrow("fresh");
  const rows = await readDuty(dir, shift);
  expect(rows).toHaveLength(1);
  expect(rows[0]).toMatchObject({ timeS: 1, rows: 4, peakNm: 11, peakSpeed: 2, energyJ: 4 });
  expect(rows[0]!.rmsNm).toBeCloseTo(Math.sqrt(84), 9);
  const demand = rows[0]!.demand!;
  expect(demand.copperJ).toBeCloseTo(84 * .18 / (.118 * 6.33) ** 2, 9);
  const md = dutyMarkdown(shift, rows);
  expect(md).toContain("600.0 s with the world parked");
  expect(md).toContain("1 of 1 mapped joints");
  expect(md).toContain("No joint has enough recorded time");
  expect(md).toContain("First-order demand");
  const native = { robot: "dog", archetype: "quad-arm", joint: "hip", effortNm: 48,
    preset: "unitree_go2_qdd_hip_class", presetProvenance: "generic", mapping: "assumed: test",
    timeS: 1, peakTauNm: 10, rmsNm: 9.165, continuousNm: 8.59, rmsCurrentA: 12, maxWindingC: 29,
    copperJ: 30, deratedS: 0, voltageLimitedS: .02, clippedS: .04, worstThermalWindowRmsNm: 0 };
  const report = dutyMarkdown(shift, rows, log(native));
  expect(report).toContain("FrankenSim drivetrain replay");
  expect(report).toContain("| 29.000 | 0.000 | 0.020 | 0.040 |");
  expect(() => dutyMarkdown(shift, rows, log(native, native))).toThrow("Duplicate");
  for (const change of [{ timeS: 600 }, { rmsNm: 8 }, { presetProvenance: "measured" }, { voltageLimitedS: 2 },
    { clippedS: 2 }, { worstThermalWindowRmsNm: 1 }]) {
    expect(() => dutyMarkdown(shift, rows, log({ ...native, ...change }))).toThrow();
  }
  const binary = join(dir, "dog.2.f32");
  for (const [index, value, why] of [[8, .25, "time"], [11, NaN, "sample"], [13, 2, "energy"]] as const) {
    const corrupt = data.slice();
    corrupt[index] = value;
    await Bun.write(binary, corrupt);
    await expect(readDuty(dir, shift)).rejects.toThrow(why);
  }
  await Bun.write(binary, data.subarray(0, 7));
  await expect(readDuty(dir, shift)).rejects.toThrow("byte count");
  await Bun.write(binary, data);
  await Bun.write(join(dir, "dog.2.json"), JSON.stringify({ ...meta, columns: meta.columns.toReversed() }));
  await expect(readDuty(dir, shift)).rejects.toThrow("layout");
  await expect(readDuty(dir, { ...shift, outcome: "interrupted" })).rejects.toThrow("terminal world shift");
});

test("a soup milestone only finishes the broccoli menu once both serving jobs and all portions are recorded", () => {
  const receipt = { ...final, menu: "soup-and-broccoli", physics: "planar", world: undefined,
    jobs: ["serve"], portions: { soup: 25, pasta: 25, broccoli: 0 } };
  const both = ["serve", "broccoli-serve"], full = { ...receipt.portions, broccoli: 25 };
  const check = (row: Record<string, unknown>, served: boolean) => {
    expect(runOutputs(row).finished).toBe(served);
    expect(summarizeShift(log(row)).outcome).toBe(served ? "finished" : "limit");
  };
  check(receipt, false);
  check({ ...receipt, portions: full }, false);
  check({ ...receipt, jobs: both, portions: { ...full, broccoli: 24 } }, false);
  check({ ...receipt, jobs: ["broccoli-serve"], portions: full }, false);
  check({ ...receipt, jobs: both, portions: full }, true);
  check({ ...receipt, jobs: ["broccoli-serve", "serve"], portions: full }, true);
  check({ ...receipt, menu: "minestrone" }, true);
});

test("a world run's log becomes its summary: outcome, digest, falls, failures, coverage, jobs and outputs", () => {
  const s = summarizeShift(log(periodic, { fall }, final));
  expect(s).toMatchObject({ physics: "world", readDelayTicks: 2, mode: "hybrid", menu: "minestrone", outcome: "limit",
    elapsedS: 1500, ticks: 9000, digest: "0123456789abcdef", qpFailures: 2, staffedCookS: 3600, cookWorkS: 1800, robotWorkS: 900 });
  expect(s.jobs).toEqual([{ id: "board-setup", atS: 25.4, worker: "chef-prep" }]);
  expect(s.falls).toEqual([fall]);
  expect(s.spilledKg).toBeCloseTo(1.75, 12); // Spilled masses only: no heat, no totals counted twice.
  expect(s.temperaturesC).toEqual({ soup: 22, pasta: 18 });
  const temperaturesC = { soup: 62, pasta: 59 };
  expect(summarizeShift(log(periodic, { ...final, temperaturesC })).temperaturesC).toEqual(temperaturesC);
  const md = shiftReportMarkdown("run", s);
  expect(md).toContain("outcome: **limit**");
  expect(md).toContain("| 3876 | 129.2 | optimus-01 | produce |");
  expect(md).toContain("straight leg 2.0 s before (left.knee, 0.02 rad)");
  expect(md).toContain("3 of 300 world-robot ticks (1.00%)");
});

test("the washed tray reports measured grip coverage, support and knife clearance only when observed", () => {
  const report = (trip?: object) => shiftReportMarkdown("tray", summarizeShift(log({ ...final, boardTrip: trip })));
  const trip = { worker: "optimus-01", carriedTicks: 128, opposedTicks: 127, travelM: 3.25,
    support: { normal: [0, 0, 1], gap_m: .0005 }, minKnifeGapM: .007, minKnifeStandGapM: .004 };
  const md = report(trip);
  expect(md).toContain("optimus-01 carried the washed tray 3.25 m");
  expect(md).toContain("opposed grip on 127/128 ticks");
  expect(md).toContain("board gap 0.5 mm");
  expect(md).toContain("knife clearance 7.0 mm, stand clearance 4.0 mm");
  const partial = report({ ...trip, support: null, minKnifeGapM: null });
  expect(partial).not.toContain("board gap 0");
  expect(partial).not.toContain("knife clearance 0");
  expect(report({ ...trip, carriedTicks: 0, worker: "" })).not.toContain("carried the washed tray");
  expect(report()).not.toContain("carried the washed tray");
});

test("an unfinished shift reports the latest physical approach without carrying old readings forward", () => {
  const pickup = { id: "board", worker: "optimus-01", phase: "collect", station: "sink",
    approachStage: 3, goalDistanceM: .00833247, gripErrorM: .65936957, accepted: 1, blocking: null };
  const frame = { ...periodic, assign: [{ ...pickup, approachStage: 2 }] };
  const report = (...rows: object[]) => shiftReportMarkdown("sink", summarizeShift(log(...rows)));
  expect(report(frame)).toContain("optimus-01 board/collect at sink, stage 2");
  const end = report(frame, { ...final, assignments: [pickup] });
  expect(end).toContain("optimus-01 board/collect at sink, stage 3");
  expect(end).toContain("8.33 mm from goal");
  expect(end).not.toContain("stage 2");
  expect(report(frame, { ...final, assignments: [] })).not.toContain("board/collect");
  const abort = {aborted: {tick: 6006, t: 200.2, finalChecks: false, error: "Rinse collision"}};
  expect(report(frame, abort)).not.toContain("board/collect");
  const interrupted = report(frame, {...abort, assignments: [{...pickup, id: "wash", approachStage: 1}]});
  expect(interrupted).toContain("optimus-01 wash/collect at sink, stage 1");
  expect(interrupted).not.toContain("board/collect");
});

test("the shift counts each transfer once even when its receipt also reports the last step or components", () => {
  const transfer = {
    ...final, carriedSoupSpilledKg: 0,
    vegetableTransfer: { spilledKg: .01, spilledTotalKg: .12 },
    pastaTransfer: { spilledTotalKg: .02, spilledHeatJ: 50 },
    pastaDrain: { spilledKg: .09, waterSpilledKg: .04, pastaSpilledKg: .03, oilSpilledKg: .02 },
    soupTransfer: { spilledKg: .07, tippedSpilledKg: .05 },
  };
  expect(summarizeShift(log(transfer)).spilledKg).toBeCloseTo(.30, 12);
  expect(summarizeShift(log({...transfer, vegetableTransfer: {spilledKg: .12}})).spilledKg).toBeCloseTo(.30, 12);
});

test("soup additions count only spilled ingredient mass alongside separate serving and finishing losses", () => {
  const transfer = {
    ...final, carriedSoupSpilledKg: .01, pastaTransfer: null, soupTransfer: null,
    soupAdditions: {
      firstWater: {spilled: {waterKg: .03}, received: {waterKg: 1}},
      broth: {spilled: {waterKg: .04, pasteKg: .05, seasoningKg: .06}, airborne: {waterKg: .5}},
      beans: {spilled: {beansKg: .07}, remainingDose: {beansKg: .22}},
    },
    pastaFill: {spilledKg: .02}, broccoliFinish: {juiceSpilledKg: .08, margarineSpilledKg: .09},
    servingSoup: {spilledKg: .10, landedKg: 2},
  };
  const s = summarizeShift(log(transfer));
  expect(s.spilledKg).toBeCloseTo(.55, 12);
  expect(shiftReportMarkdown("spill", s)).toContain("spilled 0.5500 kg");

  const withPastaServingSpill = summarizeShift(log({ ...transfer, servingPasta: { spilledKg: .15, landedKg: 1.5 } }));
  expect(withPastaServingSpill.spilledKg).toBeCloseTo(.70, 12);
  expect(shiftReportMarkdown("spill", withPastaServingSpill)).toContain("spilled 0.7000 kg");
});

test("a stall, an abort, a served menu and a run cut off mid-line are each told apart", () => {
  const stall = { tick: 50000, t: 2400, sinceS: 1500, fallen: ["optimus-01"],
    assignments: [{ worker: "optimus-01", job: "produce", phase: "deliver", progress: 0, fallen: true }] };
  const stalled = summarizeShift(log({ ...final, stall }));
  expect(stalled.outcome).toBe("stalled");
  expect(shiftReportMarkdown("s", stalled)).toContain("blocking: produce (deliver) held by optimus-01 (fallen)");
  const aborted = summarizeShift(log(periodic, { aborted: { tick: 4000, t: 133, finalChecks: false, error: "Optimus arm entered its chest" },
    physics: "world", readDelayTicks: 0, ticks: 4000, digest: "ff", stall: null, world }));
  expect(aborted).toMatchObject({ outcome: "aborted", elapsedS: 133, ticks: 4000, digest: "ff" });
  expect(aborted.jobs).toEqual([{ id: "board-setup", atS: 25.4, worker: "chef-prep" }]);
  expect(summarizeShift(log({ ...final, stoppedAtFall: true })).outcome).toBe("fell");
  expect(summarizeShift(log({ ...final, stoppedAtFall: false })).outcome).toBe("limit");
  const served = summarizeShift(log({ ...final, jobs: ["serve"], portions: { soup: 25, pasta: 25, broccoli: 0 } },
    { aborted: { tick: 9000, t: 1500, finalChecks: true, error: "late check" }, physics: "world", readDelayTicks: 2,
      ticks: 9000, digest: "0123456789abcdef", stall: null, world }));
  expect(served.outcome).toBe("finished");
  expect(summarizeShift(log(periodic, final) + '{"t": 1').digest).toBe("0123456789abcdef");
  expect(() => summarizeShift('{"t": 1\n' + log(final))).toThrow(/line 1 is not JSON/);
  expect(() => summarizeShift(log({ schema: "frob.e2elog/1" }))).toThrow(/no final receipt/);
});

test("a single-job stop needs a release witness and history, and a failed check overrides it", () => {
  const receipt = {...final, witnessedJob: "board-setup"};
  const milestone = summarizeShift(log(receipt));
  expect(milestone.outcome).toBe("milestone");
  expect(shiftReportMarkdown("brush", milestone)).toContain("Witnessed completion of board-setup");
  expect(runOutputs(receipt).finished).toBe(false);
  expect(summarizeShift(log(final)).outcome).toBe("limit");
  expect(summarizeShift(log({...receipt, history: []})).outcome).toBe("limit");
  const rejected = summarizeShift(log(receipt, {aborted: {tick: 9000, t: 1500, finalChecks: true, error: "grip"}}));
  expect(rejected.outcome).toBe("aborted");
  expect(rejected.witnessedJob).toBeUndefined();
});

test("a run stopped by the wall limit is summarized from its periodic reports and fall lines", () => {
  const later = { ...periodic, t: 1066, digest: "abcd", newlyCompleted: [{ id: "base", atS: 124.2, worker: "quad-arm-01" }] };
  const s = summarizeShift(log(periodic, { fall }, later) + '{"t": 1067, "jobs"', log(breach));
  expect(s).toMatchObject({ outcome: "wall", physics: "world", elapsedS: 1066, digest: "abcd", stall: null, aborted: null });
  expect(s.jobs.map((j) => j.id)).toEqual(["board-setup", "base"]);
  expect(s.falls).toEqual([fall]);
  const md = shiftReportMarkdown("w", s);
  expect(md).toContain("outcome: **wall** (stopped from outside, no final receipt); last report at 1066.0 s");
  expect(md).toContain("| 3876 | 129.2 | optimus-01 | produce |");
});

test("a missing final receipt is not by itself evidence of a wall or memory limit", () => {
  const partial = log(periodic, { fall }) + '{"history":';
  const memory = { ...breach, name: "envelope:memory" };
  const stderr = "warning\n{broken\n" + log(memory);
  expect(() => summarizeShift("", stderr)).toThrow(/no final receipt.*envelope memory limit/);
  const stopped = summarizeShift(partial, stderr);
  expect(stopped).toMatchObject({ outcome: "memory", falls: [fall], elapsedS: 120, stall: null });
  expect(shiftReportMarkdown("short", stopped)).toContain("outcome: **memory** (stopped from outside, no final receipt)");
  for (const err of [undefined, "", "envelope:memory", log({ ...memory, status: "pass" }),
    log({ ...memory, script: "other" }), log({ ...breach, event: "metric" }), log({ ...memory, schema: "other" })]) {
    expect(summarizeShift(partial, err).outcome).toBe("interrupted");
  }
  expect(summarizeShift(log(final), stderr).outcome).toBe("limit");
});

test("the recorded clock and factors survive an early fall, a failed check and a truncated report", () => {
  const factors = { seed: 5, values: { "read-delay": 3 }, inactive: [], how: { "read-delay": "drawn" },
    provenance: { "read-delay": "generic" } };
  const settings = { ticks: 3877, readDelayTicks: 3, mechanicsStepS: 1 / 30, mode: "hybrid", menu: "minestrone", factors };
  const frame = { ...periodic, worldReadback: settings };
  const aborted = { ...settings, physics: "world", world, aborted: { tick: 3877, t: 129.23, finalChecks: false, error: "contact" } };
  const wall = summarizeShift(log(frame, { fall }) + '{"history":', log(breach));
  expect(wall).toMatchObject({ ...settings, outcome: "wall" });
  expect(shiftReportMarkdown("partial", wall)).toContain("minestrone, hybrid crew, world physics, reading delay 3 ticks");
  expect(worldSegmentObserved(wall, 1500)).toBe(true);
  const onlyFall = summarizeShift(log({ fall }) + '{"t":', log(breach));
  expect(onlyFall).toMatchObject({ physics: "world", outcome: "wall", elapsedS: fall.t, falls: [fall] });
  expect(worldSegmentObserved(onlyFall, 1500)).toBe(true);
  expect(worldSegmentObserved(summarizeShift(log(frame)), 1500)).toBe(false);
  expect(summarizeShift(log(aborted))).toMatchObject({ ...settings, outcome: "aborted" });
  const terminal = { ...final, ...settings, mechanicsStepS: 1 / 32 };
  expect(summarizeShift(log(frame, terminal))).toMatchObject({ mechanicsStepS: 1 / 32, factors });
});

test("the G1 comparison uses the recorded model and each knee, even below the modeled effort", () => {
  const knee = (peakNm: number) => ({ peakNm, effortNm: 139, peakRatio: peakNm / 139, overS: 0, energyJ: 1 });
  const legs = { "left.knee": knee(90), "right.knee": knee(119) };
  const torques = { porter: legs, "g1-01": { "left.knee": knee(130) } };
  const torqueModels = { porter: { archetype: "g1", massKg: 33.8 }, "g1-01": { archetype: "optimus", massKg: 70 } };
  const render = (model = {}) => shiftReportMarkdown("shift", summarizeShift(log({ ...final, world: { ...world, torques, ...model } })));
  expect(render()).not.toContain("published-anchor");
  const md = render({ torqueModels });
  expect(md).toContain("https://www.unitree.com/g1/");
  expect(md).toContain("Unloaded model mass 33.80 kg");
  expect(md).toContain("left.knee peak 90.000 N·m · reaches or exceeds G1 maximum 90 N·m · below G1 EDU maximum 120 N·m");
  expect(md).toContain("right.knee peak 119.000 N·m");
  expect(md).not.toContain("peak 130.000");
  legs["left.knee"] = knee(88);
  legs["right.knee"] = knee(120);
  const next = render({ torqueModels });
  expect(next).toContain("left.knee peak 88.000 N·m · below G1 maximum");
  expect(next).toContain("right.knee peak 120.000 N·m · reaches or exceeds G1 maximum 90 N·m · reaches or exceeds G1 EDU maximum");
});

test("only a finished shift with complete torque coverage can lower actuator modeling priority", () => {
  const joint = { effortNm: 48, peakNm: 48, peakRatio: 1, overS: 0, energyJ: 3 };
  const model = { archetype: "quad-arm", jointCount: 1, sampledTicks: 90 };
  const coverage = { ...world.coverage, worldRobotTicks: 90, byRobot: { dog: { ticks: 90, scaled: 0, byNonWorld: 0 } } };
  const receipt = { ...final, elapsed: 3, ticks: 90, jobs: ["serve"], portions: { soup: 25, pasta: 25 },
    world: { ...world, coverage, torques: { dog: { hip: joint } }, torqueModels: { dog: model } } };
  const report = (change: object = {}, run: object = {}) => shiftReportMarkdown("shift",
    summarizeShift(log({ ...receipt, world: { ...receipt.world, ...change }, ...run })));
  expect(report()).toContain("0 of 1 measured joints exceeded");
  expect(report()).toContain("Actuator modeling stays low priority for this simulation.");
  expect(report({ torques: undefined })).not.toContain("Actuator modeling");
  for (const partial of [
    { torques: {} }, { torqueModels: undefined }, { torqueModels: { dog: { ...model, sampledTicks: 89 } } },
    { torqueModels: { dog: { ...model, jointCount: 2 } } }, { coverage: { ...coverage, worldRobotTicks: 180 } },
    { torques: { dog: { hip: { ...joint, peakRatio: 0.99 } } } }, { torques: { dog: { hip: { ...joint, overS: 0.01 } } } },
  ]) expect(report(partial)).not.toContain("low priority");
  expect(report({}, { jobs: [] })).not.toContain("low priority");
  expect(report({}, { aborted: { finalChecks: true, tick: 90, t: 3, error: "failed" } })).not.toContain("low priority");

  // Both numbers round to the limit in the table. Use the native duration.
  const over = { ...joint, peakNm: 48.00001, peakRatio: 48.00001 / 48, overS: 0.00001,
    peakAt: { tick: 38, job: "dry", phase: "collect" } };
  const md = report({ torques: { dog: { hip: over } } }, { jobs: [] });
  expect(md).toContain("1 of 1 measured joints exceeded");
  expect(md).toContain("dog / hip");
  expect(md).toContain("38 · dry / collect");
  expect(md).not.toContain("low priority");
});

test("a G1 knee at the published limit warrants review even within the modeled effort", () => {
  const knee = { effortNm: 139, peakNm: 90, peakRatio: 90 / 139, overS: 0, energyJ: 1 };
  const torques = { porter: { "left.knee": knee, "right.knee": knee } };
  const torqueModels = { porter: { archetype: "g1", jointCount: 2, sampledTicks: 90 } };
  const coverage = { ...world.coverage, worldRobotTicks: 90, byRobot: { porter: { ticks: 90, scaled: 0, byNonWorld: 0 } } };
  const md = shiftReportMarkdown("shift", summarizeShift(log({ ...final, ticks: 90, jobs: ["serve"],
    portions: { soup: 25, pasta: 25 }, world: { ...world, torques, torqueModels, coverage } })));
  expect(md).toContain("0 of 2 measured joints exceeded");
  expect(md).toContain("Review the G1 knee");
  expect(md).not.toContain("low priority");
});

test("the last whole reading survives a wall limit and a later terminal record wins without adding snapshots", () => {
  const joint = { effortNm: 48, peakNm: 54, peakRatio: 1.125, overS: .012, energyJ: 12,
    firstOver: { tick: 5, job: null, phase: null }, peakAt: { tick: 9, job: "dry", phase: "deliver" } };
  const torques = { dog: { thigh: joint } };
  const floor = { zones: parseFloorZones("sink=0.14"), slip: { dog: { ...noSlip(), stances: 5, slips: 1,
    maxSlipM: .041, slipM: .062, slideM: .113, slideS: .025, loadedS: 3.5, peakUse: .982, minMu: .14 } } };
  const last = { ...periodic, t: 130, digest: "ef", newlyCompleted: [{ id: "base", atS: 121, worker: "dog" }],
    worldReadback: { ticks: 3900, readDelayTicks: 3, torques, floor } };
  const wall = summarizeShift(log(periodic, last) + '{"t":132,"worldReadback":', log(breach));
  expect(wall).toMatchObject({ outcome: "wall", ticks: 3900, physics: "world", readDelayTicks: 3, torques, floor });
  const text = shiftReportMarkdown("interrupted", wall);
  expect(text).toContain("1 of 1 measured joints exceeded");
  expect(text).toContain("5 · unassigned | 9 · dry / deliver");
  expect(text).toContain("sink μ=0.14");
  expect(text).toContain("ended stances only");
  const memory = summarizeShift(log(last), log({ ...breach, name: "envelope:memory" }));
  expect(shiftReportMarkdown("memory", memory)).toContain("ended stances only");
  expect(text).toContain("| dog | 1 / 5 | 41.0 | 0.062 | 0.113 | 0.025 | 3.500 | 0.982 | 0.140 |");
  const terminal = { ...world, floor: { zones: [], slip: { dog: noSlip() } },
    torques: { dog: { thigh: { ...joint, energyJ: 20 } } } };
  const done = summarizeShift(log(last, { ...final, world: terminal }));
  expect(done.torques).toEqual(terminal.torques);
  expect(done.floor).toEqual(terminal.floor);
  expect(shiftReportMarkdown("done", done)).toContain("no floor zones");
  const aborted = summarizeShift(log(periodic, last, { physics: "world", aborted: { tick: 3901, t: 131,
    finalChecks: false, error: "stopped" }, world: terminal }));
  expect(aborted.jobs.map(j => j.id)).toEqual(["board-setup", "base"]);
  expect(aborted.torques).toEqual(terminal.torques);
  expect(aborted.floor).toEqual(terminal.floor);
  expect(summarizeShift(log(periodic, final)).floor).toBeUndefined();

  // A compact trailing abortLine (e.g. post-shift finalChecks failure) must preserve final's world/physics/drivetrains metadata.
  const drivetrains = {
    mapping: "assumed:generic",
    includesPlacement: false,
    wallS: 1,
    robots: [{ id: "g1-01", archetype: "g1", build: 1, motors: [] }],
  };
  const withFinalMeta = { ...final, world: terminal, drivetrains, stoppedAtFall: true };
  const compactAbort = summarizeShift(log(withFinalMeta, {
    aborted: { tick: 9000, t: 1500, finalChecks: true, error: "grip" },
  }));
  expect(compactAbort.physics).toBe("world");
  expect(compactAbort.readDelayTicks).toBe(2);
  expect(compactAbort.ticks).toBe(9000);
  expect(compactAbort.digest).toBe("0123456789abcdef");
  expect(compactAbort.qpFailures).toBe(terminal.qpFailures.total);
  expect(compactAbort.coverage).toEqual(terminal.coverage);
  expect(compactAbort.torques).toEqual(terminal.torques);
  expect(compactAbort.floor).toEqual(terminal.floor);
  expect(compactAbort.drivetrains).toEqual(drivetrains);
  expect(compactAbort.outcome).toBe("fell");
});
