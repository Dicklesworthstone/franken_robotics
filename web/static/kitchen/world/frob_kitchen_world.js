/* @ts-self-types="./frob_kitchen_world.d.ts" */

/**
 * The kitchen's FrankenSim world.
 */
export class KitchenWorld {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        KitchenWorldFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_kitchenworld_free(ptr, 0);
    }
    /**
     * Give a robot (already added and resting on its feet) a whole-body controller: from now on its base moves
     * only by what its feet push. Humanoids walk (DCM), quadrupeds trot.
     * @param {string} robot
     */
    add_controller(robot) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_add_controller(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * A hinged door: hinge pose, leaf half extents and offset in the hinge frame, mass, limits [rad], closer
     * stiffness and damping, closed angle.
     * @param {string} id
     * @param {Float64Array} hinge
     * @param {Float64Array} half
     * @param {Float64Array} offset
     * @param {number} mass
     * @param {number} lower
     * @param {number} upper
     * @param {number} stiffness
     * @param {number} damping
     * @param {number} closed
     * @param {number} mu
     * @returns {number}
     */
    add_door(id, hinge, half, offset, mass, lower, upper, stiffness, damping, closed, mu) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF64ToWasm0(hinge, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ptr2 = passArrayF64ToWasm0(half, wasm.__wbindgen_malloc);
        const len2 = WASM_VECTOR_LEN;
        const ptr3 = passArrayF64ToWasm0(offset, wasm.__wbindgen_malloc);
        const len3 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_add_door(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, mass, lower, upper, stiffness, damping, closed, mu);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * @param {number} height
     * @param {number} mu
     */
    add_floor(height, mu) {
        wasm.kitchenworld_add_floor(this.__wbg_ptr, height, mu);
    }
    /**
     * A free solid box prop of `mass` and half extents.
     * @param {string} id
     * @param {number} mass
     * @param {number} hx
     * @param {number} hy
     * @param {number} hz
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} qw
     * @param {number} qx
     * @param {number} qy
     * @param {number} qz
     * @param {number} mu
     * @returns {number}
     */
    add_prop_box(id, mass, hx, hy, hz, px, py, pz, qw, qx, qy, qz, mu) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_add_prop_box(this.__wbg_ptr, ptr0, len0, mass, hx, hy, hz, px, py, pz, qw, qx, qy, qz, mu);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * A free solid cylinder prop (axis z) of `mass`.
     * @param {string} id
     * @param {number} mass
     * @param {number} radius
     * @param {number} half_length
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} qw
     * @param {number} qx
     * @param {number} qy
     * @param {number} qz
     * @param {number} mu
     * @returns {number}
     */
    add_prop_cylinder(id, mass, radius, half_length, px, py, pz, qw, qx, qy, qz, mu) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_add_prop_cylinder(this.__wbg_ptr, ptr0, len0, mass, radius, half_length, px, py, pz, qw, qx, qy, qz, mu);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * A free convex-hull prop of `mass`: `points` flat `[x, y, z, …]` in its body frame, centre of mass at the
     * frame origin, inertia that of its bounding box (an estimate).
     * @param {string} id
     * @param {number} mass
     * @param {Float64Array} points
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} qw
     * @param {number} qx
     * @param {number} qy
     * @param {number} qz
     * @param {number} mu
     * @returns {number}
     */
    add_prop_hull(id, mass, points, px, py, pz, qw, qx, qy, qz, mu) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF64ToWasm0(points, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_add_prop_hull(this.__wbg_ptr, ptr0, len0, mass, ptr1, len1, px, py, pz, qw, qx, qy, qz, mu);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * A robot from URDF. Its `<mesh filename=…>` collisions are convex hulls: `hull_names` (newline-separated),
     * `hull_counts` points each, `hull_points` flat in their link frames.
     * @param {string} id
     * @param {string} xml
     * @param {string} hull_names
     * @param {Uint32Array} hull_counts
     * @param {Float64Array} hull_points
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} qw
     * @param {number} qx
     * @param {number} qy
     * @param {number} qz
     * @param {number} mu
     * @returns {number}
     */
    add_robot_urdf(id, xml, hull_names, hull_counts, hull_points, px, py, pz, qw, qx, qy, qz, mu) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(xml, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ptr2 = passStringToWasm0(hull_names, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len2 = WASM_VECTOR_LEN;
        const ptr3 = passArray32ToWasm0(hull_counts, wasm.__wbindgen_malloc);
        const len3 = WASM_VECTOR_LEN;
        const ptr4 = passArrayF64ToWasm0(hull_points, wasm.__wbindgen_malloc);
        const len4 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_add_robot_urdf(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, ptr4, len4, px, py, pz, qw, qx, qy, qz, mu);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * A fixed box; pose as position and quaternion `[w, x, y, z]`.
     * @param {number} hx
     * @param {number} hy
     * @param {number} hz
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} qw
     * @param {number} qx
     * @param {number} qy
     * @param {number} qz
     * @param {number} mu
     * @returns {number}
     */
    add_static_box(hx, hy, hz, px, py, pz, qw, qx, qy, qz, mu) {
        const ret = wasm.kitchenworld_add_static_box(this.__wbg_ptr, hx, hy, hz, px, py, pz, qw, qx, qy, qz, mu);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * Fixed axis-aligned boxes, flat `[min x, y, z, max x, y, z, …]`, each with the number of the fixture it belongs to
     * (a link's contacts with one fixture are culled together). Returns how many were added.
     * @param {Float64Array} boxes
     * @param {Uint32Array} groups
     * @param {number} mu
     * @returns {number}
     */
    add_static_boxes(boxes, groups, mu) {
        const ptr0 = passArrayF64ToWasm0(boxes, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArray32ToWasm0(groups, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_add_static_boxes(this.__wbg_ptr, ptr0, len0, ptr1, len1, mu);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * A fixed convex hull of world points, flat `[x, y, z, …]`.
     * @param {Float64Array} points
     * @param {number} mu
     * @returns {number}
     */
    add_static_hull(points, mu) {
        const ptr0 = passArrayF64ToWasm0(points, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_add_static_hull(this.__wbg_ptr, ptr0, len0, mu);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * A body's local configuration (root free joint first: position, quaternion `[w, x, y, z]`).
     * @param {string} id
     * @returns {Float64Array}
     */
    body_q(id) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_body_q(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
    /**
     * The joint behind each configuration coordinate after the root, in [`Self::body_q`] order.
     * @param {string} id
     * @returns {string[]}
     */
    body_q_names(id) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_body_q_names(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v2;
    }
    /**
     * @param {string} id
     * @returns {Float64Array}
     */
    body_v(id) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_body_v(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
    /**
     * @param {string} robot
     * @param {number} side
     */
    clear_hand_target(robot, side) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_clear_hand_target(this.__wbg_ptr, ptr0, len0, side);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Contacts in the last substep.
     * @returns {number}
     */
    contact_count() {
        const ret = wasm.kitchenworld_contact_count(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * Last step's contacts, [`CONTACT_FIELDS`] each: link a, link b (`-1` static), point, normal (a→b), distance,
     * normal and two friction forces, tangent 1, tangent 2.
     * @returns {Float64Array}
     */
    contacts() {
        const ret = wasm.kitchenworld_contacts(this.__wbg_ptr);
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Contacts dropped so far as more than eight between two things, or past the solver's row budget.
     * @returns {number}
     */
    contacts_culled() {
        const ret = wasm.kitchenworld_contacts_culled(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * The controller's last period: `[com x, y, z, com vx, vy, vz, dcm x, y, dcm ref x, y, vrp x, y, standing (1/0),
     * steps taken, QP failures, feet n]`, then per foot `[in stance (1/0), vertical force N, planned x, y, yaw, at x, y]`
     * (planned `NaN` when that foot has no planned foothold; `at` is where the foot is now).
     * @param {string} robot
     * @returns {Float64Array}
     */
    controller_state(robot) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_controller_state(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
    /**
     * Links of a body (newline-separated names) that never collide with one another, e.g. a hand's palm and fingers;
     * each still collides with everything else. Returns the pairs added.
     * @param {string} id
     * @param {string} names
     * @returns {number}
     */
    exclude_self_contacts(id, names) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(names, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_exclude_self_contacts(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * Sample points of a body's colliders (box corners, cylinder rims, hull vertices) in their links' frames, flat
     * `[link index within the body, x, y, z]`, for checking the colliders against the shapes they were made from.
     * @param {string} id
     * @returns {Float64Array}
     */
    geom_samples(id) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_geom_samples(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
    /**
     * @param {string} robot
     * @param {string} link
     * @param {string} prop
     * @param {boolean} on
     */
    grasp(robot, link, prop, on) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(link, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ptr2 = passStringToWasm0(prop, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len2 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_grasp(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, on);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Name of a robot's hand link (side 0 = left or the only arm), for [`Self::grasp`].
     * @param {string} robot
     * @param {number} side
     * @returns {string}
     */
    hand_link(robot, side) {
        let deferred3_0;
        let deferred3_1;
        try {
            const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len0 = WASM_VECTOR_LEN;
            const ret = wasm.kitchenworld_hand_link(this.__wbg_ptr, ptr0, len0, side);
            var ptr2 = ret[0];
            var len2 = ret[1];
            if (ret[3]) {
                ptr2 = 0; len2 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred3_0 = ptr2;
            deferred3_1 = len2;
            return getStringFromWasm0(ptr2, len2);
        } finally {
            wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
        }
    }
    /**
     * Joint name per link of a body (empty for its root; fixed joints keep their names).
     * @param {string} id
     * @returns {string[]}
     */
    joint_names(id) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_joint_names(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v2;
    }
    /**
     * The last refused narrowphase query, empty when none.
     * @returns {string}
     */
    last_narrowphase_error() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.kitchenworld_last_narrowphase_error(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * Total contact force [N] per link, flat `[fx, fy, fz, …]`.
     * @returns {Float64Array}
     */
    link_contact_forces() {
        const ret = wasm.kitchenworld_link_contact_forces(this.__wbg_ptr);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * @returns {string[]}
     */
    link_names() {
        const ret = wasm.kitchenworld_link_names(this.__wbg_ptr);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * `[x, y, z, qw, qx, qy, qz]` per link, world order.
     * @returns {Float64Array}
     */
    link_poses() {
        const ret = wasm.kitchenworld_link_poses(this.__wbg_ptr);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * `[start, end)` of a body's links in world order.
     * @param {string} id
     * @returns {Uint32Array}
     */
    link_range(id) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_link_range(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayU32FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v2;
    }
    /**
     * Narrowphase queries FrankenSim refused so far (those pairs had no contact that substep).
     * @returns {number}
     */
    narrowphase_error_count() {
        const ret = wasm.kitchenworld_narrowphase_error_count(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * An empty world: substep [s] and gravity (world frame, z up).
     * @param {number} substep
     * @param {number} gx
     * @param {number} gy
     * @param {number} gz
     */
    constructor(substep, gx, gy, gz) {
        const ret = wasm.kitchenworld_new(substep, gx, gy, gz);
        this.__wbg_ptr = ret;
        KitchenWorldFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Lift or lower a body so its lowest collider rests `clearance` above `z`.
     * @param {string} id
     * @param {number} z
     * @param {number} clearance
     */
    place_on(id, z, clearance) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_place_on(this.__wbg_ptr, ptr0, len0, z, clearance);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * The effective mass [kg] a contact at world point `(px, py, pz)` of a body's link meets along `(ux, uy, uz)`:
     * 1 / (J M⁻¹ Jᵀ) at the present state ([`World::point_effective_mass`]). Read-only.
     * @param {string} id
     * @param {string} link
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} ux
     * @param {number} uy
     * @param {number} uz
     * @returns {number}
     */
    point_effective_mass(id, link, px, py, pz, ux, uy, uz) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(link, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_point_effective_mass(this.__wbg_ptr, ptr0, len0, ptr1, len1, px, py, pz, ux, uy, uz);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * Remove a robot's controller (its servos keep their last targets).
     * @param {string} robot
     */
    remove_controller(robot) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.kitchenworld_remove_controller(this.__wbg_ptr, ptr0, len0);
    }
    /**
     * Base twist command: forward and lateral speed [m/s] in the robot's heading frame, yaw rate [rad/s].
     * @param {string} robot
     * @param {number} vx
     * @param {number} vy
     * @param {number} wz
     */
    set_base_command(robot, vx, vy, wz) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_base_command(this.__wbg_ptr, ptr0, len0, vx, vy, wz);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Set a body's local configuration (as [`Self::body_q`] gives it), e.g. a robot's joints to a posture before its
     * controller is added (which takes the present posture as its nominal one).
     * @param {string} id
     * @param {Float64Array} q
     */
    set_body_q(id, q) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF64ToWasm0(q, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_body_q(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Feedforward generalized forces, local dof order.
     * @param {string} id
     * @param {Float64Array} tau
     */
    set_feedforward(id, tau) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF64ToWasm0(tau, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_feedforward(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * World-aligned bounds of a grease spill on the existing floor.
     * @param {number} x0
     * @param {number} y0
     * @param {number} x1
     * @param {number} y1
     * @param {number} mu
     */
    set_floor_spill(x0, y0, x1, y1, mu) {
        const ret = wasm.kitchenworld_set_floor_spill(this.__wbg_ptr, x0, y0, x1, y1, mu);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Replace the floor's friction zones (`world::FloorZone`), [`ZONE_FIELDS`] values each: the rectangle's x0, y0, x1,
     * y1 [m], its friction, how far outside it its edge begins and how wide the edge is [m], and 1 for a smoothstep
     * edge (0 for a straight one). Empty removes them. The spill of [`Self::set_floor_spill`] is kept.
     * @param {Float64Array} rows
     */
    set_floor_zones(rows) {
        const ptr0 = passArrayF64ToWasm0(rows, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_floor_zones(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Close or open a hand's fingers (or the jaw).
     * @param {string} robot
     * @param {number} side
     * @param {boolean} closed
     */
    set_gripper(robot, side, closed) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_gripper(this.__wbg_ptr, ptr0, len0, side, closed);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * A hand target (side 0 = left or the only arm): position and quaternion `[w, x, y, z]`, in the world or (when
     * `base_frame`) in the robot's heading frame at floor level.
     * @param {string} robot
     * @param {number} side
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} qw
     * @param {number} qx
     * @param {number} qy
     * @param {number} qz
     * @param {boolean} base_frame
     */
    set_hand_target(robot, side, px, py, pz, qw, qx, qy, qz, base_frame) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_hand_target(this.__wbg_ptr, ptr0, len0, side, px, py, pz, qw, qx, qy, qz, base_frame);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Command named joints (newline-separated names) to angles [rad]; `NaN` hands a joint back to the nominal posture.
     * The robot's own torques track them (see `Controller::set_joint_posture`); leg joints are refused.
     * @param {string} robot
     * @param {string} names
     * @param {Float64Array} q
     */
    set_joint_posture(robot, names, q) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(names, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ptr2 = passArrayF64ToWasm0(q, wasm.__wbindgen_malloc);
        const len2 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_joint_posture(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Servo targets and gains, in the body's local qpos and dof order.
     * @param {string} id
     * @param {Float64Array} q_des
     * @param {Float64Array} kp
     * @param {Float64Array} kd
     */
    set_joint_targets(id, q_des, kp, kd) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF64ToWasm0(q_des, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ptr2 = passArrayF64ToWasm0(kp, wasm.__wbindgen_malloc);
        const len2 = WASM_VECTOR_LEN;
        const ptr3 = passArrayF64ToWasm0(kd, wasm.__wbindgen_malloc);
        const len3 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_joint_targets(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * A load of `mass` [kg] carried at `(px, py, pz)` in a link's frame, which is not a body of the world (a pot the
     * kitchen's task layer has in a robot's hands): its weight acts there. Zero removes it. Pair it with
     * [`Self::set_payload`] so the robot's controller balances it.
     * @param {string} id
     * @param {string} link
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} mass
     */
    set_link_load(id, link, px, py, pz, mass) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(link, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_link_load(this.__wbg_ptr, ptr0, len0, ptr1, len1, px, py, pz, mass);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Accepted rack and door motion as flat rows of 15 values (see `World::set_moving_boxes`).
     * @param {Float64Array} rows
     * @param {number} duration
     * @param {number} mu
     */
    set_moving_boxes(rows, duration, mu) {
        const ptr0 = passArrayF64ToWasm0(rows, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_moving_boxes(this.__wbg_ptr, ptr0, len0, duration, mu);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * A load held in a hand [kg], for the controller's dynamics (pair it with [`Self::grasp`]).
     * @param {string} robot
     * @param {number} side
     * @param {number} mass
     */
    set_payload(robot, side, mass) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_payload(this.__wbg_ptr, ptr0, len0, side, mass);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Read back, from the next substep on, what the feet's contacts with the floor do (`world::FootFloor`); `false`
     * stops it. It only reads.
     * @param {boolean} on
     */
    set_slip_readback(on) {
        wasm.kitchenworld_set_slip_readback(this.__wbg_ptr, on);
    }
    /**
     * A place to stand (`on`): the middle of the feet at (x, y), heading `yaw`. A quadruped steps its feet onto
     * footholds about it and stands (see `Controller::set_stance_target`); `on = false` clears it.
     * @param {string} robot
     * @param {number} x
     * @param {number} y
     * @param {number} yaw
     * @param {boolean} on
     */
    set_stance_target(robot, x, y, yaw, on) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_stance_target(this.__wbg_ptr, ptr0, len0, x, y, yaw, on);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Read back, from the next substep on, the torque every robot joint delivers (`world::TorqueReadback`); `false`
     * stops it. It only reads.
     * @param {boolean} on
     */
    set_torque_readback(on) {
        wasm.kitchenworld_set_torque_readback(this.__wbg_ptr, on);
    }
    /**
     * Keep a humanoid's feet in the twist box while it walks forward (`true`, the default for every controller), or
     * let them twist with their whole friction (`false`): `Controller::set_twist_box`.
     * @param {string} robot
     * @param {boolean} on
     */
    set_twist_box(robot, on) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_set_twist_box(this.__wbg_ptr, ptr0, len0, on);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Substeps redone as two halves because the contact solve did not converge at its tolerance, so far.
     * @returns {number}
     */
    split_substeps() {
        const ret = wasm.kitchenworld_split_substeps(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * @param {number} dt
     */
    step(dt) {
        const ret = wasm.kitchenworld_step(this.__wbg_ptr, dt);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Advance `dt` seconds with every controller acting each control period (4 ms).
     * @param {number} dt
     */
    step_controlled(dt) {
        const ret = wasm.kitchenworld_step_controlled(this.__wbg_ptr, dt);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * A body's bumper over every substep since it was last taken, and a fresh one started (`world::Bumper`), as
     * [`BUMPER_FIELDS`] values: the strongest total force between it and any one other body [N] (the floor and what it
     * stands on excluded), its link and the other side (world link indices, `-1` for none or the static world), that
     * pair's point x, y, z, the substep it was read in [s], the strongest such force in the last substep [N], the
     * contact impulse Σ F·h [N·s], the strongest force between two of its own links [N] and those links, then the time
     * [s] and substeps covered and the shortest substep [s].
     * @param {string} id
     * @returns {Float64Array}
     */
    take_bumper(id) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_take_bumper(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
    /**
     * A controlled robot's stances: `[largest slip of any stance so far m, rows]`, then [`STANCE_FIELDS`] values for
     * each stance that ended since this was last called, and for each foot's present one: foot, 1 if it has ended,
     * first and last time planted [s], where its sole's centre was first planted (x, y) and the farthest the centre got
     * from there [m], the largest friction utilisation |f_t|/(μ·f_n), the lowest friction met (NaN when its contacts
     * were never read), the path its contact points slid [m], the time they did [s], and the time it was loaded [s].
     * Without the readback only the head is there.
     * @param {string} robot
     * @returns {Float64Array}
     */
    take_stances(robot) {
        const ptr0 = passStringToWasm0(robot, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_take_stances(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
    /**
     * A robot's joint torques since they were last taken, and a fresh readback started: `[joints n, time s, substeps]`,
     * then per joint (in [`Self::body_q_names`] order) [`TORQUE_FIELDS`] values: rated effort [N·m], the last
     * substep's torque [N·m], the largest |torque| [N·m] and its ratio to the effort, time above the effort [s],
     * mechanical energy [J] and the largest mechanical power [W]. Empty while the readback is off.
     * @param {string} id
     * @returns {Float64Array}
     */
    take_torques(id) {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchenworld_take_torques(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
    /**
     * @returns {number}
     */
    time() {
        const ret = wasm.kitchenworld_time(this.__wbg_ptr);
        return ret;
    }
}
if (Symbol.dispose) KitchenWorld.prototype[Symbol.dispose] = KitchenWorld.prototype.free;
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg_Error_67e7344beaa85059: function(arg0, arg1) {
            const ret = Error(getStringFromWasm0(arg0, arg1));
            return ret;
        },
        __wbg___wbindgen_throw_5d9e815e6fdf150f: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
        },
        __wbg_error_4ddef55a4855a359: function(arg0, arg1) {
            console.error(getStringFromWasm0(arg0, arg1));
        },
        __wbindgen_generic_0000000000000001: function(arg0, arg1) {
            // Cast intrinsic for `Ref(String) -> Externref`.
            const ret = getStringFromWasm0(arg0, arg1);
            return ret;
        },
        __wbindgen_init_externref_table: function() {
            const table = wasm.__wbindgen_externrefs;
            const offset = table.grow(4);
            table.set(0, undefined);
            table.set(offset + 0, undefined);
            table.set(offset + 1, null);
            table.set(offset + 2, true);
            table.set(offset + 3, false);
        },
    };
    return {
        __proto__: null,
        "./frob_kitchen_world_bg.js": import0,
    };
}

const KitchenWorldFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_kitchenworld_free(ptr, 1));

function getArrayF64FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getFloat64ArrayMemory0().subarray(ptr / 8, ptr / 8 + len);
}

function getArrayJsValueFromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    const mem = getDataViewMemory0();
    const result = [];
    for (let i = ptr; i < ptr + 4 * len; i += 4) {
        result.push(wasm.__wbindgen_externrefs.get(mem.getUint32(i, true)));
    }
    wasm.__externref_drop_slice(ptr, len);
    return result;
}

function getArrayU32FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint32ArrayMemory0().subarray(ptr / 4, ptr / 4 + len);
}

let cachedDataViewMemory0 = null;
function getDataViewMemory0() {
    if (cachedDataViewMemory0 === null || cachedDataViewMemory0.buffer.detached === true || (cachedDataViewMemory0.buffer.detached === undefined && cachedDataViewMemory0.buffer !== wasm.memory.buffer)) {
        cachedDataViewMemory0 = new DataView(wasm.memory.buffer);
    }
    return cachedDataViewMemory0;
}

let cachedFloat64ArrayMemory0 = null;
function getFloat64ArrayMemory0() {
    if (cachedFloat64ArrayMemory0 === null || cachedFloat64ArrayMemory0.byteLength === 0) {
        cachedFloat64ArrayMemory0 = new Float64Array(wasm.memory.buffer);
    }
    return cachedFloat64ArrayMemory0;
}

function getStringFromWasm0(ptr, len) {
    return decodeText(ptr >>> 0, len);
}

let cachedUint32ArrayMemory0 = null;
function getUint32ArrayMemory0() {
    if (cachedUint32ArrayMemory0 === null || cachedUint32ArrayMemory0.byteLength === 0) {
        cachedUint32ArrayMemory0 = new Uint32Array(wasm.memory.buffer);
    }
    return cachedUint32ArrayMemory0;
}

let cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
    if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) {
        cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
    }
    return cachedUint8ArrayMemory0;
}

function passArray32ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 4, 4) >>> 0;
    getUint32ArrayMemory0().set(arg, ptr / 4);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArrayF64ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 8, 8) >>> 0;
    getFloat64ArrayMemory0().set(arg, ptr / 8);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passStringToWasm0(arg, malloc, realloc) {
    if (realloc === undefined) {
        const buf = cachedTextEncoder.encode(arg);
        const ptr = malloc(buf.length, 1) >>> 0;
        getUint8ArrayMemory0().subarray(ptr, ptr + buf.length).set(buf);
        WASM_VECTOR_LEN = buf.length;
        return ptr;
    }

    let len = arg.length;
    let ptr = malloc(len, 1) >>> 0;

    const mem = getUint8ArrayMemory0();

    let offset = 0;

    for (; offset < len; offset++) {
        const code = arg.charCodeAt(offset);
        if (code > 0x7F) break;
        mem[ptr + offset] = code;
    }
    if (offset !== len) {
        if (offset !== 0) {
            arg = arg.slice(offset);
        }
        ptr = realloc(ptr, len, len = offset + arg.length * 3, 1) >>> 0;
        const view = getUint8ArrayMemory0().subarray(ptr + offset, ptr + len);
        const ret = cachedTextEncoder.encodeInto(arg, view);

        offset += ret.written;
        ptr = realloc(ptr, len, offset, 1) >>> 0;
    }

    WASM_VECTOR_LEN = offset;
    return ptr;
}

function takeFromExternrefTable0(idx) {
    const value = wasm.__wbindgen_externrefs.get(idx);
    wasm.__externref_table_dealloc(idx);
    return value;
}

let cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true, fatal: true });
cachedTextDecoder.decode();
const MAX_SAFARI_DECODE_BYTES = 2146435072;
let numBytesDecoded = 0;
function decodeText(ptr, len) {
    numBytesDecoded += len;
    if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
        cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true, fatal: true });
        cachedTextDecoder.decode();
        numBytesDecoded = len;
    }
    return cachedTextDecoder.decode(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

const cachedTextEncoder = new TextEncoder();

if (!('encodeInto' in cachedTextEncoder)) {
    cachedTextEncoder.encodeInto = function (arg, view) {
        const buf = cachedTextEncoder.encode(arg);
        view.set(buf);
        return {
            read: arg.length,
            written: buf.length
        };
    };
}

let WASM_VECTOR_LEN = 0;

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
    cachedDataViewMemory0 = null;
    cachedFloat64ArrayMemory0 = null;
    cachedUint32ArrayMemory0 = null;
    cachedUint8ArrayMemory0 = null;
    wasm.__wbindgen_start();
    return wasm;
}

async function __wbg_load(module, imports) {
    if (typeof Response === 'function' && module instanceof Response) {
        if (!module.ok) {
            throw new Error(`failed to fetch Wasm: ${module.status} ${module.statusText} fetching '${module.url}'`);
        }

        if (typeof WebAssembly.instantiateStreaming === 'function') {
            try {
                return await WebAssembly.instantiateStreaming(module, imports);
            } catch (e) {
                const validResponse = expectedResponseType(module.type);

                if (validResponse && module.headers.get('Content-Type') !== 'application/wasm') {
                    console.warn("`WebAssembly.instantiateStreaming` failed because your server does not serve Wasm with `application/wasm` MIME type. Falling back to `WebAssembly.instantiate` which is slower. Original error:\n", e);

                } else { throw e; }
            }
        }

        const bytes = await module.arrayBuffer();
        return await WebAssembly.instantiate(bytes, imports);
    } else {
        const instance = await WebAssembly.instantiate(module, imports);

        if (instance instanceof WebAssembly.Instance) {
            return { instance, module };
        } else {
            return instance;
        }
    }

    function expectedResponseType(type) {
        switch (type) {
            case 'basic': case 'cors': case 'default': return true;
        }
        return false;
    }
}

function initSync(module) {
    if (wasm !== undefined) return wasm;


    if (module !== undefined) {
        if (Object.getPrototypeOf(module) === Object.prototype) {
            ({module} = module)
        } else {
            console.warn('using deprecated parameters for `initSync()`; pass a single object instead')
        }
    }

    const imports = __wbg_get_imports();
    if (!(module instanceof WebAssembly.Module)) {
        module = new WebAssembly.Module(module);
    }
    const instance = new WebAssembly.Instance(module, imports);
    return __wbg_finalize_init(instance, module);
}

async function __wbg_init(module_or_path) {
    if (wasm !== undefined) return wasm;


    if (module_or_path !== undefined) {
        if (Object.getPrototypeOf(module_or_path) === Object.prototype) {
            ({module_or_path} = module_or_path)
        } else {
            console.warn('using deprecated parameters for the initialization function; pass a single object instead')
        }
    }

    if (module_or_path === undefined) {
        module_or_path = new URL('frob_kitchen_world_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
