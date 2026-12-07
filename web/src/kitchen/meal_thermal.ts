import type * as KitchenLab from "../../static/kitchen/thermal/fs_kitchen_engine";
import assembly from "../../static/kitchen/assets/commissary_catering_3200.fsim.json";
import { CarrotCutting } from "./meal_fracture";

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
  private gasW = 0;
  private panW = 0;
  private gasJ = 0;
  constructor(readonly lab: KitchenMeasurements, private steelKg: number) {
    if (!Number.isFinite(steelKg) || steelKg < 0) throw new RangeError("Invalid vessel tare");
  }

  get contentsKg() {
    return this.foodKg + this.waterKg;
  }
  private get capacity() {
    return this.steelKg * 500 + this.foodKg * 3600 + this.waterKg * waterHeatJkgK;
  }
  burner() {
    return { gasW: this.gasW, panW: this.panW, gasJ: this.gasJ, firing: this.gasW / this.lab.gasRingW };
  }

  add(foodKg: number, waterKg: number, temperatureC: number) {
    if (![foodKg, waterKg, temperatureC].every(Number.isFinite) || Math.min(foodKg, waterKg) < 0) {
      throw new Error("Invalid ingredient mass or temperature");
    }
    if (foodKg === 0 && waterKg === 0) return;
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
    if (!Number.isFinite(dt) || dt < 0) throw new RangeError("Invalid stockpot time step");
    if (dt === 0) return;
    this.gasW = this.panW = 0;
    if (this.contentsKg === 0) {
      // The burner is off when the kettle is empty. Its steel still exchanges heat with the room.
      if (this.steelKg > 0) {
        this.temperatureC += (ambientC - this.temperatureC) * -Math.expm1(-5.5 * dt / this.capacity);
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
    const lossW = 5.5 * (this.temperatureC - ambientC);
    const powerW = setting === "off"
      ? 0
      : Math.min(full, Math.max(0, lossW + (target - this.temperatureC) * (setting === "pass" ? 18 : 230)));
    this.suppliedJ += powerW * dt;
    if (setting === "pass") this.passHeatJ += powerW * dt;
    else if (powerW > 0) {
      this.panW = powerW;
      this.gasW = this.lab.gasInputFor(powerW);
      this.gasJ += this.gasW * dt;
    }
    const energy = (powerW - lossW) * dt;
    const sensible = this.waterKg > 0 && energy > 0
      ? Math.min(energy, Math.max(0, (boiling - this.temperatureC) * this.capacity))
      : energy;
    this.temperatureC += sensible / this.capacity;
    const vapor = Math.max(0, Math.min(this.waterKg, (energy - sensible) / vaporHeatJkg));
    this.waterKg -= vapor;
    this.evaporatedKg += vapor;
    const remainder = energy - sensible - vapor * vaporHeatJkg;
    if (remainder > 0 && this.capacity > 0) this.temperatureC += remainder / this.capacity;
  }

  drainPasta(dryKg: number) {
    if (!Number.isFinite(dryKg) || dryKg < 0) throw new RangeError("Invalid dry pasta mass");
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
