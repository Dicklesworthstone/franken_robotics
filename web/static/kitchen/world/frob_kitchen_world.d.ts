/* tslint:disable */
/* eslint-disable */

/**
 * The kitchen's FrankenSim world.
 */
export class KitchenWorld {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * A hinged door: hinge pose, leaf half extents and offset in the hinge frame, mass, limits [rad], closer
     * stiffness and damping, closed angle.
     */
    add_door(id: string, hinge: Float64Array, half: Float64Array, offset: Float64Array, mass: number, lower: number, upper: number, stiffness: number, damping: number, closed: number, mu: number): number;
    add_floor(height: number, mu: number): void;
    /**
     * A free solid box prop of `mass` and half extents.
     */
    add_prop_box(id: string, mass: number, hx: number, hy: number, hz: number, px: number, py: number, pz: number, qw: number, qx: number, qy: number, qz: number, mu: number): number;
    /**
     * A free solid cylinder prop (axis z) of `mass`.
     */
    add_prop_cylinder(id: string, mass: number, radius: number, half_length: number, px: number, py: number, pz: number, qw: number, qx: number, qy: number, qz: number, mu: number): number;
    /**
     * A free convex-hull prop of `mass`: `points` flat `[x, y, z, …]` in its body frame, centre of mass at the
     * frame origin, inertia that of its bounding box (an estimate).
     */
    add_prop_hull(id: string, mass: number, points: Float64Array, px: number, py: number, pz: number, qw: number, qx: number, qy: number, qz: number, mu: number): number;
    /**
     * A robot from URDF. Its `<mesh filename=…>` collisions are convex hulls: `hull_names` (newline-separated),
     * `hull_counts` points each, `hull_points` flat in their link frames.
     */
    add_robot_urdf(id: string, xml: string, hull_names: string, hull_counts: Uint32Array, hull_points: Float64Array, px: number, py: number, pz: number, qw: number, qx: number, qy: number, qz: number, mu: number): number;
    /**
     * A fixed box; pose as position and quaternion `[w, x, y, z]`.
     */
    add_static_box(hx: number, hy: number, hz: number, px: number, py: number, pz: number, qw: number, qx: number, qy: number, qz: number, mu: number): number;
    /**
     * A fixed convex hull of world points, flat `[x, y, z, …]`.
     */
    add_static_hull(points: Float64Array, mu: number): number;
    /**
     * A body's local configuration (root free joint first: position, quaternion `[w, x, y, z]`).
     */
    body_q(id: string): Float64Array;
    body_v(id: string): Float64Array;
    /**
     * Last step's contacts, [`CONTACT_FIELDS`] each: link a, link b (`-1` static), point, normal (a→b), distance,
     * normal and two friction forces, tangent 1, tangent 2.
     */
    contacts(): Float64Array;
    grasp(robot: string, link: string, prop: string, on: boolean): void;
    /**
     * Joint name per link of a body (empty for its root and fixed links).
     */
    joint_names(id: string): string[];
    /**
     * The last refused narrowphase query, empty when none.
     */
    last_narrowphase_error(): string;
    /**
     * Total contact force [N] per link, flat `[fx, fy, fz, …]`.
     */
    link_contact_forces(): Float64Array;
    link_names(): string[];
    /**
     * `[x, y, z, qw, qx, qy, qz]` per link, world order.
     */
    link_poses(): Float64Array;
    /**
     * `[start, end)` of a body's links in world order.
     */
    link_range(id: string): Uint32Array;
    /**
     * Narrowphase queries FrankenSim refused so far (those pairs had no contact that substep).
     */
    narrowphase_error_count(): number;
    /**
     * An empty world: substep [s] and gravity (world frame, z up).
     */
    constructor(substep: number, gx: number, gy: number, gz: number);
    /**
     * Lift or lower a body so its lowest collider rests `clearance` above `z`.
     */
    place_on(id: string, z: number, clearance: number): void;
    /**
     * Feedforward generalized forces, local dof order.
     */
    set_feedforward(id: string, tau: Float64Array): void;
    /**
     * Servo targets and gains, in the body's local qpos and dof order.
     */
    set_joint_targets(id: string, q_des: Float64Array, kp: Float64Array, kd: Float64Array): void;
    step(dt: number): void;
    time(): number;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_kitchenworld_free: (a: number, b: number) => void;
    readonly kitchenworld_add_door: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number) => [number, number, number];
    readonly kitchenworld_add_floor: (a: number, b: number, c: number) => void;
    readonly kitchenworld_add_prop_box: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number) => [number, number, number];
    readonly kitchenworld_add_prop_cylinder: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number];
    readonly kitchenworld_add_prop_hull: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number];
    readonly kitchenworld_add_robot_urdf: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number, q: number, r: number, s: number) => [number, number, number];
    readonly kitchenworld_add_static_box: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number, number];
    readonly kitchenworld_add_static_hull: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly kitchenworld_body_q: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_body_v: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_contacts: (a: number) => [number, number];
    readonly kitchenworld_grasp: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number];
    readonly kitchenworld_joint_names: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_last_narrowphase_error: (a: number) => [number, number];
    readonly kitchenworld_link_contact_forces: (a: number) => [number, number, number, number];
    readonly kitchenworld_link_names: (a: number) => [number, number, number, number];
    readonly kitchenworld_link_poses: (a: number) => [number, number, number, number];
    readonly kitchenworld_link_range: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_narrowphase_error_count: (a: number) => number;
    readonly kitchenworld_new: (a: number, b: number, c: number, d: number) => number;
    readonly kitchenworld_place_on: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly kitchenworld_set_feedforward: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly kitchenworld_set_joint_targets: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number];
    readonly kitchenworld_step: (a: number, b: number) => [number, number];
    readonly kitchenworld_time: (a: number) => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __externref_drop_slice: (a: number, b: number) => void;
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
