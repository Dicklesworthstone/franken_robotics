/* tslint:disable */
/* eslint-disable */

/**
 * The kitchen's cold chain: the walk-in cooler and freezer, a reach-in refrigerator and freezer,
 * the ice machine and the blast chiller.
 */
export class ColdTwin {
    free(): void;
    [Symbol.dispose](): void;
    static book_fields(): string[];
    static chiller_fields(): string[];
    static ice_fields(): string[];
    /**
     * Every cold fixture at its set point at `time_of_day_s`, the rooms' stock in them when
     * `with_stock`, `ice_kg` in the ice bin.
     *
     * # Errors
     * FrankenSim's refusal of a room, cycle or food body, as the message.
     */
    constructor(with_stock: boolean, time_of_day_s: number, ice_kg: number);
    /**
     * Room `i`'s books since it was built, [`BOOK_FIELDS`]: heat the air gained from outside (envelope,
     * door, fans, defrost heat and the crew's food) and the evaporator removed, heat given to the
     * stock and the stock's moisture enthalpy [J], electricity [J], the first-law closure (relative)
     * and the air's starting temperature [K].
     *
     * # Errors
     * No such room.
     */
    room_books(i: number): Float64Array;
    static room_fields(): string[];
    /**
     * The rooms' fixture ids, in index order.
     */
    room_fixtures(): string[];
    /**
     * `[setpoint_k, hold_limit_k, band_k, door_leaves, door_width_m, door_height_m, c_j_k,
     * ua_kitchen_w_k, ua_slab_w_k]` of room `i`.
     *
     * # Errors
     * No such room.
     */
    room_spec(i: number): Float64Array;
    /**
     * Step the blast chiller by `dt_s` (at most 60 s), the door at `door_fraction`, the food giving
     * `food_w` to the air, at `setpoint_k` (NaN: hard chill), the coil `on`. Returns
     * [`CHILLER_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_chiller(dt_s: number, door_fraction: number, food_w: number, setpoint_k: number, on: boolean): Float64Array;
    /**
     * Step the ice machine by `dt_s` at condenser air `air_k` and inlet water `water_k`, the crew
     * scooping `scoop_kg`, switched `on`. Returns [`ICE_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_ice(dt_s: number, air_k: number, water_k: number, scoop_kg: number, on: boolean): Float64Array;
    /**
     * Step room `i` by `dt_s` (at most 60 s). `door_fraction`: 0 shut .. 1 one leaf open (up to its
     * leaves); `food_w`: heat the crew's food puts into the air; `condenser_k`, `setpoint_k`: NaN for
     * the kitchen air and the room's own; `defrost`: -1 the schedule, 0 forced off, 1 forced on.
     * Returns [`ROOM_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_room(i: number, dt_s: number, door_fraction: number, food_w: number, condenser_k: number, setpoint_k: number, compressor_enabled: boolean, defrost: number): Float64Array;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_coldtwin_free: (a: number, b: number) => void;
    readonly coldtwin_book_fields: () => [number, number];
    readonly coldtwin_chiller_fields: () => [number, number];
    readonly coldtwin_ice_fields: () => [number, number];
    readonly coldtwin_new: (a: number, b: number, c: number) => [number, number, number];
    readonly coldtwin_room_books: (a: number, b: number) => [number, number, number, number];
    readonly coldtwin_room_fields: () => [number, number];
    readonly coldtwin_room_fixtures: (a: number) => [number, number];
    readonly coldtwin_room_spec: (a: number, b: number) => [number, number, number, number];
    readonly coldtwin_step_chiller: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly coldtwin_step_ice: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly coldtwin_step_room: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number, number, number];
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __externref_drop_slice: (a: number, b: number) => void;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __externref_table_dealloc: (a: number) => void;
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
