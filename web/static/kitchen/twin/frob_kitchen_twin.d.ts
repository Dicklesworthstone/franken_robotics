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
     * A combination oven, cold, at room temperature `room_k` and site pressure `p_pa`: FrankenSim's
     * oven model fitted to the measured ASTM F2861 22.4 kW twelve-pan combi, its steam generator fed
     * with supply water at `water_in_k`. Returns the oven's index.
     *
     * # Errors
     * FrankenSim's refusal of the fit, room or pressure, as the message.
     */
    add_combi(water_in_k: number, room_k: number, p_pa: number): number;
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
    constructor();
    /**
     * The field names of [`Self::step_pot`]'s result, in order.
     */
    static pot_fields(): string[];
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
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_kitchentwin_free: (a: number, b: number) => void;
    readonly kitchentwin_add_burner: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly kitchentwin_add_combi: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly kitchentwin_add_placed_combi: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number, number];
    readonly kitchentwin_burner_input_w: (a: number, b: number) => [number, number, number];
    readonly kitchentwin_combi_fields: () => [number, number];
    readonly kitchentwin_combi_spec: (a: number, b: number) => [number, number, number, number];
    readonly kitchentwin_new: () => number;
    readonly kitchentwin_pot_fields: () => [number, number];
    readonly kitchentwin_step_combi: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number) => [number, number, number, number];
    readonly kitchentwin_step_pot: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number, number, number];
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __externref_table_dealloc: (a: number) => void;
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
