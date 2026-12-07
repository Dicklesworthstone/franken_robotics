import assembly from "../../static/kitchen/assets/commissary_catering_3200.fsim.json";
import { getKitchenWasmBindings, type KitchenWasmBindings } from "./badas_edge";
import type { LemonBroccoliSide } from "./meal_side";
import type { KitchenMeasurements, Stockpot } from "./meal_thermal";

type DoorFlux = NonNullable<KitchenWasmBindings["kitchen_door_exchange"]>;
export type ApplianceDoors = Record<"cooler" | "freezer" | "combi" | "holding", number | null>;
const kelvin = 273.15;
const ambient = assembly.ambient;
const roomC = ambient.t_amb_k - kelvin;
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
  }
  step(dt: number, angle: number, enable: boolean, foodJ: number) {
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
      storedJ: (this.airC - roomC) * this.capacityJK,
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
  constructor(lab: KitchenMeasurements, private doors: () => ApplianceDoors) {
    const flux = getKitchenWasmBindings()?.kitchen_door_exchange;
    if (!flux) throw new Error("FrankenSim appliance doorway solver is unavailable");
    this.cooler = new WalkIn("walkin-cooler-14x16", flux, lab.pressurePa);
    this.produceC = this.cooler.setpointC;
    this.freezer = new WalkIn("walkin-freezer-10x14", flux, lab.pressurePa);
    this.combi = new HotCabinet("combi-rollin-1", lab.boilingC, flux, lab.pressurePa);
    const holding = fixture("holding-cab-1");
    this.holding = new HotCabinet(
      holding.fixture_id,
      holding.si_parameters.setpoint_k! - kelvin,
      flux,
      lab.pressurePa,
    );
  }
  advance(dt: number, side: LemonBroccoliSide | undefined, passHeatW: number, produce?: ProduceLoad) {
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
    this.produceKg = produce?.kg ?? 0;
    for (let left = dt; left > 0;) {
      const h = Math.min(0.25, left);
      left -= h;
      const before = side?.equipmentHeatJ ?? 0;
      side?.advance(h, {
        steamOn: sealed(combi) && this.combi.airC >= this.combi.setpointC - 0.1,
        holdingOn: sealed(holding),
        passHeatW,
        freezerC: this.freezer.airC,
        combiAirC: this.combi.airC,
        holdingAirC: this.holding.airC,
      });
      const received = (side?.equipmentHeatJ ?? 0) - before;
      // The produce tray exposes 0.30 × 0.22 m. The cooler's air film comes from cold_chain_rig.
      // Prep air (8 W/m²K), the rinse film (140 W/m²K) and the 18 °C cold tap are scenario estimates.
      let coolerFoodJ = 0;
      if (produce && produce.kg > 0) {
        const sourceC = produce.inCooler ? this.cooler.airC : produce.washing ? 18 : roomC;
        const conductance = 0.30 * 0.22 * (produce.inCooler ? 18.5 : produce.washing ? 140 : 8);
        const capacity = produce.kg * 3600;
        const changeC = (sourceC - this.produceC) * -Math.expm1(-conductance * h / capacity);
        this.produceC += changeC;
        if (produce.inCooler) coolerFoodJ = capacity * changeC;
      }
      this.cooler.step(h, cooler, coolerFoodJ);
      this.freezer.step(h, freezer, stage === "freezer" ? received : 0);
      this.combi.step(
        h,
        combi,
        stage === "loading" || stage === "steaming",
        stage === "steaming" ? received : 0,
      );
      this.holding.step(
        h,
        holding,
        stage === "steaming" || stage === "dressed" || stage === "to-warmer" || stage === "holding",
        stage === "holding" ? received : 0,
      );
    }
  }
  snapshot(soup: Stockpot, pasta: Stockpot) {
    return {
      source: "FrankenSim fs-airflow",
      produceC: this.produceKg > 0 ? this.produceC : null,
      cooler: this.cooler.snapshot(),
      freezer: this.freezer.snapshot(),
      combi: this.combi.snapshot(),
      holding: this.holding.snapshot(),
      range: { "range-6b-1": soup.burner(), "range-6b-2": pasta.burner() },
    };
  }
}
