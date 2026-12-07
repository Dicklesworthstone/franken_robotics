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
}
if (Symbol.dispose) KitchenTwin.prototype[Symbol.dispose] = KitchenTwin.prototype.free;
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
        "./frob_kitchen_twin_bg.js": import0,
    };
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
