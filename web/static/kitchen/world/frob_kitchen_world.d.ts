/* tslint:disable */
/* eslint-disable */

/**
 * The kitchen's FrankenSim world.
 */
export class KitchenWorld {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Give a robot (already added and resting on its feet) a whole-body controller: from now on its base moves
     * only by what its feet push. Humanoids walk (DCM), quadrupeds trot.
     */
    add_controller(robot: string): void;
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
     * Fixed axis-aligned boxes, flat `[min x, y, z, max x, y, z, …]`, each with the number of the fixture it belongs to
     * (a link's contacts with one fixture are culled together). Returns how many were added.
     */
    add_static_boxes(boxes: Float64Array, groups: Uint32Array, mu: number): number;
    /**
     * A fixed convex hull of world points, flat `[x, y, z, …]`.
     */
    add_static_hull(points: Float64Array, mu: number): number;
    /**
     * A body's local configuration (root free joint first: position, quaternion `[w, x, y, z]`).
     */
    body_q(id: string): Float64Array;
    /**
     * The joint behind each configuration coordinate after the root, in [`Self::body_q`] order.
     */
    body_q_names(id: string): string[];
    body_v(id: string): Float64Array;
    clear_hand_target(robot: string, side: number): void;
    /**
     * Contacts in the last substep.
     */
    contact_count(): number;
    /**
     * Last step's contacts, [`CONTACT_FIELDS`] each: link a, link b (`-1` static), point, normal (a→b), distance,
     * normal and two friction forces, tangent 1, tangent 2.
     */
    contacts(): Float64Array;
    /**
     * Contacts dropped so far as more than eight between two things, or past the solver's row budget.
     */
    contacts_culled(): number;
    /**
     * The controller's last period: `[com x, y, z, com vx, vy, vz, dcm x, y, dcm ref x, y, vrp x, y, standing (1/0),
     * steps taken, QP failures, feet n]`, then per foot `[in stance (1/0), vertical force N, planned x, y, yaw, at x, y]`
     * (planned `NaN` when that foot has no planned foothold; `at` is where the foot is now).
     */
    controller_state(robot: string): Float64Array;
    /**
     * Links of a body (newline-separated names) that never collide with one another, e.g. a hand's palm and fingers;
     * each still collides with everything else. Returns the pairs added.
     */
    exclude_self_contacts(id: string, names: string): number;
    /**
     * Sample points of a body's colliders (box corners, cylinder rims, hull vertices) in their links' frames, flat
     * `[link index within the body, x, y, z]`, for checking the colliders against the shapes they were made from.
     */
    geom_samples(id: string): Float64Array;
    grasp(robot: string, link: string, prop: string, on: boolean): void;
    /**
     * Name of a robot's hand link (side 0 = left or the only arm), for [`Self::grasp`].
     */
    hand_link(robot: string, side: number): string;
    /**
     * Joint name per link of a body (empty for its root; fixed joints keep their names).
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
     * The effective mass [kg] a contact at world point `(px, py, pz)` of a body's link meets along `(ux, uy, uz)`:
     * 1 / (J M⁻¹ Jᵀ) at the present state ([`World::point_effective_mass`]). Read-only.
     */
    point_effective_mass(id: string, link: string, px: number, py: number, pz: number, ux: number, uy: number, uz: number): number;
    /**
     * Remove a robot's controller (its servos keep their last targets).
     */
    remove_controller(robot: string): void;
    /**
     * Base twist command: forward and lateral speed [m/s] in the robot's heading frame, yaw rate [rad/s].
     */
    set_base_command(robot: string, vx: number, vy: number, wz: number): void;
    /**
     * Set a body's local configuration (as [`Self::body_q`] gives it), e.g. a robot's joints to a posture before its
     * controller is added (which takes the present posture as its nominal one).
     */
    set_body_q(id: string, q: Float64Array): void;
    /**
     * Feedforward generalized forces, local dof order.
     */
    set_feedforward(id: string, tau: Float64Array): void;
    /**
     * World-aligned bounds of a grease spill on the existing floor.
     */
    set_floor_spill(x0: number, y0: number, x1: number, y1: number, mu: number): void;
    /**
     * Replace the floor's friction zones (`world::FloorZone`), [`ZONE_FIELDS`] values each: the rectangle's x0, y0, x1,
     * y1 [m], its friction, how far outside it its edge begins and how wide the edge is [m], and 1 for a smoothstep
     * edge (0 for a straight one). Empty removes them. The spill of [`Self::set_floor_spill`] is kept.
     */
    set_floor_zones(rows: Float64Array): void;
    /**
     * Close or open a hand's fingers (or the jaw).
     */
    set_gripper(robot: string, side: number, closed: boolean): void;
    /**
     * A hand target (side 0 = left or the only arm): position and quaternion `[w, x, y, z]`, in the world or (when
     * `base_frame`) in the robot's heading frame at floor level.
     */
    set_hand_target(robot: string, side: number, px: number, py: number, pz: number, qw: number, qx: number, qy: number, qz: number, base_frame: boolean): void;
    /**
     * Command named joints (newline-separated names) to angles [rad]; `NaN` hands a joint back to the nominal posture.
     * The robot's own torques track them (see `Controller::set_joint_posture`); leg joints are refused.
     */
    set_joint_posture(robot: string, names: string, q: Float64Array): void;
    /**
     * Servo targets and gains, in the body's local qpos and dof order.
     */
    set_joint_targets(id: string, q_des: Float64Array, kp: Float64Array, kd: Float64Array): void;
    /**
     * A load of `mass` [kg] carried at `(px, py, pz)` in a link's frame, which is not a body of the world (a pot the
     * kitchen's task layer has in a robot's hands): its weight acts there. Zero removes it. Pair it with
     * [`Self::set_payload`] so the robot's controller balances it.
     */
    set_link_load(id: string, link: string, px: number, py: number, pz: number, mass: number): void;
    /**
     * Accepted rack and door motion as flat rows of 15 values (see `World::set_moving_boxes`).
     */
    set_moving_boxes(rows: Float64Array, duration: number, mu: number): void;
    /**
     * A load held in a hand [kg], for the controller's dynamics (pair it with [`Self::grasp`]).
     */
    set_payload(robot: string, side: number, mass: number): void;
    /**
     * Read back, from the next substep on, what the feet's contacts with the floor do (`world::FootFloor`); `false`
     * stops it. It only reads.
     */
    set_slip_readback(on: boolean): void;
    /**
     * A place to stand (`on`): the middle of the feet at (x, y), heading `yaw`. A quadruped steps its feet onto
     * footholds about it and stands (see `Controller::set_stance_target`); `on = false` clears it.
     */
    set_stance_target(robot: string, x: number, y: number, yaw: number, on: boolean): void;
    /**
     * Read back, from the next substep on, the torque every robot joint delivers (`world::TorqueReadback`); `false`
     * stops it. It only reads.
     */
    set_torque_readback(on: boolean): void;
    /**
     * Keep a humanoid's feet in the twist box while it walks forward (`true`, the default for every controller), or
     * let them twist with their whole friction (`false`): `Controller::set_twist_box`.
     */
    set_twist_box(robot: string, on: boolean): void;
    /**
     * Substeps redone as two halves because the contact solve did not converge at its tolerance, so far.
     */
    split_substeps(): number;
    step(dt: number): void;
    /**
     * Advance `dt` seconds with every controller acting each control period (4 ms).
     */
    step_controlled(dt: number): void;
    /**
     * A body's bumper over every substep since it was last taken, and a fresh one started (`world::Bumper`), as
     * [`BUMPER_FIELDS`] values: the strongest total force between it and any one other body [N] (the floor and what it
     * stands on excluded), its link and the other side (world link indices, `-1` for none or the static world), that
     * pair's point x, y, z, the substep it was read in [s], the strongest such force in the last substep [N], the
     * contact impulse Σ F·h [N·s], the strongest force between two of its own links [N] and those links, then the time
     * [s] and substeps covered and the shortest substep [s].
     */
    take_bumper(id: string): Float64Array;
    /**
     * A controlled robot's stances: `[largest slip of any stance so far m, rows]`, then [`STANCE_FIELDS`] values for
     * each stance that ended since this was last called, and for each foot's present one: foot, 1 if it has ended,
     * first and last time planted [s], where its sole's centre was first planted (x, y) and the farthest the centre got
     * from there [m], the largest friction utilisation |f_t|/(μ·f_n), the lowest friction met (NaN when its contacts
     * were never read), the path its contact points slid [m], the time they did [s], and the time it was loaded [s].
     * Without the readback only the head is there.
     */
    take_stances(robot: string): Float64Array;
    /**
     * A robot's joint torques since they were last taken, and a fresh readback started: `[joints n, time s, substeps]`,
     * then per joint (in [`Self::body_q_names`] order) [`TORQUE_FIELDS`] values: rated effort [N·m], the last
     * substep's torque [N·m], the largest |torque| [N·m] and its ratio to the effort, time above the effort [s],
     * mechanical energy [J] and the largest mechanical power [W]. Empty while the readback is off.
     */
    take_torques(id: string): Float64Array;
    time(): number;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_kitchenworld_free: (a: number, b: number) => void;
    readonly kitchenworld_add_controller: (a: number, b: number, c: number) => [number, number];
    readonly kitchenworld_add_door: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number) => [number, number, number];
    readonly kitchenworld_add_floor: (a: number, b: number, c: number) => void;
    readonly kitchenworld_add_prop_box: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number) => [number, number, number];
    readonly kitchenworld_add_prop_cylinder: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number];
    readonly kitchenworld_add_prop_hull: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number) => [number, number, number];
    readonly kitchenworld_add_robot_urdf: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number, n: number, o: number, p: number, q: number, r: number, s: number) => [number, number, number];
    readonly kitchenworld_add_static_box: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number, number];
    readonly kitchenworld_add_static_boxes: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number];
    readonly kitchenworld_add_static_hull: (a: number, b: number, c: number, d: number) => [number, number, number];
    readonly kitchenworld_body_q: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_body_q_names: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_body_v: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_clear_hand_target: (a: number, b: number, c: number, d: number) => [number, number];
    readonly kitchenworld_contact_count: (a: number) => number;
    readonly kitchenworld_contacts: (a: number) => [number, number];
    readonly kitchenworld_contacts_culled: (a: number) => number;
    readonly kitchenworld_controller_state: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_exclude_self_contacts: (a: number, b: number, c: number, d: number, e: number) => [number, number, number];
    readonly kitchenworld_geom_samples: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_grasp: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number) => [number, number];
    readonly kitchenworld_hand_link: (a: number, b: number, c: number, d: number) => [number, number, number, number];
    readonly kitchenworld_joint_names: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_last_narrowphase_error: (a: number) => [number, number];
    readonly kitchenworld_link_contact_forces: (a: number) => [number, number, number, number];
    readonly kitchenworld_link_names: (a: number) => [number, number, number, number];
    readonly kitchenworld_link_poses: (a: number) => [number, number, number, number];
    readonly kitchenworld_link_range: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_narrowphase_error_count: (a: number) => number;
    readonly kitchenworld_new: (a: number, b: number, c: number, d: number) => number;
    readonly kitchenworld_place_on: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly kitchenworld_point_effective_mass: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number) => [number, number, number];
    readonly kitchenworld_remove_controller: (a: number, b: number, c: number) => void;
    readonly kitchenworld_set_base_command: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly kitchenworld_set_body_q: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly kitchenworld_set_feedforward: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly kitchenworld_set_floor_spill: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number];
    readonly kitchenworld_set_floor_zones: (a: number, b: number, c: number) => [number, number];
    readonly kitchenworld_set_gripper: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly kitchenworld_set_hand_target: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number) => [number, number];
    readonly kitchenworld_set_joint_posture: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number];
    readonly kitchenworld_set_joint_targets: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number];
    readonly kitchenworld_set_link_load: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number) => [number, number];
    readonly kitchenworld_set_moving_boxes: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly kitchenworld_set_payload: (a: number, b: number, c: number, d: number, e: number) => [number, number];
    readonly kitchenworld_set_slip_readback: (a: number, b: number) => void;
    readonly kitchenworld_set_stance_target: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number];
    readonly kitchenworld_set_torque_readback: (a: number, b: number) => void;
    readonly kitchenworld_set_twist_box: (a: number, b: number, c: number, d: number) => [number, number];
    readonly kitchenworld_split_substeps: (a: number) => number;
    readonly kitchenworld_step: (a: number, b: number) => [number, number];
    readonly kitchenworld_step_controlled: (a: number, b: number) => [number, number];
    readonly kitchenworld_take_bumper: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_take_stances: (a: number, b: number, c: number) => [number, number, number, number];
    readonly kitchenworld_take_torques: (a: number, b: number, c: number) => [number, number, number, number];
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
