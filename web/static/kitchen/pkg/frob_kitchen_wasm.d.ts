/* tslint:disable */
/* eslint-disable */

/**
 * Zero-alloc WASM wrapper around `BadasEdgeHyperKernel` (single-pass RGBA -> T=16 arena -> K=6 rollouts).
 */
export class WasmBadasKernel {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Infer BADAS-3.0 risk, `(a, kappa)` stopping trajectory fan, `KA-266` lawfulness,
     * and 16x16 patch heatmap directly from raw camera pixels (`RGBA` or `RGB`).
     */
    infer_rgba(pixels: Uint8Array, channels: number, width: number, height: number, frame_seq: number, ego_speed_mps: number, mu_est: number, wheelbase_m: number, max_steer_rad: number): Float64Array;
    constructor();
    reset(): void;
}

/**
 * Persistent physics engine combining MuJoCo coupled Delassus multi-contact PGS,
 * `frob-lie` 4-chart Log + bounded Cayley SE(3) integration, and 4-corner Split-Mu
 * mechanics + Kelvin-Voigt suspension ODE.
 */
export class WasmKitchenPhysics {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Resume a chassis spring at the pose actually admitted by the articulated
     * scene. A clipped motor step ends at rest. Other bodies retain their spring
     * displacement and velocity, including neighbours in the same native batch.
     */
    accept_stopped_suspension(body_id: number, heave_m: number, pitch_rad: number, roll_rad: number): boolean;
    clear_state(): void;
    /**
     * Supply the verified cross-body sweeps for this prepared substep. Omitted
     * pairs use their normal fitted planar manifold. A zero-count row is clear.
     */
    finish_peer_step(room_w: number, room_d: number, packed: Float64Array): Float64Array;
    /**
     * Applied body-frame drive Fx/Fy (N), yaw moment (N m), and the force
     * (N) and yaw moment (N m) limits, in the last step's body order.
     */
    last_drive_effort(): Float64Array;
    constructor();
    /**
     * Prepare traction once. Rows are body id, free end x/y/yaw, body vx/vy,
     * yaw rate, free end heave/pitch/roll and measured tire/sole friction slip.
     */
    prepare_peer_step(dt_s: number, wet_floor: boolean, body_inputs: Float64Array): Float64Array;
    /**
     * Predict the paths left by room, fixture and unchecked peer contacts before
     * sweeping the fitted pairs. The real substep still owns all warm starts,
     * traction and suspension. An empty result means the free paths stand.
     */
    preview_unchecked_step(room_w: number, room_d: number, checked_zero_headers: Float64Array): Float64Array;
    /**
     * Undo every native substep of a failed scene transaction, including new bodies.
     */
    restore_suspensions(): void;
    /**
     * Preserve the spring positions and rates before a scene-checked fleet frame.
     */
    save_suspensions(): void;
    /**
     * Set grounded body heights and fixture underside elevations in packed row
     * order. Re-upload after replacing the obstacles or changing the fleet.
     */
    set_contact_heights(body_heights_m: Float64Array, obstacle_min_z_m: Float64Array): void;
    /**
     * Upload active static/dynamic obstacle AABBs (`[id, min_x, min_y, max_x, max_y, mu] * N`).
     */
    set_obstacles(data: Float64Array): void;
    /**
     * Replace dynamic peer outlines: each row is body id, vertex count, then x/y pairs.
     */
    set_peer_footprints(packed: Float64Array): void;
    /**
     * Move only the central grease spill, preserving the surveyed freezer and dish-pit surfaces.
     */
    set_spill_offset(x_m: number, y_m: number): void;
    /**
     * Step all robots simultaneously over `dt_s` with coupled Delassus contact resolution.
     *
     * Input per robot (`BODY_INPUT_STRIDE = 21`):
     * `[0]=id, [1]=x, [2]=y, [3]=yaw, [4]=vx_prev, [5]=vy_prev, [6]=omega_prev,`
     * `[7]=half_len, [8]=half_wid, [9]=mass_kg, [10]=inertia_zz, [11]=wheelbase,`
     * `[12]=track_w, [13]=cg_h, [14]=goal_x, [15]=goal_y, [16]=goal_yaw,`
     * `[17]=cmd_vx_body, [18]=cmd_vy_body, [19]=cmd_omega, [20]=max_accel`
     *
     * Output per robot (`BODY_OUTPUT_STRIDE = 30`):
     * `[0]=x, [1]=y, [2]=yaw, [3]=vx_body, [4]=vy_body, [5]=omega,`
     * `[6]=heave_m, [7]=pitch_rad, [8]=roll_rad, [9]=slip_ratio, [10]=mu_eff,`
     * `[11..15]=fz_fl..fz_rr, [15..19]=mu_fl..mu_rr, [19]=split_mu_yaw_nm,`
     * `[20]=contact_count, [21]=max_force_n, [22]=has_cp, [23]=cp_x, [24]=cp_y,`
     * `[25]=slip_impulse_ns, [26]=lie_log_norm, [27]=lie_power_w, [28]=lie_substeps, [29]=chart_code`
     */
    step_fleet(room_w: number, room_d: number, dt_s: number, wet_floor: boolean, body_inputs: Float64Array): Float64Array;
}

/**
 * Return air density inside the room (kg/m³), exchange mass flow (kg/s),
 * sensible heat, latent heat, frost-fusion load (W), and incoming moisture (kg/s).
 * Positive terms enter the enclosure. An invalid boundary condition is an error.
 */
export function kitchen_door_exchange(width_m: number, height_m: number, open_fraction: number, curtain_transmission: number, pressure_pa: number, ambient_k: number, ambient_rh: number, enclosure_k: number, enclosure_rh: number): Float64Array;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_wasmbadaskernel_free: (a: number, b: number) => void;
    readonly __wbg_wasmkitchenphysics_free: (a: number, b: number) => void;
    readonly kitchen_door_exchange: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number, number, number];
    readonly wasmbadaskernel_infer_rgba: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number) => [number, number];
    readonly wasmbadaskernel_new: () => number;
    readonly wasmbadaskernel_reset: (a: number) => void;
    readonly wasmkitchenphysics_accept_stopped_suspension: (a: number, b: number, c: number, d: number, e: number) => number;
    readonly wasmkitchenphysics_clear_state: (a: number) => void;
    readonly wasmkitchenphysics_finish_peer_step: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly wasmkitchenphysics_last_drive_effort: (a: number) => [number, number];
    readonly wasmkitchenphysics_new: () => number;
    readonly wasmkitchenphysics_prepare_peer_step: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly wasmkitchenphysics_preview_unchecked_step: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly wasmkitchenphysics_restore_suspensions: (a: number) => void;
    readonly wasmkitchenphysics_save_suspensions: (a: number) => void;
    readonly wasmkitchenphysics_set_contact_heights: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly wasmkitchenphysics_set_obstacles: (a: number, b: number, c: number) => void;
    readonly wasmkitchenphysics_set_peer_footprints: (a: number, b: number, c: number) => void;
    readonly wasmkitchenphysics_set_spill_offset: (a: number, b: number, c: number) => void;
    readonly wasmkitchenphysics_step_fleet: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number];
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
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
