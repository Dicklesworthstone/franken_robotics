/* tslint:disable */
/* eslint-disable */

/**
 * The kitchen's appliance twins. Burners are built once per placed burner; pots are stepped
 * statelessly, because the kitchen owns what is in them. Each combination oven keeps its own state.
 */
export class KitchenTwin {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * One open-top gas burner of full input `input_hhv_w` (higher heating value) and standing pilot
     * `pilot_hhv_w`, sized for a pot of diameter `pot_diameter_m`, in a room at `room_k` and site
     * pressure `p_pa`. Returns the burner's index.
     *
     * # Errors
     * FrankenSim's refusal of the burner, as the message.
     */
    add_burner(input_hhv_w: number, pilot_hhv_w: number, pot_diameter_m: number, room_k: number, p_pa: number): number;
    /**
     * An installed holding cabinet of exterior `w x d x h` [m] and element `rated_w`, cold.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    add_cabinet(rated_w: number, w_m: number, d_m: number, h_m: number, setpoint_k: number, room_k: number, room_rh: number, p_pa: number): number;
    /**
     * A combination oven, cold, at room temperature `room_k` and site pressure `p_pa`: FrankenSim's
     * oven model fitted to the measured ASTM F2861 22.4 kW twelve-pan combi, its steam generator fed
     * with supply water at `water_in_k`. Returns the oven's index.
     *
     * # Errors
     * FrankenSim's refusal of the fit, room or pressure, as the message.
     */
    add_combi(water_in_k: number, room_k: number, p_pa: number): number;
    /**
     * The installed conveyor dishwasher of `machine_w` with its `booster_w` rinse booster, filled from
     * the hot-water supply.
     */
    add_dishwasher(machine_w: number, booster_w: number, p_pa: number): number;
    /**
     * The installed twin-vat gas fryer, both vats cold and on.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    add_gas_fryer(rated_w: number, setpoint_k: number, room_k: number, p_pa: number): number;
    /**
     * The installed gas griddle, cold, its four burners solved at plate temperature `setpoint_k`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    add_gas_griddle(rated_w: number, setpoint_k: number, room_k: number, p_pa: number): number;
    /**
     * The installed steam-jacketed kettle of `element_w` and capacity `capacity_m3`, cold.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    add_kettle(element_w: number, capacity_m3: number, room_k: number, p_pa: number): number;
    /**
     * A microwave holding a dish of `mass_kg` of `food` (a FrankenSim food card id) at `t0_k` on a
     * `dish_l_m x dish_w_m` dish.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    add_microwave(food: string, mass_kg: number, t0_k: number, dish_l_m: number, dish_w_m: number, p_pa: number): number;
    /**
     * An installed combination oven of total rating `rated_w` and cavity `cavity_*_m`, cold, scaled
     * from the measured F2861 combi as `combi::placed_combi_spec` documents (the rating and cavity
     * known; the element and generator shares, wall, cavity capacity and steam leak estimated).
     * Returns the oven's index.
     *
     * # Errors
     * FrankenSim's refusal of the fit, rating, cavity, room or pressure, as the message.
     */
    add_placed_combi(rated_w: number, cavity_w_m: number, cavity_d_m: number, cavity_h_m: number, water_in_k: number, room_k: number, p_pa: number): number;
    /**
     * The installed tilt skillet, cold.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    add_tilt_skillet(rated_w: number, room_k: number, p_pa: number): number;
    /**
     * Full input of burner `i`, higher heating value [W].
     *
     * # Errors
     * No such burner.
     */
    burner_input_w(i: number): number;
    /**
     * The field names of [`Self::step_combi`]'s result, in order.
     */
    static combi_fields(): string[];
    /**
     * `[food_h_w_m2_k, cavity width, depth, height (m), element_w]` of combi `i`, for the food's heat.
     *
     * # Errors
     * No such oven.
     */
    combi_spec(i: number): Float64Array;
    /**
     * Drop `mass_kg` of frozen fries into basket `basket` of vat `vat` of fryer `i`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    fryer_drop_fries(i: number, vat: number, basket: number, mass_kg: number): void;
    /**
     * `[flame_k, efficiency_hhv]` of fryer `i`'s burners.
     *
     * # Errors
     * No such fryer.
     */
    fryer_gas_side(i: number): Float64Array;
    /**
     * Switch vat `vat` of fryer `i` on or off.
     *
     * # Errors
     * No such fryer.
     */
    fryer_switch(i: number, vat: number, on: boolean): void;
    constructor();
    /**
     * The field names of [`Self::step_pot`]'s result, in order.
     */
    static pot_fields(): string[];
    /**
     * Step cabinet `i`, its door open by `door_open` (0..1). Returns `[inside_k, element_w,
     * envelope_w, door_w, skin_k, rh]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_cabinet(i: number, dt_s: number, setpoint_k: number, room_k: number, room_rh: number, door_open: number): Float64Array;
    /**
     * Step combi `i` by `dt_s` (at most 60 s) in steam (`steam`) or convection mode at `setpoint_k`.
     * The kitchen gives the heat the cavity gave the food over the step and the steam that condensed
     * on it, the heat into the pans, and the heat that left through the open door. While `door_open`
     * the interlock holds the elements and generator off. Returns [`COMBI_FIELDS`]: the cavity
     * temperature after the step, and the step's mean rates and masses.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_combi(i: number, steam: boolean, dt_s: number, setpoint_k: number, room_k: number, food_heat_j: number, food_condensed_kg: number, pans_j: number, door_j: number, door_open: boolean): Float64Array;
    /**
     * Step dishwasher `i` at `racks_per_hour` (0 idle). Returns `[tank_k, booster_k, tank_heater_w,
     * booster_heater_w, motors_w, water_kg_s, vapour_kg_s, ware_w, room_w]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_dishwasher(i: number, dt_s: number, racks_per_hour: number, ware_in_k: number, room_k: number, room_rh: number): Float64Array;
    /**
     * Step fryer `i`. Returns `[oil_k vat 0, oil_k vat 1, gas_w, oil_w, flue_w, tripped 0, tripped 1,
     * lifted, lifted_core_k, lifted_water_loss]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_gas_fryer(i: number, dt_s: number, setpoint_k: number): Float64Array;
    /**
     * Step griddle `i` with `food_w` (heat into food) and `covered` (fraction food covers) for each of
     * its four zones. Returns `[surface_k zone 0..3, zones_firing, gas_w, plate_w, flue_w, food_w,
     * surface_loss_w]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_gas_griddle(i: number, dt_s: number, setpoint_k: number, room_k: number, food_w: Float64Array, covered: Float64Array): Float64Array;
    /**
     * Step kettle `i`, its dial holding the jacket at `jacket_set_k`, holding a product of `water_kg`
     * and solids of `solids_j_k` at `temp_k`. Returns `[temp_k, water_kg, jacket_k, jacket_gauge_pa,
     * element_w, product_w, jacket_loss_w, evaporated_kg, boiled_kg, cutoff (1/0)]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_kettle(i: number, dt_s: number, jacket_set_k: number, temp_k: number, water_kg: number, solids_j_k: number, lidded: boolean, room_k: number, room_rh: number): Float64Array;
    /**
     * Step microwave `i` at power `level` (0..1), its door open or shut. Returns `[mean_k, coldest_k,
     * hottest_k, surface_k, absorbed_w, electric_w, reflected, penetration_m, edge_refusal (1/0),
     * water_kg]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_microwave(i: number, dt_s: number, level: number, door_open: boolean, room_k: number, room_rh: number): Float64Array;
    /**
     * One step of `dt_s` (at most 60 s) of a lidded pot holding `water_kg` of water and solids
     * (steel and food) of heat capacity `solids_j_k`, at `temp_k`, in a room at `room_k`. With
     * `burner` given it sits on that burner at `setting` (0 off .. 1 full); without, it only loses
     * heat. Returns [`POT_FIELDS`]: the new temperature and water, and the step's mean rates.
     *
     * # Errors
     * FrankenSim's refusal (a bad step, setting, state or shape, the burner's operating point, or
     * IF97), as the message.
     */
    step_pot(burner: number | null | undefined, setting: number, dt_s: number, temp_k: number, water_kg: number, solids_j_k: number, diameter_m: number, height_m: number, emissivity: number, room_k: number, p_pa: number): Float64Array;
    /**
     * Step skillet `i` holding contents of `water_kg` and solids of `solids_j_k` at `temp_k`.
     * Returns `[temp_k, water_kg, contents_w, element_w, surface_k zone 0..2, evaporated_kg,
     * boiled_kg, top_room_w]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_tilt_skillet(i: number, dt_s: number, setpoint_k: number, temp_k: number, water_kg: number, solids_j_k: number, lidded: boolean, room_k: number, room_rh: number): Float64Array;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_kitchentwin_free: (a: number, b: number) => void;
    readonly kitchentwin_add_burner: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly kitchentwin_add_cabinet: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number, number];
    readonly kitchentwin_add_combi: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly kitchentwin_add_dishwasher: (a: number, b: number, c: number, d: number) => number;
    readonly kitchentwin_add_gas_fryer: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly kitchentwin_add_gas_griddle: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly kitchentwin_add_kettle: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly kitchentwin_add_microwave: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly kitchentwin_add_placed_combi: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly kitchentwin_add_tilt_skillet: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly kitchentwin_burner_input_w: (a: number, b: number) => [number, number, number];
    readonly kitchentwin_combi_fields: () => [number, number];
    readonly kitchentwin_combi_spec: (a: number, b: number) => [number, number, number, number];
    readonly kitchentwin_fryer_drop_fries: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly kitchentwin_fryer_gas_side: (a: number, b: number) => [number, number, number, number];
    readonly kitchentwin_fryer_switch: (a: number, b: number, c: number, d: number) => [number, number];
    readonly kitchentwin_new: () => number;
    readonly kitchentwin_pot_fields: () => [number, number];
    readonly kitchentwin_step_cabinet: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number, number];
    readonly kitchentwin_step_combi: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number) => [number, number, number, number];
    readonly kitchentwin_step_dishwasher: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number, number];
    readonly kitchentwin_step_gas_fryer: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly kitchentwin_step_gas_griddle: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number, number, number];
    readonly kitchentwin_step_kettle: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number) => [number, number, number, number];
    readonly kitchentwin_step_microwave: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number, number, number];
    readonly kitchentwin_step_pot: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number, number, number];
    readonly kitchentwin_step_tilt_skillet: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number) => [number, number, number, number];
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __externref_drop_slice: (a: number, b: number) => void;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
