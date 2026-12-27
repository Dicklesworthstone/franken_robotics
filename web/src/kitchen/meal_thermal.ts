import type * as KitchenLab from "../../static/kitchen/thermal/fs_kitchen_engine";
import assembly from "../../static/kitchen/assets/commissary_catering_3200.fsim.json";
import { CarrotCutting } from "./meal_fracture";
import { loadKitchenTwin, rangeBurnerInputW, stepPot, type KitchenTwinBindings, type KitchenTwinHandle, type PotContents, type PotStep } from "./appliance_twin";
import { loadColdTwin, type ColdTwinBindings, type ColdTwinHandle } from "./cold_twin";

type KettleSize = "20qt" | "8qt";
type Setting = "off" | "boil" | "simmer" | "hold" | "pass" | "carried";
interface RangeHead {
  fullInputW: number;
  step(contents: PotContents, knob: number | undefined, seconds: number): PotStep;
}

export interface KitchenMeasurements {
  gasEfficiency: number;
  pressurePa: number;
  gasRingW: number;
  gasInputFor(usefulW: number): number;
  boilingC: number;
  carrotForceN: number;
  carrotFractureJ: number;
  carrotPieces: number;
  cutReceipt: string;
  range?: Readonly<Record<KettleSize, RangeHead>>;
  /** Release the native range-burner `KitchenTwin` handle created by `withRangeBurners`. */
  disposeRange?(): void;
  /** A shift scenario's multiple of the off-range vessels' lumped heat-loss coefficient (`withRangeBurners`). */
  potLossScale?: number;
  createApplianceTwin?(): KitchenTwinHandle;
  /** The cold chain's FrankenSim twins (`apps/kitchen_cold_wasm`) for one service shift, its rooms stocked at the
   * shift's time of day [s]. */
  createColdTwin?(timeOfDayS: number): ColdTwinHandle;
  /** A fresh knife and contact history for one service shift. Its material WASM state is lazy. */
  createCarrotCutting(): CarrotCutting;
}

const measuredLabs = new WeakMap<typeof KitchenLab, Map<number, KitchenMeasurements>>();

/** The same published WASM and material database used by FrankenSim's kitchen lab. */
export function measureKitchenLab(lab: typeof KitchenLab, pressurePa = 101325): KitchenMeasurements {
  if (!Number.isFinite(pressurePa) || pressurePa < 65_000 || pressurePa > 115_000) {
    throw new RangeError("Kitchen pressure falls outside the studio kernel range");
  }
  const calibrations = measuredLabs.get(lab) ?? new Map<number, KitchenMeasurements>();
  const prior = calibrations.get(pressurePa);
  if (prior) return { ...prior };
  const room = new lab.StudioKitchenKernel();
  const prep = new lab.KitchenTwinSim();
  try {
    const hood = assembly.hoods.find((h) => h.hood_id === "hood-hotline-24ft")!;
    const ratedKw = (source: string) =>
      assembly.fixtures.reduce((n, f) => n + (f.heating_source === source ? f.rated_power_w / 1000 : 0), 0);
    const gasKw = ratedKw("GasBurner"), electricKw = ratedKw("ElectricResistance");
    room.set_kitchen_spec(
      4,
      assembly.shell.width_mm * assembly.shell.depth_mm / 1e6,
      assembly.shell.ceiling_height_mm / 1000,
      hood.canopy_height_mm / 1000,
      assembly.hoods.reduce((n, h) => n + h.exhaust_cfm, 0),
      gasKw + electricKw,
      gasKw,
      ratedKw("CompressorRefrigeration"),
      0,
    );
    // Kitchen-lab's stove uses a 10 kW gas head corrected for atmospheric pressure.
    const gasRingW = 10_000 * Math.sqrt(pressurePa / 101325);
    const parameters = [
      hood.exhaust_cfm,
      15,
      assembly.ambient.t_amb_k - 273.15,
      pressurePa,
      assembly.ambient.rh_amb,
      0,
      1,
      2,
      false,
      10,
    ] as const;
    room.set_params(false, 1, ...parameters);
    const roomSample = room.evaluate_snapshot();
    if (room.fallback_mask() !== 0) throw new Error("FrankenSim kitchen equipment solve did not converge");
    const calibration = [{ input: 0, useful: 0 }];
    for (const firing of [0.15, 0.25, 0.5, 0.75, 1]) {
      const sample = firing === 1 ? roomSample : room.evaluate_whatif(false, firing, ...parameters);
      const input = gasRingW * firing, useful = input * sample[16]!;
      if (
        !Number.isFinite(useful) || useful <= calibration[calibration.length - 1]!.useful || useful > input
      ) {
        throw new Error("Invalid FrankenSim gas burner operating curve");
      }
      calibration.push({ input, useful });
    }
    // Material 0 is raw carrot. Use the source lab's three-stage cutting model.
    prep.set_prep_config(0, 1.2, 0, 3, 52);
    prep.trigger_knife_cut();
    const cut = prep.prep_spatial_detail();
    const result = {
      gasEfficiency: roomSample[16]!,
      pressurePa,
      gasRingW,
      gasInputFor(usefulW: number) {
        if (!Number.isFinite(usefulW) || usefulW < 0) throw new RangeError("Invalid requested burner heat");
        const next = calibration.findIndex((p) => p.useful >= usefulW);
        if (next < 0) return gasRingW;
        if (next === 0) return 0;
        const a = calibration[next - 1]!, b = calibration[next]!;
        return a.input + (b.input - a.input) * (usefulW - a.useful) / (b.useful - a.useful);
      },
      boilingC: roomSample[13]!,
      carrotForceN: prep.snapshot()[111]!,
      carrotFractureJ: cut[16]!,
      carrotPieces: cut[15]!,
      cutReceipt: prep.split_receipt_hex(),
      createCarrotCutting: () => new CarrotCutting(() => new lab.KitchenTwinSim()),
    };
    if (
      !(result.gasEfficiency > 0 && result.gasEfficiency <= 1 && result.boilingC > 80 &&
        result.carrotForceN > 0 && result.carrotFractureJ > 0 && result.carrotPieces > 1)
    ) {
      throw new Error("FrankenSim returned invalid burner or cutting measurements");
    }
    calibrations.set(pressurePa, result);
    measuredLabs.set(lab, calibrations);
    return { ...result };
  } finally {
    prep.free();
    room.free();
  }
}

export async function loadKitchenMeasurements() {
  const url = "/kitchen/thermal/fs_kitchen_engine.js";
  // Importing the glue alone doesn't fetch the thermal engine. Start its
  // WASM download as soon as the glue arrives, alongside both twins.
  const lab = import(url).then(async (bindings: typeof KitchenLab) => {
    await bindings.default();
    return bindings;
  });
  const [bindings, twin, cold] = await Promise.all([lab, loadKitchenTwin(), loadColdTwin()]);
  return withColdChain(withRangeBurners(measureKitchenLab(bindings), twin), cold);
}

/** Give the measurements FrankenSim's cold chain: the walk-ins, reach-ins, ice machine and blast chiller. */
export function withColdChain(measured: KitchenMeasurements, bindings: ColdTwinBindings): KitchenMeasurements {
  // The rooms start stocked at their set points and the ice bin full from the night (the twin clamps to its bin).
  return { ...measured, createColdTwin: (timeOfDayS) => new bindings.ColdTwin(true, timeOfDayS, Number.POSITIVE_INFINITY) };
}

/**
 * A shift scenario's pot heat (`shift_factors.ts`, the headless runner's `--factors`), as multiples of the published
 * values: the range burners' full input, and the vessels' heat loss (the range pots' surface emissivity, which sets the
 * native hob plant's radiant loss, and the off-range vessels' lumped 5.5 W/K). Omitted, each is 1.
 */
export interface PotHeatScenario {
  burnerPowerScale?: number;
  heatLossScale?: number;
}

/** Diameter and lid-seat height from FrankenSim's published 20 qt soup pot and 8 qt pasta pot. */
export function withRangeBurners(measured: KitchenMeasurements, bindings: KitchenTwinBindings,
  scenario: PotHeatScenario = {}): KitchenMeasurements {
  const power = scenario.burnerPowerScale ?? 1, loss = scenario.heatLossScale ?? 1;
  if (!(power > 0 && power <= 4 && loss > 0 && loss <= 3)) throw new RangeError("Pot heat scenario outside (0, 4] power, (0, 3] loss");
  const twin = new bindings.KitchenTwin();
  let disposed = false;
  function head(fixtureId: string, diameterM: number, heightM: number): RangeHead {
    const fixture = assembly.fixtures.find(f => f.fixture_id === fixtureId)!;
    const fullInputW = rangeBurnerInputW(fixture) * power;
    const roomK = assembly.ambient.t_amb_k, pressurePa = measured.pressurePa;
    // The assembly names no standing pilot input. Stainless emissivity is the source grade's 0.3.
    const index = twin.add_burner(fullInputW, 0, diameterM, roomK, pressurePa);
    const shape = { diameterM, heightM, emissivity: 0.3 * loss };
    return { fullInputW, step: (pot, knob, dt) => {
      if (disposed) throw new Error("The range burners belong to a finished kitchen shift");
      return stepPot(twin, knob === undefined ? undefined : index, knob ?? 0, dt, pot, shape, roomK - 273.15, pressurePa);
    } };
  }
  try {
    const { potLossScale: _priorLoss, ...base } = measured;
    return { ...base, ...(loss === 1 ? {} : { potLossScale: loss }), createApplianceTwin: () => new bindings.KitchenTwin(),
      disposeRange: () => {
        if (!disposed) {
          twin.free();
          disposed = true;
        }
      },
      range: { "20qt": head("range-6b-1", 0.31, 0.259), "8qt": head("range-6b-2", 0.24, 0.179) } };
  } catch (error) {
    twin.free();
    throw error;
  }
}

const waterHeatJkgK = 4184;
const vaporHeatJkg = 2_257_000;
const ambientC = 22;

/** A stirred inventory shares its temperature with the steel vessel. The two range kettles use the native hob plant. */
export class Stockpot {
  temperatureC = ambientC;
  foodKg = 0;
  waterKg = 0;
  evaporatedKg = 0;
  suppliedJ = 0;
  passHeatJ = 0;
  private gasW = 0;
  private panW = 0;
  private gasJ = 0;
  private readonly head?: RangeHead;
  private pendingS = 0;
  private setting: Setting = "off";
  private lastLossW = 0;
  constructor(readonly lab: KitchenMeasurements, private steelKg: number, size?: KettleSize) {
    if (!Number.isFinite(steelKg) || steelKg < 0 || size && steelKg === 0) throw new RangeError("Invalid vessel tare");
    this.head = size && lab.range?.[size];
  }

  get contentsKg() {
    return this.foodKg + this.waterKg;
  }
  /** Lumped heat-loss coefficient of a vessel off the range [W/K]. */
  private get lossWK() {
    return 5.5 * (this.lab.potLossScale ?? 1);
  }
  private get capacity() {
    return this.steelKg * 500 + this.foodKg * 3600 + this.waterKg * waterHeatJkgK;
  }
  burner() {
    return { gasW: this.gasW, panW: this.panW, gasJ: this.gasJ, firing: this.gasW / (this.head?.fullInputW ?? this.lab.gasRingW) };
  }

  private flushRange() {
    if (!this.head || this.pendingS === 0) return;
    const targetC = this.setting === "boil" ? this.lab.boilingC + 1 : this.setting === "simmer" ? this.lab.boilingC - 4 : 66;
    const demandW = Math.max(0, this.lastLossW + 230 * (targetC - this.temperatureC));
    const usefulMax = this.lab.gasRingW * this.lab.gasEfficiency;
    const gasNeedW = demandW <= usefulMax ? this.lab.gasInputFor(demandW) : demandW / this.lab.gasEfficiency;
    const knob = this.setting === "carried" ? undefined
      : this.setting === "off" || !this.contentsKg ? 0 : Math.min(1, gasNeedW / this.head.fullInputW);
    const q = this.head.step({ temperatureC: this.temperatureC, waterKg: this.waterKg,
      solidsJK: this.steelKg * 500 + this.foodKg * 3600 }, knob, this.pendingS);
    this.temperatureC = q.temperatureC;
    this.waterKg = q.waterKg;
    this.evaporatedKg += q.boiledKg;
    // Removing the pot leaves a manual gas valve where the cook last set it.
    if (this.setting !== "carried") this.gasW = q.gasW;
    this.panW = q.potW;
    this.lastLossW = q.lossW;
    this.suppliedJ += q.potW * this.pendingS;
    this.gasJ += this.gasW * this.pendingS;
    this.pendingS = 0;
  }

  add(foodKg: number, waterKg: number, temperatureC: number) {
    if (![foodKg, waterKg, temperatureC].every(Number.isFinite) || Math.min(foodKg, waterKg) < 0) {
      throw new Error("Invalid ingredient mass or temperature");
    }
    if (foodKg === 0 && waterKg === 0) return;
    this.flushRange();
    const previous = this.capacity;
    this.foodKg += foodKg;
    this.waterKg += waterKg;
    this.temperatureC = (previous * this.temperatureC + (this.capacity - previous) * temperatureC) /
      this.capacity;
  }

  /** Positive heat above the pressure-dependent boiling point leaves as water vapor. */
  advance(
    dt: number,
    setting: Setting,
    shelf?: { limitW: number; setpointC: number },
  ) {
    if (!Number.isFinite(dt) || dt < 0) throw new RangeError("Invalid stockpot time step");
    if (dt === 0) return;
    if (this.head) {
      if (this.setting !== setting) {
        this.flushRange();
        this.setting = setting;
        if (setting === "off") this.gasW = this.panW = 0;
        if (setting === "carried") this.panW = 0;
      }
      if (setting !== "pass") {
        // Match FrankenSim's one-second grade clock. A knob or inventory change closes its fraction first.
        while (dt > 0) {
          const step = Math.min(dt, 1 - this.pendingS);
          this.pendingS += step;
          dt -= step;
          if (this.pendingS >= 1 - 1e-12) this.flushRange();
        }
        return;
      }
    }
    this.panW = 0;
    if (setting === "carried") this.gasJ += this.gasW * dt;
    else this.gasW = 0;
    if (this.contentsKg === 0 || setting === "off" || setting === "carried") {
      // Unpowered vessels (empty or off-range) cool exponentially toward room temperature without Euler overshoot.
      if (this.capacity > 0) {
        this.temperatureC += (ambientC - this.temperatureC) * -Math.expm1(-this.lossWK * dt / this.capacity);
      }
      return;
    }
    if (
      setting === "pass" &&
      (!shelf || !Number.isFinite(shelf.limitW) || shelf.limitW < 0 || !Number.isFinite(shelf.setpointC))
    ) {
      throw new RangeError("Heated shelf needs a finite power allocation and thermostat setpoint");
    }
    const boiling = this.lab.boilingC;
    const target = setting === "pass"
      ? shelf!.setpointC
      : setting === "boil"
      ? boiling + 1
      : setting === "simmer"
      ? boiling - 4
      : 66;
    // Commercial gas ring rated 10 kW as in the source stove. A cook turns it down at the target.
    const full = setting === "pass" ? shelf!.limitW : this.lab.gasRingW * this.lab.gasEfficiency;
    const gain = setting === "pass" ? 18 : 230;
    const maxRate = this.lossWK + gain;
    let remaining = dt;
    while (remaining > 0) {
      const cap = this.capacity;
      if (!(cap > 0)) break;
      const step = Math.min(remaining, Math.max(1e-3, (0.25 * cap) / maxRate));
      remaining = step >= remaining ? 0 : remaining - step;
      const lossW = this.lossWK * (this.temperatureC - ambientC);
      const powerW = Math.min(full, Math.max(0, lossW + (target - this.temperatureC) * gain));
      this.suppliedJ += powerW * step;
      if (setting === "pass") this.passHeatJ += powerW * step;
      else if (powerW > 0) {
        this.panW = powerW;
        this.gasW = this.lab.gasInputFor(powerW);
        this.gasJ += this.gasW * step;
      }
      const energy = (powerW - lossW) * step;
      const sensible = this.waterKg > 0 && energy > 0
        ? Math.min(energy, Math.max(0, (boiling - this.temperatureC) * cap))
        : energy;
      this.temperatureC += sensible / cap;
      const vapor = Math.max(0, Math.min(this.waterKg, (energy - sensible) / vaporHeatJkg));
      this.waterKg -= vapor;
      this.evaporatedKg += vapor;
      const remainder = energy - sensible - vapor * vaporHeatJkg;
      if (remainder > 0 && this.capacity > 0) this.temperatureC += remainder / this.capacity;
    }
  }

  drainPasta(dryKg: number) {
    if (!Number.isFinite(dryKg) || dryKg < 0) throw new RangeError("Invalid dry pasta mass");
    this.flushRange();
    // Absorption is a recipe estimate. Weigh the discarded water separately.
    const retained = Math.min(this.waterKg, 1.45 * dryKg);
    const drain = this.waterKg - retained;
    this.waterKg = retained;
    return drain;
  }

  /** Move the constituents and return the sensible energy they carried, in joules relative to 0 °C. */
  transferMass(to: Stockpot | null, foodKg: number, waterKg: number) {
    if (to === this || !Number.isFinite(foodKg) || !Number.isFinite(waterKg) || foodKg < 0 || waterKg < 0 ||
      foodKg > this.foodKg + 1e-9 || waterKg > this.waterKg + 1e-9) {
      throw new RangeError("Transfer exceeds the source inventory");
    }
    if (foodKg === 0 && waterKg === 0) return 0;
    this.flushRange();
    if (waterKg > this.waterKg + 1e-9) throw new RangeError("Transfer exceeds unevaporated water");
    const food = Math.min(foodKg, this.foodKg), water = Math.min(waterKg, this.waterKg);
    this.foodKg -= food;
    this.waterKg -= water;
    if (to && (food || water)) to.add(food, water, this.temperatureC);
    return (food * 3600 + water * waterHeatJkgK) * this.temperatureC;
  }

  transferMixedKg(to: Stockpot | null, kg: number) {
    if (to === this || !Number.isFinite(kg) || kg < 0 || kg > this.contentsKg + 1e-8) {
      throw new RangeError("Ladle transfer exceeds the mixed contents");
    }
    if (kg === 0) return 0;
    this.flushRange();
    if (kg > this.contentsKg + 1e-8) throw new RangeError("Ladle transfer exceeds the unevaporated contents");
    if (this.contentsKg === 0) return 0;
    const fraction = Math.min(1, kg / this.contentsKg);
    return this.transferMass(to, this.foodKg * fraction, this.waterKg * fraction);
  }

  transferFraction(fraction: number) {
    if (!Number.isFinite(fraction)) throw new RangeError("Invalid transfer fraction");
    this.flushRange();
    const part = Math.max(0, Math.min(1, fraction));
    const mass = this.contentsKg * part;
    this.foodKg *= 1 - part;
    this.waterKg *= 1 - part;
    return mass;
  }
}
