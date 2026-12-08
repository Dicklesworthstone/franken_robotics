/* tslint:disable */
/* eslint-disable */

/**
 * The kitchen's prep equipment twins, each created once for a placed fixture and stepped as the kitchen
 * runs.
 */
export class PrepTwin {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * A 20 qt planetary mixer at rest, its bowl empty, in a room at `room_c`. Returns its index.
     *
     * # Errors
     * The motor does not build.
     */
    add_mixer(room_c: number): number;
    /**
     * An S-blade processor at rest, its bowl empty, in a room at `room_c`. Returns its index.
     *
     * # Errors
     * The motor does not build.
     */
    add_processor(room_c: number): number;
    /**
     * A portion scale, empty. Returns its index.
     */
    add_scale(): number;
    /**
     * A rotary slicer at rest in a room at `room_c`. Returns its index.
     *
     * # Errors
     * The motor does not build.
     */
    add_slicer(room_c: number): number;
    static mixer_fields(): string[];
    /**
     * Put dough into mixer `i`'s bowl.
     *
     * # Errors
     * The mixer's refusal, as the message.
     */
    mixer_load(i: number, food: number, mass_kg: number, temp_c: number): void;
    /**
     * Set mixer `i`'s controls: switch, speed 1-3, guard, bowl lift.
     *
     * # Errors
     * A bad speed or a shift while running, as the message.
     */
    mixer_set(i: number, on: boolean, speed: number, guard_closed: boolean, bowl_up: boolean): void;
    /**
     * Take the dough out of mixer `i`. Returns `[food code, mass kg, temperature C]`, empty if none.
     *
     * # Errors
     * No such mixer.
     */
    mixer_unload(i: number): Float64Array;
    constructor();
    static processor_fields(): string[];
    /**
     * Put a batch into processor `i`'s bowl.
     *
     * # Errors
     * The processor's or FrankenSim's refusal, as the message.
     */
    processor_load(i: number, food: number, mass_kg: number, piece_m: number, temp_c: number): void;
    /**
     * Switch processor `i`.
     *
     * # Errors
     * No such processor.
     */
    processor_switch(i: number, on: boolean): void;
    /**
     * Empty processor `i`'s bowl. Returns `[food code, mass kg, temperature C]`, empty if it was empty.
     *
     * # Errors
     * No such processor.
     */
    processor_unload(i: number): Float64Array;
    static scale_fields(): string[];
    /**
     * Set `mass_kg` down on scale `i` from `drop_m`.
     *
     * # Errors
     * The scale's refusal, as the message.
     */
    scale_place(i: number, mass_kg: number, drop_m: number): void;
    /**
     * Lift `mass_kg` off scale `i`.
     *
     * # Errors
     * The scale's refusal, as the message.
     */
    scale_remove(i: number, mass_kg: number): void;
    /**
     * Zero scale `i`.
     *
     * # Errors
     * No such scale.
     */
    scale_tare(i: number): void;
    static slicer_fields(): string[];
    /**
     * Push slicer `i`'s carriage through a pass (see `Slicer::start_pass`); `food` is a food code.
     *
     * # Errors
     * FrankenSim's refusal or the slicer's, as the message.
     */
    slicer_pass(i: number, food: number, temp_c: number, width_m: number, height_m: number, thickness_m: number, carriage_m_s: number): void;
    /**
     * Switch slicer `i`'s knife.
     *
     * # Errors
     * No such slicer.
     */
    slicer_switch(i: number, on: boolean): void;
    /**
     * Advance mixer `i` by `dt_s`. Returns [`MIXER_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_mixer(i: number, dt_s: number): Float64Array;
    /**
     * Advance processor `i` by `dt_s`. Returns [`PROCESSOR_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_processor(i: number, dt_s: number): Float64Array;
    /**
     * Advance scale `i` by `dt_s`. Returns [`SCALE_FIELDS`].
     *
     * # Errors
     * A bad step, as the message.
     */
    step_scale(i: number, dt_s: number): Float64Array;
    /**
     * Advance slicer `i` by `dt_s`. Returns [`SLICER_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     */
    step_slicer(i: number, dt_s: number): Float64Array;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_preptwin_free: (a: number, b: number) => void;
    readonly preptwin_add_mixer: (a: number, b: number) => [number, number, number];
    readonly preptwin_add_processor: (a: number, b: number) => [number, number, number];
    readonly preptwin_add_scale: (a: number) => number;
    readonly preptwin_add_slicer: (a: number, b: number) => [number, number, number];
    readonly preptwin_mixer_fields: () => [number, number];
    readonly preptwin_mixer_load: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly preptwin_mixer_set: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly preptwin_mixer_unload: (a: number, b: number) => [number, number, number, number];
    readonly preptwin_new: () => number;
    readonly preptwin_processor_fields: () => [number, number];
    readonly preptwin_processor_load: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly preptwin_processor_switch: (a: number, b: number, c: number) => [number, number];
    readonly preptwin_processor_unload: (a: number, b: number) => [number, number, number, number];
    readonly preptwin_scale_fields: () => [number, number];
    readonly preptwin_scale_place: (a: number, b: number, c: number, d: number) => [number, number];
    readonly preptwin_scale_remove: (a: number, b: number, c: number) => [number, number];
    readonly preptwin_scale_tare: (a: number, b: number) => [number, number];
    readonly preptwin_slicer_fields: () => [number, number];
    readonly preptwin_slicer_pass: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number];
    readonly preptwin_slicer_switch: (a: number, b: number, c: number) => [number, number];
    readonly preptwin_step_mixer: (a: number, b: number, c: number) => [number, number, number, number];
    readonly preptwin_step_processor: (a: number, b: number, c: number) => [number, number, number, number];
    readonly preptwin_step_scale: (a: number, b: number, c: number) => [number, number, number, number];
    readonly preptwin_step_slicer: (a: number, b: number, c: number) => [number, number, number, number];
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
