/**
 * Run the shipped combi twin (web/static/kitchen/twin, FrankenSim's fitted `Oven`) through the ASTM F2861 preheat
 * and idle that ENERGY STAR lists for commercial combination ovens, at one listed model's rating and pan count.
 *
 * F2861 convection mode is dry heat at 350 °F with the fan at maximum. Preheat time runs from a cold oven at room
 * temperature (75 ± 5 °F) to the thermostat set point; the idle energy rate is the stabilized oven's mean draw at
 * that set point. Steam mode is reported beside it: the cavity reaching saturation, and the saturated idle.
 *
 *   bun tools/kitchen_demo/combi_twin_f2861.ts --model "<brand> <model>" --pd-id <ENERGY STAR id> \
 *     --rated-w 37200 --pans 20 --cavity-mm 640,700,1680 --out <prediction.json>
 *
 * To score a twin package before it ships, name its directory and what it was built from:
 * `--twin <package dir> --twin-source "frankensim <sha>, franken_robotics <sha>"`.
 *
 * The prediction is written as canonical JSON and its SHA-256 is printed, so it can be frozen (committed) before the
 * model's measured row is read. An existing file is never overwritten: a new model gets a new prediction file.
 */
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { addPlacedCombi, combiSpec, type KitchenTwinBindings, stepCombi } from "../../web/src/kitchen/appliance_twin";

const kelvin = 273.15;
const fToC = (f: number) => (f - 32) * 5 / 9;

export interface F2861Run {
  ratedW: number;
  cavityMm: [number, number, number];
  roomC: number;
  pressurePa: number;
  waterInC: number;
}

export interface F2861Prediction {
  elementW: number;
  convection: { setpointC: number; preheatS: number; preheatKwh: number; idleKw: number };
  steam: { saturationC: number; preheatS: number; idleKw: number };
}

const none = { foodHeatJ: 0, foodCondensedKg: 0, pansJ: 0, doorJ: 0, doorOpen: false };

/** Preheat from cold in 1 s steps; return the moment the condition holds, interpolated within the last step. */
function preheat(
  twin: InstanceType<KitchenTwinBindings["KitchenTwin"]>,
  i: number,
  mode: "convection" | "steam",
  setpointC: number,
  run: F2861Run,
  done: (cavityC: number, saturationC: number) => boolean,
) {
  let joules = 0;
  let lastW = 0;
  for (let s = 0; s < 3_600; s++) {
    const out = stepCombi(twin, i, mode, 1, setpointC, run.roomC, none);
    joules += out.electricW;
    // In convection the thermostat opens inside the step at the moment the cavity reaches its target, so the
    // step's mean electric power over the previous step's is the heated fraction of that second.
    if (done(out.cavityC, out.saturationC)) {
      return { seconds: s + (mode === "convection" && lastW > 0 ? Math.min(1, out.electricW / lastW) : 1), joules };
    }
    lastW = out.electricW;
  }
  throw new Error(`The twin did not finish its ${mode} preheat within an hour`);
}

/** Hold the set point for `settleS`, then return the mean electric draw over `measureS` [W]. */
function idle(
  twin: InstanceType<KitchenTwinBindings["KitchenTwin"]>,
  i: number,
  mode: "convection" | "steam",
  setpointC: number,
  run: F2861Run,
  settleS = 3_600,
  measureS = 3_600,
) {
  for (let s = 0; s < settleS; s++) stepCombi(twin, i, mode, 1, setpointC, run.roomC, none);
  let joules = 0;
  for (let s = 0; s < measureS; s++) joules += stepCombi(twin, i, mode, 1, setpointC, run.roomC, none).electricW;
  return joules / measureS;
}

export function predictF2861(bindings: KitchenTwinBindings, run: F2861Run): F2861Prediction {
  const [w, d, h] = run.cavityMm;
  const fixture = { rated_power_w: run.ratedW, cavity_width_mm: w, cavity_depth_mm: d, cavity_height_mm: h };
  const convectionC = fToC(350);
  const twin = new bindings.KitchenTwin();
  try {
    const dry = addPlacedCombi(twin, fixture, run.waterInC, run.roomC, run.pressurePa);
    const elementW = combiSpec(twin, dry).elementW;
    const heat = preheat(twin, dry, "convection", convectionC, run, (c) => c >= convectionC - 1e-9);
    const idleW = idle(twin, dry, "convection", convectionC, run);
    // A second cold oven for steam mode. The generator's rating is the measured oven's share of the elements.
    const wet = addPlacedCombi(twin, fixture, run.waterInC, run.roomC, run.pressurePa);
    let saturationC = NaN;
    const steam = preheat(twin, wet, "steam", 100, run, (c, sat) => {
      saturationC = sat;
      return c >= sat - 0.1;
    });
    const steamIdleW = idle(twin, wet, "steam", 100, run);
    return {
      elementW,
      convection: { setpointC: convectionC, preheatS: heat.seconds, preheatKwh: heat.joules / 3.6e6, idleKw: idleW / 1e3 },
      // Steam preheat is reported at the end of the 1 s step in which the cavity reaches saturation.
      steam: { saturationC, preheatS: steam.seconds, idleKw: steamIdleW / 1e3 },
    };
  } finally {
    twin.free();
  }
}

/** JSON with sorted keys and no whitespace, so the hash names the content. */
export function canonicalJson(value: unknown): string {
  if (Array.isArray(value)) return "[" + value.map(canonicalJson).join(",") + "]";
  if (value && typeof value === "object") {
    const entries = Object.entries(value as Record<string, unknown>).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    return "{" + entries.map(([k, v]) => JSON.stringify(k) + ":" + canonicalJson(v)).join(",") + "}";
  }
  if (typeof value === "number" && !Number.isFinite(value)) throw new Error("Non-finite number in a frozen record");
  return JSON.stringify(value);
}

/** The shipped twin package, or the one in `dir` (the same file names). */
export function loadTwin(dir?: string) {
  const pkg = dir ? pathToFileURL(resolve(dir) + "/") : new URL("../../web/static/kitchen/twin/", import.meta.url);
  const wasm = readFileSync(new URL("frob_kitchen_twin_bg.wasm", pkg));
  return import(new URL("frob_kitchen_twin.js", pkg).href).then((bindings) => {
    bindings.initSync({ module: wasm });
    return { bindings: bindings as KitchenTwinBindings, wasmSha256: createHash("sha256").update(wasm).digest("hex") };
  });
}

if (import.meta.main) {
  const arg = (name: string) => {
    const at = Bun.argv.indexOf("--" + name);
    if (at < 0 || at + 1 >= Bun.argv.length) throw new Error(`Missing --${name}`);
    return Bun.argv[at + 1]!;
  };
  const cavityMm = arg("cavity-mm").split(",").map(Number) as [number, number, number];
  if (cavityMm.length !== 3 || !cavityMm.every((v) => Number.isFinite(v) && v > 0)) throw new Error("Bad --cavity-mm");
  const run: F2861Run = {
    ratedW: Number(arg("rated-w")),
    cavityMm,
    // F2861's laboratory: 75 ± 5 °F room, here at sea level; supply water at the kitchen's 18 °C tap.
    roomC: fToC(75),
    pressurePa: 101_325,
    waterInC: 18,
  };
  const given = Bun.argv.includes("--twin") ? arg("twin") : undefined;
  const { bindings, wasmSha256 } = await loadTwin(given);
  const prediction = predictF2861(bindings, run);
  const record = {
    schema: "frob-combi-f2861-prediction-v1",
    model: arg("model"),
    energyStarPdId: Number(arg("pd-id")),
    pans: Number(arg("pans")),
    twin: given
      ? { wasm: "not shipped: frob_kitchen_twin_bg.wasm", wasmSha256, source: arg("twin-source") }
      : { wasm: "web/static/kitchen/twin/frob_kitchen_twin_bg.wasm", wasmSha256 },
    run,
    prediction,
    frozenAt: new Date().toISOString(),
  };
  const text = canonicalJson(record) + "\n";
  writeFileSync(arg("out"), text, { flag: "wx" });
  console.log(JSON.stringify({ out: arg("out"), sha256: createHash("sha256").update(text).digest("hex"), prediction }));
}
