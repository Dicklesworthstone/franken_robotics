/* @ts-self-types="./frob_kitchen_wasm.d.ts" */

/**
 * Zero-alloc WASM wrapper around `BadasEdgeHyperKernel` (single-pass RGBA -> T=16 arena -> K=6 rollouts).
 */
export class WasmBadasKernel {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        WasmBadasKernelFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_wasmbadaskernel_free(ptr, 0);
    }
    /**
     * Infer BADAS-3.0 risk, `(a, kappa)` stopping trajectory fan, `KA-266` lawfulness,
     * and 16x16 patch heatmap directly from raw camera pixels (`RGBA` or `RGB`).
     * @param {Uint8Array} pixels
     * @param {number} channels
     * @param {number} width
     * @param {number} height
     * @param {number} frame_seq
     * @param {number} ego_speed_mps
     * @param {number} mu_est
     * @param {number} wheelbase_m
     * @param {number} max_steer_rad
     * @returns {Float64Array}
     */
    infer_rgba(pixels, channels, width, height, frame_seq, ego_speed_mps, mu_est, wheelbase_m, max_steer_rad) {
        const ptr0 = passArray8ToWasm0(pixels, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.wasmbadaskernel_infer_rgba(this.__wbg_ptr, ptr0, len0, channels, width, height, frame_seq, ego_speed_mps, mu_est, wheelbase_m, max_steer_rad);
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
    constructor() {
        const ret = wasm.wasmbadaskernel_new();
        this.__wbg_ptr = ret;
        WasmBadasKernelFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    reset() {
        wasm.wasmbadaskernel_reset(this.__wbg_ptr);
    }
}
if (Symbol.dispose) WasmBadasKernel.prototype[Symbol.dispose] = WasmBadasKernel.prototype.free;

/**
 * Persistent physics engine combining MuJoCo coupled Delassus multi-contact PGS,
 * `frob-lie` 4-chart Log + bounded Cayley SE(3) integration, and 4-corner Split-Mu
 * mechanics + Kelvin-Voigt suspension ODE.
 */
export class WasmKitchenPhysics {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        WasmKitchenPhysicsFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_wasmkitchenphysics_free(ptr, 0);
    }
    clear_state() {
        wasm.wasmkitchenphysics_clear_state(this.__wbg_ptr);
    }
    /**
     * Applied body-frame drive Fx/Fy (N), yaw moment (N m), and the force
     * (N) and yaw moment (N m) limits, in the last step's body order.
     * @returns {Float64Array}
     */
    last_drive_effort() {
        const ret = wasm.wasmkitchenphysics_last_drive_effort(this.__wbg_ptr);
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    constructor() {
        const ret = wasm.wasmkitchenphysics_new();
        this.__wbg_ptr = ret;
        WasmKitchenPhysicsFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Set grounded body heights and fixture underside elevations in packed row
     * order. Re-upload after replacing the obstacles or changing the fleet.
     * @param {Float64Array} body_heights_m
     * @param {Float64Array} obstacle_min_z_m
     */
    set_contact_heights(body_heights_m, obstacle_min_z_m) {
        const ptr0 = passArrayF64ToWasm0(body_heights_m, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF64ToWasm0(obstacle_min_z_m, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        wasm.wasmkitchenphysics_set_contact_heights(this.__wbg_ptr, ptr0, len0, ptr1, len1);
    }
    /**
     * Upload active static/dynamic obstacle AABBs (`[id, min_x, min_y, max_x, max_y, mu] * N`).
     * @param {Float64Array} data
     */
    set_obstacles(data) {
        const ptr0 = passArrayF64ToWasm0(data, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.wasmkitchenphysics_set_obstacles(this.__wbg_ptr, ptr0, len0);
    }
    /**
     * Replace dynamic peer outlines: each row is body id, vertex count, then x/y pairs.
     * @param {Float64Array} packed
     */
    set_peer_footprints(packed) {
        const ptr0 = passArrayF64ToWasm0(packed, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.wasmkitchenphysics_set_peer_footprints(this.__wbg_ptr, ptr0, len0);
    }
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
     * @param {number} room_w
     * @param {number} room_d
     * @param {number} dt_s
     * @param {boolean} wet_floor
     * @param {Float64Array} body_inputs
     * @returns {Float64Array}
     */
    step_fleet(room_w, room_d, dt_s, wet_floor, body_inputs) {
        const ptr0 = passArrayF64ToWasm0(body_inputs, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.wasmkitchenphysics_step_fleet(this.__wbg_ptr, room_w, room_d, dt_s, wet_floor, ptr0, len0);
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
}
if (Symbol.dispose) WasmKitchenPhysics.prototype[Symbol.dispose] = WasmKitchenPhysics.prototype.free;
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg___wbindgen_throw_5d9e815e6fdf150f: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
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
        "./frob_kitchen_wasm_bg.js": import0,
    };
}

const WasmBadasKernelFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_wasmbadaskernel_free(ptr, 1));
const WasmKitchenPhysicsFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_wasmkitchenphysics_free(ptr, 1));

function getArrayF64FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getFloat64ArrayMemory0().subarray(ptr / 8, ptr / 8 + len);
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

function passArray8ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 1, 1) >>> 0;
    getUint8ArrayMemory0().set(arg, ptr / 1);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArrayF64ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 8, 8) >>> 0;
    getFloat64ArrayMemory0().set(arg, ptr / 8);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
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

let WASM_VECTOR_LEN = 0;

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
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
        module_or_path = new URL('frob_kitchen_wasm_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
