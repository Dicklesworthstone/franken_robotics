import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import assembly from "../static/kitchen/assets/commissary_catering_3200.fsim.json";
import {
  checkPrepFields,
  createPrepTwins,
  PrepFood,
  type PrepTwinBindings,
  stepMixer,
  stepProcessor,
  stepScale,
  stepSlicer,
} from "./kitchen/prep_twin";

// The shipped wasm-bindgen package, loaded synchronously from its bytes.
const pkg = new URL("../static/kitchen/prep/", import.meta.url);
const bindings = await import(new URL("frob_kitchen_prep.js", pkg).href);
bindings.initSync({ module: readFileSync(new URL("frob_kitchen_prep_bg.wasm", pkg)) });
const { PrepTwin } = bindings as PrepTwinBindings;
const roomC = assembly.ambient.t_amb_k - 273.15;

test("the package's field lists match the wrapper's", () => {
  checkPrepFields(bindings as PrepTwinBindings);
});

test("every prep fixture of the assembly gets its twin", () => {
  const twin = new PrepTwin();
  try {
    const twins = createPrepTwins(twin, assembly.fixtures, roomC);
    const kinds = [...twins.values()].map((t) => t.kind).sort();
    expect(kinds).toEqual(["processor", "processor", "scale", "scale", "slicer", "slicer"]);
  } finally {
    twin.free();
  }
});

test("a running slicer cuts a chilled cheddar slab and counts it", () => {
  const twin = new PrepTwin();
  try {
    const i = twin.add_slicer(roomC);
    twin.slicer_switch(i, true);
    const t0 = performance.now();
    for (let k = 0; k < 60; k++) stepSlicer(twin, i, 1 / 30);
    console.log(`wasm slicer: ${((performance.now() - t0) / 2).toFixed(1)} ms per simulated second`);
    const idle = stepSlicer(twin, i, 1 / 30);
    expect(idle.knifeRpm).toBeGreaterThan(400);
    twin.slicer_pass(i, PrepFood.agedCheddar, 4, 0.1, 0.08, 0.002, 0.15);
    const mid = stepSlicer(twin, i, 0.2);
    expect(mid.cutting).toBe(true);
    expect(mid.electricW).toBeGreaterThan(idle.electricW);
    let s = mid;
    for (let k = 0; k < 20; k++) s = stepSlicer(twin, i, 0.1);
    expect(s.slabs).toBe(1);
    expect(s.fatSmearing).toBe(false);
  } finally {
    twin.free();
  }
});

test("a processor chops a carrot batch finer and warms it", () => {
  const twin = new PrepTwin();
  try {
    const i = twin.add_processor(roomC);
    twin.processor_load(i, PrepFood.rawCarrot, 1.5, 0.025, 4);
    twin.processor_switch(i, true);
    let s = stepProcessor(twin, i, 1 / 30);
    expect(s.loaded).toBe(true);
    const d50 = s.d50Mm;
    for (let k = 0; k < 300; k++) s = stepProcessor(twin, i, 1 / 30);
    expect(s.d50Mm).toBeLessThan(d50);
    expect(s.batchC).toBeGreaterThan(4);
    expect(s.batchKg).toBeCloseTo(1.5, 9);
    expect(twin.processor_unload(i).length).toBe(3);
    const empty = stepProcessor(twin, i, 1 / 30);
    expect(empty.loaded).toBe(false);
    expect(empty.batchKg).toBe(0);
    expect(twin.processor_unload(i)).toHaveLength(0);
  } finally {
    twin.free();
  }
});

test("fresh prep twins share the WASM module but keep their own processor loads", () => {
  const a = new PrepTwin();
  const b = new PrepTwin();
  try {
    const first = a.add_processor(roomC);
    a.processor_load(first, PrepFood.rawCarrot, 1.5, 0.025, 4);
    const second = b.add_processor(roomC);
    expect(b.processor_unload(second)).toHaveLength(0);
    b.processor_load(second, PrepFood.rawPotato, 1, 0.025, 8);
    expect(Array.from(a.processor_unload(first))).toEqual([PrepFood.rawCarrot, 1.5, 4]);
    expect(Array.from(b.processor_unload(second))).toEqual([PrepFood.rawPotato, 1, 8]);
  } finally {
    a.free();
    b.free();
  }
});

test("the mixer refuses to run with its guard open and refuses a carrot", () => {
  const twin = new PrepTwin();
  try {
    const i = twin.add_mixer(roomC);
    twin.mixer_load(i, PrepFood.breadDough60, 8, 24);
    twin.mixer_set(i, true, 1, false, true);
    let s = stepMixer(twin, i, 0.5);
    expect(s.interlocked).toBe(true);
    expect(Math.abs(s.hookRpm)).toBeLessThan(1);
    twin.mixer_set(i, true, 1, true, true);
    for (let k = 0; k < 40; k++) s = stepMixer(twin, i, 0.25);
    expect(s.hookRpm).toBeGreaterThan(85);
    expect(s.doughC).toBeGreaterThan(24);
    expect(() => twin.mixer_set(i, true, 2, true, true)).toThrow(/stop the mixer/);
    expect(() => twin.mixer_load(i, PrepFood.rawCarrot, 1, 20)).toThrow();
  } finally {
    twin.free();
  }
});

test("the scale settles to a placed pan in whole divisions", () => {
  const twin = new PrepTwin();
  try {
    const i = twin.add_scale();
    twin.scale_place(i, 2.4, 0.05);
    let s = stepScale(twin, i, 0.01);
    for (let k = 0; k < 400; k++) s = stepScale(twin, i, 0.01);
    expect(s.stable).toBe(true);
    expect(Math.abs(s.shownKg - 2.4)).toBeLessThanOrEqual(0.001 + 1e-12);
  } finally {
    twin.free();
  }
});
