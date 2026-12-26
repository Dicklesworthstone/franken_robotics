/** Repack the pinned BADAS export, one verified encoder layer at a time.
 * The stem and heads remain byte-for-byte copies of the released graphs.
 * The 40 encoder blocks share a graph. Only their parameters differ.
 */
import {createHash} from 'node:crypto';
import {readFile, mkdir, writeFile} from 'node:fs/promises';
import {createRequire} from 'node:module';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {parseArgs} from 'node:util';
import {manifestSha256 as sourceDigest, packageIndex} from './package_browser_checkpoint.mjs';

const partLimit = 24 * 1024 ** 2;
const sha = bytes => createHash('sha256').update(bytes).digest('hex');

/** Each block begins with its little-endian FP32 scale. Pack the offset
 * integers low bit first. A group always ends on a word boundary. */
export function packMatrix(values, bits, block = 64) {
  if (![4, 6, 7, 8].includes(bits) || ![64, 128].includes(block) || !values.length || values.length % block)
    throw Error('Invalid BADAS matrix or quantization width');
  const center = 1 << (bits - 1);
  const bytes = Buffer.allocUnsafe(values.length * bits / 8 + 4 * (values.length / block));
  let dest = 0;
  for (let offset = 0; offset < values.length; offset += block) {
    let peak = 0;
    for (let i = offset; i < offset + block; i++) peak = Math.max(peak, Math.abs(values[i]));
    if (!Number.isFinite(peak)) throw Error('Nonfinite encoder weight');
    const scale = Math.fround(peak / (center - 1));
    bytes.writeFloatLE(scale, dest);
    dest += 4;
    let word = 0, used = 0;
    for (let i = offset; i < offset + block; i++) {
      const q = scale ? Math.round(values[i] / scale) : 0;
      word |= (q + center) << used;
      used += bits;
      if (used >= 8) {
        bytes[dest++] = word & 255;
        word >>>= 8;
        used -= 8;
      }
    }
  }
  return bytes;
}

// All three rotary sections act on consecutive pairs within each
// attention head. Concatenate the original factors once and swap each
// pair with a single gather. The last four channels pass through.
function compactRotary(graph) {
  const producer = new Map(graph.node.flatMap(node => node.output.map(name => [name, node])));
  const outputs = graph.node.filter(n => n.opType === 'Concat' && n.input.length === 4);
  if (outputs.length !== 2) throw Error('Unexpected BADAS rotary encoding');
  function constant(name, values, dims, dataType) {
    return {name, opType: 'Constant', output: [name], attribute: [{name: 'value', type: 4,
      t: {dataType, dims, rawData: new Uint8Array(values.buffer)}}]};
  }
  const tail = (name, value) => constant(name, new Float32Array(2048 * 4).fill(value), [1, 1, 2048, 4], 1);
  // For channels 60–63 use x * 1 + x * 0, including the sign of zero.
  const indices = Int32Array.from({length: 64}, (_, i) => i < 60 ? i ^ 1 : i);
  const signs = Float32Array.from({length: 64}, (_, i) => i >= 60 || i % 2 ? 1 : -1);
  const shared = [constant('pair', indices, [64], 6), constant('sign', signs, [64], 1), tail('no_cos', 1), tail('no_sin', 0)];
  graph.node = [...shared, ...graph.node.flatMap(node => {
    if (!outputs.includes(node)) return [node];
    const suffix = node.name + '/rotary_', x = producer.get(node.input[3]).input[0];
    const cos = [], sin = [];
    for (const input of node.input.slice(0, 3)) {
      const sum = producer.get(input);
      const [a, b] = sum.input.map(key => producer.get(key));
      if (sum.opType !== 'Add' || a.opType !== 'Mul' || b.opType !== 'Mul' ||
          producer.get(a.input[0]).input[0] !== x) throw Error('Unexpected rotary factor');
      cos.push(a.input[1]);
      sin.push(b.input[1]);
    }
    function op(name, opType, input, axis = false, output = suffix + name) {
      return {name: suffix + name, opType, input, output: [output],
        attribute: axis ? [{name: 'axis', type: 2, i: -1}] : []};
    }
    return [
      op('cos', 'Concat', [...cos, 'no_cos'], true), op('sin', 'Concat', [...sin, 'no_sin'], true),
      op('factor', 'Mul', [suffix + 'sin', 'sign']), op('swap', 'Gather', [x, 'pair'], true),
      op('a', 'Mul', [x, suffix + 'cos']), op('b', 'Mul', [suffix + 'swap', suffix + 'factor']),
      op('sum', 'Add', [suffix + 'a', suffix + 'b'], false, node.output[0]),
    ];
  })];
  // Remove just the now-unreferenced Slice, Reshape and pairwise rotation
  // chains, walking the topological order backwards from the outputs.
  const live = new Set(graph.output.map(o => o.name));
  graph.node = graph.node.reverse().filter(n => {
    if (!n.output.some(key => live.has(key))) return false;
    for (const key of n.input ?? []) live.add(key);
    return true;
  }).reverse();
}

// Attention normalizes over the 2,048 keys of a single head. Partition
// only the independent head axis. This keeps each score tensor at most
// 64 MiB, so the pinned WebGPU backend can pool it across all 40 layers.
function splitAttention(graph) {
  const chunks = [4, 4, 4, 4, 3, 3];
  const index = graph.node.findIndex(n => n.name === '/layer/attention/MatMul');
  const [score, softmax, mix] = graph.node.slice(index, index + 3);
  if (score?.opType !== 'MatMul' || softmax?.opType !== 'Softmax' || mix?.opType !== 'MatMul' ||
      Number(softmax.attribute.find(a => a.name === 'axis')?.i) !== -1 ||
      score.output[0] !== softmax.input[0] || softmax.output[0] !== mix.input[0])
    throw Error('Unexpected attention subgraph');
  const axis = {name: 'axis', type: 2, i: 1};
  const sizes = {name: 'chunks', opType: 'Constant', output: ['chunks'], attribute: [
    {name: 'value', type: 4, t: {dataType: 7, dims: [chunks.length], int64Data: chunks}},
  ]};
  const split = [score.input[0], score.input[1], mix.input[1]].map((input, i) => ({
    name: 'parts' + i, opType: 'Split', input: [input, 'chunks'],
    output: chunks.map((_, j) => 'part' + i + '_' + j), attribute: [axis],
  }));
  const nodes = [sizes, ...split], result = [];
  for (const i of chunks.keys()) {
    const suffix = '_' + i + '_split', output = 'weighted' + i;
    nodes.push(
      {...score, name: score.name + suffix, input: [split[0].output[i], split[1].output[i]], output: ['probs' + i]},
      {...softmax, name: softmax.name + suffix, input: ['probs' + i], output: ['soft' + i]},
      {...mix, name: mix.name + suffix, input: ['soft' + i, split[2].output[i]], output: [output]},
    );
    result.push(output);
  }
  nodes.push({name: 'joinHeads', opType: 'Concat', input: result, output: mix.output, attribute: [axis]});
  graph.node.splice(index, 3, ...nodes);
}

// Preserve normalization, rotary encoding, residuals and softmax in FP32.
// Only the six dense products can use half precision on shader-f16 devices.
function encoderTemplate(onnx, model, layout, half) {
  const graph = model.graph;
  compactRotary(graph);
  splitAttention(graph);
  const matrices = new Set();
  for (const {name, dims} of layout) {
    const matrix = dims.length === 2;
    if (matrix) matrices.add(name);
    graph.input.push({name, type: {tensorType: {
      elemType: half && matrix ? 10 : 1,
      shape: {dim: dims.map(dimValue => ({dimValue}))},
    }}});
  }
  graph.initializer = [];
  if (half) {
    const cast = (from, to, type) => ({
      name: to + '/cast', opType: 'Cast', input: [from], output: [to],
      attribute: [{name: 'to', type: 2, i: type}],
    });
    graph.node = graph.node.flatMap(node => {
      if (node.opType !== 'MatMul' || !matrices.has(node.input[1])) return [node];
      const input = node.name + '/in16', output = node.name + '/out16';
      return [cast(node.input[0], input, 10), {...node, input: [input, node.input[1]], output: [output]},
        cast(output, node.output[0], 1)];
    });
  }
  return onnx.ModelProto.encode(model).finish();
}

async function checkedGraph(dir, graph, name) {
  const bytes = Buffer.allocUnsafe(graph.bytes);
  let offset = 0;
  for (const part of graph.parts) {
    const data = await readFile(join(dir, part.url));
    if (data.length !== part.bytes) throw Error('Incomplete BADAS part ' + part.url);
    offset += data.copy(bytes, offset);
  }
  if (offset !== graph.bytes || sha(bytes) !== graph.sha256) throw Error('Bad source graph ' + name);
  return bytes;
}

const f32Tmp = new Float32Array(1);
const u32Tmp = new Uint32Array(f32Tmp.buffer);

export function f32ToF16(val) {
  f32Tmp[0] = val;
  const x = u32Tmp[0];
  const sign = (x >>> 16) & 0x8000;
  const exp = (x >>> 23) & 0xff;
  const frac = x & 0x7fffff;
  if (exp === 0xff) return sign | 0x7c00 | (frac ? 1 : 0);
  const newExp = exp - 127 + 15;
  if (newExp >= 31) return sign | 0x7bff;
  if (newExp <= 0) {
    if (newExp < -10) return sign;
    const m = (frac | 0x800000) >>> (13 - newExp);
    return sign | ((m + 1) >>> 1);
  }
  const bits = (newExp << 10) + ((frac + 0x1000) >>> 13);
  return sign | Math.min(bits, 0x7bff);
}

export function f16ToF32(h) {
  const sign = (h & 0x8000) << 16;
  let exp = (h >>> 10) & 0x1f;
  let frac = h & 0x3ff;
  let out;
  if (exp === 0) {
    if (frac === 0) out = sign;
    else {
      exp = 1;
      while ((frac & 0x400) === 0) { frac <<= 1; exp--; }
      frac &= 0x3ff;
      out = sign | ((exp + 112) << 23) | (frac << 13);
    }
  } else if (exp === 31) {
    out = sign | 0x7f800000 | (frac << 13);
  } else {
    out = sign | ((exp + 112) << 23) | (frac << 13);
  }
  u32Tmp[0] = out >>> 0;
  return f32Tmp[0];
}

/** Pack row-major FP32 weight matrix W[K, N] into K-axis grouped asymmetric Q4A64
 * (group=64, FP16 min+scale, transposed [N, K/64], 9 u32/64 wt). */
export function packMatrixQ4A64(W_kn, K, N) {
  if (!K || !N || K % 64 !== 0 || W_kn.length !== K * N) throw Error('Invalid Q4A64 matrix shape');
  const G = K / 64;
  const out = new Uint32Array(N * G * 9);
  const q = new Uint32Array(64);
  for (let n = 0; n < N; n++) {
    for (let g = 0; g < G; g++) {
      const kBase = g * 64;
      let mn0 = Infinity, mx0 = -Infinity;
      for (let i = 0; i < 64; i++) {
        const v = W_kn[(kBase + i) * N + n];
        if (!Number.isFinite(v)) throw Error('Nonfinite encoder weight');
        if (v < mn0) mn0 = v;
        if (v > mx0) mx0 = v;
      }
      const mnH = f32ToF16(mn0);
      const mn = f16ToF32(mnH);
      const scH = f32ToF16(Math.max(0, (mx0 - mn) / 15));
      const sc = f16ToF32(scH);
      const invSc = sc > 1e-12 ? 1 / sc : 0;
      for (let i = 0; i < 64; i++) {
        const v = W_kn[(kBase + i) * N + n];
        let qi = invSc ? Math.round((v - mn) * invSc) : 0;
        if (qi < 0) qi = 0; else if (qi > 15) qi = 15;
        q[i] = qi;
      }
      const dst = (n * G + g) * 9;
      out[dst] = (mnH | (scH << 16)) >>> 0;
      for (let w = 0; w < 8; w++) {
        const b = w * 8;
        out[dst + 1 + w] = (
          q[b] | (q[b + 1] << 4) | (q[b + 2] << 8) | (q[b + 3] << 12) |
          (q[b + 4] << 16) | (q[b + 5] << 20) | (q[b + 6] << 24) | (q[b + 7] << 28)
        ) >>> 0;
      }
    }
  }
  return Buffer.from(out.buffer, out.byteOffset, out.byteLength);
}

/** Pack row-major FP32 weight matrix W[K, N] into K-axis grouped asymmetric Q5A64
 * (group=64, FP16 min+scale, transposed [N, K/64], 11 u32/64 wt). */
export function packMatrixQ5A64(W_kn, K, N) {
  if (!K || !N || K % 64 !== 0 || W_kn.length !== K * N) throw Error('Invalid Q5A64 matrix shape');
  const G = K / 64;
  const out = new Uint32Array(N * G * 11);
  const q = new Uint32Array(64);
  for (let n = 0; n < N; n++) {
    for (let g = 0; g < G; g++) {
      const kBase = g * 64;
      let mn0 = Infinity, mx0 = -Infinity;
      for (let i = 0; i < 64; i++) {
        const v = W_kn[(kBase + i) * N + n];
        if (!Number.isFinite(v)) throw Error('Nonfinite encoder weight');
        if (v < mn0) mn0 = v;
        if (v > mx0) mx0 = v;
      }
      const mnH = f32ToF16(mn0);
      const mn = f16ToF32(mnH);
      const scH = f32ToF16(Math.max(0, (mx0 - mn) / 31));
      const sc = f16ToF32(scH);
      const invSc = sc > 1e-12 ? 1 / sc : 0;
      for (let i = 0; i < 64; i++) {
        const v = W_kn[(kBase + i) * N + n];
        let qi = invSc ? Math.round((v - mn) * invSc) : 0;
        if (qi < 0) qi = 0; else if (qi > 31) qi = 31;
        q[i] = qi;
      }
      const dst = (n * G + g) * 11;
      out[dst] = (mnH | (scH << 16)) >>> 0;
      for (let half = 0; half < 2; half++) {
        const b = half * 32;
        const d = dst + 1 + half * 5;
        out[d + 0] = (q[b + 0] | (q[b + 1] << 5) | (q[b + 2] << 10) | (q[b + 3] << 15) | (q[b + 4] << 20) | (q[b + 5] << 25) | ((q[b + 6] & 3) << 30)) >>> 0;
        out[d + 1] = ((q[b + 6] >>> 2) | (q[b + 7] << 3) | (q[b + 8] << 8) | (q[b + 9] << 13) | (q[b + 10] << 18) | (q[b + 11] << 23) | ((q[b + 12] & 15) << 28)) >>> 0;
        out[d + 2] = ((q[b + 12] >>> 4) | (q[b + 13] << 1) | (q[b + 14] << 6) | (q[b + 15] << 11) | (q[b + 16] << 16) | (q[b + 17] << 21) | (q[b + 18] << 26) | ((q[b + 19] & 1) << 31)) >>> 0;
        out[d + 3] = ((q[b + 19] >>> 1) | (q[b + 20] << 4) | (q[b + 21] << 9) | (q[b + 22] << 14) | (q[b + 23] << 19) | (q[b + 24] << 24) | ((q[b + 25] & 7) << 29)) >>> 0;
        out[d + 4] = ((q[b + 25] >>> 3) | (q[b + 26] << 2) | (q[b + 27] << 7) | (q[b + 28] << 12) | (q[b + 29] << 17) | (q[b + 30] << 22) | (q[b + 31] << 27)) >>> 0;
      }
    }
  }
  return Buffer.from(out.buffer, out.byteOffset, out.byteLength);
}

/** Pack row-major FP32 weight matrix W[K, N] into K-axis grouped asymmetric Q6A128
 * (group=128, FP16 min+scale, transposed [N, K/128], 25 u32/128 wt). */
export function packMatrixQ6A128(W_kn, K, N) {
  if (!K || !N || K % 128 !== 0 || W_kn.length !== K * N) throw Error('Invalid Q6A128 matrix shape');
  const G = K / 128;
  const out = new Uint32Array(N * G * 25);
  const q = new Uint32Array(128);
  for (let n = 0; n < N; n++) {
    for (let g = 0; g < G; g++) {
      const kBase = g * 128;
      let mn0 = Infinity, mx0 = -Infinity;
      for (let i = 0; i < 128; i++) {
        const v = W_kn[(kBase + i) * N + n];
        if (!Number.isFinite(v)) throw Error('Nonfinite encoder weight');
        if (v < mn0) mn0 = v;
        if (v > mx0) mx0 = v;
      }
      const mnH = f32ToF16(mn0);
      const mn = f16ToF32(mnH);
      const scH = f32ToF16(Math.max(0, (mx0 - mn) / 63));
      const sc = f16ToF32(scH);
      const invSc = sc > 1e-12 ? 1 / sc : 0;
      for (let i = 0; i < 128; i++) {
        const v = W_kn[(kBase + i) * N + n];
        let qi = invSc ? Math.round((v - mn) * invSc) : 0;
        if (qi < 0) qi = 0; else if (qi > 63) qi = 63;
        q[i] = qi;
      }
      const dst = (n * G + g) * 25;
      out[dst] = (mnH | (scH << 16)) >>> 0;
      for (let c = 0; c < 8; c++) {
        const b = c * 16;
        out[dst + 1 + c * 3] = (
          q[b] | (q[b + 1] << 6) | (q[b + 2] << 12) | (q[b + 3] << 18) | (q[b + 4] << 24) | ((q[b + 5] & 3) << 30)
        ) >>> 0;
        out[dst + 2 + c * 3] = (
          (q[b + 5] >>> 2) | (q[b + 6] << 4) | (q[b + 7] << 10) | (q[b + 8] << 16) | (q[b + 9] << 22) | ((q[b + 10] & 15) << 28)
        ) >>> 0;
        out[dst + 3 + c * 3] = (
          (q[b + 10] >>> 4) | (q[b + 11] << 2) | (q[b + 12] << 8) | (q[b + 13] << 14) | (q[b + 14] << 20) | (q[b + 15] << 26)
        ) >>> 0;
      }
    }
  }
  return Buffer.from(out.buffer, out.byteOffset, out.byteLength);
}

/** Pack row-major FP32 weight matrix W[K, N] into K-axis grouped asymmetric Q7A128
 * (group=128, FP16 min+scale, transposed [N, K/128], 29 u32/128 wt). */
export function packMatrixQ7A128(W_kn, K, N) {
  if (!K || !N || K % 128 !== 0 || W_kn.length !== K * N) throw Error('Invalid Q7A128 matrix shape');
  const G = K / 128;
  const out = new Uint32Array(N * G * 29);
  const q = new Uint32Array(128);
  for (let n = 0; n < N; n++) {
    for (let g = 0; g < G; g++) {
      const kBase = g * 128;
      let mn0 = Infinity, mx0 = -Infinity;
      for (let i = 0; i < 128; i++) {
        const v = W_kn[(kBase + i) * N + n];
        if (!Number.isFinite(v)) throw Error('Nonfinite encoder weight');
        if (v < mn0) mn0 = v;
        if (v > mx0) mx0 = v;
      }
      const mnH = f32ToF16(mn0);
      const mn = f16ToF32(mnH);
      const scH = f32ToF16(Math.max(0, (mx0 - mn) / 127));
      const sc = f16ToF32(scH);
      const invSc = sc > 1e-12 ? 1 / sc : 0;
      for (let i = 0; i < 128; i++) {
        const v = W_kn[(kBase + i) * N + n];
        let qi = invSc ? Math.round((v - mn) * invSc) : 0;
        if (qi < 0) qi = 0; else if (qi > 127) qi = 127;
        q[i] = qi;
      }
      const dst = (n * G + g) * 29;
      out[dst] = (mnH | (scH << 16)) >>> 0;
      for (let qtr = 0; qtr < 4; qtr++) {
        const b = qtr * 32;
        const d = dst + 1 + qtr * 7;
        out[d + 0] = (q[b + 0] | (q[b + 1] << 7) | (q[b + 2] << 14) | (q[b + 3] << 21) | ((q[b + 4] & 15) << 28)) >>> 0;
        out[d + 1] = ((q[b + 4] >>> 4) | (q[b + 5] << 3) | (q[b + 6] << 10) | (q[b + 7] << 17) | (q[b + 8] << 24) | ((q[b + 9] & 1) << 31)) >>> 0;
        out[d + 2] = ((q[b + 9] >>> 1) | (q[b + 10] << 6) | (q[b + 11] << 13) | (q[b + 12] << 20) | ((q[b + 13] & 31) << 27)) >>> 0;
        out[d + 3] = ((q[b + 13] >>> 5) | (q[b + 14] << 2) | (q[b + 15] << 9) | (q[b + 16] << 16) | (q[b + 17] << 23) | ((q[b + 18] & 3) << 30)) >>> 0;
        out[d + 4] = ((q[b + 18] >>> 2) | (q[b + 19] << 5) | (q[b + 20] << 12) | (q[b + 21] << 19) | ((q[b + 22] & 63) << 26)) >>> 0;
        out[d + 5] = ((q[b + 22] >>> 6) | (q[b + 23] << 1) | (q[b + 24] << 8) | (q[b + 25] << 15) | (q[b + 26] << 22) | ((q[b + 27] & 7) << 29)) >>> 0;
        out[d + 6] = ((q[b + 27] >>> 3) | (q[b + 28] << 4) | (q[b + 29] << 11) | (q[b + 30] << 18) | (q[b + 31] << 25)) >>> 0;
      }
    }
  }
  return Buffer.from(out.buffer, out.byteOffset, out.byteLength);
}

function quantizePerAxisU8(f32, dims, axis) {
  const outer = dims[0], inner = dims.slice(1).reduce((a, b) => a * b, 1);
  const numCh = axis === 0 ? outer : inner;
  const scales = new Float32Array(numCh);
  const zps = new Uint8Array(numCh);
  const q = new Uint8Array(f32.length);
  if (axis === 0) {
    for (let c = 0; c < outer; c++) {
      let mn = Infinity, mx = -Infinity;
      const base = c * inner;
      for (let i = 0; i < inner; i++) { const v = f32[base + i]; if (v < mn) mn = v; if (v > mx) mx = v; }
      const sc = mx > mn ? (mx - mn) / 255 : 1e-8;
      const zp = Math.max(0, Math.min(255, Math.round(-mn / sc)));
      scales[c] = sc;
      zps[c] = zp;
      for (let i = 0; i < inner; i++) {
        let vq = Math.round(f32[base + i] / sc) + zp;
        if (vq < 0) vq = 0; else if (vq > 255) vq = 255;
        q[base + i] = vq;
      }
    }
  } else {
    for (let n = 0; n < inner; n++) {
      let mn = Infinity, mx = -Infinity;
      for (let k = 0; k < outer; k++) { const v = f32[k * inner + n]; if (v < mn) mn = v; if (v > mx) mx = v; }
      const sc = mx > mn ? (mx - mn) / 255 : 1e-8;
      const zp = Math.max(0, Math.min(255, Math.round(-mn / sc)));
      scales[n] = sc;
      zps[n] = zp;
      for (let k = 0; k < outer; k++) {
        let vq = Math.round(f32[k * inner + n] / sc) + zp;
        if (vq < 0) vq = 0; else if (vq > 255) vq = 255;
        q[k * inner + n] = vq;
      }
    }
  }
  return {q, scales, zps};
}

/** Per-output-channel uint8 DequantizeLinear weight compression for stem.onnx and heads.onnx (FP32 compute). */
export function quantizeOnnxU8(onnx, bytes, minBytes = 16384) {
  const model = onnx.ModelProto.decode(bytes);
  const consumers = new Map();
  for (const n of model.graph.node) {
    for (const inp of n.input) {
      if (!consumers.has(inp)) consumers.set(inp, []);
      consumers.get(inp).push(n);
    }
  }
  const newInits = [], dqNodes = [];
  for (const init of model.graph.initializer) {
    const dims = init.dims.map(Number);
    const sz = init.rawData?.length || 0;
    const users = consumers.get(init.name) || [];
    const okOp = users.length === 1 && ['MatMul', 'Gemm', 'Conv'].includes(users[0].opType);
    if (init.dataType === 1 && sz >= minBytes && okOp && (dims.length === 2 || (dims.length === 5 && users[0].opType === 'Conv'))) {
      const aligned = init.rawData.byteOffset % 4 === 0 ? init.rawData : Uint8Array.from(init.rawData);
      const f32 = new Float32Array(aligned.buffer, aligned.byteOffset, aligned.byteLength / 4);
      const axis = users[0].opType === 'MatMul' ? 1 : 0;
      const {q, scales, zps} = quantizePerAxisU8(f32, dims, axis);
      const qName = init.name + '__q8', sName = init.name + '__sc', zName = init.name + '__zp';
      newInits.push(
        {name: qName, dims: init.dims, dataType: 2, rawData: q},
        {name: sName, dims: [scales.length], dataType: 1, rawData: new Uint8Array(scales.buffer)},
        {name: zName, dims: [zps.length], dataType: 2, rawData: zps},
      );
      dqNodes.push({
        name: init.name + '__dq', opType: 'DequantizeLinear',
        input: [qName, sName, zName], output: [init.name],
        attribute: [{name: 'axis', type: 2, i: axis}],
      });
    } else {
      newInits.push(init);
    }
  }
  model.graph.initializer = newInits;
  model.graph.node = [...dqNodes, ...model.graph.node];
  return Buffer.from(onnx.ModelProto.encode(model).finish());
}

/** Repack the pinned FP32 BADAS export into schema frob.badas.webgpu/3 for the Pure-WGSL encoder. */
export async function quantizeWgslCheckpoint(source, destination, {bits = 7, block, onLayer = () => {}, write} = {}) {
  const expectedBlock = bits >= 6 ? 128 : 64;
  if (![4, 5, 6, 7].includes(bits) || (block !== undefined && block !== expectedBlock))
    throw Error('Invalid WGSL quantization width or block size');
  const group = block ?? expectedBlock;
  const packMat = bits === 7 ? packMatrixQ7A128
    : bits === 6 ? packMatrixQ6A128
    : bits === 5 ? packMatrixQ5A64
    : packMatrixQ4A64;
  const original = await readFile(join(source, 'manifest.json'));
  if (sha(original) !== sourceDigest) throw Error('Expected the pinned FP32 BADAS manifest');
  const {graphs, model_id, checkpoint_sha256} = JSON.parse(original);
  const index = await packageIndex(), notices = new Map();
  for (const name of ['LICENSE', 'LICENSE-WEIGHTS', 'NOTICE']) {
    const data = await readFile(join(source, name));
    if (sha(data) !== index.get(name)) throw Error('Bad source notice ' + name);
    notices.set(name, data);
  }
  const {onnx} = createRequire(new URL('../../web/package.json', import.meta.url))(
    './node_modules/onnxruntime-web/lib/onnxjs/ort-schema/protobuf/onnx.js');
  if (!write) {
    await mkdir(destination);
    write = (path, data) => writeFile(path, data, {flag: 'wx'});
  }
  const files = {};
  async function emit(name, data) {
    const parts = [];
    for (let offset = 0; offset < data.length; offset += partLimit) {
      const piece = data.subarray(offset, offset + partLimit);
      const url = name + '.' + parts.length + '.bin';
      await write(join(destination, url), piece);
      parts.push({url, bytes: piece.length});
    }
    files[name] = {bytes: data.length, sha256: sha(data), parts};
  }
  const expectedShapes = [
    [1408], [1408], [1408], [1408], [1408], [1408], [1408], [1408], [6144], [1408],
    [1408, 1408], [1408, 1408], [1408, 1408], [1408, 1408], [1408, 6144], [6144, 1408],
  ];
  for (let i = 0; i < 40; i++) {
    const name = 'layer-' + i + '.onnx';
    const raw = await checkedGraph(source, graphs[name], name);
    const model = onnx.ModelProto.decode(raw);
    const inits = model.graph.initializer;
    if (inits.length !== 16) throw Error(`Expected 16 initializers at ${name}, got ${inits.length}`);
    for (let j = 0; j < 16; j++) {
      const dims = inits[j].dims.map(Number);
      const exp = expectedShapes[j];
      if (inits[j].dataType !== 1 || dims.length !== exp.length || dims.some((d, k) => d !== exp[k]) ||
          inits[j].rawData.length !== 4 * exp.reduce((a, b) => a * b, 1))
        throw Error(`Incompatible encoder parameter ${inits[j].name} at ${name}`);
    }
    const getF32 = init => {
      const a = init.rawData.byteOffset % 4 === 0 ? init.rawData : new Uint8Array(init.rawData);
      return new Float32Array(a.buffer, a.byteOffset, a.byteLength / 4);
    };
    const vecs = Buffer.concat(inits.slice(0, 10).map(init => Buffer.from(init.rawData)));
    const packed = Buffer.concat([
      vecs,
      packMat(getF32(inits[10]), 1408, 1408), // Wq
      packMat(getF32(inits[11]), 1408, 1408), // Wk
      packMat(getF32(inits[12]), 1408, 1408), // Wv
      packMat(getF32(inits[13]), 1408, 1408), // Wo
      packMat(getF32(inits[14]), 1408, 6144), // Wfc1
      packMat(getF32(inits[15]), 6144, 1408), // Wfc2
    ]);
    await emit('layer-' + i, packed);
    onLayer(i, files['layer-' + i]);
  }
  for (const name of ['stem.onnx', 'heads.onnx']) {
    const raw = await checkedGraph(source, graphs[name], name);
    await emit(name, quantizeOnnxU8(onnx, raw));
  }
  for (const [name, data] of notices) await write(join(destination, name), data);
  const precision = `wgsl-q${bits}a${group}-f32`;
  const manifest = Buffer.from(JSON.stringify({
    schema: 'frob.badas.webgpu/3',
    model_id, checkpoint_sha256, source_sha256: sourceDigest,
    precision, bits, block: group, graphs: files,
  }) + '\n');
  await write(join(destination, 'manifest.json'), manifest);
  const graphBytes = Object.values(files).reduce((n, g) => n + g.bytes, 0);
  const noticeBytes = [...notices.values()].reduce((n, d) => n + d.length, 0);
  return {
    schema: 'frob.badas.webgpu/3',
    manifestSha256: sha(manifest),
    precision,
    bytes: graphBytes,
    totalDirBytes: graphBytes + noticeBytes + manifest.length,
    parts: Object.values(files).reduce((n, g) => n + g.parts.length, 0),
    bits, block: group,
  };
}

/** The CLI only writes to fresh directories. The website installer can also
 * supply its atomic cache writer, including when repairing a damaged piece. */
export async function quantizeCheckpoint(source, destination, {schema = 'frob.badas.webgpu/2', bits, block = 64, onLayer = () => {}, write}) {
  if (schema === 'frob.badas.webgpu/3') {
    return quantizeWgslCheckpoint(source, destination, {bits, block, onLayer, write});
  }
  if (![4, 6, 7, 8].includes(bits) || ![64, 128].includes(block)) throw Error('Invalid quantization width');
  const original = await readFile(join(source, 'manifest.json'));
  if (sha(original) !== sourceDigest) throw Error('Expected the pinned FP32 BADAS manifest');
  const {graphs, model_id, checkpoint_sha256} = JSON.parse(original);
  // The source manifest authenticates the graphs only. Check the three
  // release notices before writing any parameter files in standalone mode.
  const index = await packageIndex(), notices = new Map();
  for (const name of ['LICENSE', 'LICENSE-WEIGHTS', 'NOTICE']) {
    const data = await readFile(join(source, name));
    if (sha(data) !== index.get(name)) throw Error('Bad source notice ' + name);
    notices.set(name, data);
  }
  // Use the protobuf schema shipped with the same pinned ORT as the browser.
  const {onnx} = createRequire(new URL('../../web/package.json', import.meta.url))(
    './node_modules/onnxruntime-web/lib/onnxjs/ort-schema/protobuf/onnx.js');
  if (!write) {
    await mkdir(destination);
    write = (path, data) => writeFile(path, data, {flag: 'wx'});
  }
  const files = {};
  async function emit(name, data) {
    const parts = [];
    for (let offset = 0; offset < data.length; offset += partLimit) {
      const piece = data.subarray(offset, offset + partLimit);
      const url = name + '.' + parts.length + '.bin';
      await write(join(destination, url), piece);
      parts.push({url, bytes: piece.length});
    }
    files[name] = {bytes: data.length, sha256: sha(data), parts};
  }
  let layout;
  for (let i = 0; i < 40; i++) {
    const name = 'layer-' + i + '.onnx';
    const originalLayer = await checkedGraph(source, graphs[name], name);
    const model = onnx.ModelProto.decode(originalLayer);
    const weights = model.graph.initializer;
    const current = weights.map(w => ({name: w.name, dims: w.dims.map(Number)}));
    layout ??= current;
    if (JSON.stringify(layout) !== JSON.stringify(current) || layout.filter(w => w.dims.length === 2).length !== 6)
      throw Error('Incompatible encoder parameters at ' + name);
    const packed = weights.map((w, j) => {
      const dims = layout[j].dims;
      if (w.dataType !== 1 || ![1, 2].includes(dims.length) ||
          w.rawData.length !== 4 * dims.reduce((a, b) => a * b, 1)) throw Error('Invalid parameter ' + w.name);
      if (dims.length === 1) return w.rawData;
      // Protobuf fields can start off a float boundary. The typed-array
      // constructor copies raw bytes directly, avoiding a JS iterator over
      // each of the four billion source bytes in Bun.
      const aligned = w.rawData.byteOffset % 4 === 0 ? w.rawData : new Uint8Array(w.rawData);
      return packMatrix(new Float32Array(aligned.buffer, aligned.byteOffset, aligned.byteLength / 4), bits, block);
    });
    const template = encoderTemplate(onnx, model, layout, false);
    if (!i) {
      await emit('encoder.onnx', template);
      await emit('encoder-f16.onnx', encoderTemplate(onnx, onnx.ModelProto.decode(originalLayer), layout, true));
    } else if (sha(template) !== files['encoder.onnx'].sha256) {
      throw Error('Encoder graphs differ at ' + name);
    }
    await emit('layer-' + i, Buffer.concat(packed));
    onLayer(i, files['layer-' + i]);
  }
  for (const name of ['stem.onnx', 'heads.onnx']) await emit(name, await checkedGraph(source, graphs[name], name));
  for (const [name, data] of notices) await write(join(destination, name), data);
  const manifest = Buffer.from(JSON.stringify({
    schema: 'frob.badas.webgpu/2', model_id, checkpoint_sha256, source_sha256: sourceDigest,
    precision: 'q' + bits, block, layout, graphs: files,
  }) + '\n');
  await write(join(destination, 'manifest.json'), manifest);
  return {manifestSha256: sha(manifest), bytes: Object.values(files).reduce((n, g) => n + g.bytes, 0),
    parts: Object.values(files).reduce((n, g) => n + g.parts.length, 0), bits, block};
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const {values} = parseArgs({options: {
    source: {type: 'string'}, out: {type: 'string'},
    schema: {type: 'string', default: 'frob.badas.webgpu/3'},
    bits: {type: 'string', default: '7'}, block: {type: 'string', default: '128'},
  }});
  if (!values.source || !values.out) throw Error('Pass --source <verified FP32 directory> --out <new directory>');
  const result = await quantizeCheckpoint(values.source, values.out, {
    schema: values.schema, bits: Number(values.bits), block: Number(values.block), onLayer(i) {
      if ((i + 1) % 10 === 0) console.log('Verified and packed ' + (i + 1) + '/40 layers');
    },
  });
  console.log(JSON.stringify(result));
}
