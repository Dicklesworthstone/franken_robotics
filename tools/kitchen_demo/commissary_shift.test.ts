import { expect, test } from "bun:test";
import type { MealWorker } from "../../web/src/kitchen/meal_service";
import { breakEvenBands, loadCommissary, schedule, supplyRoster, timeSavings } from "./commissary_shift";

test("each supply carrier has its own identity and an unknown robot cannot enter as a humanoid", () => {
  expect(supplyRoster("optimus, arm-dog,arm-dog,optimus")).toEqual([
    {id: "optimus", role: "humanoid"}, {id: "dog", role: "arm-dog"},
    {id: "dog2", role: "arm-dog"}, {id: "optimus2", role: "humanoid"},
  ]);
  for (const input of ["", "arm-dog,", "g1", "optimus,,optimus"]) {
    expect(() => supplyRoster(input)).toThrow("--supply");
  }
});

test("two staggered soups share a carrier, paying for its return but releasing it during simmer", () => {
  const carrier: MealWorker = { id: "dog", role: "arm-dog", position: [0, 0] };
  const menu = (startS: number) => {
    // Two seconds of supply work, then six seconds of heat without a robot.
    let supply = 2, simmer = 6, ticks = 0;
    return {
      startS,
      get finished() { return simmer === 0; },
      get elapsed() { return ticks; },
      step(offered: MealWorker[]) {
        ticks++;
        if (!supply) {
          simmer--;
          return [];
        }
        if (!offered.includes(carrier)) return [];
        return [{ robot: carrier, done: --supply === 0 }];
      },
    };
  };
  const first = menu(0), second = menu(1);
  let returning = 0;
  const result = schedule([first, second], [carrier], () => ++returning % 2 === 0);
  expect(result.deployments).toEqual([
    { robot: "dog", line: 0, startS: 0, workEndS: 2, releaseS: 4 },
    { robot: "dog", line: 1, startS: 4, workEndS: 6, releaseS: 8 },
  ]);
  expect([first.elapsed, second.elapsed, result.durationS]).toEqual([8, 11, 12]);
});

test("a last delivery remains deployed through the walk back even after the menu finishes", () => {
  const carrier: MealWorker = { id: "optimus", role: "humanoid", position: [0, 0] };
  const line = {
    startS: 2, finished: false,
    step() {
      this.finished = true;
      return [{ robot: carrier, done: true }];
    },
  };
  const shift = schedule([line], [carrier], () => true);
  expect(shift.durationS).toBe(4);
  expect(shift.deployments).toEqual([{ robot: "optimus", line: 0, startS: 2, workEndS: 3, releaseS: 4 }]);
});

function pair(paidSaving: number, activeSaving: number) {
  const control = { finished: true, durationS: 250, staffedCookS: 400, cookWorkS: 200, robotOnShiftS: 0 };
  const mixed = { ...control, staffedCookS: 400 - paidSaving, cookWorkS: 200 - activeSaving, robotOnShiftS: 200 };
  return { control, mixed };
}

test("the paired time comparison keeps ties, delays and labour savings distinct", () => {
  const a = pair(-8, 20), b = pair(5, 9), c = pair(7, 11);
  a.mixed.durationS += 10;
  c.mixed.durationS -= 4;
  const result = timeSavings([a,b,c]);
  expect(result.serviceS).toMatchObject({n: 3, p50: 0, improved: 1});
  expect(result.serviceS.p10).toBeLessThan(0);
  expect(result.staffedCookS).toMatchObject({p50: 5, improved: 2});
  expect(result.assignedCookS).toMatchObject({p50: 11, improved: 3});
  expect(() => timeSavings([a])).toThrow("completed pairs");
  b.mixed.finished = false;
  expect(() => timeSavings([a,b])).toThrow("completed pairs");
  b.mixed.finished = true;
  b.mixed.durationS = NaN;
  expect(() => timeSavings([a,b])).toThrow("Non-finite");
});

test("two arm-dogs share 75 covers and charge each return without taking the sink regrasp", async () => {
  const shift = await loadCommissary("arm-dog,arm-dog");
  const mixed = shift("prep-relief-supply", 1);
  expect(mixed.continuousRobotS).toBe(2 * mixed.durationS);
  expect(new Set(mixed.deployments.map(d => d.robot))).toEqual(new Set(["dog","dog2"]));
  expect(mixed.robotOnShiftS).toBe(mixed.deployments.reduce((total,d) => total+d.releaseS-d.startS,0));
  for (const batch of mixed.batches) {
    expect([batch.soup, batch.pasta]).toEqual([25,25]);
    expect(batch.history.find(job => job.id === "board")?.worker).toStartWith("chef-");
  }
  const control = shift("prep-relief", 1);
  expect(control.deployments).toHaveLength(0);
  expect(control.robotOnShiftS).toBe(0);
  expect(shift("prep-relief-supply", 1)).toEqual(mixed);
}, 30000);

test("both bases charge deployment, keep losses and apply the strict 5% test even in the tails", () => {
  const samples = [pair(-4, 6), pair(8, 2)];
  const result = breakEvenBands(samples);
  expect(result.staffedPct).toMatchObject({ min: -2, max: 4, n: 2 });
  expect(result.activePct).toMatchObject({ min: 1, max: 3, n: 2 });
  expect(result.verdict).toContain("Structurally small");
  const edge = breakEvenBands([...samples, pair(6, 10)]);
  expect(edge.activePct.p90).toBeLessThan(5);
  expect(edge.verdict).toContain("Only the assigned-time basis reaches 5%");
  expect(breakEvenBands([...samples, pair(10, 2)]).verdict).toContain("reaches 5%");
});

test("a point, an unfinished arm or missing worker-seconds cannot be silently dropped from a band", () => {
  const good = pair(4, 6), bad = pair(8, 2);
  expect(() => breakEvenBands([good])).toThrow("single pair");
  bad.control.finished = false;
  expect(() => breakEvenBands([good, bad])).toThrow("complete");
  bad.control.finished = true;
  bad.mixed.robotOnShiftS = 0;
  expect(() => breakEvenBands([good, bad])).toThrow("deployments");
  bad.mixed.robotOnShiftS = 200;
  bad.mixed.cookWorkS = NaN;
  expect(() => breakEvenBands([good, bad])).toThrow("Non-finite");
});

test("headless paired commissary shifts serve all lines, reconcile every deployment and emit both bands", async () => {
  const shift = await loadCommissary();
  const pairs = [0.75, 1.5].map(labour => {
    const control = shift("prep-relief", labour);
    const mixed = shift("prep-relief-supply", labour);
    for (const arm of [control, mixed]) {
      expect(arm.batches.map(b => b.startS)).toEqual([0, 90, 180]);
      for (const b of arm.batches) {
        expect(new Set(b.history.map(job => job.id)).size).toBe(20);
        expect(b.history.at(-1)).toMatchObject({ id: "serve", atS: b.finishS });
        expect(b.history.every(j => j.atS > b.startS)).toBe(true);
        expect([b.soup, b.pasta]).toEqual([25, 25]);
        expect(b.pastaDwellS).toBeGreaterThanOrEqual(480);
        expect(b.soupDwellS).toBeGreaterThan(0);
        expect(b.finishS - b.startS).toBeGreaterThan(65 * 60);
        const tray = b.history.find(job => job.id === "return-veg-tray");
        if (!tray) throw new Error("Missing prep handoff");
        expect(b.prepExitS).toBeGreaterThan(tray.atS);
        expect(b.staffedCookS).toBe(b.prepExitS + b.finishS - 2 * b.startS);
        expect(b.cookWorkS).toBeLessThan(b.staffedCookS);
      }
    }
    expect(control.robotOnShiftS).toBe(0);
    expect(mixed.robotOnShiftS).toBeGreaterThan(mixed.robotWorkS);
    expect(mixed.continuousRobotS).toBe(2 * mixed.durationS);
    expect(mixed.robotOnShiftS).toBeLessThan(mixed.continuousRobotS);
    expect(mixed.utilisationPct).toBeCloseTo(100 * mixed.robotWorkS / mixed.robotOnShiftS);
    for (const id of ["optimus", "dog"]) {
      const duties = mixed.deployments.filter(d => d.robot === id);
      expect(new Set(duties.map(d => d.line)).size).toBeGreaterThan(1);
      let released = 0;
      for (const d of duties) {
        expect(d.startS).toBeGreaterThanOrEqual(released);
        expect(d.releaseS).toBeGreaterThan(d.workEndS);
        expect(mixed.batches[d.line]?.history.some(j => j.worker === id && j.atS === d.workEndS)).toBe(true);
        released = d.releaseS;
      }
    }
    console.info(JSON.stringify({ control, mixed }));
    return { control, mixed };
  });
  const report = breakEvenBands(pairs);
  expect(report.staffedPct.n).toBe(2);
  expect(report.activePct.n).toBe(2);
  const continuous = breakEvenBands(pairs.map(({ control, mixed }) => ({
    control, mixed: { ...mixed, robotOnShiftS: mixed.continuousRobotS },
  })));
  expect(continuous.staffedPct.max).toBeLessThan(report.staffedPct.min);
  console.info(JSON.stringify({ releasedAtReceiving: report, continuouslyDeployed: continuous }));
});
