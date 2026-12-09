/* @ts-self-types="./frob_kitchen_cold.d.ts" */

/**
 * The kitchen's cold chain: the walk-in cooler and freezer, a reach-in refrigerator and freezer,
 * the ice machine and the blast chiller.
 */
export class ColdTwin {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        ColdTwinFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_coldtwin_free(ptr, 0);
    }
    /**
     * @returns {string[]}
     */
    static book_fields() {
        const ret = wasm.coldtwin_book_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * @returns {string[]}
     */
    static chiller_fields() {
        const ret = wasm.coldtwin_chiller_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * @returns {string[]}
     */
    static ice_fields() {
        const ret = wasm.coldtwin_ice_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * Every cold fixture at its set point at `time_of_day_s`, the rooms' stock in them when
     * `with_stock`, `ice_kg` in the ice bin.
     *
     * # Errors
     * FrankenSim's refusal of a room, cycle or food body, as the message.
     * @param {boolean} with_stock
     * @param {number} time_of_day_s
     * @param {number} ice_kg
     */
    constructor(with_stock, time_of_day_s, ice_kg) {
        const ret = wasm.coldtwin_new(with_stock, time_of_day_s, ice_kg);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        this.__wbg_ptr = ret[0];
        ColdTwinFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Room `i`'s books since it was built, [`BOOK_FIELDS`]: heat the air gained from outside (envelope,
     * door, fans, defrost heat and the crew's food) and the evaporator removed, heat given to the
     * stock and the stock's moisture enthalpy [J], electricity [J], the first-law closure (relative)
     * and the air's starting temperature [K].
     *
     * # Errors
     * No such room.
     * @param {number} i
     * @returns {Float64Array}
     */
    room_books(i) {
        const ret = wasm.coldtwin_room_books(this.__wbg_ptr, i);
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
    static room_fields() {
        const ret = wasm.coldtwin_room_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * The rooms' fixture ids, in index order.
     * @returns {string[]}
     */
    room_fixtures() {
        const ret = wasm.coldtwin_room_fixtures(this.__wbg_ptr);
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * `[setpoint_k, hold_limit_k, band_k, door_leaves, door_width_m, door_height_m, c_j_k,
     * ua_kitchen_w_k, ua_slab_w_k]` of room `i`.
     *
     * # Errors
     * No such room.
     * @param {number} i
     * @returns {Float64Array}
     */
    room_spec(i) {
        const ret = wasm.coldtwin_room_spec(this.__wbg_ptr, i);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Step the blast chiller by `dt_s` (at most 60 s), the door at `door_fraction`, the food giving
     * `food_w` to the air, at `setpoint_k` (NaN: hard chill), the coil `on`. Returns
     * [`CHILLER_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} dt_s
     * @param {number} door_fraction
     * @param {number} food_w
     * @param {number} setpoint_k
     * @param {boolean} on
     * @returns {Float64Array}
     */
    step_chiller(dt_s, door_fraction, food_w, setpoint_k, on) {
        const ret = wasm.coldtwin_step_chiller(this.__wbg_ptr, dt_s, door_fraction, food_w, setpoint_k, on);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Step the ice machine by `dt_s` at condenser air `air_k` and inlet water `water_k`, the crew
     * scooping `scoop_kg`, switched `on`. Returns [`ICE_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} dt_s
     * @param {number} air_k
     * @param {number} water_k
     * @param {number} scoop_kg
     * @param {boolean} on
     * @returns {Float64Array}
     */
    step_ice(dt_s, air_k, water_k, scoop_kg, on) {
        const ret = wasm.coldtwin_step_ice(this.__wbg_ptr, dt_s, air_k, water_k, scoop_kg, on);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Step room `i` by `dt_s` (at most 60 s). `door_fraction`: 0 shut .. 1 one leaf open (up to its
     * leaves); `food_w`: heat the crew's food puts into the air; `condenser_k`, `setpoint_k`: NaN for
     * the kitchen air and the room's own; `defrost`: -1 the schedule, 0 forced off, 1 forced on.
     * Returns [`ROOM_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @param {number} door_fraction
     * @param {number} food_w
     * @param {number} condenser_k
     * @param {number} setpoint_k
     * @param {boolean} compressor_enabled
     * @param {number} defrost
     * @returns {Float64Array}
     */
    step_room(i, dt_s, door_fraction, food_w, condenser_k, setpoint_k, compressor_enabled, defrost) {
        const ret = wasm.coldtwin_step_room(this.__wbg_ptr, i, dt_s, door_fraction, food_w, condenser_k, setpoint_k, compressor_enabled, defrost);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
}
if (Symbol.dispose) ColdTwin.prototype[Symbol.dispose] = ColdTwin.prototype.free;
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
        "./frob_kitchen_cold_bg.js": import0,
    };
}

const ColdTwinFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_coldtwin_free(ptr, 1));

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
        module_or_path = new URL('frob_kitchen_cold_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
