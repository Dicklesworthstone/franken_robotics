/**
 * The kitchen's cold-chain digital twins: FrankenSim's own cold-room, refrigeration-cycle, ice-machine and
 * blast-chiller physics, compiled unchanged into `apps/kitchen_cold_wasm` (fs-cli's `kitchen_cold` and
 * `kitchen_cooling`, as FrankenSim's kitchen-lab `engine-run` compiles them) and stepped per fixture as the
 * kitchen runs.
 *
 * - Rooms: the walk-in cooler and freezer as FrankenSim's own commissary cold-room request sets them up, plus a
 *   two-door reach-in refrigerator and a one-door reach-in freezer (FrankenSim's `NSF-REACHIN-2D` and
 *   `NSF-REACHIN-FREEZER-1DOOR` archetypes, the estimates named in the crate). FrankenSim's `kitchen_cold`
 *   resolves each room; the live step is its room step with the crew's door (Gosney–Olama, `fs-airflow`), its
 *   implicit evaporator, the `fs-multiphase` Peng–Robinson cycle for the compressor, and the stock as
 *   `kitchen_food` porous bodies. The crate's test holds the step bit-for-bit to `kitchen_cold`'s `planned_step`.
 * - The ice machine: `kitchen_cold`'s cuber, the `fs-multiphase` ice-harvester cycle over the Choi–Okos
 *   water-to-ice enthalpy, with its bin.
 * - The blast chiller: `kitchen_cooling`'s chiller air node on FrankenSim's 20-pan cooling-coil card (standing
 *   in for the commissary's 15-pan; no 15-pan card exists).
 */

/** The wasm-bindgen class `apps/kitchen_cold_wasm` exports (its `src/web.rs`). */
export interface ColdTwinHandle {
  room_fixtures(): string[];
  room_spec(i: number): Float64Array;
  room_books(i: number): Float64Array;
  step_room(
    i: number,
    dtS: number,
    doorFraction: number,
    foodW: number,
    condenserK: number,
    setpointK: number,
    compressorEnabled: boolean,
    defrost: number,
  ): Float64Array;
  step_ice(dtS: number, airK: number, waterK: number, scoopKg: number, on: boolean): Float64Array;
  step_chiller(dtS: number, doorFraction: number, foodW: number, setpointK: number, on: boolean): Float64Array;
  free(): void;
}

export interface ColdTwinBindings {
  ColdTwin: new (withStock: boolean, timeOfDayS: number, iceKg: number) => ColdTwinHandle;
}

const kelvin = 273.15;
let loading: Promise<ColdTwinBindings> | null = null;

/** Load the cold-chain twin module the site serves at `/kitchen/twin/`. */
export function loadColdTwin(url = "/kitchen/twin/frob_kitchen_cold.js"): Promise<ColdTwinBindings> {
  loading ??= (async () => {
    const bindings = await import(/* @vite-ignore */ url);
    await bindings.default();
    return bindings as ColdTwinBindings;
  })().catch((error) => {
    loading = null;
    throw error;
  });
  return loading;
}

/** A room's fixed physics, as FrankenSim resolved it. */
export interface ColdRoomSpec {
  setpointC: number;
  holdLimitC: number;
  bandK: number;
  doorLeaves: number;
  doorWidthM: number;
  doorHeightM: number;
  heatCapacityJK: number;
  uaKitchenWK: number;
  uaSlabWK: number;
}

export function coldRoomSpec(twin: ColdTwinHandle, i: number): ColdRoomSpec {
  const v = twin.room_spec(i);
  return {
    setpointC: v[0]! - kelvin,
    holdLimitC: v[1]! - kelvin,
    bandK: v[2]!,
    doorLeaves: v[3]!,
    doorWidthM: v[4]!,
    doorHeightM: v[5]!,
    heatCapacityJK: v[6]!,
    uaKitchenWK: v[7]!,
    uaSlabWK: v[8]!,
  };
}

/** The crew's and the controller's inputs to one room step. */
export interface ColdRoomInputs {
  /** Open fraction of the door: 0 shut .. 1 one leaf open (a two-door reach-in up to 2). */
  doorFraction: number;
  /** Heat the crew's food puts into the room air [W]; positive for warm food going in. */
  foodW?: number;
  /** Air at the condenser [°C]; default the kitchen's. */
  condenserC?: number;
  /** Set point [°C]; default the room's. */
  setpointC?: number;
  /** The compressor may run (false for a power cut or lockout). Default true. */
  compressorEnabled?: boolean;
  /** Force a defrost; default the room's schedule. */
  defrost?: boolean;
}

export interface ColdRoomStep {
  airC: number;
  /** Coldest and warmest stock core [°C]; NaN without stock. */
  stockCoreMinC: number;
  stockCoreMaxC: number;
  evaporatorW: number;
  capacityW: number;
  compressorOn: number;
  electricW: number;
  /** The door's whole exchange load on the air (sensible, latent and frost together). */
  doorW: number;
  doorSensibleW: number;
  doorLatentW: number;
  doorFrostW: number;
  envelopeW: number;
  stockW: number;
  frostKg: number;
  defrost: boolean;
  warmAlarm: boolean;
  doorAlarm: boolean;
  timeOfDayS: number;
}

/** Step cold room `i` by `dtS` seconds (at most 60). */
export function stepColdRoom(twin: ColdTwinHandle, i: number, dtS: number, input: ColdRoomInputs): ColdRoomStep {
  const v = twin.step_room(
    i, dtS, input.doorFraction, input.foodW ?? 0,
    input.condenserC === undefined ? NaN : input.condenserC + kelvin,
    input.setpointC === undefined ? NaN : input.setpointC + kelvin,
    input.compressorEnabled ?? true,
    input.defrost === undefined ? -1 : input.defrost ? 1 : 0,
  );
  return {
    airC: v[0]! - kelvin,
    stockCoreMinC: v[1]! - kelvin,
    stockCoreMaxC: v[2]! - kelvin,
    evaporatorW: v[3]!,
    capacityW: v[4]!,
    compressorOn: v[5]!,
    electricW: v[6]!,
    doorW: v[17]!,
    doorSensibleW: v[7]!,
    doorLatentW: v[8]!,
    doorFrostW: v[9]!,
    envelopeW: v[10]!,
    stockW: v[11]!,
    frostKg: v[12]!,
    defrost: v[13] === 1,
    warmAlarm: v[14] === 1,
    doorAlarm: v[15] === 1,
    timeOfDayS: v[16]!,
  };
}

/** A room's books since it was built: what its air gained from outside (envelope, door, fans, defrost heat, the
 * crew's food) and its evaporator removed, heat given to the stock and the stock's moisture enthalpy [J],
 * electricity [J], the first-law closure (relative) and the air's starting temperature [°C]. */
export interface ColdRoomBooks {
  gainedJ: number;
  removedJ: number;
  toStockJ: number;
  stockMatterJ: number;
  electricJ: number;
  closure: number;
  air0C: number;
}

export function coldRoomBooks(twin: ColdTwinHandle, i: number): ColdRoomBooks {
  const v = twin.room_books(i);
  return {
    gainedJ: v[0]!,
    removedJ: v[1]!,
    toStockJ: v[2]!,
    stockMatterJ: v[3]!,
    electricJ: v[4]!,
    closure: v[5]!,
    air0C: v[6]! - kelvin,
  };
}

export interface IceStep {
  harvestKgS: number;
  iceKg: number;
  running: boolean;
  compressorW: number;
  electricW: number;
  rejectedW: number;
  waterKgS: number;
  meltKgS: number;
  binFull: boolean;
}

/** Step the ice machine by `dtS` seconds at condenser air and inlet water temperatures, the crew scooping `scoopKg`. */
export function stepIceMachine(
  twin: ColdTwinHandle,
  dtS: number,
  airC: number,
  waterC: number,
  scoopKg = 0,
  on = true,
): IceStep {
  const v = twin.step_ice(dtS, airC + kelvin, waterC + kelvin, scoopKg, on);
  return {
    harvestKgS: v[0]!,
    iceKg: v[1]!,
    running: v[2] === 1,
    compressorW: v[3]!,
    electricW: v[4]!,
    rejectedW: v[5]!,
    waterKgS: v[6]!,
    meltKgS: v[7]!,
    binFull: v[8] === 1,
  };
}

export interface ChillerStep {
  airC: number;
  coilW: number;
  capacityW: number;
  cop: number;
  electricW: number;
  doorW: number;
  /** The cabinet air was outside the coil card's validity and was evaluated at its edge. */
  clamped: boolean;
}

/** Step the blast chiller by `dtS` seconds (at most 60): door, the food's heat into its air, set point (default hard chill). */
export function stepBlastChiller(
  twin: ColdTwinHandle,
  dtS: number,
  doorFraction: number,
  foodW: number,
  setpointC?: number,
  on = true,
): ChillerStep {
  const v = twin.step_chiller(dtS, doorFraction, foodW, setpointC === undefined ? NaN : setpointC + kelvin, on);
  return {
    airC: v[0]! - kelvin,
    coilW: v[1]!,
    capacityW: v[2]!,
    cop: v[3]!,
    electricW: v[4]!,
    doorW: v[5]!,
    clamped: v[6] === 1,
  };
}
