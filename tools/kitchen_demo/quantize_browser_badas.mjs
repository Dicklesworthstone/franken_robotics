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

/** The CLI only writes to fresh directories. The website installer can also
 * supply its atomic cache writer, including when repairing a damaged piece. */
export async function quantizeCheckpoint(source, destination, {bits, block = 64, onLayer = () => {}, write}) {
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
    source: {type: 'string'}, out: {type: 'string'}, bits: {type: 'string', default: '7'}, block: {type: 'string', default: '128'},
  }});
  if (!values.source || !values.out) throw Error('Pass --source <verified FP32 directory> --out <new directory>');
  const result = await quantizeCheckpoint(values.source, values.out, {
    bits: Number(values.bits), block: Number(values.block), onLayer(i) {
      if ((i + 1) % 10 === 0) console.log('Verified and packed ' + (i + 1) + '/40 layers');
    },
  });
  console.log(JSON.stringify(result));
}
