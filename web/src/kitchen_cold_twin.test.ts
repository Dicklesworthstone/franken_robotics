import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import {
  coldRoomSpec,
  type ColdTwinBindings,
  stepBlastChiller,
  stepColdRoom,
  stepIceMachine,
} from "./kitchen/cold_twin";

// The shipped wasm-bindgen package, loaded synchronously from its bytes.
const pkg = new URL("../static/kitchen/twin/", import.meta.url);
const bindings = await import(new URL("frob_kitchen_cold.js", pkg).href);
bindings.initSync({ module: readFileSync(new URL("frob_kitchen_cold_bg.wasm", pkg)) });
const { ColdTwin } = bindings as ColdTwinBindings;

test("the cold crate's vendored assembly is byte-for-byte the one the page loads", () => {
  // `apps/kitchen_cold_wasm` compiles its own copy (a remote build cannot read web/static); the twin must resolve
  // exactly the kitchen the page draws.
  const vendored = readFileSync(new URL("../../apps/kitchen_cold_wasm/assets/commissary_catering_3200.fsim.json", import.meta.url));
  const served = readFileSync(new URL("../static/kitchen/assets/commissary_catering_3200.fsim.json", import.meta.url));
  expect(vendored.equals(served)).toBe(true);
});

test("the cold chain holds its set points with the doors shut", () => {
  const twin = new ColdTwin(true, 3 * 3600, 100);
  try {
    expect(twin.room_fixtures()).toEqual([
      "walkin-cooler-14x16",
      "walkin-freezer-10x14",
      "reachin-refrigerator-1",
      "reachin-freezer-1",
    ]);
    for (let i = 0; i < 4; i++) {
      const spec = coldRoomSpec(twin, i);
      let s = stepColdRoom(twin, i, 30, { doorFraction: 0 });
      for (let k = 0; k < 120; k++) s = stepColdRoom(twin, i, 30, { doorFraction: 0 });
      expect(Math.abs(s.airC - spec.setpointC)).toBeLessThan(spec.bandK + 0.5);
      expect(s.warmAlarm).toBe(false);
      expect(Number.isFinite(s.stockCoreMinC)).toBe(true);
    }
  } finally {
    twin.free();
  }
});

test("an open walk-in freezer door warms the air, frosts the coil and sounds after five minutes", () => {
  const twin = new ColdTwin(false, 4 * 3600, 0);
  try {
    const freezer = 1;
    const shut = stepColdRoom(twin, freezer, 60, { doorFraction: 0 });
    let s = shut;
    for (let k = 0; k < 6; k++) s = stepColdRoom(twin, freezer, 60, { doorFraction: 1 });
    expect(s.airC).toBeGreaterThan(shut.airC);
    expect(s.doorSensibleW).toBeGreaterThan(0);
    expect(s.doorFrostW).toBeGreaterThan(0);
    expect(s.frostKg).toBeGreaterThan(0);
    expect(s.doorAlarm).toBe(true);
    expect(s.electricW).toBeGreaterThan(shut.electricW);
  } finally {
    twin.free();
  }
});

test("the ice machine fills its bin and the blast chiller pulls a hot load down", () => {
  const twin = new ColdTwin(false, 0, 0);
  try {
    let ice = stepIceMachine(twin, 60, 22, 10);
    expect(ice.running).toBe(true);
    expect(ice.harvestKgS).toBeGreaterThan(0);
    for (let k = 0; k < 60; k++) ice = stepIceMachine(twin, 60, 22, 10);
    expect(ice.iceKg).toBeGreaterThan(0);
    let chill = stepBlastChiller(twin, 60, 1, 4000);
    for (let k = 0; k < 50; k++) chill = stepBlastChiller(twin, 60, 0, 2500);
    expect(chill.airC).toBeLessThan(-15);
    expect(chill.coilW).toBeGreaterThan(2500);
  } finally {
    twin.free();
  }
});
