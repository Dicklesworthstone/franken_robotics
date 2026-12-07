import { expect, test } from "bun:test";
import * as lab from "../static/kitchen/thermal/fs_kitchen_engine.js";
import { CarrotCutting } from "./kitchen/meal_fracture";
import { measureKitchenLab } from "./kitchen/meal_thermal";

lab.initSync({
  module: await Bun.file(new URL("../static/kitchen/thermal/fs_kitchen_engine_bg.wasm", import.meta.url))
    .arrayBuffer(),
});

// A level edge parallel to world X. Travel along Z moves the flat of the blade sideways.
function frame(sim: CarrotCutting, t: number, x: number, y: number, gap: number | null, z = 2) {
  return sim.observe(t, { x, y, z }, { x: x - 0.16, y, z }, { x: x + 0.032, y, z }, gap);
}

function reference(ratio: number, priorCuts: number) {
  const sim = new lab.KitchenTwinSim();
  try {
    sim.set_prep_config(0, ratio, priorCuts, 1, 36);
    const split = sim.prep_spatial_detail(), state = sim.snapshot();
    return {
      pushForceN: state[111],
      edgeRadiusUm: state[112],
      pieces: split[15],
      fractureWorkJ: split[16],
      frictionHeatJ: split[17],
      energyResidualJ: split[18],
      receipt: sim.split_receipt_hex(),
    };
  } finally {
    sim.free();
  }
}

test("accepted descending edge contact produces one FrankenSim split with measured draw and single-stroke wear", () => {
  const knife = measureKitchenLab(lab).createCarrotCutting();
  try {
    expect(frame(knife, 0, 0, 1.01, null)).toBeNull();
    expect(frame(knife, 1, 0, 1, 0.0001)).toBeNull();
    expect(frame(knife, 2, 0.002, 0.999, -0.0001)).toBeNull();
    const first = frame(knife, 3, 0.008, 0.996, -0.001)!;
    expect(first.pushM).toBeCloseTo(0.004, 10);
    expect(first.sliceM).toBeCloseTo(0.008, 10);
    expect(first.slicePushRatio).toBeCloseTo(2, 10);
    expect(first).toMatchObject(reference(first.modelSlicePushRatio, 0));
    expect(first.pieces).toBe(2);
    expect(Math.abs(first.energyResidualJ)).toBeLessThan(1e-8);
    expect(first.receipt).toMatch(/^[0-9a-f]{16}$/);
    // A deeper continuation, a lost sample, and a repeated display still belong to this downstroke.
    expect(frame(knife, 4, 0.012, 0.994, -0.002)).toBeNull();
    expect(frame(knife, 5, 0.016, 0.992, null)).toBeNull();
    expect(frame(knife, 6, 0.020, 0.990, -0.003)).toBeNull();
    expect(frame(knife, 6, 0.052, 0.960, -0.020)).toBeNull();
    expect(knife.snapshot().strokes).toBe(1);
    // Lift free, re-engage and push straight down with substantial transverse drift.
    expect(frame(knife, 7, 0.020, 1.020, null)).toBeNull();
    expect(frame(knife, 8, 0.020, 1.000, 0.0004)).toBeNull();
    const second = frame(knife, 9, 0.020, 0.996, -0.002, 2.005)!;
    expect(second.slicePushRatio).toBe(0);
    expect(second.modelPriorCuts).toBeGreaterThan(1);
    expect(second.edgeRadiusUm).toBeGreaterThan(first.edgeRadiusUm);
    expect(second).toMatchObject(reference(0, second.modelPriorCuts));
    expect(second.pushForceN).toBeGreaterThan(first.pushForceN);
    expect(knife.snapshot()).toEqual({
      strokes: 2,
      fractureWorkJ: first.fractureWorkJ + second.fractureWorkJ,
      frictionHeatJ: first.frictionHeatJ + second.frictionHeatJ,
      last: second,
    });
  } finally {
    knife.dispose();
  }
});

test("a blocked hand, air stroke, grazing contact, or interrupted grasp cannot fracture food", () => {
  let allocations = 0;
  const knife = new CarrotCutting(() => {
    allocations++;
    return new lab.KitchenTwinSim();
  });
  try {
    frame(knife, 0, 0, 0.95, null);
    frame(knife, 1, 0.20, 0.90, null);
    frame(knife, 2, 0.20, 0.88, 0.0005);
    // The accepted pose stays fixed while an attempted push remains blocked.
    for (let i = 3; i <= 100; i++) frame(knife, i, 0.20, 0.88, -0.001);
    frame(knife, 101, 0.22, 0.88, -0.001); // horizontal rub
    frame(knife, 102, 0.25, 0.879, -0.002); // less than the contact skin
    knife.endStroke();
    frame(knife, 103, 0.26, 0.876, -0.003); // a new worker cannot inherit the last sample
    frame(knife, 104, 0.27, 0.877, -0.002);
    expect(allocations).toBe(0);
    expect(knife.snapshot()).toEqual({ strokes: 0, fractureWorkJ: 0, frictionHeatJ: 0, last: null });
    frame(knife, 105, 0.28, 0.872, 0.0005); // skin-only contact has no material engagement
    expect(allocations).toBe(0);
    const cut = frame(knife, 106, 0.50, 0.869, -0.002)!;
    expect(cut.slicePushRatio).toBeGreaterThan(8);
    expect(cut.modelSlicePushRatio).toBe(8);
    expect(cut).toMatchObject(reference(8, 0));
    expect(allocations).toBe(1);
  } finally {
    knife.dispose();
  }
  knife.dispose();
  expect(() => frame(knife, 107, 0, 0.9, null)).toThrow("shift has ended");
});
