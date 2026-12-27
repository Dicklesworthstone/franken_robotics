/**
 * Pure-WGSL Fused WebGPU ViT-g Encoder Engine & Worker Adapter for BADAS 3.0
 * (40 layers, D=1408, H=22, Dh=64, MLP=6144, T=2048 tokens = 8x16x16, schema frob.badas.webgpu/3).
 *
 * Weight formats (K-axis grouped asymmetric with FP16 min+scale, transposed [N, K/group]):
 *   - Q7A128 (default): 7-bit, group=128, 29 u32/128 wt (22.94 MiB/layer -> 917.64 MB / 40L)
 *   - Q6A128:           6-bit, group=128, 25 u32/128 wt (19.79 MiB/layer -> 791.49 MB / 40L)
 *   - Q5A64:            5-bit, group=64,  11 u32/64  wt (17.42 MiB/layer -> 696.87 MB / 40L)
 *   - Q4A64:            4-bit, group=64,   9 u32/64  wt (14.27 MiB/layer -> 570.72 MB / 40L)
 *
 * Dual FP32 compute backend:
 *   - Fast path (`wgsl-sgm-f32`): Hardware 8x8x8 FP32 subgroup_matrix GEMM + FlashAttention-2
 *     when WebGPU exposes `subgroups`, `chromium-experimental-subgroup-matrix` (f32/f32/8x8x8),
 *     and >= 20 KiB workgroup storage.
 *   - Portable path (`wgsl-core-f32`): Core WebGPU 1.0 FP32 tiled GEMM + FlashAttention-2
 *     (<= 16 KiB workgroup storage, zero extensions required).
 *
 * Submits in 5-layer GPU chunks so live 3D rendering stays responsive, and adapts
 * activation scratch allocation to `maxBatch` (B=1 in realtime mode to save 441 MiB VRAM,
 * B<=4 in batched lockstep mode).
 */

export const WGSL_SCHEMA = 'frob.badas.webgpu/3';
export const LAYER_DIM = 1408;
export const LAYER_HEADS = 22;
export const LAYER_HEAD_DIM = 64;
export const LAYER_MLP = 6144;
export const LAYER_TOKENS = 2048;
export const LAYER_COUNT = 40;
export const BIAS_FLOATS = 1408 + 1408 + 4224 + 1408 + 1408 + 1408 + 6144 + 1408; // 18,816 floats = 75,264 bytes

export const WGSL_GRAPH_NAMES = [
  'stem.onnx',
  'heads.onnx',
  ...Array.from({length: LAYER_COUNT}, (_, i) => 'layer-' + i),
];

export const MATRIX_SPECS = [
  {name: 'qkv', K: 1408, N: 4224},
  {name: 'o',   K: 1408, N: 1408},
  {name: 'fc1', K: 1408, N: 6144},
  {name: 'fc2', K: 6144, N: 1408},
];

export function matrixPackedBytes(K, N, bits) {
  if (bits === 4) return N * (K / 64) * 9 * 4;
  if (bits === 5) return N * (K / 64) * 11 * 4;
  if (bits === 6) return N * (K / 128) * 25 * 4;
  if (bits === 7) return N * (K / 128) * 29 * 4;
  throw Error('Unsupported WGSL quant bits: ' + bits);
}

export function layerPackedBytes(bitsOrPerMatrix) {
  let bytes = BIAS_FLOATS * 4;
  for (let i = 0; i < MATRIX_SPECS.length; i++) {
    const bits = Array.isArray(bitsOrPerMatrix) ? bitsOrPerMatrix[i] : bitsOrPerMatrix;
    bytes += matrixPackedBytes(MATRIX_SPECS[i].K, MATRIX_SPECS[i].N, bits);
  }
  return bytes;
}

export function checkWgslManifest(manifest) {
  const {bits, block, graphs, precision} = manifest ?? {};
  const validPair = ((bits === 6 || bits === 7) && block === 128) || ((bits === 4 || bits === 5) && block === 64);
  if (!validPair || precision !== `wgsl-q${bits}a${block}-f32`)
    throw Error('Invalid WGSL quantized BADAS manifest parameters');
  const expectedLayerBytes = layerPackedBytes(bits);
  for (let i = 0; i < LAYER_COUNT; i++) {
    if (graphs?.['layer-' + i]?.bytes !== expectedLayerBytes)
      throw Error('Invalid WGSL BADAS layer size at ' + i);
  }
  return {bits, block};
}

export function buildRopeTables() {
  const N = LAYER_TOKENS, Dh = LAYER_HEAD_DIM, D = 20;
  const cos = new Float32Array(N * Dh);
  const sin = new Float32Array(N * Dh);
  const omega = new Float32Array(D / 2);
  for (let i = 0; i < D / 2; i++) omega[i] = 1.0 / Math.pow(10000.0, i / (D / 2.0));
  for (let id = 0; id < N; id++) {
    const t = Math.floor(id / 256);
    const rem = id - 256 * t;
    const h = Math.floor(rem / 16);
    const w = rem - 16 * h;
    const base = id * Dh;
    const coords = [t, h, w];
    for (let axis = 0; axis < 3; axis++) {
      const p = coords[axis];
      const off = base + axis * D;
      for (let i = 0; i < 10; i++) {
        const a = p * omega[i];
        const c = Math.cos(a), s = Math.sin(a);
        cos[off + i] = c;
        cos[off + 10 + i] = c;
        sin[off + i] = s;
        sin[off + 10 + i] = s;
      }
    }
    for (let i = 60; i < 64; i++) {
      cos[base + i] = 1.0;
      sin[base + i] = 0.0;
    }
  }
  return {cos, sin};
}

const WGSL_EXACT_GELU = /* wgsl */`
fn exact_gelu(x: f32) -> f32 {
  let z = x * 0.7071067811865475;
  let ax = abs(z);
  let t = 1.0 / (1.0 + 0.3275911 * ax);
  let poly = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t;
  let e = 1.0 - poly * exp(-ax * ax);
  let erf_val = select(-e, e, z >= 0.0);
  return 0.5 * x * (1.0 + erf_val);
}
`;

export const WGSL_LAYERNORM = /* wgsl */`
struct Params { M: u32, D: u32, _pad0: u32, _pad1: u32 };
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read> gamma: array<f32>;
@group(0) @binding(3) var<storage, read> beta: array<f32>;
@group(0) @binding(4) var<storage, read_write> out: array<f32>;

var<workgroup> smem: array<f32, 256>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
  let row = wg.x;
  let tid = lid.x;
  let base = row * p.D;
  var sum: f32 = 0.0;
  for (var c = tid; c < p.D; c += 256u) {
    sum += x[base + c];
  }
  smem[tid] = sum;
  workgroupBarrier();
  for (var s = 128u; s > 0u; s >>= 1u) {
    if (tid < s) { smem[tid] += smem[tid + s]; }
    workgroupBarrier();
  }
  let mean = smem[0] / f32(p.D);
  workgroupBarrier();

  var varSum: f32 = 0.0;
  for (var c = tid; c < p.D; c += 256u) {
    let d = x[base + c] - mean;
    varSum += d * d;
  }
  smem[tid] = varSum;
  workgroupBarrier();
  for (var s = 128u; s > 0u; s >>= 1u) {
    if (tid < s) { smem[tid] += smem[tid + s]; }
    workgroupBarrier();
  }
  let invStd = inverseSqrt(smem[0] / f32(p.D) + 1e-6);
  for (var c = tid; c < p.D; c += 256u) {
    out[base + c] = (x[base + c] - mean) * invStd * gamma[c] + beta[c];
  }
}
`;

export const WGSL_ROPE_SPLIT = /* wgsl */`
@group(0) @binding(0) var<storage, read> qkv: array<f32>;
@group(0) @binding(1) var<storage, read> rcos: array<f32>;
@group(0) @binding(2) var<storage, read> rsin: array<f32>;
@group(0) @binding(3) var<storage, read_write> Q: array<f32>;
@group(0) @binding(4) var<storage, read_write> K: array<f32>;
@group(0) @binding(5) var<storage, read_write> V: array<f32>;

@compute @workgroup_size(32)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
  let tok = wg.x;
  let head = wg.y;
  let b = wg.z;
  let pair = lid.x;
  let d0 = pair * 2u;
  let d1 = d0 + 1u;

  let m = b * 2048u + tok;
  let qkvBase = m * 4224u;
  let hOff = head * 64u;

  let c0 = rcos[tok * 64u + d0];
  let s0 = rsin[tok * 64u + d0];
  let c1 = rcos[tok * 64u + d1];
  let s1 = rsin[tok * 64u + d1];

  let dstBase = ((b * 22u + head) * 2048u + tok) * 64u;

  let q0 = qkv[qkvBase + hOff + d0];
  let q1 = qkv[qkvBase + hOff + d1];
  Q[dstBase + d0] = (q0 * c0 - q1 * s0) * 0.125;
  Q[dstBase + d1] = (q1 * c1 + q0 * s1) * 0.125;

  let k0 = qkv[qkvBase + 1408u + hOff + d0];
  let k1 = qkv[qkvBase + 1408u + hOff + d1];
  K[dstBase + d0] = k0 * c0 - k1 * s0;
  K[dstBase + d1] = k1 * c1 + k0 * s1;

  V[dstBase + d0] = qkv[qkvBase + 2816u + hOff + d0];
  V[dstBase + d1] = qkv[qkvBase + 2816u + hOff + d1];
}
`;

// Portable Core WebGPU 1.0 GEMM (Q4A64, Q5A64, Q6A128, or Q7A128), 16x16 workgroup, 64x64 tile, 16 KB shared mem
function makePortableGemmWgsl(bits) {
  const dequant = bits === 4 ? /* wgsl */`
    let g = k0 >> 6u;
    let halfOff = (k0 >> 5u) & 1u;
    let wBase = (n * numGroups + g) * 9u;
    let ms = unpack2x16float(W[wBase]);
    let mn = ms.x;
    let sc = ms.y;
    let word = W[wBase + 1u + (halfOff << 2u) + loadSub];
    let q0 = vec4<f32>(
      f32(word & 15u), f32((word >> 4u) & 15u),
      f32((word >> 8u) & 15u), f32((word >> 12u) & 15u)
    );
    let q1 = vec4<f32>(
      f32((word >> 16u) & 15u), f32((word >> 20u) & 15u),
      f32((word >> 24u) & 15u), f32((word >> 28u) & 15u)
    );
    Bs[sBase] = vec4<f32>(mn) + q0 * sc;
    Bs[sBase + 1u] = vec4<f32>(mn) + q1 * sc;
  ` : bits === 5 ? /* wgsl */`
    let g = k0 >> 6u;
    let halfOff = (k0 >> 5u) & 1u;
    let wBase = (n * numGroups + g) * 11u;
    let ms = unpack2x16float(W[wBase]);
    let mn = ms.x;
    let sc = ms.y;
    let hBase = wBase + 1u + halfOff * 5u + loadSub;
    let wA = W[hBase];
    let wB = W[hBase + 1u];
    var lo32: u32 = wA;
    var hi8: u32 = wB & 255u;
    if (loadSub != 0u) {
      let sh = loadSub * 8u;
      lo32 = (wA >> sh) | (wB << (32u - sh));
      hi8 = (wB >> sh) & 255u;
    }
    let q0 = vec4<f32>(
      f32(lo32 & 31u),
      f32((lo32 >> 5u) & 31u),
      f32((lo32 >> 10u) & 31u),
      f32((lo32 >> 15u) & 31u)
    );
    let q1 = vec4<f32>(
      f32((lo32 >> 20u) & 31u),
      f32((lo32 >> 25u) & 31u),
      f32(((lo32 >> 30u) | (hi8 << 2u)) & 31u),
      f32((hi8 >> 3u) & 31u)
    );
    Bs[sBase] = vec4<f32>(mn) + q0 * sc;
    Bs[sBase + 1u] = vec4<f32>(mn) + q1 * sc;
  ` : bits === 6 ? /* wgsl */`
    let g = k0 >> 7u;
    let qtr = (k0 >> 5u) & 3u;
    let wBase = (n * (numGroups >> 1u) + g) * 25u;
    let ms = unpack2x16float(W[wBase]);
    let mn = ms.x;
    let sc = ms.y;
    let half16 = loadSub >> 1u;
    let sub8 = loadSub & 1u;
    let base3 = wBase + 1u + qtr * 6u + half16 * 3u;
    var q0: vec4<f32>;
    var q1: vec4<f32>;
    if (sub8 == 0u) {
      let w0 = W[base3];
      let w1 = W[base3 + 1u];
      q0 = vec4<f32>(f32(w0 & 63u), f32((w0 >> 6u) & 63u), f32((w0 >> 12u) & 63u), f32((w0 >> 18u) & 63u));
      q1 = vec4<f32>(f32((w0 >> 24u) & 63u), f32(((w0 >> 30u) | (w1 << 2u)) & 63u), f32((w1 >> 4u) & 63u), f32((w1 >> 10u) & 63u));
    } else {
      let w1 = W[base3 + 1u];
      let w2 = W[base3 + 2u];
      q0 = vec4<f32>(f32((w1 >> 16u) & 63u), f32((w1 >> 22u) & 63u), f32(((w1 >> 28u) | (w2 << 4u)) & 63u), f32((w2 >> 2u) & 63u));
      q1 = vec4<f32>(f32((w2 >> 8u) & 63u), f32((w2 >> 14u) & 63u), f32((w2 >> 20u) & 63u), f32((w2 >> 26u) & 63u));
    }
    Bs[sBase] = vec4<f32>(mn) + q0 * sc;
    Bs[sBase + 1u] = vec4<f32>(mn) + q1 * sc;
  ` : /* wgsl */`
    let g = k0 >> 7u;
    let qtr = (k0 >> 5u) & 3u;
    let wBase = (n * (numGroups >> 1u) + g) * 29u;
    let ms = unpack2x16float(W[wBase]);
    let mn = ms.x;
    let sc = ms.y;
    let qOff = wBase + 1u + qtr * 7u;
    var lo32: u32 = 0u;
    var hi24: u32 = 0u;
    if (loadSub == 0u) {
      lo32 = W[qOff];
      hi24 = W[qOff + 1u] & 0xFFFFFFu;
    } else if (loadSub == 1u) {
      let w1 = W[qOff + 1u]; let w2 = W[qOff + 2u]; let w3 = W[qOff + 3u];
      lo32 = (w1 >> 24u) | (w2 << 8u);
      hi24 = ((w2 >> 24u) | (w3 << 8u)) & 0xFFFFFFu;
    } else if (loadSub == 2u) {
      let w3 = W[qOff + 3u]; let w4 = W[qOff + 4u]; let w5 = W[qOff + 5u];
      lo32 = (w3 >> 16u) | (w4 << 16u);
      hi24 = ((w4 >> 16u) | (w5 << 16u)) & 0xFFFFFFu;
    } else {
      let w5 = W[qOff + 5u]; let w6 = W[qOff + 6u];
      lo32 = (w5 >> 8u) | (w6 << 24u);
      hi24 = (w6 >> 8u) & 0xFFFFFFu;
    }
    let q0 = vec4<f32>(f32(lo32 & 127u), f32((lo32 >> 7u) & 127u), f32((lo32 >> 14u) & 127u), f32((lo32 >> 21u) & 127u));
    let q1 = vec4<f32>(f32(((lo32 >> 28u) | (hi24 << 4u)) & 127u), f32((hi24 >> 3u) & 127u), f32((hi24 >> 10u) & 127u), f32((hi24 >> 17u) & 127u));
    Bs[sBase] = vec4<f32>(mn) + q0 * sc;
    Bs[sBase + 1u] = vec4<f32>(mn) + q1 * sc;
  `;

  return /* wgsl */`
struct Params { M: u32, N: u32, K: u32, epilogue: u32 };
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> A: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> W: array<u32>;
@group(0) @binding(3) var<storage, read> bias: array<f32>;
@group(0) @binding(4) var<storage, read_write> C: array<f32>;

var<workgroup> As: array<vec4<f32>, 512>;
var<workgroup> Bs: array<vec4<f32>, 512>;
${WGSL_EXACT_GELU}
@compute @workgroup_size(16, 16)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
  let lx = lid.x;
  let ly = lid.y;
  let tid = ly * 16u + lx;
  let tileM = wg.y * 64u;
  let tileN = wg.x * 64u;
  let K4 = p.K >> 2u;
  let numGroups = p.K >> 6u;

  var acc0 = vec4<f32>(0.0);
  var acc1 = vec4<f32>(0.0);
  var acc2 = vec4<f32>(0.0);
  var acc3 = vec4<f32>(0.0);

  let loadRow = tid >> 2u;
  let loadSub = tid & 3u;

  for (var k0 = 0u; k0 < p.K; k0 += 32u) {
    let aBase = (tileM + loadRow) * K4 + (k0 >> 2u) + (loadSub << 1u);
    let sBase = loadRow * 8u + (loadSub << 1u);
    As[sBase] = A[aBase];
    As[sBase + 1u] = A[aBase + 1u];

    let n = tileN + loadRow;
    ${dequant}

    workgroupBarrier();

    let r0 = (ly * 4u) * 8u;
    let r1 = r0 + 8u;
    let r2 = r0 + 16u;
    let r3 = r0 + 24u;
    let c0 = (lx * 4u) * 8u;
    let c1 = c0 + 8u;
    let c2 = c0 + 16u;
    let c3 = c0 + 24u;

    for (var k = 0u; k < 8u; k += 1u) {
      let a0 = As[r0 + k]; let a1 = As[r1 + k]; let a2 = As[r2 + k]; let a3 = As[r3 + k];
      let b0 = Bs[c0 + k]; let b1 = Bs[c1 + k]; let b2 = Bs[c2 + k]; let b3 = Bs[c3 + k];
      acc0 += vec4<f32>(dot(a0, b0), dot(a0, b1), dot(a0, b2), dot(a0, b3));
      acc1 += vec4<f32>(dot(a1, b0), dot(a1, b1), dot(a1, b2), dot(a1, b3));
      acc2 += vec4<f32>(dot(a2, b0), dot(a2, b1), dot(a2, b2), dot(a2, b3));
      acc3 += vec4<f32>(dot(a3, b0), dot(a3, b1), dot(a3, b2), dot(a3, b3));
    }
    workgroupBarrier();
  }

  let col0 = tileN + lx * 4u;
  let bVec = vec4<f32>(bias[col0], bias[col0 + 1u], bias[col0 + 2u], bias[col0 + 3u]);
  var rows = array<vec4<f32>, 4>(acc0 + bVec, acc1 + bVec, acc2 + bVec, acc3 + bVec);
  let row0 = tileM + ly * 4u;

  for (var i = 0u; i < 4u; i += 1u) {
    let outIdx = (row0 + i) * p.N + col0;
    var v = rows[i];
    if (p.epilogue == 1u) {
      v = vec4<f32>(exact_gelu(v.x), exact_gelu(v.y), exact_gelu(v.z), exact_gelu(v.w));
      C[outIdx] = v.x; C[outIdx + 1u] = v.y; C[outIdx + 2u] = v.z; C[outIdx + 3u] = v.w;
    } else if (p.epilogue == 2u) {
      C[outIdx] += v.x; C[outIdx + 1u] += v.y; C[outIdx + 2u] += v.z; C[outIdx + 3u] += v.w;
    } else {
      C[outIdx] = v.x; C[outIdx + 1u] = v.y; C[outIdx + 2u] = v.z; C[outIdx + 3u] = v.w;
    }
  }
}
`;
}

// Hardware 8x8x8 FP32 subgroup_matrix GEMM (Q4A64, Q5A64, Q6A128, or Q7A128), 32 threads, 32x32 tile, 12 KB shared mem
function makeSgmF32GemmWgsl(bits) {
  const dequant = bits === 4 ? /* wgsl */`
    let g = k0 >> 6u;
    let halfG = (k0 >> 5u) & 1u;
    let wBase = (n * numGroups + g) * 9u;
    let ms = unpack2x16float(W[wBase]);
    let mn = ms.x;
    let sc = ms.y;
    let hOff = wBase + 1u + halfG * 4u;
    for (var i = 0u; i < 4u; i += 1u) {
      let word = W[hOff + i];
      let o = sRowBase + i * 8u;
      Bs[o]      = mn + f32(word & 15u) * sc;
      Bs[o + 1u] = mn + f32((word >> 4u) & 15u) * sc;
      Bs[o + 2u] = mn + f32((word >> 8u) & 15u) * sc;
      Bs[o + 3u] = mn + f32((word >> 12u) & 15u) * sc;
      Bs[o + 4u] = mn + f32((word >> 16u) & 15u) * sc;
      Bs[o + 5u] = mn + f32((word >> 20u) & 15u) * sc;
      Bs[o + 6u] = mn + f32((word >> 24u) & 15u) * sc;
      Bs[o + 7u] = mn + f32((word >> 28u) & 15u) * sc;
    }
  ` : bits === 5 ? /* wgsl */`
    let g = k0 >> 6u;
    let halfG = (k0 >> 5u) & 1u;
    let wBase = (n * numGroups + g) * 11u;
    let ms = unpack2x16float(W[wBase]);
    let mn = ms.x;
    let sc = ms.y;
    let hOff = wBase + 1u + halfG * 5u;
    let w0 = W[hOff];
    let w1 = W[hOff + 1u];
    let w2 = W[hOff + 2u];
    let w3 = W[hOff + 3u];
    let w4 = W[hOff + 4u];
    let o = sRowBase;
    Bs[o + 0u]  = mn + f32(w0 & 31u) * sc;
    Bs[o + 1u]  = mn + f32((w0 >> 5u) & 31u) * sc;
    Bs[o + 2u]  = mn + f32((w0 >> 10u) & 31u) * sc;
    Bs[o + 3u]  = mn + f32((w0 >> 15u) & 31u) * sc;
    Bs[o + 4u]  = mn + f32((w0 >> 20u) & 31u) * sc;
    Bs[o + 5u]  = mn + f32((w0 >> 25u) & 31u) * sc;
    Bs[o + 6u]  = mn + f32(((w0 >> 30u) | (w1 << 2u)) & 31u) * sc;
    Bs[o + 7u]  = mn + f32((w1 >> 3u) & 31u) * sc;
    Bs[o + 8u]  = mn + f32((w1 >> 8u) & 31u) * sc;
    Bs[o + 9u]  = mn + f32((w1 >> 13u) & 31u) * sc;
    Bs[o + 10u] = mn + f32((w1 >> 18u) & 31u) * sc;
    Bs[o + 11u] = mn + f32((w1 >> 23u) & 31u) * sc;
    Bs[o + 12u] = mn + f32(((w1 >> 28u) | (w2 << 4u)) & 31u) * sc;
    Bs[o + 13u] = mn + f32((w2 >> 1u) & 31u) * sc;
    Bs[o + 14u] = mn + f32((w2 >> 6u) & 31u) * sc;
    Bs[o + 15u] = mn + f32((w2 >> 11u) & 31u) * sc;
    Bs[o + 16u] = mn + f32((w2 >> 16u) & 31u) * sc;
    Bs[o + 17u] = mn + f32((w2 >> 21u) & 31u) * sc;
    Bs[o + 18u] = mn + f32((w2 >> 26u) & 31u) * sc;
    Bs[o + 19u] = mn + f32(((w2 >> 31u) | (w3 << 1u)) & 31u) * sc;
    Bs[o + 20u] = mn + f32((w3 >> 4u) & 31u) * sc;
    Bs[o + 21u] = mn + f32((w3 >> 9u) & 31u) * sc;
    Bs[o + 22u] = mn + f32((w3 >> 14u) & 31u) * sc;
    Bs[o + 23u] = mn + f32((w3 >> 19u) & 31u) * sc;
    Bs[o + 24u] = mn + f32((w3 >> 24u) & 31u) * sc;
    Bs[o + 25u] = mn + f32(((w3 >> 29u) | (w4 << 3u)) & 31u) * sc;
    Bs[o + 26u] = mn + f32((w4 >> 2u) & 31u) * sc;
    Bs[o + 27u] = mn + f32((w4 >> 7u) & 31u) * sc;
    Bs[o + 28u] = mn + f32((w4 >> 12u) & 31u) * sc;
    Bs[o + 29u] = mn + f32((w4 >> 17u) & 31u) * sc;
    Bs[o + 30u] = mn + f32((w4 >> 22u) & 31u) * sc;
    Bs[o + 31u] = mn + f32((w4 >> 27u) & 31u) * sc;
  ` : bits === 6 ? /* wgsl */`
    let g = k0 >> 7u;
    let qtr = (k0 >> 5u) & 3u;
    let wBase = (n * (numGroups >> 1u) + g) * 25u;
    let ms = unpack2x16float(W[wBase]);
    let mn = ms.x;
    let sc = ms.y;
    let qOff = wBase + 1u + qtr * 6u;
    for (var h = 0u; h < 2u; h += 1u) {
      let w0 = W[qOff + h * 3u];
      let w1 = W[qOff + h * 3u + 1u];
      let w2 = W[qOff + h * 3u + 2u];
      let o = sRowBase + h * 16u;
      Bs[o + 0u]  = mn + f32(w0 & 63u) * sc;
      Bs[o + 1u]  = mn + f32((w0 >> 6u) & 63u) * sc;
      Bs[o + 2u]  = mn + f32((w0 >> 12u) & 63u) * sc;
      Bs[o + 3u]  = mn + f32((w0 >> 18u) & 63u) * sc;
      Bs[o + 4u]  = mn + f32((w0 >> 24u) & 63u) * sc;
      Bs[o + 5u]  = mn + f32(((w0 >> 30u) | (w1 << 2u)) & 63u) * sc;
      Bs[o + 6u]  = mn + f32((w1 >> 4u) & 63u) * sc;
      Bs[o + 7u]  = mn + f32((w1 >> 10u) & 63u) * sc;
      Bs[o + 8u]  = mn + f32((w1 >> 16u) & 63u) * sc;
      Bs[o + 9u]  = mn + f32((w1 >> 22u) & 63u) * sc;
      Bs[o + 10u] = mn + f32(((w1 >> 28u) | (w2 << 4u)) & 63u) * sc;
      Bs[o + 11u] = mn + f32((w2 >> 2u) & 63u) * sc;
      Bs[o + 12u] = mn + f32((w2 >> 8u) & 63u) * sc;
      Bs[o + 13u] = mn + f32((w2 >> 14u) & 63u) * sc;
      Bs[o + 14u] = mn + f32((w2 >> 20u) & 63u) * sc;
      Bs[o + 15u] = mn + f32((w2 >> 26u) & 63u) * sc;
    }
  ` : /* wgsl */`
    let g = k0 >> 7u;
    let qtr = (k0 >> 5u) & 3u;
    let wBase = (n * (numGroups >> 1u) + g) * 29u;
    let ms = unpack2x16float(W[wBase]);
    let mn = ms.x;
    let sc = ms.y;
    let qOff = wBase + 1u + qtr * 7u;
    let w0 = W[qOff + 0u]; let w1 = W[qOff + 1u]; let w2 = W[qOff + 2u];
    let w3 = W[qOff + 3u]; let w4 = W[qOff + 4u]; let w5 = W[qOff + 5u]; let w6 = W[qOff + 6u];
    let o = sRowBase;
    Bs[o + 0u]  = mn + f32(w0 & 127u) * sc;
    Bs[o + 1u]  = mn + f32((w0 >> 7u) & 127u) * sc;
    Bs[o + 2u]  = mn + f32((w0 >> 14u) & 127u) * sc;
    Bs[o + 3u]  = mn + f32((w0 >> 21u) & 127u) * sc;
    Bs[o + 4u]  = mn + f32(((w0 >> 28u) | (w1 << 4u)) & 127u) * sc;
    Bs[o + 5u]  = mn + f32((w1 >> 3u) & 127u) * sc;
    Bs[o + 6u]  = mn + f32((w1 >> 10u) & 127u) * sc;
    Bs[o + 7u]  = mn + f32((w1 >> 17u) & 127u) * sc;
    Bs[o + 8u]  = mn + f32((w1 >> 24u) & 127u) * sc;
    Bs[o + 9u]  = mn + f32(((w1 >> 31u) | (w2 << 1u)) & 127u) * sc;
    Bs[o + 10u] = mn + f32((w2 >> 6u) & 127u) * sc;
    Bs[o + 11u] = mn + f32((w2 >> 13u) & 127u) * sc;
    Bs[o + 12u] = mn + f32((w2 >> 20u) & 127u) * sc;
    Bs[o + 13u] = mn + f32(((w2 >> 27u) | (w3 << 5u)) & 127u) * sc;
    Bs[o + 14u] = mn + f32((w3 >> 2u) & 127u) * sc;
    Bs[o + 15u] = mn + f32((w3 >> 9u) & 127u) * sc;
    Bs[o + 16u] = mn + f32((w3 >> 16u) & 127u) * sc;
    Bs[o + 17u] = mn + f32((w3 >> 23u) & 127u) * sc;
    Bs[o + 18u] = mn + f32(((w3 >> 30u) | (w4 << 2u)) & 127u) * sc;
    Bs[o + 19u] = mn + f32((w4 >> 5u) & 127u) * sc;
    Bs[o + 20u] = mn + f32((w4 >> 12u) & 127u) * sc;
    Bs[o + 21u] = mn + f32((w4 >> 19u) & 127u) * sc;
    Bs[o + 22u] = mn + f32(((w4 >> 26u) | (w5 << 6u)) & 127u) * sc;
    Bs[o + 23u] = mn + f32((w5 >> 1u) & 127u) * sc;
    Bs[o + 24u] = mn + f32((w5 >> 8u) & 127u) * sc;
    Bs[o + 25u] = mn + f32((w5 >> 15u) & 127u) * sc;
    Bs[o + 26u] = mn + f32((w5 >> 22u) & 127u) * sc;
    Bs[o + 27u] = mn + f32(((w5 >> 29u) | (w6 << 3u)) & 127u) * sc;
    Bs[o + 28u] = mn + f32((w6 >> 4u) & 127u) * sc;
    Bs[o + 29u] = mn + f32((w6 >> 11u) & 127u) * sc;
    Bs[o + 30u] = mn + f32((w6 >> 18u) & 127u) * sc;
    Bs[o + 31u] = mn + f32((w6 >> 25u) & 127u) * sc;
  `;

  return /* wgsl */`
enable subgroups;
enable chromium_experimental_subgroup_matrix;
struct Params { M: u32, N: u32, K: u32, epilogue: u32 };
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> A: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> W: array<u32>;
@group(0) @binding(3) var<storage, read> bias: array<f32>;
@group(0) @binding(4) var<storage, read_write> C: array<f32>;

var<workgroup> As: array<f32, 1024>;
var<workgroup> Bs: array<f32, 1024>;
var<workgroup> Cs: array<f32, 1024>;
${WGSL_EXACT_GELU}
@compute @workgroup_size(32)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
  let tid = lid.x;
  let tileM = wg.y * 32u;
  let tileN = wg.x * 32u;
  let K4 = p.K >> 2u;
  let numGroups = p.K >> 6u;

  var acc00 = subgroup_matrix_result<f32, 8, 8>();
  var acc01 = subgroup_matrix_result<f32, 8, 8>();
  var acc02 = subgroup_matrix_result<f32, 8, 8>();
  var acc03 = subgroup_matrix_result<f32, 8, 8>();
  var acc10 = subgroup_matrix_result<f32, 8, 8>();
  var acc11 = subgroup_matrix_result<f32, 8, 8>();
  var acc12 = subgroup_matrix_result<f32, 8, 8>();
  var acc13 = subgroup_matrix_result<f32, 8, 8>();
  var acc20 = subgroup_matrix_result<f32, 8, 8>();
  var acc21 = subgroup_matrix_result<f32, 8, 8>();
  var acc22 = subgroup_matrix_result<f32, 8, 8>();
  var acc23 = subgroup_matrix_result<f32, 8, 8>();
  var acc30 = subgroup_matrix_result<f32, 8, 8>();
  var acc31 = subgroup_matrix_result<f32, 8, 8>();
  var acc32 = subgroup_matrix_result<f32, 8, 8>();
  var acc33 = subgroup_matrix_result<f32, 8, 8>();

  let n = tileN + tid;
  let aRowBase = (tileM + tid) * K4;
  let sRowBase = tid * 32u;

  for (var k0 = 0u; k0 < p.K; k0 += 32u) {
    let aOff = aRowBase + (k0 >> 2u);
    for (var i = 0u; i < 8u; i += 1u) {
      let v = A[aOff + i];
      let o = sRowBase + i * 4u;
      As[o] = v.x; As[o + 1u] = v.y; As[o + 2u] = v.z; As[o + 3u] = v.w;
    }

    ${dequant}
    workgroupBarrier();

    for (var k = 0u; k < 32u; k += 8u) {
      let a0 = subgroupMatrixLoad<subgroup_matrix_left<f32, 8, 8>>(&As, 0u * 32u + k, false, 32u);
      let a1 = subgroupMatrixLoad<subgroup_matrix_left<f32, 8, 8>>(&As, 8u * 32u + k, false, 32u);
      let a2 = subgroupMatrixLoad<subgroup_matrix_left<f32, 8, 8>>(&As, 16u * 32u + k, false, 32u);
      let a3 = subgroupMatrixLoad<subgroup_matrix_left<f32, 8, 8>>(&As, 24u * 32u + k, false, 32u);

      let b0 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&Bs, 0u * 32u + k, true, 32u);
      let b1 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&Bs, 8u * 32u + k, true, 32u);
      let b2 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&Bs, 16u * 32u + k, true, 32u);
      let b3 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&Bs, 24u * 32u + k, true, 32u);

      acc00 = subgroupMatrixMultiplyAccumulate(a0, b0, acc00);
      acc01 = subgroupMatrixMultiplyAccumulate(a0, b1, acc01);
      acc02 = subgroupMatrixMultiplyAccumulate(a0, b2, acc02);
      acc03 = subgroupMatrixMultiplyAccumulate(a0, b3, acc03);
      acc10 = subgroupMatrixMultiplyAccumulate(a1, b0, acc10);
      acc11 = subgroupMatrixMultiplyAccumulate(a1, b1, acc11);
      acc12 = subgroupMatrixMultiplyAccumulate(a1, b2, acc12);
      acc13 = subgroupMatrixMultiplyAccumulate(a1, b3, acc13);
      acc20 = subgroupMatrixMultiplyAccumulate(a2, b0, acc20);
      acc21 = subgroupMatrixMultiplyAccumulate(a2, b1, acc21);
      acc22 = subgroupMatrixMultiplyAccumulate(a2, b2, acc22);
      acc23 = subgroupMatrixMultiplyAccumulate(a2, b3, acc23);
      acc30 = subgroupMatrixMultiplyAccumulate(a3, b0, acc30);
      acc31 = subgroupMatrixMultiplyAccumulate(a3, b1, acc31);
      acc32 = subgroupMatrixMultiplyAccumulate(a3, b2, acc32);
      acc33 = subgroupMatrixMultiplyAccumulate(a3, b3, acc33);
    }
    workgroupBarrier();
  }

  subgroupMatrixStore(&Cs, 0u * 32u + 0u,  acc00, false, 32u);
  subgroupMatrixStore(&Cs, 0u * 32u + 8u,  acc01, false, 32u);
  subgroupMatrixStore(&Cs, 0u * 32u + 16u, acc02, false, 32u);
  subgroupMatrixStore(&Cs, 0u * 32u + 24u, acc03, false, 32u);
  subgroupMatrixStore(&Cs, 8u * 32u + 0u,  acc10, false, 32u);
  subgroupMatrixStore(&Cs, 8u * 32u + 8u,  acc11, false, 32u);
  subgroupMatrixStore(&Cs, 8u * 32u + 16u, acc12, false, 32u);
  subgroupMatrixStore(&Cs, 8u * 32u + 24u, acc13, false, 32u);
  subgroupMatrixStore(&Cs, 16u * 32u + 0u,  acc20, false, 32u);
  subgroupMatrixStore(&Cs, 16u * 32u + 8u,  acc21, false, 32u);
  subgroupMatrixStore(&Cs, 16u * 32u + 16u, acc22, false, 32u);
  subgroupMatrixStore(&Cs, 16u * 32u + 24u, acc23, false, 32u);
  subgroupMatrixStore(&Cs, 24u * 32u + 0u,  acc30, false, 32u);
  subgroupMatrixStore(&Cs, 24u * 32u + 8u,  acc31, false, 32u);
  subgroupMatrixStore(&Cs, 24u * 32u + 16u, acc32, false, 32u);
  subgroupMatrixStore(&Cs, 24u * 32u + 24u, acc33, false, 32u);
  workgroupBarrier();

  let outRow = (tileM + tid) * p.N + tileN;
  if (p.epilogue == 1u) {
    for (var i = 0u; i < 32u; i += 1u) {
      C[outRow + i] = exact_gelu(Cs[sRowBase + i] + bias[tileN + i]);
    }
  } else if (p.epilogue == 2u) {
    for (var i = 0u; i < 32u; i += 1u) {
      C[outRow + i] += Cs[sRowBase + i] + bias[tileN + i];
    }
  } else {
    for (var i = 0u; i < 32u; i += 1u) {
      C[outRow + i] = Cs[sRowBase + i] + bias[tileN + i];
    }
  }
}
`;
}

// Portable Core WebGPU 1.0 FlashAttention-2 (Br=32, Bc=16, 16 KB shared mem)
export const WGSL_FLASH_ATTN_CORE = /* wgsl */`
@group(0) @binding(0) var<storage, read> Q: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> K: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> V: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> O: array<vec4<f32>>;

var<workgroup> Qs: array<vec4<f32>, 512>;
var<workgroup> Ks: array<vec4<f32>, 256>;
var<workgroup> Vs: array<vec4<f32>, 256>;

@compute @workgroup_size(32)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
  let tid = lid.x;
  let qBlock = wg.x * 32u;
  let head = wg.y;
  let b = wg.z;
  let bhBase = (b * 22u + head) * 2048u * 16u;

  let qGlobalBase = bhBase + (qBlock + tid) * 16u;
  let qLocalBase = tid * 16u;
  for (var d = 0u; d < 16u; d += 1u) { Qs[qLocalBase + d] = Q[qGlobalBase + d]; }

  var oAcc: array<vec4<f32>, 16>;
  for (var d = 0u; d < 16u; d += 1u) { oAcc[d] = vec4<f32>(0.0); }
  var m_i: f32 = -1e30;
  var l_i: f32 = 0.0;

  let kvRow = tid >> 1u;
  let kvHalf = (tid & 1u) * 8u;

  for (var kb = 0u; kb < 2048u; kb += 16u) {
    let gOff = bhBase + (kb + kvRow) * 16u + kvHalf;
    let sOff = kvRow * 16u + kvHalf;
    for (var d = 0u; d < 8u; d += 1u) {
      Ks[sOff + d] = K[gOff + d];
      Vs[sOff + d] = V[gOff + d];
    }
    workgroupBarrier();

    var scores: array<f32, 16>;
    var m_blk: f32 = -1e30;
    for (var j = 0u; j < 16u; j += 1u) {
      let kBase = j * 16u;
      var s: f32 = 0.0;
      for (var d = 0u; d < 16u; d += 1u) { s += dot(Qs[qLocalBase + d], Ks[kBase + d]); }
      scores[j] = s;
      m_blk = max(m_blk, s);
    }

    let m_new = max(m_i, m_blk);
    let alpha = exp(m_i - m_new);
    var l_blk: f32 = 0.0;
    for (var d = 0u; d < 16u; d += 1u) { oAcc[d] *= alpha; }

    for (var j = 0u; j < 16u; j += 1u) {
      let p_j = exp(scores[j] - m_new);
      l_blk += p_j;
      let vBase = j * 16u;
      for (var d = 0u; d < 16u; d += 1u) { oAcc[d] += p_j * Vs[vBase + d]; }
    }
    l_i = l_i * alpha + l_blk;
    m_i = m_new;
    workgroupBarrier();
  }

  let invL = 1.0 / l_i;
  let outBase = (b * 2048u + qBlock + tid) * 352u + head * 16u;
  for (var d = 0u; d < 16u; d += 1u) { O[outBase + d] = oAcc[d] * invL; }
}
`;

// Hardware 8x8x8 FP32 subgroup_matrix FlashAttention-2 (Br=16, Bc=32, 18.2 KB shared mem)
export const WGSL_FLASH_ATTN_SGM_F32 = /* wgsl */`
enable subgroups;
enable chromium_experimental_subgroup_matrix;
@group(0) @binding(0) var<storage, read> Q: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> K: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> V: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> O: array<vec4<f32>>;

var<workgroup> Qs: array<f32, 1024>;
var<workgroup> KVs: array<f32, 2048>;
var<workgroup> Ss: array<f32, 512>;
var<workgroup> Os: array<f32, 1024>;
var<workgroup> rowM: array<f32, 16>;
var<workgroup> rowL: array<f32, 16>;
var<workgroup> rowAlpha: array<f32, 16>;

@compute @workgroup_size(32)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
  let tid = lid.x;
  let qBlock = wg.x * 16u;
  let head = wg.y;
  let b = wg.z;
  let bhBase = (b * 22u + head) * 2048u * 16u;

  let qRow = tid >> 1u;
  let qHalf = (tid & 1u) * 8u;
  for (var i = 0u; i < 8u; i += 1u) {
    let v = Q[bhBase + (qBlock + qRow) * 16u + qHalf + i];
    let o = qRow * 64u + (qHalf + i) * 4u;
    Qs[o] = v.x; Qs[o + 1u] = v.y; Qs[o + 2u] = v.z; Qs[o + 3u] = v.w;
    Os[o] = 0.0; Os[o + 1u] = 0.0; Os[o + 2u] = 0.0; Os[o + 3u] = 0.0;
  }
  if (tid < 16u) { rowM[tid] = -1e30; rowL[tid] = 0.0; }
  workgroupBarrier();

  for (var kb = 0u; kb < 2048u; kb += 32u) {
    let gBase = bhBase + (kb + tid) * 16u;
    let sBase = tid * 64u;
    for (var i = 0u; i < 16u; i += 1u) {
      let vk = K[gBase + i];
      let o = sBase + i * 4u;
      KVs[o] = vk.x; KVs[o + 1u] = vk.y; KVs[o + 2u] = vk.z; KVs[o + 3u] = vk.w;
    }
    workgroupBarrier();

    var s00 = subgroup_matrix_result<f32, 8, 8>();
    var s01 = subgroup_matrix_result<f32, 8, 8>();
    var s02 = subgroup_matrix_result<f32, 8, 8>();
    var s03 = subgroup_matrix_result<f32, 8, 8>();
    var s10 = subgroup_matrix_result<f32, 8, 8>();
    var s11 = subgroup_matrix_result<f32, 8, 8>();
    var s12 = subgroup_matrix_result<f32, 8, 8>();
    var s13 = subgroup_matrix_result<f32, 8, 8>();
    for (var d = 0u; d < 64u; d += 8u) {
      let qa0 = subgroupMatrixLoad<subgroup_matrix_left<f32, 8, 8>>(&Qs, 0u * 64u + d, false, 64u);
      let qa1 = subgroupMatrixLoad<subgroup_matrix_left<f32, 8, 8>>(&Qs, 8u * 64u + d, false, 64u);
      let k0 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&KVs, 0u * 64u + d, true, 64u);
      let k1 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&KVs, 8u * 64u + d, true, 64u);
      let k2 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&KVs, 16u * 64u + d, true, 64u);
      let k3 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&KVs, 24u * 64u + d, true, 64u);
      s00 = subgroupMatrixMultiplyAccumulate(qa0, k0, s00);
      s01 = subgroupMatrixMultiplyAccumulate(qa0, k1, s01);
      s02 = subgroupMatrixMultiplyAccumulate(qa0, k2, s02);
      s03 = subgroupMatrixMultiplyAccumulate(qa0, k3, s03);
      s10 = subgroupMatrixMultiplyAccumulate(qa1, k0, s10);
      s11 = subgroupMatrixMultiplyAccumulate(qa1, k1, s11);
      s12 = subgroupMatrixMultiplyAccumulate(qa1, k2, s12);
      s13 = subgroupMatrixMultiplyAccumulate(qa1, k3, s13);
    }
    subgroupMatrixStore(&Ss, 0u * 32u + 0u,  s00, false, 32u);
    subgroupMatrixStore(&Ss, 0u * 32u + 8u,  s01, false, 32u);
    subgroupMatrixStore(&Ss, 0u * 32u + 16u, s02, false, 32u);
    subgroupMatrixStore(&Ss, 0u * 32u + 24u, s03, false, 32u);
    subgroupMatrixStore(&Ss, 8u * 32u + 0u,  s10, false, 32u);
    subgroupMatrixStore(&Ss, 8u * 32u + 8u,  s11, false, 32u);
    subgroupMatrixStore(&Ss, 8u * 32u + 16u, s12, false, 32u);
    subgroupMatrixStore(&Ss, 8u * 32u + 24u, s13, false, 32u);
    workgroupBarrier();

    if (tid < 16u) {
      let base = tid * 32u;
      var mBlk: f32 = -1e30;
      for (var j = 0u; j < 32u; j += 1u) { mBlk = max(mBlk, Ss[base + j]); }
      let mOld = rowM[tid];
      let mNew = max(mOld, mBlk);
      let alpha = exp(mOld - mNew);
      rowAlpha[tid] = alpha;
      rowM[tid] = mNew;
      var lBlk: f32 = 0.0;
      for (var j = 0u; j < 32u; j += 1u) {
        let pv = exp(Ss[base + j] - mNew);
        Ss[base + j] = pv;
        lBlk += pv;
      }
      rowL[tid] = rowL[tid] * alpha + lBlk;
    }
    for (var i = 0u; i < 16u; i += 1u) {
      let vv = V[gBase + i];
      let o = sBase + i * 4u;
      KVs[o] = vv.x; KVs[o + 1u] = vv.y; KVs[o + 2u] = vv.z; KVs[o + 3u] = vv.w;
    }
    workgroupBarrier();

    let alp = rowAlpha[qRow];
    let oOff = qRow * 64u + qHalf * 4u;
    for (var i = 0u; i < 32u; i += 1u) { Os[oOff + i] *= alp; }
    workgroupBarrier();

    for (var colHalf = 0u; colHalf < 64u; colHalf += 32u) {
      var o00 = subgroupMatrixLoad<subgroup_matrix_result<f32, 8, 8>>(&Os, 0u * 64u + colHalf + 0u,  false, 64u);
      var o01 = subgroupMatrixLoad<subgroup_matrix_result<f32, 8, 8>>(&Os, 0u * 64u + colHalf + 8u,  false, 64u);
      var o02 = subgroupMatrixLoad<subgroup_matrix_result<f32, 8, 8>>(&Os, 0u * 64u + colHalf + 16u, false, 64u);
      var o03 = subgroupMatrixLoad<subgroup_matrix_result<f32, 8, 8>>(&Os, 0u * 64u + colHalf + 24u, false, 64u);
      var o10 = subgroupMatrixLoad<subgroup_matrix_result<f32, 8, 8>>(&Os, 8u * 64u + colHalf + 0u,  false, 64u);
      var o11 = subgroupMatrixLoad<subgroup_matrix_result<f32, 8, 8>>(&Os, 8u * 64u + colHalf + 8u,  false, 64u);
      var o12 = subgroupMatrixLoad<subgroup_matrix_result<f32, 8, 8>>(&Os, 8u * 64u + colHalf + 16u, false, 64u);
      var o13 = subgroupMatrixLoad<subgroup_matrix_result<f32, 8, 8>>(&Os, 8u * 64u + colHalf + 24u, false, 64u);
      for (var k = 0u; k < 32u; k += 8u) {
        let p0 = subgroupMatrixLoad<subgroup_matrix_left<f32, 8, 8>>(&Ss, 0u * 32u + k, false, 32u);
        let p1 = subgroupMatrixLoad<subgroup_matrix_left<f32, 8, 8>>(&Ss, 8u * 32u + k, false, 32u);
        let v0 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&KVs, k * 64u + colHalf + 0u,  false, 64u);
        let v1 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&KVs, k * 64u + colHalf + 8u,  false, 64u);
        let v2 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&KVs, k * 64u + colHalf + 16u, false, 64u);
        let v3 = subgroupMatrixLoad<subgroup_matrix_right<f32, 8, 8>>(&KVs, k * 64u + colHalf + 24u, false, 64u);
        o00 = subgroupMatrixMultiplyAccumulate(p0, v0, o00);
        o01 = subgroupMatrixMultiplyAccumulate(p0, v1, o01);
        o02 = subgroupMatrixMultiplyAccumulate(p0, v2, o02);
        o03 = subgroupMatrixMultiplyAccumulate(p0, v3, o03);
        o10 = subgroupMatrixMultiplyAccumulate(p1, v0, o10);
        o11 = subgroupMatrixMultiplyAccumulate(p1, v1, o11);
        o12 = subgroupMatrixMultiplyAccumulate(p1, v2, o12);
        o13 = subgroupMatrixMultiplyAccumulate(p1, v3, o13);
      }
      subgroupMatrixStore(&Os, 0u * 64u + colHalf + 0u,  o00, false, 64u);
      subgroupMatrixStore(&Os, 0u * 64u + colHalf + 8u,  o01, false, 64u);
      subgroupMatrixStore(&Os, 0u * 64u + colHalf + 16u, o02, false, 64u);
      subgroupMatrixStore(&Os, 0u * 64u + colHalf + 24u, o03, false, 64u);
      subgroupMatrixStore(&Os, 8u * 64u + colHalf + 0u,  o10, false, 64u);
      subgroupMatrixStore(&Os, 8u * 64u + colHalf + 8u,  o11, false, 64u);
      subgroupMatrixStore(&Os, 8u * 64u + colHalf + 16u, o12, false, 64u);
      subgroupMatrixStore(&Os, 8u * 64u + colHalf + 24u, o13, false, 64u);
    }
    workgroupBarrier();
  }

  let invL = 1.0 / rowL[qRow];
  let outBase = (b * 2048u + qBlock + qRow) * 352u + head * 16u + qHalf;
  for (var i = 0u; i < 8u; i += 1u) {
    let o = qRow * 64u + (qHalf + i) * 4u;
    O[outBase + i] = vec4<f32>(Os[o], Os[o + 1u], Os[o + 2u], Os[o + 3u]) * invL;
  }
}
`;

export function adapterSupportsSgmF32(adapter) {
  if (!adapter) return false;
  if (!adapter.features.has('subgroups') || !adapter.features.has('chromium-experimental-subgroup-matrix'))
    return false;
  if ((adapter.limits?.maxComputeWorkgroupStorageSize ?? 16384) < 20480) return false;
  // SGM kernels hardcode @workgroup_size(32) for one 32-lane subgroup (guard Intel 8/16 and AMD Wave64).
  if (adapter.info?.subgroupMinSize !== 32 || adapter.info?.subgroupMaxSize !== 32) return false;
  const cfgs = adapter.info?.subgroupMatrixConfigs;
  if (!cfgs) return false;
  for (const c of cfgs) {
    if (c.componentType === 'f32' && c.resultComponentType === 'f32' && c.M === 8 && c.N === 8 && c.K === 8)
      return true;
  }
  return false;
}

export async function requestOptimalWebGpuDevice(adapter, forceCore = false, wantBatch = 4) {
  const wantSgm = !forceCore && adapterSupportsSgmF32(adapter);
  const clampedBatch = Math.max(1, Math.min(4, wantBatch));
  const requiredFeatures = [];
  if (adapter.features.has('shader-f16')) requiredFeatures.push('shader-f16');
  if (wantSgm) requiredFeatures.push('subgroups', 'chromium-experimental-subgroup-matrix');
  const requiredLimits = {};
  if (clampedBatch > 1) {
    // B=4 needs 192 MiB actMlp; B=1 needs only 48 MiB (well under the 128 MiB core default).
    const wantStorage = clampedBatch * LAYER_TOKENS * LAYER_MLP * 4;
    requiredLimits.maxStorageBufferBindingSize = Math.min(wantStorage, adapter.limits.maxStorageBufferBindingSize);
    requiredLimits.maxBufferSize = Math.min(wantStorage, adapter.limits.maxBufferSize);
  }
  if (wantSgm) {
    requiredLimits.maxComputeWorkgroupStorageSize = Math.min(
      32768,
      adapter.limits.maxComputeWorkgroupStorageSize,
    );
  }
  const device = await adapter.requestDevice({requiredFeatures, requiredLimits});
  const maxBatchSupported = Math.max(
    1,
    Math.min(clampedBatch, Math.floor(device.limits.maxStorageBufferBindingSize / (LAYER_TOKENS * LAYER_MLP * 4))),
  );
  return {device, useSgmF32: wantSgm, maxBatchSupported};
}

/**
 * Create a resident 40-layer Pure-WGSL ViT-g encoder on `device`.
 * `layerBits`: 4, 5, 6, 7, or a 40-element array of [qkvBits, oBits, fc1Bits, fc2Bits].
 */
export async function createWgslEncoder(device, {layerBits = 7, useSgmF32 = false, maxBatch = 1, layersPerChunk = 5} = {}) {
  const buffers = [];
  const mkBuf = (size, usage, data) => {
    const b = device.createBuffer({size, usage, mappedAtCreation: Boolean(data)});
    buffers.push(b);
    if (data) {
      new Uint8Array(b.getMappedRange()).set(
        data instanceof Uint8Array ? data : new Uint8Array(data.buffer, data.byteOffset, data.byteLength),
      );
      b.unmap();
    }
    return b;
  };
  const mkUni = (a, b, c, d) => mkBuf(16, GPUBufferUsage.UNIFORM, new Uint32Array([a, b, c, d]));

  const hasQ4 = layerBits === 4 || (Array.isArray(layerBits) && layerBits.flat().includes(4));
  const hasQ5 = layerBits === 5 || (Array.isArray(layerBits) && layerBits.flat().includes(5));
  const hasQ6 = layerBits === 6 || (Array.isArray(layerBits) && layerBits.flat().includes(6));
  const hasQ7 = layerBits === 7 || (Array.isArray(layerBits) && layerBits.flat().includes(7));

  const compilePipe = async (code, label) => {
    const mod = device.createShaderModule({code, label});
    const info = await mod.getCompilationInfo();
    const errs = info.messages.filter(m => m.type === 'error');
    if (errs.length) throw Error(`WGSL compile error (${label}): ${errs.map(e => `L${e.lineNum}: ${e.message}`).join('; ')}`);
    return device.createComputePipelineAsync({layout: 'auto', compute: {module: mod, entryPoint: 'main'}});
  };

  const [pLN, pRope, pAttn, pQ4, pQ5, pQ6, pQ7] = await Promise.all([
    compilePipe(WGSL_LAYERNORM, 'ln'),
    compilePipe(WGSL_ROPE_SPLIT, 'rope'),
    compilePipe(useSgmF32 ? WGSL_FLASH_ATTN_SGM_F32 : WGSL_FLASH_ATTN_CORE, useSgmF32 ? 'flash_sgm_f32' : 'flash_core'),
    hasQ4 ? compilePipe(useSgmF32 ? makeSgmF32GemmWgsl(4) : makePortableGemmWgsl(4), useSgmF32 ? 'sgm_q4' : 'core_q4') : null,
    hasQ5 ? compilePipe(useSgmF32 ? makeSgmF32GemmWgsl(5) : makePortableGemmWgsl(5), useSgmF32 ? 'sgm_q5' : 'core_q5') : null,
    hasQ6 ? compilePipe(useSgmF32 ? makeSgmF32GemmWgsl(6) : makePortableGemmWgsl(6), useSgmF32 ? 'sgm_q6' : 'core_q6') : null,
    hasQ7 ? compilePipe(useSgmF32 ? makeSgmF32GemmWgsl(7) : makePortableGemmWgsl(7), useSgmF32 ? 'sgm_q7' : 'core_q7') : null,
  ]);
  const gemmPipe = bits => (bits === 4 ? pQ4 : bits === 5 ? pQ5 : bits === 6 ? pQ6 : pQ7);
  const tileDiv = useSgmF32 ? 32 : 64;

  const rope = buildRopeTables();
  const S = GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST;
  const maxM = maxBatch * LAYER_TOKENS;
  const uniformsByB = new Map();
  let ropeCosBuf, ropeSinBuf, actX, actNorm, actQkv, actQ, actK, actV, actO, actMlp, bgRope, bgAttn;
  try {
    ropeCosBuf = mkBuf(rope.cos.byteLength, GPUBufferUsage.STORAGE, rope.cos);
    ropeSinBuf = mkBuf(rope.sin.byteLength, GPUBufferUsage.STORAGE, rope.sin);

    actX    = mkBuf(maxM * LAYER_DIM * 4, S);
    actNorm = mkBuf(maxM * LAYER_DIM * 4, S);
    actQkv  = mkBuf(maxM * 4224 * 4, S);
    actQ    = mkBuf(maxM * LAYER_DIM * 4, S);
    actK    = mkBuf(maxM * LAYER_DIM * 4, S);
    actV    = mkBuf(maxM * LAYER_DIM * 4, S);
    actO    = mkBuf(maxM * LAYER_DIM * 4, S);
    actMlp  = mkBuf(maxM * LAYER_MLP * 4, S);

    for (let B = 1; B <= maxBatch; B++) {
      const M = B * LAYER_TOKENS;
      uniformsByB.set(B, {
        ln:  mkUni(M, LAYER_DIM, 0, 0),
        qkv: mkUni(M, 4224, LAYER_DIM, 0),
        o:   mkUni(M, LAYER_DIM, LAYER_DIM, 2),
        fc1: mkUni(M, LAYER_MLP, LAYER_DIM, 1),
        fc2: mkUni(M, LAYER_DIM, LAYER_MLP, 2),
      });
    }

    bgRope = device.createBindGroup({
      layout: pRope.getBindGroupLayout(0),
      entries: [
        {binding: 0, resource: {buffer: actQkv}},
        {binding: 1, resource: {buffer: ropeCosBuf}},
        {binding: 2, resource: {buffer: ropeSinBuf}},
        {binding: 3, resource: {buffer: actQ}},
        {binding: 4, resource: {buffer: actK}},
        {binding: 5, resource: {buffer: actV}},
      ],
    });
    bgAttn = device.createBindGroup({
      layout: pAttn.getBindGroupLayout(0),
      entries: [
        {binding: 0, resource: {buffer: actQ}},
        {binding: 1, resource: {buffer: actK}},
        {binding: 2, resource: {buffer: actV}},
        {binding: 3, resource: {buffer: actO}},
      ],
    });
  } catch (err) {
    for (const b of buffers.splice(0)) b.destroy();
    throw err;
  }

  const layers = [];

  function bitsForLayer(idx) {
    const spec = Array.isArray(layerBits) ? layerBits[idx] : layerBits;
    return Array.isArray(spec) ? spec : [spec, spec, spec, spec];
  }

  function uploadLayer(idx, bytes) {
    const bits4 = bitsForLayer(idx);
    const expected = layerPackedBytes(bits4);
    if (bytes.byteLength !== expected)
      throw Error(`Layer ${idx} byte mismatch: got ${bytes.byteLength}, expected ${expected}`);

    let off = 0;
    const take = len => {
      const slice = bytes.subarray(off, off + len);
      off += len;
      return mkBuf(len, GPUBufferUsage.STORAGE, slice);
    };
    const n1w = take(1408 * 4), n1b = take(1408 * 4);
    const qkvB = take(4224 * 4), ob = take(1408 * 4);
    const n2w = take(1408 * 4), n2b = take(1408 * 4);
    const fc1b = take(6144 * 4), fc2b = take(1408 * 4);
    const wQkv = take(matrixPackedBytes(1408, 4224, bits4[0]));
    const wO   = take(matrixPackedBytes(1408, 1408, bits4[1]));
    const wFc1 = take(matrixPackedBytes(1408, 6144, bits4[2]));
    const wFc2 = take(matrixPackedBytes(6144, 1408, bits4[3]));

    const bgsByB = new Map();
    for (let B = 1; B <= maxBatch; B++) {
      const u = uniformsByB.get(B);
      const mkLN = (g, b) => device.createBindGroup({
        layout: pLN.getBindGroupLayout(0),
        entries: [
          {binding: 0, resource: {buffer: u.ln}},
          {binding: 1, resource: {buffer: actX}},
          {binding: 2, resource: {buffer: g}},
          {binding: 3, resource: {buffer: b}},
          {binding: 4, resource: {buffer: actNorm}},
        ],
      });
      const mkG = (bits, uni, A, W, bi, C) => device.createBindGroup({
        layout: gemmPipe(bits).getBindGroupLayout(0),
        entries: [
          {binding: 0, resource: {buffer: uni}},
          {binding: 1, resource: {buffer: A}},
          {binding: 2, resource: {buffer: W}},
          {binding: 3, resource: {buffer: bi}},
          {binding: 4, resource: {buffer: C}},
        ],
      });
      bgsByB.set(B, {
        ln1: mkLN(n1w, n1b),
        ln2: mkLN(n2w, n2b),
        qkv: mkG(bits4[0], u.qkv, actNorm, wQkv, qkvB, actQkv),
        o:   mkG(bits4[1], u.o,   actO,    wO,   ob,   actX),
        fc1: mkG(bits4[2], u.fc1, actNorm, wFc1, fc1b, actMlp),
        fc2: mkG(bits4[3], u.fc2, actMlp,  wFc2, fc2b, actX),
      });
    }
    layers[idx] = {bits4, bgsByB};
  }

  /**
   * Run all 40 transformer blocks in-place on `actX` for `B` batched clips (1..maxBatch).
   * Submits in chunks of `layersPerChunk` layers with GPU yield so 3D rendering stays fluid.
   */
  async function runInPlace(B = 1, {onProgress, shouldContinue} = {}) {
    if (B < 1 || B > maxBatch) throw Error(`Invalid batch size ${B} (max ${maxBatch})`);
    if (layers.length !== LAYER_COUNT) throw Error(`Expected ${LAYER_COUNT} uploaded layers, have ${layers.length}`);
    const M = B * LAYER_TOKENS;
    const wgM = M / tileDiv;
    const wgQkvN = 4224 / tileDiv;
    const wgON   = 1408 / tileDiv;
    const wgFc1N = 6144 / tileDiv;
    const attnWgX = useSgmF32 ? 128 : 64;

    for (let start = 0; start < LAYER_COUNT; start += layersPerChunk) {
      if (shouldContinue && !shouldContinue()) return false;
      const end = Math.min(start + layersPerChunk, LAYER_COUNT);
      const enc = device.createCommandEncoder();
      const pass = enc.beginComputePass();
      for (let l = start; l < end; l++) {
        const {bits4, bgsByB} = layers[l];
        const bg = bgsByB.get(B);

        pass.setPipeline(pLN);
        pass.setBindGroup(0, bg.ln1);
        pass.dispatchWorkgroups(M);

        pass.setPipeline(gemmPipe(bits4[0]));
        pass.setBindGroup(0, bg.qkv);
        pass.dispatchWorkgroups(wgQkvN, wgM);

        pass.setPipeline(pRope);
        pass.setBindGroup(0, bgRope);
        pass.dispatchWorkgroups(LAYER_TOKENS, LAYER_HEADS, B);

        pass.setPipeline(pAttn);
        pass.setBindGroup(0, bgAttn);
        pass.dispatchWorkgroups(attnWgX, LAYER_HEADS, B);

        pass.setPipeline(gemmPipe(bits4[1]));
        pass.setBindGroup(0, bg.o);
        pass.dispatchWorkgroups(wgON, wgM);

        pass.setPipeline(pLN);
        pass.setBindGroup(0, bg.ln2);
        pass.dispatchWorkgroups(M);

        pass.setPipeline(gemmPipe(bits4[2]));
        pass.setBindGroup(0, bg.fc1);
        pass.dispatchWorkgroups(wgFc1N, wgM);

        pass.setPipeline(gemmPipe(bits4[3]));
        pass.setBindGroup(0, bg.fc2);
        pass.dispatchWorkgroups(wgON, wgM);
      }
      pass.end();
      device.queue.submit([enc.finish()]);
      if (layersPerChunk < LAYER_COUNT && end < LAYER_COUNT) {
        await device.queue.onSubmittedWorkDone();
        if (onProgress) onProgress(end);
      }
    }
    await device.queue.onSubmittedWorkDone();
    if (onProgress) onProgress(LAYER_COUNT);
    return true;
  }

  return {
    backend: useSgmF32 ? 'wgsl-sgm-f32' : 'wgsl-core-f32',
    actX,
    uploadLayer,
    runInPlace,
    destroy() {
      for (const b of buffers.splice(0)) b.destroy();
    },
  };
}

/**
 * Prepare a resident Pure-WGSL BADAS predictor using the worker's verified `read(name)` fetcher.
 * Automatically selects hardware 8x8x8 FP32 subgroup_matrix kernels when supported and falls
 * back cleanly to portable WebGPU 1.0 FP32 kernels otherwise.
 */
export async function prepareWgslPredictor(
  ort,
  adapter,
  manifest,
  read,
  report = () => {},
  {maxBatch = 4} = {},
) {
  const {bits} = checkWgslManifest(manifest);
  // Pre-seed useSgmF32 before requestOptimalWebGpuDevice so a subgroup_matrix
  // requestDevice() rejection still falls back to portable core WebGPU 1.0.
  let device, useSgmF32 = adapterSupportsSgmF32(adapter), maxBatchSupported, encoder;
  try {
    ({device, useSgmF32, maxBatchSupported} = await requestOptimalWebGpuDevice(adapter, false, maxBatch));
    encoder = await createWgslEncoder(device, {
      layerBits: bits,
      useSgmF32,
      maxBatch: maxBatchSupported,
      layersPerChunk: 5,
    });
  } catch (err) {
    encoder?.destroy();
    device?.destroy();
    if (!useSgmF32) throw err;
    // Retry on portable core WebGPU 1.0 if subgroup_matrix device/pipeline setup fails.
    device = encoder = undefined;
    try {
      ({device, useSgmF32, maxBatchSupported} = await requestOptimalWebGpuDevice(adapter, true, maxBatch));
      encoder = await createWgslEncoder(device, {
        layerBits: bits,
        useSgmF32: false,
        maxBatch: maxBatchSupported,
        layersPerChunk: 5,
      });
    } catch (fallbackErr) {
      encoder?.destroy();
      device?.destroy();
      throw fallbackErr;
    }
  }

  let lostError = null;
  device.lost.then(
    info => { lostError = Error('BADAS WGSL GPU device lost: ' + info.message); },
    err => { lostError = err instanceof Error ? err : Error('BADAS WGSL GPU device lost: ' + String(err)); },
  );
  const uncaptured = [];
  const onUncapturedError = e => {
    uncaptured.push(e.error?.message ?? String(e.error));
  };
  device.addEventListener('uncapturederror', onUncapturedError);

  let stemSession, headsSession, readbackBuf;
  async function close() {
    device.removeEventListener('uncapturederror', onUncapturedError);
    readbackBuf?.destroy();
    encoder?.destroy();
    await Promise.allSettled([stemSession?.release(), headsSession?.release()]);
    device.destroy();
  }

  try {
    const stemBytes = await read('stem.onnx');
    report('session-create', 'stem.onnx');
    stemSession = await ort.InferenceSession.create(stemBytes, {
      executionProviders: ['webgpu'], graphOptimizationLevel: 'all',
    });
    const headsBytes = await read('heads.onnx');
    report('session-create', 'heads.onnx');
    headsSession = await ort.InferenceSession.create(headsBytes, {
      executionProviders: ['webgpu'], graphOptimizationLevel: 'all',
    });

    // Stream and upload layers in pairs (bounded <= 48 MiB CPU RAM during load).
    for (let i = 0; i < LAYER_COUNT; i += 2) {
      const pair = await Promise.allSettled([read('layer-' + i), read('layer-' + (i + 1))]);
      if (lostError) throw lostError;
      device.pushErrorScope('out-of-memory');
      device.pushErrorScope('validation');
      let valErr, oomErr;
      try {
        for (const [j, res] of pair.entries()) {
          if (res.status === 'rejected') throw res.reason;
          encoder.uploadLayer(i + j, res.value);
        }
      } finally {
        [valErr, oomErr] = await Promise.all([device.popErrorScope(), device.popErrorScope()]);
      }
      if (valErr || oomErr) throw Error('BADAS WGSL GPU allocation failed: ' + (valErr ?? oomErr).message);
    }
    await device.queue.onSubmittedWorkDone();
    if (uncaptured.length) throw Error('BADAS WGSL GPU error: ' + uncaptured.shift());

    const clipTokBytes = LAYER_TOKENS * LAYER_DIM * 4;
    const stride = LAYER_TOKENS * LAYER_DIM;
    readbackBuf = device.createBuffer({
      size: maxBatchSupported * clipTokBytes,
      usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
    });

    async function runBatch(jobs, {normalize, clipBlake3, decodeHeads, blake3, onStage = () => {}}) {
      if (lostError) throw lostError;
      const results = new Array(jobs.length);
      let cursor = 0;
      while (cursor < jobs.length) {
        const chunk = [];
        while (cursor < jobs.length && chunk.length < maxBatchSupported) {
          const idx = cursor++;
          if (jobs[idx].current()) chunk.push({idx, job: jobs[idx]});
        }
        if (!chunk.length) break;
        const B = chunk.length;

        for (let k = 0; k < B; k++) {
          const {job} = chunk[k];
          if (!job.current()) continue;
          onStage('run', 'stem.onnx', job.camera?.id);
          const rgb = new ort.Tensor('float32', normalize(job.frames), [1, 3, 16, 256, 256]);
          let out;
          try {
            out = await stemSession.run({rgb});
            const tok = out.tokens ?? Object.values(out)[0];
            onStage('readback', 'stem.onnx', job.camera?.id);
            const data = await tok.getData();
            device.queue.writeBuffer(encoder.actX, k * clipTokBytes, data.buffer, data.byteOffset, clipTokBytes);
          } finally {
            rgb.dispose();
            if (out) for (const t of Object.values(out)) t.dispose();
          }
        }

        if (!chunk.some(({job}) => job.current())) continue;

        const completed = await encoder.runInPlace(B, {
          shouldContinue: () => chunk.some(({job}) => job.current()),
          onProgress(doneLayers) {
            onStage('run', `layer-${Math.min(doneLayers, LAYER_COUNT) - 1}`);
          },
        });
        if (lostError) throw lostError;
        if (uncaptured.length) throw Error('BADAS WGSL GPU error: ' + uncaptured.shift());
        if (!completed || !chunk.some(({job}) => job.current())) continue;

        const cp = device.createCommandEncoder();
        cp.copyBufferToBuffer(encoder.actX, 0, readbackBuf, 0, B * clipTokBytes);
        device.queue.submit([cp.finish()]);
        await readbackBuf.mapAsync(GPUMapMode.READ, 0, B * clipTokBytes);
        let encOut;
        try {
          encOut = new Float32Array(readbackBuf.getMappedRange(0, B * clipTokBytes).slice(0));
        } finally {
          readbackBuf.unmap();
        }

        for (let k = 0; k < B; k++) {
          const {idx, job} = chunk[k];
          if (!job.current()) continue;
          onStage('run', 'heads.onnx', job.camera?.id);
          const tokT = new ort.Tensor('float32', encOut.subarray(k * stride, (k + 1) * stride), [1, LAYER_TOKENS, LAYER_DIM]);
          const spdT = new ort.Tensor('float32', Float32Array.of(job.speed), [1]);
          let outs;
          try {
            outs = await headsSession.run({tokens: tokT, sensor_speed: spdT});
            const heads = {};
            for (const [key, t] of Object.entries(outs)) {
              onStage('readback', 'heads.onnx', job.camera?.id);
              heads[key] = (await t.getData()).slice();
            }
            if (job.current()) {
              results[idx] = {
                clipHash: clipBlake3(job.frames, blake3),
                ...decodeHeads(heads, job.speed, job.previous),
              };
            }
          } finally {
            tokT.dispose();
            spdT.dispose();
            if (outs) for (const t of Object.values(outs)) t.dispose();
          }
        }
      }
      return results;
    }

    return {
      close,
      precision: manifest.precision,
      backend: encoder.backend,
      maxBatch: maxBatchSupported,
      runBatch,
    };
  } catch (error) {
    await close();
    throw error;
  }
}
