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
 * with the estimated parts named. The fit sizes the cavity from the record's mean preheat power, so at full element
 * power the measured oven preheats in about 70 s where the lab measured 310 s.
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
  })();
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
