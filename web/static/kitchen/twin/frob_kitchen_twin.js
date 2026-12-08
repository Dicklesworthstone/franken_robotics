/* @ts-self-types="./frob_kitchen_twin.d.ts" */

/**
 * The kitchen's appliance twins. Burners are built once per placed burner; pots are stepped
 * statelessly, because the kitchen owns what is in them. Each combination oven keeps its own state.
 */
export class KitchenTwin {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        KitchenTwinFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_kitchentwin_free(ptr, 0);
    }
    /**
     * One open-top gas burner of full input `input_hhv_w` (higher heating value) and standing pilot
     * `pilot_hhv_w`, sized for a pot of diameter `pot_diameter_m`, in a room at `room_k` and site
     * pressure `p_pa`. Returns the burner's index.
     *
     * # Errors
     * FrankenSim's refusal of the burner, as the message.
     * @param {number} input_hhv_w
     * @param {number} pilot_hhv_w
     * @param {number} pot_diameter_m
     * @param {number} room_k
     * @param {number} p_pa
     * @returns {number}
     */
    add_burner(input_hhv_w, pilot_hhv_w, pot_diameter_m, room_k, p_pa) {
        const ret = wasm.kitchentwin_add_burner(this.__wbg_ptr, input_hhv_w, pilot_hhv_w, pot_diameter_m, room_k, p_pa);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * An installed holding cabinet of exterior `w x d x h` [m] and element `rated_w`, cold.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} rated_w
     * @param {number} w_m
     * @param {number} d_m
     * @param {number} h_m
     * @param {number} setpoint_k
     * @param {number} room_k
     * @param {number} room_rh
     * @param {number} p_pa
     * @returns {number}
     */
    add_cabinet(rated_w, w_m, d_m, h_m, setpoint_k, room_k, room_rh, p_pa) {
        const ret = wasm.kitchentwin_add_cabinet(this.__wbg_ptr, rated_w, w_m, d_m, h_m, setpoint_k, room_k, room_rh, p_pa);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * A combination oven, cold, at room temperature `room_k` and site pressure `p_pa`: FrankenSim's
     * oven model fitted to the measured ASTM F2861 22.4 kW twelve-pan combi, its steam generator fed
     * with supply water at `water_in_k`. Returns the oven's index.
     *
     * # Errors
     * FrankenSim's refusal of the fit, room or pressure, as the message.
     * @param {number} water_in_k
     * @param {number} room_k
     * @param {number} p_pa
     * @returns {number}
     */
    add_combi(water_in_k, room_k, p_pa) {
        const ret = wasm.kitchentwin_add_combi(this.__wbg_ptr, water_in_k, room_k, p_pa);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * The installed conveyor dishwasher of `machine_w` with its `booster_w` rinse booster, filled from
     * the hot-water supply.
     * @param {number} machine_w
     * @param {number} booster_w
     * @param {number} p_pa
     * @returns {number}
     */
    add_dishwasher(machine_w, booster_w, p_pa) {
        const ret = wasm.kitchentwin_add_dishwasher(this.__wbg_ptr, machine_w, booster_w, p_pa);
        return ret >>> 0;
    }
    /**
     * The installed twin-vat gas fryer, both vats cold and on.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} rated_w
     * @param {number} setpoint_k
     * @param {number} room_k
     * @param {number} p_pa
     * @returns {number}
     */
    add_gas_fryer(rated_w, setpoint_k, room_k, p_pa) {
        const ret = wasm.kitchentwin_add_gas_fryer(this.__wbg_ptr, rated_w, setpoint_k, room_k, p_pa);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * The installed gas griddle, cold, its four burners solved at plate temperature `setpoint_k`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} rated_w
     * @param {number} setpoint_k
     * @param {number} room_k
     * @param {number} p_pa
     * @returns {number}
     */
    add_gas_griddle(rated_w, setpoint_k, room_k, p_pa) {
        const ret = wasm.kitchentwin_add_gas_griddle(this.__wbg_ptr, rated_w, setpoint_k, room_k, p_pa);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * The installed steam-jacketed kettle of `element_w` and capacity `capacity_m3`, cold.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} element_w
     * @param {number} capacity_m3
     * @param {number} room_k
     * @param {number} p_pa
     * @returns {number}
     */
    add_kettle(element_w, capacity_m3, room_k, p_pa) {
        const ret = wasm.kitchentwin_add_kettle(this.__wbg_ptr, element_w, capacity_m3, room_k, p_pa);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * A microwave holding a dish of `mass_kg` of `food` (a FrankenSim food card id) at `t0_k` on a
     * `dish_l_m x dish_w_m` dish.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {string} food
     * @param {number} mass_kg
     * @param {number} t0_k
     * @param {number} dish_l_m
     * @param {number} dish_w_m
     * @param {number} p_pa
     * @returns {number}
     */
    add_microwave(food, mass_kg, t0_k, dish_l_m, dish_w_m, p_pa) {
        const ptr0 = passStringToWasm0(food, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.kitchentwin_add_microwave(this.__wbg_ptr, ptr0, len0, mass_kg, t0_k, dish_l_m, dish_w_m, p_pa);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * An installed combination oven of total rating `rated_w` and cavity `cavity_*_m`, cold, scaled
     * from the measured F2861 combi as `combi::placed_combi_spec` documents (the rating and cavity
     * known; the element and generator shares, wall, cavity capacity and steam leak estimated).
     * Returns the oven's index.
     *
     * # Errors
     * FrankenSim's refusal of the fit, rating, cavity, room or pressure, as the message.
     * @param {number} rated_w
     * @param {number} cavity_w_m
     * @param {number} cavity_d_m
     * @param {number} cavity_h_m
     * @param {number} water_in_k
     * @param {number} room_k
     * @param {number} p_pa
     * @returns {number}
     */
    add_placed_combi(rated_w, cavity_w_m, cavity_d_m, cavity_h_m, water_in_k, room_k, p_pa) {
        const ret = wasm.kitchentwin_add_placed_combi(this.__wbg_ptr, rated_w, cavity_w_m, cavity_d_m, cavity_h_m, water_in_k, room_k, p_pa);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * The installed tilt skillet, cold.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} rated_w
     * @param {number} room_k
     * @param {number} p_pa
     * @returns {number}
     */
    add_tilt_skillet(rated_w, room_k, p_pa) {
        const ret = wasm.kitchentwin_add_tilt_skillet(this.__wbg_ptr, rated_w, room_k, p_pa);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * Full input of burner `i`, higher heating value [W].
     *
     * # Errors
     * No such burner.
     * @param {number} i
     * @returns {number}
     */
    burner_input_w(i) {
        const ret = wasm.kitchentwin_burner_input_w(this.__wbg_ptr, i);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * The field names of [`Self::step_combi`]'s result, in order.
     * @returns {string[]}
     */
    static combi_fields() {
        const ret = wasm.kitchentwin_combi_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * `[food_h_w_m2_k, cavity width, depth, height (m), element_w]` of combi `i`, for the food's heat.
     *
     * # Errors
     * No such oven.
     * @param {number} i
     * @returns {Float64Array}
     */
    combi_spec(i) {
        const ret = wasm.kitchentwin_combi_spec(this.__wbg_ptr, i);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Drop `mass_kg` of frozen fries into basket `basket` of vat `vat` of fryer `i`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} vat
     * @param {number} basket
     * @param {number} mass_kg
     */
    fryer_drop_fries(i, vat, basket, mass_kg) {
        const ret = wasm.kitchentwin_fryer_drop_fries(this.__wbg_ptr, i, vat, basket, mass_kg);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * `[flame_k, efficiency_hhv]` of fryer `i`'s burners.
     *
     * # Errors
     * No such fryer.
     * @param {number} i
     * @returns {Float64Array}
     */
    fryer_gas_side(i) {
        const ret = wasm.kitchentwin_fryer_gas_side(this.__wbg_ptr, i);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Switch vat `vat` of fryer `i` on or off.
     *
     * # Errors
     * No such fryer.
     * @param {number} i
     * @param {number} vat
     * @param {boolean} on
     */
    fryer_switch(i, vat, on) {
        const ret = wasm.kitchentwin_fryer_switch(this.__wbg_ptr, i, vat, on);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    constructor() {
        const ret = wasm.kitchentwin_new();
        this.__wbg_ptr = ret;
        KitchenTwinFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * The field names of [`Self::step_pot`]'s result, in order.
     * @returns {string[]}
     */
    static pot_fields() {
        const ret = wasm.kitchentwin_pot_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * Step cabinet `i`, its door open by `door_open` (0..1). Returns `[inside_k, element_w,
     * envelope_w, door_w, skin_k, rh]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @param {number} setpoint_k
     * @param {number} room_k
     * @param {number} room_rh
     * @param {number} door_open
     * @returns {Float64Array}
     */
    step_cabinet(i, dt_s, setpoint_k, room_k, room_rh, door_open) {
        const ret = wasm.kitchentwin_step_cabinet(this.__wbg_ptr, i, dt_s, setpoint_k, room_k, room_rh, door_open);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Step combi `i` by `dt_s` (at most 60 s) in steam (`steam`) or convection mode at `setpoint_k`.
     * The kitchen gives the heat the cavity gave the food over the step and the steam that condensed
     * on it, the heat into the pans, and the heat that left through the open door. While `door_open`
     * the interlock holds the elements and generator off. Returns [`COMBI_FIELDS`]: the cavity
     * temperature after the step, and the step's mean rates and masses.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {boolean} steam
     * @param {number} dt_s
     * @param {number} setpoint_k
     * @param {number} room_k
     * @param {number} food_heat_j
     * @param {number} food_condensed_kg
     * @param {number} pans_j
     * @param {number} door_j
     * @param {boolean} door_open
     * @returns {Float64Array}
     */
    step_combi(i, steam, dt_s, setpoint_k, room_k, food_heat_j, food_condensed_kg, pans_j, door_j, door_open) {
        const ret = wasm.kitchentwin_step_combi(this.__wbg_ptr, i, steam, dt_s, setpoint_k, room_k, food_heat_j, food_condensed_kg, pans_j, door_j, door_open);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Step dishwasher `i` at `racks_per_hour` (0 idle). Returns `[tank_k, booster_k, tank_heater_w,
     * booster_heater_w, motors_w, water_kg_s, vapour_kg_s, ware_w, room_w]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @param {number} racks_per_hour
     * @param {number} ware_in_k
     * @param {number} room_k
     * @param {number} room_rh
     * @returns {Float64Array}
     */
    step_dishwasher(i, dt_s, racks_per_hour, ware_in_k, room_k, room_rh) {
        const ret = wasm.kitchentwin_step_dishwasher(this.__wbg_ptr, i, dt_s, racks_per_hour, ware_in_k, room_k, room_rh);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Step fryer `i`. Returns `[oil_k vat 0, oil_k vat 1, gas_w, oil_w, flue_w, tripped 0, tripped 1,
     * lifted, lifted_core_k, lifted_water_loss]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @param {number} setpoint_k
     * @returns {Float64Array}
     */
    step_gas_fryer(i, dt_s, setpoint_k) {
        const ret = wasm.kitchentwin_step_gas_fryer(this.__wbg_ptr, i, dt_s, setpoint_k);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Step griddle `i` with `food_w` (heat into food) and `covered` (fraction food covers) for each of
     * its four zones. Returns `[surface_k zone 0..3, zones_firing, gas_w, plate_w, flue_w, food_w,
     * surface_loss_w]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @param {number} setpoint_k
     * @param {number} room_k
     * @param {Float64Array} food_w
     * @param {Float64Array} covered
     * @returns {Float64Array}
     */
    step_gas_griddle(i, dt_s, setpoint_k, room_k, food_w, covered) {
        const ptr0 = passArrayF64ToWasm0(food_w, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF64ToWasm0(covered, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.kitchentwin_step_gas_griddle(this.__wbg_ptr, i, dt_s, setpoint_k, room_k, ptr0, len0, ptr1, len1);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v3 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v3;
    }
    /**
     * Step kettle `i`, its dial holding the jacket at `jacket_set_k`, holding a product of `water_kg`
     * and solids of `solids_j_k` at `temp_k`. Returns `[temp_k, water_kg, jacket_k, jacket_gauge_pa,
     * element_w, product_w, jacket_loss_w, evaporated_kg, boiled_kg, cutoff (1/0)]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @param {number} jacket_set_k
     * @param {number} temp_k
     * @param {number} water_kg
     * @param {number} solids_j_k
     * @param {boolean} lidded
     * @param {number} room_k
     * @param {number} room_rh
     * @returns {Float64Array}
     */
    step_kettle(i, dt_s, jacket_set_k, temp_k, water_kg, solids_j_k, lidded, room_k, room_rh) {
        const ret = wasm.kitchentwin_step_kettle(this.__wbg_ptr, i, dt_s, jacket_set_k, temp_k, water_kg, solids_j_k, lidded, room_k, room_rh);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Step microwave `i` at power `level` (0..1), its door open or shut. Returns `[mean_k, coldest_k,
     * hottest_k, surface_k, absorbed_w, electric_w, reflected, penetration_m, edge_refusal (1/0),
     * water_kg]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @param {number} level
     * @param {boolean} door_open
     * @param {number} room_k
     * @param {number} room_rh
     * @returns {Float64Array}
     */
    step_microwave(i, dt_s, level, door_open, room_k, room_rh) {
        const ret = wasm.kitchentwin_step_microwave(this.__wbg_ptr, i, dt_s, level, door_open, room_k, room_rh);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * One step of `dt_s` (at most 60 s) of a lidded pot holding `water_kg` of water and solids
     * (steel and food) of heat capacity `solids_j_k`, at `temp_k`, in a room at `room_k`. With
     * `burner` given it sits on that burner at `setting` (0 off .. 1 full); without, it only loses
     * heat. Returns [`POT_FIELDS`]: the new temperature and water, and the step's mean rates.
     *
     * # Errors
     * FrankenSim's refusal (a bad step, setting, state or shape, the burner's operating point, or
     * IF97), as the message.
     * @param {number | null | undefined} burner
     * @param {number} setting
     * @param {number} dt_s
     * @param {number} temp_k
     * @param {number} water_kg
     * @param {number} solids_j_k
     * @param {number} diameter_m
     * @param {number} height_m
     * @param {number} emissivity
     * @param {number} room_k
     * @param {number} p_pa
     * @returns {Float64Array}
     */
    step_pot(burner, setting, dt_s, temp_k, water_kg, solids_j_k, diameter_m, height_m, emissivity, room_k, p_pa) {
        const ret = wasm.kitchentwin_step_pot(this.__wbg_ptr, isLikeNone(burner) ? Number.MAX_SAFE_INTEGER : (burner) >>> 0, setting, dt_s, temp_k, water_kg, solids_j_k, diameter_m, height_m, emissivity, room_k, p_pa);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Step skillet `i` holding contents of `water_kg` and solids of `solids_j_k` at `temp_k`.
     * Returns `[temp_k, water_kg, contents_w, element_w, surface_k zone 0..2, evaporated_kg,
     * boiled_kg, top_room_w]`.
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @param {number} setpoint_k
     * @param {number} temp_k
     * @param {number} water_kg
     * @param {number} solids_j_k
     * @param {boolean} lidded
     * @param {number} room_k
     * @param {number} room_rh
     * @returns {Float64Array}
     */
    step_tilt_skillet(i, dt_s, setpoint_k, temp_k, water_kg, solids_j_k, lidded, room_k, room_rh) {
        const ret = wasm.kitchentwin_step_tilt_skillet(this.__wbg_ptr, i, dt_s, setpoint_k, temp_k, water_kg, solids_j_k, lidded, room_k, room_rh);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
}
if (Symbol.dispose) KitchenTwin.prototype[Symbol.dispose] = KitchenTwin.prototype.free;
function __wbg_get_imports() {
    const import0 = Object.assign(Object.create(null), {
        __wbg_Error_67e7344beaa85059: function(arg0, arg1) {
            const ret = Error(getStringFromWasm0(arg0, arg1));
            return ret;
        },
        __wbg___wbindgen_throw_5d9e815e6fdf150f: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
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
    });
    return Object.assign(Object.create(null), {
        "./frob_kitchen_twin_bg.js": import0,
    });
}

const KitchenTwinFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_kitchentwin_free(ptr, 1));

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

let cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
    if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) {
        cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
    }
    return cachedUint8ArrayMemory0;
}

function isLikeNone(x) {
    return x === undefined || x === null;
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
        module_or_path = new URL('frob_kitchen_twin_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
