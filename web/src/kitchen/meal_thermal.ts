import type * as KitchenLab from "../../static/kitchen/thermal/fs_kitchen_engine";
import { CarrotCutting } from "./meal_fracture";

export interface KitchenMeasurements {
  gasEfficiency: number;
  boilingC: number;
  carrotForceN: number;
  carrotFractureJ: number;
  carrotPieces: number;
  cutReceipt: string;
  /** A fresh knife and contact history for one service shift. Its material WASM state is lazy. */
  createCarrotCutting(): CarrotCutting;
}

/** The same published WASM and material database used by FrankenSim's kitchen lab. */
export function measureKitchenLab(lab: typeof KitchenLab, pressurePa = 101325): KitchenMeasurements {
  const room = new lab.StudioKitchenKernel();
  const prep = new lab.KitchenTwinSim();
  try {
    // Studio inputs are gas, full firing, hood CFM, crossdraft %, ambient °C, Pa and RH.
    room.set_params(false, 1, 3200, 15, 22, pressurePa, 0.5, 0.05, 0, 2, false, 5);
    const roomSample = room.evaluate_snapshot();
    if (room.fallback_mask() !== 0) throw new Error("FrankenSim kitchen equipment solve did not converge");
    // Material 0 is raw carrot. Use the source lab's three-stage cutting model.
    prep.set_prep_config(0, 1.2, 0, 3, 52);
    prep.trigger_knife_cut();
    const cut = prep.prep_spatial_detail();
    const result = {
      gasEfficiency: roomSample[16]!,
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
    return result;
  } finally {
    prep.free();
    room.free();
  }
}

export async function loadKitchenMeasurements() {
  const url = "/kitchen/thermal/fs_kitchen_engine.js";
  const bindings: typeof KitchenLab = await import(url);
  await bindings.default();
  return measureKitchenLab(bindings);
}

const waterHeatJkgK = 4184;
const vaporHeatJkg = 2_257_000;
const ambientC = 22;

/** Stirred batch and steel vessel share one temperature. Heat transfer and pot losses are estimates. */
export class Stockpot {
  temperatureC = ambientC;
  foodKg = 0;
  waterKg = 0;
  evaporatedKg = 0;
  suppliedJ = 0;
  passHeatJ = 0;
  constructor(readonly lab: KitchenMeasurements, private steelKg: number) {}

  get contentsKg() {
    return this.foodKg + this.waterKg;
  }
  private get capacity() {
    return this.steelKg * 500 + this.foodKg * 3600 + this.waterKg * waterHeatJkgK;
  }

  add(foodKg: number, waterKg: number, temperatureC: number) {
    if (![foodKg, waterKg, temperatureC].every(Number.isFinite) || Math.min(foodKg, waterKg) < 0) {
      throw new Error("Invalid ingredient mass or temperature");
    }
    const previous = this.capacity;
    this.foodKg += foodKg;
    this.waterKg += waterKg;
    this.temperatureC = (previous * this.temperatureC + (this.capacity - previous) * temperatureC) /
      this.capacity;
  }

  /** Positive heat above the pressure-dependent boiling point leaves as water vapor. */
  advance(
    dt: number,
    setting: "off" | "boil" | "simmer" | "hold" | "pass",
    shelf?: { limitW: number; setpointC: number },
  ) {
    if (this.contentsKg === 0 || dt <= 0) return;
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
    const full = setting === "pass" ? shelf!.limitW : 10_000 * this.lab.gasEfficiency;
    const lossW = 5.5 * (this.temperatureC - ambientC);
    const powerW = setting === "off"
      ? 0
      : Math.min(full, Math.max(0, lossW + (target - this.temperatureC) * (setting === "pass" ? 18 : 230)));
    this.suppliedJ += powerW * dt;
    if (setting === "pass") this.passHeatJ += powerW * dt;
    const energy = (powerW - lossW) * dt;
    const sensible = Math.min(energy, (boiling - this.temperatureC) * this.capacity);
    this.temperatureC += sensible / this.capacity;
    const vapor = Math.max(0, Math.min(this.waterKg, (energy - sensible) / vaporHeatJkg));
    this.waterKg -= vapor;
    this.evaporatedKg += vapor;
  }

  drainPasta(dryKg: number) {
    // Absorption is a recipe estimate. Weigh the discarded water separately.
    const retained = Math.min(this.waterKg, 1.45 * dryKg);
    const drain = this.waterKg - retained;
    this.waterKg = retained;
    return drain;
  }

  /** Move the constituents and return the sensible energy they carried, in joules relative to 0 °C. */
  transferMass(to: Stockpot | null, foodKg: number, waterKg: number) {
    if (
      to === this || !Number.isFinite(foodKg) || !Number.isFinite(waterKg) ||
      foodKg < 0 || waterKg < 0 || foodKg > this.foodKg + 1e-9 || waterKg > this.waterKg + 1e-9
    ) {
      throw new RangeError("Transfer exceeds the source inventory");
    }
    const food = Math.min(foodKg, this.foodKg), water = Math.min(waterKg, this.waterKg);
    this.foodKg -= food;
    this.waterKg -= water;
    if (to && (food || water)) to.add(food, water, this.temperatureC);
    return (food * 3600 + water * waterHeatJkgK) * this.temperatureC;
  }

  transferMixedKg(to: Stockpot | null, kg: number) {
    if (!Number.isFinite(kg) || kg < 0 || kg > this.contentsKg + 1e-8) {
      throw new RangeError("Ladle transfer exceeds the mixed contents");
    }
    if (kg === 0 || this.contentsKg === 0) return 0;
    const fraction = Math.min(1, kg / this.contentsKg);
    return this.transferMass(to, this.foodKg * fraction, this.waterKg * fraction);
  }

  transferFraction(fraction: number) {
    const part = Math.max(0, Math.min(1, fraction));
    const mass = this.contentsKg * part;
    this.foodKg *= 1 - part;
    this.waterKg *= 1 - part;
    return mass;
  }
}
