/**
 * The kitchen's appliance digital twins: FrankenSim's own appliance physics, compiled unchanged into
 * `apps/kitchen_twin_wasm` (fs-cli's `kitchen_appliance.rs`, as FrankenSim's kitchen-lab `engine-run`
 * compiles it) and stepped per placed fixture as the kitchen runs.
 *
 * A range pot ({@link stepPot}) is the step of FrankenSim's `run_hob_day` (ASTM F1521 range-top grade):
 * the GRI-Mech 3.0 open-top burner's heat into the pot bottom at the pot's temperature and the knob's
 * setting, the pot's lid and side-wall losses, IF97 water, and steam once at the boil. The crate's test
 * holds it to FrankenSim's own `run_day`. The kitchen owns what is in each pot, so the step is stateless:
 * pass the pot's current contents and temperature, and take back the new temperature and water. Step a pot on a
 * lit burner in whole seconds: the burner's flame solve costs about 1.4 ms (native) per step.
 *
 * A combination oven ({@link stepCombi}) is FrankenSim's `Oven` (fan-stirred cavity, thermostat, steam generator,
 * IF97 steam books), fitted as FrankenSim's cook-yield fits it to the ASTM F2861 record of a measured 22.4 kW
 * twelve-pan electric combi. The commissary's 37.2 kW 20-pan roll-ins ({@link addPlacedCombi}) are scaled from it,
 * with the estimated parts named. The fit takes the record's convection preheat time, preheat energy and idle
 * together: the elements warm the empty cavity no faster than the record's 0.49 K/s, so the measured oven preheats in
 * the lab's 310 s, and a load still gets their full input.
 *
 * ENERGY STAR Parity (published-anchor) for the combi kW and kWh on the meal panel: tools/kitchen_demo/
 * combi_energystar_parity_heat_up.json. Run through F2861 at the listed 37.2 kW, 20-pan Lainox NAE201BS (dataset
 * c8av-ccf7, row-629j_niy9-jmig) with its prediction frozen before scoring, the twin idles at 1.98 kW in convection
 * (listed 1.97 kW) and preheats in 5.17 min (listed 4.00 min; 2.90-4.33 min across the 24 listed 37-38.5 kW, 20-pan
 * electric roll-ins): a roll-in keeps the measured oven's rate of rise. Its steam preheat is 1.50 min (listed
 * 5.83 min), and its steam idle is 1.65 kW (listed 2.60 kW).
 */

/** The wasm-bindgen class `apps/kitchen_twin_wasm` exports (its `src/web.rs`). */
export interface KitchenTwinHandle {
  add_burner(inputHhvW: number, pilotHhvW: number, potDiameterM: number, roomK: number, pressurePa: number): number;
  step_pot(
    burner: number | undefined,
    setting: number,
    dtS: number,
    tempK: number,
    waterKg: number,
    solidsJK: number,
    diameterM: number,
    heightM: number,
    emissivity: number,
    roomK: number,
    pressurePa: number,
  ): Float64Array;
  burner_input_w(i: number): number;
  add_combi(waterInK: number, roomK: number, pressurePa: number): number;
  add_placed_combi(
    ratedW: number,
    cavityWM: number,
    cavityDM: number,
    cavityHM: number,
    waterInK: number,
    roomK: number,
    pressurePa: number,
  ): number;
  combi_spec(i: number): Float64Array;
  step_combi(
    i: number,
    steam: boolean,
    dtS: number,
    setpointK: number,
    roomK: number,
    foodHeatJ: number,
    foodCondensedKg: number,
    pansJ: number,
    doorJ: number,
    doorOpen: boolean,
  ): Float64Array;
  add_cabinet(ratedW: number, wM: number, dM: number, hM: number, setpointK: number, roomK: number, roomRh: number, pressurePa: number): number;
  step_cabinet(i: number, dtS: number, setpointK: number, roomK: number, roomRh: number, doorOpen: number): Float64Array;
  add_gas_griddle(ratedW: number, setpointK: number, roomK: number, pressurePa: number): number;
  step_gas_griddle(i: number, dtS: number, setpointK: number, roomK: number, foodW: Float64Array, covered: Float64Array): Float64Array;
  add_tilt_skillet(ratedW: number, roomK: number, pressurePa: number): number;
  step_tilt_skillet(
    i: number, dtS: number, setpointK: number, tempK: number, waterKg: number, solidsJK: number, lidded: boolean,
    roomK: number, roomRh: number,
  ): Float64Array;
  add_kettle(elementW: number, capacityM3: number, roomK: number, pressurePa: number): number;
  step_kettle(
    i: number, dtS: number, jacketSetK: number, tempK: number, waterKg: number, solidsJK: number, lidded: boolean,
    roomK: number, roomRh: number,
  ): Float64Array;
  add_gas_fryer(ratedW: number, setpointK: number, roomK: number, pressurePa: number): number;
  fryer_gas_side(i: number): Float64Array;
  fryer_drop_fries(i: number, vat: number, basket: number, massKg: number): void;
  fryer_switch(i: number, vat: number, on: boolean): void;
  step_gas_fryer(i: number, dtS: number, setpointK: number): Float64Array;
  add_dishwasher(machineW: number, boosterW: number, pressurePa: number): number;
  step_dishwasher(i: number, dtS: number, racksPerHour: number, wareInK: number, roomK: number, roomRh: number): Float64Array;
  add_microwave(food: string, massKg: number, t0K: number, dishLM: number, dishWM: number, pressurePa: number): number;
  step_microwave(i: number, dtS: number, level: number, doorOpen: boolean, roomK: number, roomRh: number): Float64Array;
  free(): void;
}

export interface KitchenTwinBindings {
  KitchenTwin: (new () => KitchenTwinHandle) & { pot_fields(): string[] };
}

const kelvin = 273.15;

let loading: Promise<KitchenTwinBindings> | null = null;

/** Load the twin module the site serves at `/kitchen/twin/`. */
export function loadKitchenTwin(url = "/kitchen/twin/frob_kitchen_twin.js"): Promise<KitchenTwinBindings> {
  loading ??= (async () => {
    const bindings = await import(/* @vite-ignore */ url);
    await bindings.default();
    return bindings as KitchenTwinBindings;
  })().catch((error) => {
    loading = null;
    throw error;
  });
  return loading;
}

/** A pot's outside, as its losses see it. */
export interface PotShape {
  diameterM: number;
  heightM: number;
  /** Emissivity of the wall and lid. */
  emissivity: number;
}

/** What is in a pot and how hot it is. The kitchen owns it. */
export interface PotContents {
  temperatureC: number;
  waterKg: number;
  /** Heat capacity of the steel and the food together [J/K]. */
  solidsJK: number;
}

/** One step's result: the pot's new temperature and water, and the step's mean rates. */
export interface PotStep {
  temperatureC: number;
  waterKg: number;
  /** Gas burned, higher heating value, pilot included [W]. */
  gasW: number;
  /** Flame heat into the pot bottom [W]. */
  potW: number;
  /** The pot's lid and side-wall losses [W]. */
  lossW: number;
  /** All heat to the kitchen: flue past the pot, the pot's losses, boiled-off steam [W]. */
  roomW: number;
  radiantW: number;
  plumeW: number;
  vapourKgS: number;
  boiledKg: number;
  boilingC: number;
}

/**
 * Step a pot by `dtS` seconds (at most 60). On `burner` (an index from `add_burner`) at `setting` (0 off .. 1
 * full) it takes the flame's heat; with `burner` undefined it is off the range and only loses heat.
 */
export function stepPot(
  twin: KitchenTwinHandle,
  burner: number | undefined,
  setting: number,
  dtS: number,
  pot: PotContents,
  shape: PotShape,
  roomC: number,
  pressurePa: number,
): PotStep {
  const v = twin.step_pot(
    burner, setting, dtS, pot.temperatureC + kelvin, pot.waterKg, pot.solidsJK,
    shape.diameterM, shape.heightM, shape.emissivity, roomC + kelvin, pressurePa,
  );
  return {
    temperatureC: v[0]! - kelvin,
    waterKg: v[1]!,
    gasW: v[2]!,
    potW: v[3]!,
    lossW: v[4]!,
    roomW: v[5]!,
    radiantW: v[6]!,
    plumeW: v[7]!,
    vapourKgS: v[8]!,
    boiledKg: v[9]!,
    boilingC: v[10]! - kelvin,
  };
}

/** The fitted combi's food coefficient and cavity, for computing the food's share of the cavity's heat. */
export interface CombiSpec {
  /** Apparent (convective plus radiative) coefficient from the fan-stirred cavity to food and pans [W/(m² K)]. */
  foodHWM2K: number;
  cavityM: [number, number, number];
  elementW: number;
}

export function combiSpec(twin: KitchenTwinHandle, i: number): CombiSpec {
  const v = twin.combi_spec(i);
  return { foodHWM2K: v[0]!, cavityM: [v[1]!, v[2]!, v[3]!], elementW: v[4]! };
}

/** What the cavity did over one combi step. */
export interface CombiStep {
  cavityC: number;
  saturationC: number;
  electricW: number;
  wallW: number;
  foodW: number;
  pansW: number;
  doorW: number;
  steamOutW: number;
  waterInKg: number;
  ventedKg: number;
  leakedKg: number;
  drainedKg: number;
}

/**
 * Step combi `i` (from `add_combi`) by `dtS` seconds (at most 60) in steam or convection mode. The kitchen gives
 * what left the cavity over the step: the heat into the food and the steam that condensed on it, the heat into
 * the pans, and the heat lost through the open door. While `doorOpen` the oven's interlock holds its elements and
 * steam generator off. Not yet booked: FrankenSim's oven holds its steam as a function of cavity temperature, so
 * opening a steam-filled cavity books neither the steam it expels nor the refill after resealing (about 1.1 MJ for
 * a 0.75 m³ cavity); see the crate's `Combi::step`.
 */
export function stepCombi(
  twin: KitchenTwinHandle,
  i: number,
  mode: "steam" | "convection",
  dtS: number,
  setpointC: number,
  roomC: number,
  exchange: { foodHeatJ: number; foodCondensedKg: number; pansJ: number; doorJ: number; doorOpen: boolean },
): CombiStep {
  const v = twin.step_combi(
    i, mode === "steam", dtS, setpointC + kelvin, roomC + kelvin,
    exchange.foodHeatJ, exchange.foodCondensedKg, exchange.pansJ, exchange.doorJ, exchange.doorOpen,
  );
  return {
    cavityC: v[0]! - kelvin,
    saturationC: v[1]! - kelvin,
    electricW: v[2]!,
    wallW: v[3]!,
    foodW: v[4]!,
    pansW: v[5]!,
    doorW: v[6]!,
    steamOutW: v[7]!,
    waterInKg: v[8]!,
    ventedKg: v[9]!,
    leakedKg: v[10]!,
    drainedKg: v[11]!,
  };
}

/**
 * An installed combi of the assembly (its rating and cavity known), scaled from the measured F2861 oven: the element
 * and generator shares, wall conductance, cavity heat capacity and steam leak are estimates (see the crate's
 * `placed_combi_spec`). Returns its index.
 */
export function addPlacedCombi(
  twin: KitchenTwinHandle,
  fixture: { rated_power_w: number; cavity_width_mm: number | null; cavity_depth_mm: number | null; cavity_height_mm: number | null },
  waterInC: number,
  roomC: number,
  pressurePa: number,
) {
  const { cavity_width_mm: w, cavity_depth_mm: d, cavity_height_mm: h } = fixture;
  if (!w || !d || !h) throw new Error("A combi fixture needs its cavity dimensions");
  return twin.add_placed_combi(fixture.rated_power_w, w / 1000, d / 1000, h / 1000, waterInC + kelvin, roomC + kelvin, pressurePa);
}

/** Full input of one burner of a range fixture of the assembly [W]: its rated input over its burners. */
export function rangeBurnerInputW(fixture: { archetype_id: string; rated_power_w: number }) {
  const burners = /-(\d+)B$/.exec(fixture.archetype_id)?.[1];
  if (!burners) throw new Error(`${fixture.archetype_id} is not a multi-burner range`);
  return fixture.rated_power_w / Number(burners);
}

// ---------------------------------------------------------------------------------------------------------------------
// Hot-line twins: each `step*` is one step of the twin, its result named. See the crate's module docs for each model's
// physics, what is FrankenSim's own and what is estimated.
// ---------------------------------------------------------------------------------------------------------------------

type Fixture = { rated_power_w: number; width_mm: number; depth_mm: number; height_mm: number; si_parameters?: Record<string, number | undefined> };
const c = (k: number) => k - kelvin;

/** A holding cabinet (FrankenSim's `HoldingCabinet`, its F2140 grade's fitted class) built from an assembly fixture. */
export function addCabinet(twin: KitchenTwinHandle, f: Fixture, setpointC: number, roomC: number, roomRh: number, pressurePa: number) {
  return twin.add_cabinet(f.rated_power_w, f.width_mm / 1000, f.depth_mm / 1000, f.height_mm / 1000, setpointC + kelvin, roomC + kelvin, roomRh, pressurePa);
}

/** One cabinet step, the door open by `doorOpen` (0 shut .. 1 wide). Food is not coupled (see the crate's `Cabinet`). */
export function stepCabinet(twin: KitchenTwinHandle, i: number, dtS: number, setpointC: number, roomC: number, roomRh: number, doorOpen: number) {
  const v = twin.step_cabinet(i, dtS, setpointC + kelvin, roomC + kelvin, roomRh, doorOpen);
  return { insideC: c(v[0]!), elementW: v[1]!, envelopeW: v[2]!, doorW: v[3]!, skinC: c(v[4]!), rh: v[5]! };
}

/** The gas griddle's four zones: heat into food and fraction covered, per zone. */
export function stepGasGriddle(
  twin: KitchenTwinHandle, i: number, dtS: number, setpointC: number, roomC: number, foodW: number[], covered: number[],
) {
  const v = twin.step_gas_griddle(i, dtS, setpointC + kelvin, roomC + kelvin, Float64Array.from(foodW), Float64Array.from(covered));
  return {
    zoneSurfaceC: [c(v[0]!), c(v[1]!), c(v[2]!), c(v[3]!)],
    zonesFiring: v[4]!, gasW: v[5]!, plateW: v[6]!, flueW: v[7]!, foodW: v[8]!, surfaceLossW: v[9]!,
  };
}

/** What a skillet or kettle holds: the kitchen owns it. */
export interface Contents { temperatureC: number; waterKg: number; solidsJK: number }

export function stepTiltSkillet(
  twin: KitchenTwinHandle, i: number, dtS: number, setpointC: number, contents: Contents, lidded: boolean, roomC: number, roomRh: number,
) {
  const v = twin.step_tilt_skillet(
    i, dtS, setpointC + kelvin, contents.temperatureC + kelvin, contents.waterKg, contents.solidsJK, lidded, roomC + kelvin, roomRh,
  );
  return {
    temperatureC: c(v[0]!), waterKg: v[1]!, contentsW: v[2]!, elementW: v[3]!,
    zoneSurfaceC: [c(v[4]!), c(v[5]!), c(v[6]!)], evaporatedKg: v[7]!, boiledKg: v[8]!, topRoomW: v[9]!,
  };
}

export function stepKettle(
  twin: KitchenTwinHandle, i: number, dtS: number, jacketSetC: number, contents: Contents, lidded: boolean, roomC: number, roomRh: number,
) {
  const v = twin.step_kettle(
    i, dtS, jacketSetC + kelvin, contents.temperatureC + kelvin, contents.waterKg, contents.solidsJK, lidded, roomC + kelvin, roomRh,
  );
  return {
    temperatureC: c(v[0]!), waterKg: v[1]!, jacketC: c(v[2]!), jacketGaugePa: v[3]!, elementW: v[4]!, productW: v[5]!,
    jacketLossW: v[6]!, evaporatedKg: v[7]!, boiledKg: v[8]!, cutoff: v[9]! === 1,
  };
}

export function stepGasFryer(twin: KitchenTwinHandle, i: number, dtS: number, setpointC: number) {
  const v = twin.step_gas_fryer(i, dtS, setpointC + kelvin);
  return {
    oilC: [c(v[0]!), c(v[1]!)], gasW: v[2]!, oilW: v[3]!, flueW: v[4]!, tripped: [v[5]! === 1, v[6]! === 1],
    lifted: v[7]!, liftedCoreC: c(v[8]!), liftedWaterLoss: v[9]!,
  };
}

export function stepDishwasher(twin: KitchenTwinHandle, i: number, dtS: number, racksPerHour: number, wareInC: number, roomC: number, roomRh: number) {
  const v = twin.step_dishwasher(i, dtS, racksPerHour, wareInC + kelvin, roomC + kelvin, roomRh);
  return {
    tankC: c(v[0]!), boosterC: c(v[1]!), tankHeaterW: v[2]!, boosterHeaterW: v[3]!, motorsW: v[4]!, waterKgS: v[5]!,
    vapourKgS: v[6]!, wareW: v[7]!, roomW: v[8]!,
  };
}

/** The microwave's food cards (FrankenSim's kitchen-v1 foods). */
export type MicrowaveFood = "broccoli-floret-raw" | "pasta-semolina-cooked" | "potato-russet-whole" | "sauce-marinara-tomato";

export function stepMicrowave(twin: KitchenTwinHandle, i: number, dtS: number, level: number, doorOpen: boolean, roomC: number, roomRh: number) {
  const v = twin.step_microwave(i, dtS, level, doorOpen, roomC + kelvin, roomRh);
  return {
    meanC: c(v[0]!), coldestC: c(v[1]!), hottestC: c(v[2]!), surfaceC: c(v[3]!), absorbedW: v[4]!, electricW: v[5]!,
    reflected: v[6]!, penetrationM: v[7]!, edgeRefusal: v[8]! === 1, waterKg: v[9]!,
  };
}
