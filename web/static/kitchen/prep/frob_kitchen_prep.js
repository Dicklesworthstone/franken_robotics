/* @ts-self-types="./frob_kitchen_prep.d.ts" */

/**
 * The kitchen's prep equipment twins, each created once for a placed fixture and stepped as the kitchen
 * runs.
 */
export class PrepTwin {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        PrepTwinFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_preptwin_free(ptr, 0);
    }
    /**
     * A 20 qt planetary mixer at rest, its bowl empty, in a room at `room_c`. Returns its index.
     *
     * # Errors
     * The motor does not build.
     * @param {number} room_c
     * @returns {number}
     */
    add_mixer(room_c) {
        const ret = wasm.preptwin_add_mixer(this.__wbg_ptr, room_c);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * An S-blade processor at rest, its bowl empty, in a room at `room_c`. Returns its index.
     *
     * # Errors
     * The motor does not build.
     * @param {number} room_c
     * @returns {number}
     */
    add_processor(room_c) {
        const ret = wasm.preptwin_add_processor(this.__wbg_ptr, room_c);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * A portion scale, empty. Returns its index.
     * @returns {number}
     */
    add_scale() {
        const ret = wasm.preptwin_add_scale(this.__wbg_ptr);
        return ret >>> 0;
    }
    /**
     * A rotary slicer at rest in a room at `room_c`. Returns its index.
     *
     * # Errors
     * The motor does not build.
     * @param {number} room_c
     * @returns {number}
     */
    add_slicer(room_c) {
        const ret = wasm.preptwin_add_slicer(this.__wbg_ptr, room_c);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] >>> 0;
    }
    /**
     * @returns {string[]}
     */
    static mixer_fields() {
        const ret = wasm.preptwin_mixer_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * Put dough into mixer `i`'s bowl.
     *
     * # Errors
     * The mixer's refusal, as the message.
     * @param {number} i
     * @param {number} food
     * @param {number} mass_kg
     * @param {number} temp_c
     */
    mixer_load(i, food, mass_kg, temp_c) {
        const ret = wasm.preptwin_mixer_load(this.__wbg_ptr, i, food, mass_kg, temp_c);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Set mixer `i`'s controls: switch, speed 1-3, guard, bowl lift.
     *
     * # Errors
     * A bad speed or a shift while running, as the message.
     * @param {number} i
     * @param {boolean} on
     * @param {number} speed
     * @param {boolean} guard_closed
     * @param {boolean} bowl_up
     */
    mixer_set(i, on, speed, guard_closed, bowl_up) {
        const ret = wasm.preptwin_mixer_set(this.__wbg_ptr, i, on, speed, guard_closed, bowl_up);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Take the dough out of mixer `i`. Returns `[food code, mass kg, temperature C]`, empty if none.
     *
     * # Errors
     * No such mixer.
     * @param {number} i
     * @returns {Float64Array}
     */
    mixer_unload(i) {
        const ret = wasm.preptwin_mixer_unload(this.__wbg_ptr, i);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    constructor() {
        const ret = wasm.preptwin_new();
        this.__wbg_ptr = ret;
        PrepTwinFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * @returns {string[]}
     */
    static processor_fields() {
        const ret = wasm.preptwin_processor_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * Put a batch into processor `i`'s bowl.
     *
     * # Errors
     * The processor's or FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} food
     * @param {number} mass_kg
     * @param {number} piece_m
     * @param {number} temp_c
     */
    processor_load(i, food, mass_kg, piece_m, temp_c) {
        const ret = wasm.preptwin_processor_load(this.__wbg_ptr, i, food, mass_kg, piece_m, temp_c);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Switch processor `i`.
     *
     * # Errors
     * No such processor.
     * @param {number} i
     * @param {boolean} on
     */
    processor_switch(i, on) {
        const ret = wasm.preptwin_processor_switch(this.__wbg_ptr, i, on);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Empty processor `i`'s bowl. Returns `[food code, mass kg, temperature C]`, empty if it was empty.
     *
     * # Errors
     * No such processor.
     * @param {number} i
     * @returns {Float64Array}
     */
    processor_unload(i) {
        const ret = wasm.preptwin_processor_unload(this.__wbg_ptr, i);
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
    static scale_fields() {
        const ret = wasm.preptwin_scale_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * Set `mass_kg` down on scale `i` from `drop_m`.
     *
     * # Errors
     * The scale's refusal, as the message.
     * @param {number} i
     * @param {number} mass_kg
     * @param {number} drop_m
     */
    scale_place(i, mass_kg, drop_m) {
        const ret = wasm.preptwin_scale_place(this.__wbg_ptr, i, mass_kg, drop_m);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Lift `mass_kg` off scale `i`.
     *
     * # Errors
     * The scale's refusal, as the message.
     * @param {number} i
     * @param {number} mass_kg
     */
    scale_remove(i, mass_kg) {
        const ret = wasm.preptwin_scale_remove(this.__wbg_ptr, i, mass_kg);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Zero scale `i`.
     *
     * # Errors
     * No such scale.
     * @param {number} i
     */
    scale_tare(i) {
        const ret = wasm.preptwin_scale_tare(this.__wbg_ptr, i);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * @returns {string[]}
     */
    static slicer_fields() {
        const ret = wasm.preptwin_slicer_fields();
        var v1 = getArrayJsValueFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v1;
    }
    /**
     * Push slicer `i`'s carriage through a pass (see `Slicer::start_pass`); `food` is a food code.
     *
     * # Errors
     * FrankenSim's refusal or the slicer's, as the message.
     * @param {number} i
     * @param {number} food
     * @param {number} temp_c
     * @param {number} width_m
     * @param {number} height_m
     * @param {number} thickness_m
     * @param {number} carriage_m_s
     */
    slicer_pass(i, food, temp_c, width_m, height_m, thickness_m, carriage_m_s) {
        const ret = wasm.preptwin_slicer_pass(this.__wbg_ptr, i, food, temp_c, width_m, height_m, thickness_m, carriage_m_s);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Switch slicer `i`'s knife.
     *
     * # Errors
     * No such slicer.
     * @param {number} i
     * @param {boolean} on
     */
    slicer_switch(i, on) {
        const ret = wasm.preptwin_slicer_switch(this.__wbg_ptr, i, on);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Advance mixer `i` by `dt_s`. Returns [`MIXER_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @returns {Float64Array}
     */
    step_mixer(i, dt_s) {
        const ret = wasm.preptwin_step_mixer(this.__wbg_ptr, i, dt_s);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Advance processor `i` by `dt_s`. Returns [`PROCESSOR_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @returns {Float64Array}
     */
    step_processor(i, dt_s) {
        const ret = wasm.preptwin_step_processor(this.__wbg_ptr, i, dt_s);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Advance scale `i` by `dt_s`. Returns [`SCALE_FIELDS`].
     *
     * # Errors
     * A bad step, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @returns {Float64Array}
     */
    step_scale(i, dt_s) {
        const ret = wasm.preptwin_step_scale(this.__wbg_ptr, i, dt_s);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Advance slicer `i` by `dt_s`. Returns [`SLICER_FIELDS`].
     *
     * # Errors
     * FrankenSim's refusal, as the message.
     * @param {number} i
     * @param {number} dt_s
     * @returns {Float64Array}
     */
    step_slicer(i, dt_s) {
        const ret = wasm.preptwin_step_slicer(this.__wbg_ptr, i, dt_s);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
}
if (Symbol.dispose) PrepTwin.prototype[Symbol.dispose] = PrepTwin.prototype.free;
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
        "./frob_kitchen_prep_bg.js": import0,
    };
}

const PrepTwinFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_preptwin_free(ptr, 1));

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
        module_or_path = new URL('frob_kitchen_prep_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
