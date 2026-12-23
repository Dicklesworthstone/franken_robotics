/** BADAS encoder parameters stay packed on the GPU. Expand only the layer
 * currently in use, once for all cameras in a batch. All 40 layers share
 * the same ORT graph and the same six destination buffers. */
const D = 1408;
const SHAPES = [
  [D], [D], [D], [D], [D], [D], [D], [D], [6144], [D],
  [D, D], [D, D], [D, D], [D, D], [D, 6144], [6144, D],
];
const elements = dims => dims.reduce((n, d) => n * d, 1);
const packedSize = (dims, bits, block) =>
  dims.length === 1 ? dims[0] * 4 : elements(dims) / block * (4 + block * bits / 8);

export function checkEncoder(manifest) {
  const {layout, block, graphs, precision} = manifest;
  if (!['q4', 'q6', 'q7', 'q8'].includes(precision) || ![64, 128].includes(block) || !Array.isArray(layout) ||
      layout.length !== SHAPES.length || layout.some((param, i) =>
        typeof param?.name !== 'string' || !/^(layer\.[a-zA-Z0-9_.]+|onnx::MatMul_\d+)$/.test(param.name) ||
        JSON.stringify(param.dims) !== JSON.stringify(SHAPES[i])) ||
      new Set(layout.map(p => p.name)).size !== layout.length)
    throw Error('Invalid quantized BADAS encoder layout');
  const bits = Number(precision.slice(1));
  const size = SHAPES.reduce((total, dims) => total + packedSize(dims, bits, block), 0);
  for (let i = 0; i < 40; i++)
    if (graphs?.['layer-' + i]?.bytes !== size) throw Error('Invalid BADAS layer size at ' + i);
  return bits;
}

// Each invocation expands four weights. Six- and seven-bit codes can
// straddle words. Every group starts at a word boundary with its scale.
function unpackShader(bits, block, half) {
  const scalar = half ? 'f16' : 'f32';
  return `
    ${half ? 'enable f16;' : ''}
    @group(0) @binding(0) var<storage, read> packed: array<u32>;
    @group(0) @binding(1) var<storage, read_write> matrix: array<vec4<${scalar}>>;
    @compute @workgroup_size(128)
    fn main(@builtin(global_invocation_id) id: vec3<u32>) {
      let i = id.x;
      if (i >= arrayLength(&matrix)) { return; }
      let start = (i / ${block / 4}u) * ${1 + block * bits / 32}u;
      let bit = (i % ${block / 4}u) * ${bits * 4}u;
      let addr = start + 1u + bit / 32u;
      let shift = bit % 32u;
      var word = packed[addr] >> shift;
      if (shift > ${32 - bits * 4}u) {
        word |= packed[addr + 1u] << (32u - shift);
      }
      let q = (vec4<u32>(word) >> vec4<u32>(0u, ${bits}u, ${bits * 2}u, ${bits * 3}u)) &
              vec4<u32>(${(1 << bits) - 1}u);
      let values = (vec4<f32>(q) - vec4<f32>(${1 << (bits - 1)}.0)) * bitcast<f32>(packed[start]);
      matrix[i] = vec4<${scalar}>(values);
    }`;
}

/** read() returns a digest-verified, complete graph or parameter file. */
export async function prepareEncoder(ort, manifest, read, report = () => {}, allowHalf = false) {
  const bits = checkEncoder(manifest);
  const sessions = [], buffers = [], params = [];
  async function close() {
    for (const tensor of params.splice(0)) tensor.dispose();
    for (const buffer of buffers.splice(0)) buffer.destroy();
    await Promise.allSettled(sessions.splice(0).map(s => s.release()));
  }
  async function open(name, gpuOutput) {
    const data = await read(name);
    report('session-create', name);
    const session = await ort.InferenceSession.create(data, {
      executionProviders: ['webgpu'], graphOptimizationLevel: 'all',
      ...(gpuOutput && {preferredOutputLocation: 'gpu-buffer'}),
    });
    sessions.push(session);
    return session;
  }
  try {
    const stem = await open('stem.onnx', true);
    const device = await ort.env.webgpu.device;
    const half = allowHalf && device.features.has('shader-f16');
    const encoder = await open(half ? 'encoder-f16.onnx' : 'encoder.onnx', true);
    const heads = await open('heads.onnx', false);
    const pipeline = await device.createComputePipelineAsync({
      layout: 'auto', compute: {
        module: device.createShaderModule({code: unpackShader(bits, manifest.block, half)}), entryPoint: 'main',
      },
    });
    const layers = [], matrices = new Map();
    function buffer(size, usage, data) {
      const result = device.createBuffer({size, usage, mappedAtCreation: !!data});
      buffers.push(result);
      if (data) {
        new Uint8Array(result.getMappedRange()).set(data);
        result.unmap();
      }
      return result;
    }
    function stage(data, i) {
      const inputs = Object.create(null), products = [];
      let offset = 0;
      for (const {name, dims} of manifest.layout) {
        const size = packedSize(dims, bits, manifest.block);
        if (dims.length === 1) {
          // A view into the download here would retain the whole layer on the CPU.
          const vector = new Float32Array(data.buffer, data.byteOffset + offset, dims[0]).slice();
          inputs[name] = new ort.Tensor('float32', vector, dims);
          params.push(inputs[name]);
        } else {
          const count = elements(dims);
          if (!i) {
            const dense = buffer(count * (half ? 2 : 4),
              GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST);
            const tensor = ort.Tensor.fromGpuBuffer(dense, {dataType: half ? 'float16' : 'float32', dims});
            params.push(tensor);
            matrices.set(name, {dense, tensor});
          }
          const {dense, tensor} = matrices.get(name);
          inputs[name] = tensor;
          const packed = buffer(size, GPUBufferUsage.STORAGE, data.subarray(offset, offset + size));
          products.push({
            group: device.createBindGroup({layout: pipeline.getBindGroupLayout(0), entries: [
              {binding: 0, resource: {buffer: packed}}, {binding: 1, resource: {buffer: dense}},
            ]}),
            workgroups: Math.ceil(count / (4 * 128)),
          });
        }
        offset += size;
      }
      if (offset !== data.byteLength) throw Error('Invalid BADAS packed bytes for layer ' + i);
      layers.push({inputs, products});
    }
    // Coalesce the run of small requests, while bounding the number of
    // assembled layers in CPU memory. Validate allocations before use.
    let lost;
    device.lost.then(info => { lost = Error('BADAS GPU device lost: ' + info.message); });
    for (let i = 0; i < 40; i += 2) {
      const pair = await Promise.allSettled([read('layer-' + i), read('layer-' + (i + 1))]);
      if (lost) throw lost;
      device.pushErrorScope('out-of-memory');
      device.pushErrorScope('validation');
      let validation, allocation;
      try {
        for (const [j, result] of pair.entries()) {
          if (result.status === 'rejected') throw result.reason;
          stage(result.value, i + j);
        }
      } finally {
        [validation, allocation] = await Promise.all([device.popErrorScope(), device.popErrorScope()]);
      }
      if (validation || allocation) throw Error('BADAS GPU allocation failed: ' + (validation ?? allocation).message);
    }
    return {
      close,
      precision: manifest.precision + (half ? '-f16' : '-f32'),
      prepare(index) {
        if (lost) throw lost;
        if (index === 0) return {session: stem};
        if (index === 41) return {session: heads};
        const {inputs, products} = layers[index - 1];
        const command = device.createCommandEncoder();
        const pass = command.beginComputePass();
        pass.setPipeline(pipeline);
        for (const {group, workgroups} of products) {
          pass.setBindGroup(0, group);
          pass.dispatchWorkgroups(workgroups);
        }
        pass.end();
        device.queue.submit([command.finish()]);
        return {session: encoder, inputs};
      },
      // Keep a bounded amount of work ahead of the renderer on a shared GPU.
      async drain() {
        await device.queue.onSubmittedWorkDone();
        if (lost) throw lost;
      },
    };
  } catch (error) {
    await close();
    throw error;
  }
}
