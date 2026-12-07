import assembly from "../../static/kitchen/assets/commissary_catering_3200.fsim.json";
import { addPlacedCombi, stepCombi, type KitchenTwinHandle } from "./appliance_twin";
import { getKitchenWasmBindings, type KitchenWasmBindings } from "./badas_edge";
import type { LemonBroccoliSide } from "./meal_side";
import type { KitchenMeasurements, Stockpot } from "./meal_thermal";

type DoorFlux = NonNullable<KitchenWasmBindings["kitchen_door_exchange"]>;
export type ApplianceDoors = Record<"cooler" | "freezer" | "combi" | "holding", number | null>;
const kelvin = 273.15;
const ambient = assembly.ambient;
const roomC = ambient.t_amb_k - kelvin;
// Kitchen-lab's cold_chain_rig supplies the refrigerated air film. Values for prep air and rinse water are estimates.
const coldFilm = 18.5, prepFilm = 8, rinseFilm = 140, tapC = 18;
const steelDensity = 7930, steelCp = 500, airCp = 1006;
interface ProduceLoad {
  kg: number;
  inCooler: boolean;
  washing: boolean;
}
// Kitchen-lab cold_chain_rig uses 85% internal RH and the kitchen-v1 vinyl strip curtain card.
const coldRh = 0.85, curtainTransmission = 0.15;
const sealed = (angle: number) => angle <= 0.005;

function fixture(id: string) {
  const value = assembly.fixtures.find((f) => f.fixture_id === id);
  if (!value) throw new Error(`Missing physical kitchen fixture ${id}`);
  return value;
}

function aperture(angle: number) {
  if (!Number.isFinite(angle) || angle < 0) throw new RangeError("Invalid appliance door travel");
  // Width of the throat swept open by the leaf. Beyond 90 degrees the opening is clear.
  return Math.sin(Math.min(angle, Math.PI / 2));
}

/** A well-mixed cold room with its authored envelope, evaporator and Gosney–Olama doorway. */
class WalkIn {
  readonly spec;
  readonly clearWidth;
  private readonly wallUK;
  private readonly floorUK;
  private readonly capacityJK;
  readonly setpointC;
  airC;
  cooling = false;
  doorRad = 0;
  infiltrationW = 0;
  frostLoadW = 0;
  coolingW = 0;
  doorJ = 0;
  doorMoistureKg = 0;
  shellJ = 0;
  coolingJ = 0;
  foodJ = 0;
  constructor(id: string, private flux: DoorFlux, private pressurePa: number) {
    const spec = assembly.walk_ins.find((r) => r.fixture_id === id);
    if (!spec) throw new Error(`Missing walk-in assembly ${id}`);
    this.spec = spec;
    const f = fixture(id);
    this.clearWidth = f.si_parameters.door_clear_width_m!;
    const w = f.width_mm / 1000, d = f.depth_mm / 1000, h = f.height_mm / 1000;
    this.floorUK = w * d / spec.wall_r_value_m2_k_w;
    this.wallUK = this.floorUK + 2 * h * (w + d) / spec.wall_r_value_m2_k_w;
    this.setpointC = this.airC = spec.setpoint_k - kelvin;
    this.capacityJK = this.exchange(0)[0]! * spec.internal_volume_m3 * airCp;
  }
  private exchange(open: number) {
    return this.flux(
      this.clearWidth,
      this.spec.door_area_m2 / this.clearWidth,
      open,
      curtainTransmission,
      this.pressurePa,
      ambient.t_amb_k,
      ambient.rh_amb,
      this.airC + kelvin,
      coldRh,
    );
  }
  step(dt: number, angle: number, foodJ: number) {
    this.doorRad = angle;
    const open = aperture(angle);
    this.infiltrationW = this.frostLoadW = 0;
    if (open > 0) {
      const exchange = this.exchange(open);
      this.frostLoadW = exchange[4]!;
      this.infiltrationW = exchange[2]! + exchange[3]! + this.frostLoadW;
      this.doorMoistureKg += exchange[5]! * dt;
    }
    const wallW = this.wallUK * (roomC - this.airC) +
      this.floorUK * (assembly.shell.slab_temp_k - kelvin - this.airC);
    const incomingJ = (this.infiltrationW + wallW) * dt - foodJ;
    // Half a degree of thermostat differential. The final on-cycle stops at the setpoint.
    if (this.airC >= this.setpointC + 0.5) this.cooling = true;
    const removedJ = this.cooling
      ? Math.min(
        this.spec.evaporator_capacity_w * dt,
        Math.max(0, (this.airC - this.setpointC) * this.capacityJK + incomingJ),
      )
      : 0;
    this.airC += (incomingJ - removedJ) / this.capacityJK;
    if (this.airC <= this.setpointC + 1e-9) this.cooling = false;
    this.coolingW = removedJ / dt;
    this.coolingJ += removedJ;
    this.doorJ += this.infiltrationW * dt;
    this.shellJ += wallW * dt;
    this.foodJ += foodJ;
  }
  snapshot() {
    return {
      fixture: this.spec.fixture_id,
      airC: this.airC,
      setpointC: this.setpointC,
      doorRad: this.doorRad,
      infiltrationW: this.infiltrationW,
      frostLoadW: this.frostLoadW,
      coolingW: this.coolingW,
      capacityW: this.spec.evaporator_capacity_w,
      doorJ: this.doorJ,
      doorMoistureKg: this.doorMoistureKg,
      shellJ: this.shellJ,
      coolingJ: this.coolingJ,
      foodJ: this.foodJ,
      storedJ: (this.airC - this.setpointC) * this.capacityJK,
    };
  }
}

/** Air and a 1 mm stainless liner share a temperature. Steam generation and pan heating draw on the same element. */
class HotCabinet {
  private readonly oven?: { twin: KitchenTwinHandle; index: number; released: boolean };
  private saturated = false;
  private steamOutJ = 0;
  private condensateSensibleJ = 0;
  private feedWaterKg = 0;
  private storedFromPortsJ = 0;
  private readonly doorWidth;
  private readonly height;
  private readonly capacityJK;
  private readonly shellUK;
  readonly ratedW;
  airC = roomC;
  doorRad = 0;
  electricW = 0;
  electricJ = 0;
  doorJ = 0;
  shellJ = 0;
  foodJ = 0;
  constructor(
    readonly id: string,
    readonly setpointC: number,
    private flux: DoorFlux,
    private pressurePa: number,
    createOven?: () => KitchenTwinHandle,
  ) {
    const f = fixture(id);
    // Where the assembly only specifies exterior dimensions, allow 40 mm of insulation per face.
    const width = (f.cavity_width_mm ?? f.width_mm - 80) / 1000;
    this.doorWidth = f.si_parameters.door_clear_width_m ?? width;
    const depth = (f.cavity_depth_mm ?? f.depth_mm - 80) / 1000;
    this.height = (f.cavity_height_mm ?? f.height_mm - 80) / 1000;
    const area = 2 * (width * depth + (width + depth) * this.height);
    this.ratedW = f.rated_power_w;
    this.capacityJK = area * 0.001 * steelDensity * steelCp + width * depth * this.height * 1.2 * airCp;
    this.shellUK = area * 0.035 / 0.04;
    if (createOven) {
      const twin = createOven();
      try {
        this.oven = { twin, index: addPlacedCombi(twin, f, tapC, roomC, pressurePa), released: false };
      } catch (error) {
        twin.free();
        throw error;
      }
    }
  }
  dispose() {
    if (this.oven && !this.oven.released) {
      this.oven.twin.free();
      this.oven.released = true;
    }
  }
  get disposed() { return this.oven?.released === true; }
  get steamReady() {
    return this.oven ? this.saturated : this.airC >= this.setpointC - 0.1;
  }
  step(dt: number, angle: number, enable: boolean, foodJ: number, latentJ = 0, condensedKg = 0) {
    if (this.disposed) throw new Error("The oven belongs to a finished kitchen shift");
    this.doorRad = angle;
    const open = aperture(angle);
    // Only sensible exchange is charged to the dry cavity/liner state. Steam delivered to the food is charged below.
    const doorW = open === 0 ? 0 : this.flux(
      this.doorWidth,
      this.height,
      open,
      1,
      this.pressurePa,
      ambient.t_amb_k,
      ambient.rh_amb,
      this.airC + kelvin,
      0.15,
    )[2]!;
    if (this.oven) {
      const doorHeatJ = doorW * dt, incomingJ = Math.max(0, doorHeatJ);
      // The native oven accepts outward door heat and a signed sensible load. A warmer
      // room supplies that node through the same sensible port; meter it at the door.
      // The food already received the latent heat from the steam that condensed on it.
      const out = stepCombi(this.oven.twin, this.oven.index, enable ? "steam" : "convection",
        dt, enable ? this.setpointC : -kelvin, roomC, {
          foodHeatJ: foodJ - latentJ - incomingJ, foodCondensedKg: condensedKg, pansJ: 0,
          doorJ: Math.max(0, -doorHeatJ), doorOpen: !sealed(angle),
        });
      this.airC = out.cavityC;
      // Native steam mode stays saturated as the thermostat cycles. Start the
      // recipe clock once the sealed cavity reaches working temperature.
      this.saturated = enable && sealed(angle) && (this.saturated || out.cavityC >= out.saturationC - .1);
      this.electricW = out.electricW;
      this.electricJ += out.electricW * dt;
      this.doorJ += doorHeatJ;
      this.shellJ -= out.wallW * dt;
      this.foodJ += foodJ;
      this.condensateSensibleJ += out.foodW * dt + incomingJ - foodJ;
      this.steamOutJ += out.steamOutW * dt;
      this.feedWaterKg += out.waterInKg;
      this.storedFromPortsJ += (out.electricW - out.wallW - out.foodW - out.doorW - out.steamOutW) * dt;
      return;
    }
    const shellW = this.shellUK * (roomC - this.airC);
    const lossesJ = foodJ - (doorW + shellW) * dt;
    const inputJ = enable && sealed(angle)
      ? Math.max(0, Math.min(this.ratedW * dt, (this.setpointC - this.airC) * this.capacityJK + lossesJ))
      : 0;
    this.airC += (inputJ - lossesJ) / this.capacityJK;
    this.electricW = inputJ / dt;
    this.electricJ += inputJ;
    this.doorJ += doorW * dt;
    this.shellJ += shellW * dt;
    this.foodJ += foodJ;
  }
  snapshot() {
    return {
      fixture: this.id,
      airC: this.airC,
      setpointC: this.setpointC,
      doorRad: this.doorRad,
      electricW: this.electricW,
      capacityW: this.ratedW,
      electricJ: this.electricJ,
      doorJ: this.doorJ,
      shellJ: this.shellJ,
      foodJ: this.foodJ,
      // The native binding exposes all energy ports and the cavity temperature.
      // Steam admitted or drained contributes to this change in stored energy.
      storedJ: this.oven ? this.storedFromPortsJ : (this.airC - roomC) * this.capacityJK,
      ...(this.oven && { source: "FrankenSim Oven", feedWaterKg: this.feedWaterKg,
        condensateSensibleJ: this.condensateSensibleJ, steamOutJ: this.steamOutJ }),
    };
  }
}

export class KitchenAppliances {
  readonly cooler;
  readonly freezer;
  readonly combi;
  readonly holding;
  produceC;
  private produceKg = 0;
  private steamCondensationW = 0;
  constructor(lab: KitchenMeasurements, private doors: () => ApplianceDoors) {
    const flux = getKitchenWasmBindings()?.kitchen_door_exchange;
    if (!flux) throw new Error("FrankenSim appliance doorway solver is unavailable");
    this.cooler = new WalkIn("walkin-cooler-14x16", flux, lab.pressurePa);
    this.produceC = this.cooler.setpointC;
    this.freezer = new WalkIn("walkin-freezer-10x14", flux, lab.pressurePa);
    this.combi = new HotCabinet("combi-rollin-1", lab.boilingC, flux, lab.pressurePa, lab.createApplianceTwin);
    const holding = fixture("holding-cab-1");
    this.holding = new HotCabinet(
      holding.fixture_id,
      holding.si_parameters.setpoint_k! - kelvin,
      flux,
      lab.pressurePa,
    );
  }
  dispose() { this.combi.dispose(); }
  private conditionProduce(kg: number, seconds: number, sourceC: number, filmWm2K: number) {
    // Wetted area of the exposed tray, 0.30 × 0.22 m. Positive heat enters the produce.
    if (kg === 0 || seconds === 0) return 0;
    const capacity = kg * 3600;
    const changeC = (sourceC - this.produceC) * -Math.expm1(-0.30 * 0.22 * filmWm2K * seconds / capacity);
    this.produceC += changeC;
    return capacity * changeC;
  }
  /** Condition the tray on the drainboard for exactly the part of the step the sprayer ran. */
  advanceSinkTray(dt: number, kg: number, sprayS: number) {
    if (![dt, kg, sprayS].every(Number.isFinite) || dt <= 0 || dt > 2.5 || kg < 0 || sprayS < 0 || sprayS > dt) {
      throw new RangeError("Invalid sink tray exposure");
    }
    this.produceKg = kg;
    this.conditionProduce(kg, sprayS, tapC, rinseFilm);
    this.conditionProduce(kg, dt - sprayS, roomC, prepFilm);
  }
  advance(dt: number, side: LemonBroccoliSide | undefined, passHeatW: number, produce?: ProduceLoad) {
    if (this.combi.disposed) throw new Error("The oven belongs to a finished kitchen shift");
    if (!Number.isFinite(dt) || dt <= 0 || dt > 2.5) throw new RangeError("Invalid appliance time step");
    if (
      produce && (!Number.isFinite(produce.kg) || produce.kg < 0 || (produce.inCooler && produce.washing))
    ) {
      throw new RangeError("Invalid produce load or location");
    }
    if (!Number.isFinite(passHeatW) || passHeatW < 0) throw new RangeError("Invalid serving shelf power");
    const { cooler, freezer, combi, holding } = this.doors();
    if (cooler === null || freezer === null || combi === null || holding === null) {
      throw new Error("Missing accepted kitchen appliance hinge");
    }
    if (![cooler, freezer, combi, holding].every((angle) => Number.isFinite(angle) && angle >= 0)) {
      throw new RangeError("Invalid appliance door travel");
    }
    const stage = side?.stage;
    const initialSteamJ = side?.steamHeatJ ?? 0;
    this.produceKg = produce?.kg ?? 0;
    for (let left = dt; left > 0;) {
      const h = Math.min(0.25, left);
      left -= h;
      const before = side?.equipmentHeatJ ?? 0;
      const latentBefore = side?.steamHeatJ ?? 0, condensateBefore = side?.condensateKg ?? 0;
      side?.advance(h, {
        steamOn: sealed(combi) && this.combi.steamReady,
        holdingOn: sealed(holding),
        passHeatW,
        freezerC: this.freezer.airC,
        combiAirC: this.combi.airC,
        holdingAirC: this.holding.airC,
      });
      const received = (side?.equipmentHeatJ ?? 0) - before;
      let coolerFoodJ = 0;
      if (produce && produce.kg > 0) {
        const sourceC = produce.inCooler ? this.cooler.airC : produce.washing ? tapC : roomC;
        const film = produce.inCooler ? coldFilm : produce.washing ? rinseFilm : prepFilm;
        const heatJ = this.conditionProduce(produce.kg, h, sourceC, film);
        if (produce.inCooler) coolerFoodJ = heatJ;
      }
      this.cooler.step(h, cooler, coolerFoodJ);
      this.freezer.step(h, freezer, stage === "freezer" ? received : 0);
      this.combi.step(
        h,
        combi,
        stage === "loading" || stage === "steaming",
        stage === "steaming" ? received : 0,
        (side?.steamHeatJ ?? 0) - latentBefore,
        (side?.condensateKg ?? 0) - condensateBefore,
      );
      this.holding.step(
        h,
        holding,
        stage === "steaming" || stage === "dressed" || stage === "to-warmer" || stage === "holding",
        stage === "holding" ? received : 0,
      );
    }
    // Report only latent heat that actually reached the food over this entire solver step.
    this.steamCondensationW = ((side?.steamHeatJ ?? 0) - initialSteamJ) / dt;
  }
  snapshot({ soupKettle, pastaKettle }: { soupKettle: Stockpot; pastaKettle: Stockpot }) {
    return {
      source: "FrankenSim fs-airflow",
      produceC: this.produceKg > 0 ? this.produceC : null,
      cooler: this.cooler.snapshot(),
      freezer: this.freezer.snapshot(),
      combi: { ...this.combi.snapshot(), steamCondensationW: this.steamCondensationW },
      holding: this.holding.snapshot(),
      range: { "range-6b-1": soupKettle.burner(), "range-6b-2": pastaKettle.burner() },
    };
  }
}
