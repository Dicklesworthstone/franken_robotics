import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { test } from 'node:test';
import {
  createCrewScheduler,
  downloadGraph,
  decodeHeads,
  clipBlake3,
  validateManifest,
} from '../../web/static/kitchen/badas_webgpu_worker.mjs';
import {
  adapterSupportsSgmF32,
  createWgslEncoder,
  layerPackedBytes,
  prepareWgslPredictor,
} from '../../web/static/kitchen/badas_wgsl_engine.mjs';
import { encodeClip } from './badas_pipe.mjs';

const rgb = Buffer.alloc(256 * 256 * 3, 37);
const b64 = rgb.toString('base64');
const track = (id, generation = 1) => ({ type: 'crew_track', robot_id: id, generation });
const frame = (id, seq, generation = 1) => ({
  type: 'crew_fpv',
  robot_id: id,
  generation,
  frame_seq: seq,
  capture_time_s: seq / 8,
  exposure_tick: seq * 4,
  sensor_speed_mps: 0.375,
  width: 256,
  height: 256,
  rgb_base64: b64,
});
const nextTurn = () => new Promise((resolve) => setTimeout(resolve, 0));

test('a real interrupted HTTP piece can resume or restart without losing its verified graph bytes', async (t) => {
  const head = Buffer.from('a pinned header');
  const body = Buffer.from('real bytes after a network interruption');
  const split = 7;
  const cases = new Map();
  const server = createServer((req, res) => {
    const url = new URL(req.url, 'http://localhost');
    const behavior = url.searchParams.get('case');
    const requests = cases.get(behavior);
    requests.push([url.pathname, req.headers.range ?? null]);
    if (url.pathname === '/head') {
      res.end(head);
      return;
    }
    const attempts = requests.filter(([path]) => path === '/body').length;
    if (behavior === 'missing') {
      res.writeHead(404).end();
    } else if (behavior === 'corrupt') {
      res.end(Buffer.alloc(body.length, 7));
    } else if (behavior === 'unavailable' || (behavior === 'resume' && attempts === 2)) {
      res.writeHead(attempts % 2 ? 503 : 429).end();
    } else if (attempts === 1) {
      res.writeHead(200, { 'Content-Type': 'application/octet-stream' });
      res.write(body.subarray(0, split));
      // Cover both an interrupted connection and a normally closed, truncated response.
      if (behavior === 'resume') setTimeout(() => res.destroy(), 25);
      else res.end();
    } else if (behavior === 'restart') {
      res.end(body);
    } else {
      const start = behavior === 'invalid range' ? 0 : split;
      res.writeHead(206, { 'Content-Range': 'bytes ' + start + '-' + (body.length - 1) + '/' + body.length });
      res.end(body.subarray(start));
    }
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  t.after(() => {
    server.closeAllConnections();
    return new Promise((resolve) => server.close(resolve));
  });
  const url = 'http://127.0.0.1:' + server.address().port + '/manifest.json';
  const original = Buffer.concat([head, body]);
  const graph = {
    bytes: original.length,
    sha256: createHash('sha256').update(original).digest('hex'),
    parts: [
      { url: 'head', bytes: head.length },
      { url: 'body', bytes: body.length },
    ],
  };
  for (const behavior of ['resume', 'restart', 'invalid range', 'missing', 'corrupt', 'unavailable']) {
    const requests = [];
    cases.set(behavior, requests);
    const parts = graph.parts.map((part) => ({
      ...part,
      url: part.url + '?case=' + encodeURIComponent(behavior),
    }));
    const progress = [];
    const result = downloadGraph({ ...graph, parts }, 'layer-7.onnx', url, (n) => progress.push(n));
    if (behavior === 'resume' || behavior === 'restart') {
      assert.deepEqual(Buffer.from(await result), original);
      assert.deepEqual(progress, [head.length, original.length]);
      assert.equal(requests.filter(([path]) => path === '/head').length, 1);
    } else {
      const reason = {
        'invalid range': /layer-7\.onnx part 2\/2 .*Invalid Content-Range/,
        missing: /layer-7\.onnx part 2\/2 .*HTTP 404/,
        corrupt: /failed SHA-256 for layer-7\.onnx/,
        unavailable: /layer-7\.onnx part 2\/2 .*HTTP 429/,
      }[behavior];
      await assert.rejects(result, reason);
    }
    const ranges = requests.filter(([path]) => path === '/body').map(([, range]) => range);
    const range = 'bytes=' + split + '-';
    assert.deepEqual(
      ranges,
      {
        resume: [null, range, range],
        restart: [null, range],
        'invalid range': [null, range],
        missing: [null],
        corrupt: [null],
        unavailable: [null, null, null, null],
      }[behavior],
    );
  }
});

test('parallel pieces keep progressing past the idle limit and only a stalled piece resumes',
  {timeout: 30000}, async t => {
    const mib = 1024 * 1024;
    const first = Buffer.alloc(5 * mib, 19), second = Buffer.alloc(2 * mib, 63);
    const requests = [], progress = [];
    let ended = false;
    const server = createServer((req, res) => {
      requests.push([req.url, req.headers.range]);
      if (req.url === '/steady') {
        // A static server that ignores Range. The whole transfer takes
        // longer than the configured idle timeout, each gap is shorter.
        res.writeHead(200, {'Content-Length': first.length});
        let offset = 0;
        const send = () => {
          if (res.destroyed) return;
          res.write(first.subarray(offset, offset + mib));
          offset += mib;
          if (offset < first.length) setTimeout(send, 700);
          else { ended = true; res.end(); }
        };
        send();
      } else if (!req.headers.range) {
        res.writeHead(200, {'Content-Length': second.length});
        res.write(second.subarray(0, mib)); // Deliberately stall after 1 MiB.
      } else {
        res.writeHead(206, {'Content-Range': `bytes ${mib}-${second.length - 1}/${second.length}`});
        res.end(second.subarray(mib));
      }
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    t.after(() => {
      server.closeAllConnections();
      return new Promise(resolve => server.close(resolve));
    });
    const original = Buffer.concat([first, second]);
    const graph = {bytes: original.length, sha256: createHash('sha256').update(original).digest('hex'),
      parts: [{url: 'steady', bytes: first.length}, {url: 'stall', bytes: second.length}]};
    const received = await downloadGraph(graph, 'heads.onnx', 'http://127.0.0.1:' + server.address().port + '/',
      n => progress.push({n, ended}), 2000);
    assert.deepEqual(Buffer.from(received), original);
    assert.equal(requests.filter(([path]) => path === '/steady').length, 1);
    assert.deepEqual(requests.filter(([path]) => path === '/stall').map(([, range]) => range),
      [undefined, 'bytes=' + mib + '-']);
    assert.ok(progress.some(p => !p.ended && p.n >= 2 * mib));
    assert.ok(progress.every(({n}, i) => i === 0 || n > progress[i - 1].n));
    assert.equal(progress.at(-1).n, original.length);
  });

test('a single packed layer reports progress while the response is open, without counting a restart twice',
  {timeout: 30000}, async t => {
    const bytes = Buffer.alloc(3 * 1024 * 1024, 77);
    const seen = [];
    let requests = 0, resume;
    const server = createServer((req, res) => {
      ++requests;
      res.writeHead(200, {'Content-Length': bytes.length});
      if (requests === 1) {
        resume = () => res.destroy();
        res.write(bytes.subarray(0, bytes.length / 2));
      } else {
        // Ignore the resume range and restart from zero.
        res.end(bytes);
      }
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    t.after(() => {
      server.closeAllConnections();
      return new Promise(resolve => server.close(resolve));
    });
    const asset = {bytes: bytes.length, parts: [{url: 'layer-2.0.bin', bytes: bytes.length}],
      sha256: createHash('sha256').update(bytes).digest('hex')};
    const data = await downloadGraph(asset, 'layer-2', 'http://127.0.0.1:' + server.address().port + '/', count => {
      seen.push(count);
      if (requests === 1) resume();
    });
    assert.equal(requests, 2);
    assert.ok(seen[0] > 0 && seen[0] < bytes.length);
    assert.ok(seen.every((count, i) => i === 0 || count > seen[i - 1]));
    assert.equal(seen.at(-1), bytes.length);
    assert.deepEqual(Buffer.from(data), bytes);
  });

test('the digest input is byte-identical to the native replay clip including its NPY header', () => {
  const data = [];
  const testCollector = {
    create() {
      return {
        update(bytes) {
          data.push(bytes);
          return this;
        },
        digest() {
          return new Uint8Array(32);
        },
      };
    },
  };
  const frames = Array.from({ length: 16 }, () => ({ rgb }));
  clipBlake3(frames, testCollector);
  assert.deepEqual(Buffer.concat(data), encodeClip(frames.map((f) => f.rgb)));
});

test('each ready robot gets a turn and repeated track preserves its first half-window', async () => {
  const out = [],
    started = [],
    releases = [];
  const scheduler = createCrewScheduler(
    (clips) =>
      new Promise((resolve) => {
        started.push(clips.map(({ frames }) => [frames[0].seq, frames.at(-1).seq]));
        releases.push(() =>
          resolve(clips.map(() => ({ channels: new Float32Array(1408), clipHash: 'a'.repeat(64), prediction: {} }))),
        );
      }),
    (m) => out.push(m),
    (e) => {
      throw e;
    },
  );
  for (const id of ['a', 'b', 'c']) scheduler(track(id));
  const window = (id, first) => {
    for (let i = first; i < first + 16; i++) {
      if (i === first + 8) scheduler(track(id));
      scheduler(frame(id, i));
    }
  };
  window('a', 1);
  window('a', 17);
  window('b', 1);
  window('c', 1);
  window('a', 33);
  for (let i = 0; i < 2; i++) {
    releases.shift()();
    await nextTurn();
  }
  assert.deepEqual(
    out.filter((m) => m.type === 'crew_prediction').map((m) => [m.robot_id, m.prediction.frame_seq]),
    [
      ['a', 16],
      ['b', 16],
      ['c', 16],
      ['a', 48],
    ],
  );
  assert.deepEqual(started, [
    [[1, 16]],
    [[1, 16], [1, 16], [33, 48]],
  ]);
  assert.deepEqual(
    out.filter((m) => m.type === 'crew_drop').map((m) => m.frame_seq),
    [32],
  );
});

test('replacing the camera suppresses its in-flight result; gaps, stale clocks and missing speed cannot enter a clip', async () => {
  const receipts = [],
    clips = [],
    releases = [];
  const scheduler = createCrewScheduler(
    ([{ frames }]) =>
      new Promise((resolve) => {
        clips.push(frames);
        releases.push(() => resolve([{ channels: [], clipHash: 'b'.repeat(64), prediction: {} }]));
      }),
    (p) => receipts.push(p),
    (e) => {
      throw e;
    },
  );
  scheduler(track('g1'));
  for (let i = 1; i <= 16; i++) scheduler(frame('g1', i));
  scheduler({ ...track('g1'), type: 'crew_untrack' });
  scheduler(track('g1', 2));
  scheduler(frame('g1', 17));
  scheduler({ ...frame('g1', 1, 2), sensor_speed_mps: undefined });
  scheduler(frame('g1', 1, 2));
  scheduler({ ...frame('g1', 2, 2), exposure_tick: 4 });
  for (let i = 4; i <= 19; i++) scheduler(frame('g1', i, 2));
  releases.shift()();
  await nextTurn();
  releases.shift()();
  await nextTurn();
  assert.deepEqual(
    clips.map((f) => [f[0].seq, f.at(-1).seq]),
    [
      [1, 16],
      [4, 19],
    ],
  );
  assert.deepEqual(
    receipts.map((p) => [p.type, p.reason ?? p.generation]),
    [
      ['crew_reject', 'late'],
      ['crew_reject', 'invalid'],
      ['crew_reject', 'frozen'],
      ['crew_restart', 2],
      ['crew_prediction', 2],
    ],
  );
});

test('synchronized cameras share a pass and preserve individual speed, cancellation and history', async () => {
  const out = [], batches = [], releases = [];
  const scheduler = createCrewScheduler(
    (clips) => new Promise((resolve) => {
      batches.push(clips);
      releases.push(() => resolve(clips.map(({ frames }) => {
        const speed = frames.at(-1).speed;
        return { channels: Float32Array.of(speed), clipHash: String(speed).repeat(64), prediction: { speed_mps: speed } };
      })));
    }),
    (packet) => out.push(packet),
    assert.fail,
  );
  const ids = ['g1', 'dog', 'optimus'];
  for (const id of ids) scheduler(track(id));
  function expose(start, end, roster) {
    for (let seq = start; seq <= end; seq++) {
      for (const id of roster) scheduler({ ...frame(id, seq), sensor_speed_mps: ids.indexOf(id) + 1 });
    }
  }
  expose(1, 15, ids);
  expose(16, 16, ['g1']);
  await nextTurn();
  assert.equal(batches.length, 0);
  expose(16, 16, ['optimus', 'dog']);
  assert.equal(batches[0].length, 3);
  scheduler({ ...track('dog'), type: 'crew_untrack' });
  scheduler(track('dog'));
  assert.deepEqual(batches[0].map((clip) => clip.current()), [true, false, true]);
  releases.shift()();
  await nextTurn();
  assert.equal(out[0].reason, 'late');
  assert.deepEqual(out.slice(1).map((m) => [m.robot_id, m.prediction.speed_mps, m.prediction.batch_size]), [
    ['g1', 1, 3], ['optimus', 3, 3],
  ]);
  expose(17, 32, ['optimus', 'g1']);
  assert.deepEqual(batches[1].map((clip) => [clip.frames[0].speed, clip.previous[0]]), [[1, 1], [3, 3]]);
  releases.shift()();
  await nextTurn();
  assert.deepEqual(out.slice(3).map((m) => m.prediction.robot_inference_count), [2, 2]);
});

test('bad base64 or padding cannot consume an exposure and valid RGB retains every byte', async () => {
  const messages = [], pixels = [];
  const send = createCrewScheduler(async ([{frames}]) => {
    pixels.push(...frames.map(f => f.rgb));
    return [{channels: [], clipHash: 'c'.repeat(64), prediction: {}}];
  }, message => messages.push(message), assert.fail);
  send(track('eye'));
  const bytes = Buffer.alloc(rgb.length);
  for (let i = 0; i < bytes.length; i++) bytes[i] = i & 255;
  const encoded = bytes.toString('base64');
  for (const suffix of ['!', '=']) send({...frame('eye', 1), rgb_base64: encoded.slice(0, -1) + suffix});
  for (let i = 1; i <= 16; i++) send({...frame('eye', i), rgb_base64: encoded});
  await nextTurn();
  assert.deepEqual(messages.map(p => p.reason ?? p.type), ['invalid', 'invalid', 'crew_prediction']);
  assert.equal(pixels.length, 16);
  for (const data of pixels) assert.equal(Buffer.compare(bytes, data), 0);
});

test('live cameras take turns on the latest 16 consecutive exposures and discard gaps', async () => {
  const receipts = [], batches = [], finish = [];
  const predict = clips => new Promise(resolve => {
    batches.push(clips.map(({camera, frames}) => [camera.id, frames.map(f => f.seq)]));
    finish.push(() => resolve([{channels: [], clipHash: 'c'.repeat(64), prediction: {}}]));
  });
  predict.precision = 'wgsl-q7a128-f32';
  const send = createCrewScheduler(predict, message => receipts.push(message), assert.fail,
    {realtime: true, manifestSha256: '8'.repeat(64)});
  for (const id of ['a', 'b', 'c']) send(track(id));
  for (let i = 1; i <= 39; i++) for (const id of ['a', 'b', 'c']) send(frame(id, i));
  // Camera c's pending window must be retired when it skips exposure 40.
  send(frame('c', 41));
  finish.shift()();
  await nextTurn();
  for (let i = 40; i <= 43; i++) send(frame('a', i));
  finish.shift()();
  await nextTurn();
  finish.shift()();
  await nextTurn();
  const window = end => Array.from({length: 16}, (_, i) => end - 15 + i);
  assert.deepEqual(batches, [[['a', window(16)]], [['b', window(39)]], [['a', window(43)]]]);
  assert.deepEqual(receipts.filter(m => m.type === 'crew_prediction').map(m =>
    [m.robot_id, m.prediction.window_first_seq, m.prediction.frame_seq, m.prediction.batch_size]),
    [['a', 1, 16, 1], ['b', 24, 39, 1], ['a', 28, 43, 1]]);
  for (const {prediction} of receipts.filter(m => m.type === 'crew_prediction')) {
    assert.equal(prediction.precision, 'wgsl-q7a128-f32');
    assert.equal(prediction.manifest_sha256, '8'.repeat(64));
  }
  assert.ok(receipts.some(m => m.type === 'crew_restart' && m.frame_seq === 41));
});

test('a stalled peer on its last frame cannot starve a complete camera window', async () => {
  let done;
  const received = new Promise((resolve) => { done = resolve; });
  const scheduler = createCrewScheduler(
    async () => [{ channels: [], clipHash: 'c'.repeat(64), prediction: {} }],
    done,
    assert.fail,
  );
  scheduler(track('a'));
  scheduler(track('b'));
  for (let i = 1; i <= 15; i++) {
    scheduler(frame('a', i));
    scheduler(frame('b', i));
  }
  scheduler(frame('a', 16));
  const result = await received;
  assert.equal(result.robot_id, 'a');
  assert.equal(result.prediction.batch_size, 1);
  assert.equal(result.prediction.frame_seq, 16);
});

test('sensor-speed stopping integration, chosen-mode controls, latent RMS and old-latent delta', () => {
  const controls = new Float32Array(6 * 64 * 2);
  for (let i = 0; i < 64; i++) {
    controls[2 * (3 * 64 + i)] = -2;
    controls[2 * (3 * 64 + i) + 1] = 0.5;
  }
  const latent = Float32Array.from({ length: 1408 }, (_, i) => (i < 88 ? 2 : 0));
  const heads = {
    logits: Float32Array.of(0, 0, 0, 3, 0, 0),
    controls,
    risk_logit: [0],
    visual_speed: [5],
    latent,
  };
  const { prediction: p } = decodeHeads(heads, 0.1, new Float32Array(1408));
  assert.equal(p.trajectory_best_mode, 3);
  assert.equal(p.trajectory_mode_probs.length, 6);
  assert.equal(p.visual_speed_mps, 5);
  assert.equal(p.control_plan[0].target_speed_mps, 0);
  assert.equal(p.control_plan[1].steering_rad, 0);
  assert.deepEqual(p.trajectory_xy[3][0], p.trajectory_xy[3][63]);
  assert.equal(p.collision_risk, 0.5);
  assert.equal(p.latent_groups[0], 2);
  assert.equal(p.latent_groups[1], 0);
  assert.equal(p.latent_norm, p.latent_delta);
  assert.throws(() => decodeHeads({ ...heads, risk_logit: [NaN] }, 0.1), /Invalid checkpoint/);
  assert.throws(() => validateManifest({ schema: 'arbitrary' }), /released FP32/);
});

test('prepareWgslPredictor falls back to portable core WebGPU when subgroup_matrix requestDevice rejects', async () => {
  const layerBytes = layerPackedBytes(7);
  const validManifest = {
    bits: 7,
    block: 128,
    precision: 'wgsl-q7a128-f32',
    graphs: Object.fromEntries(Array.from({ length: 40 }, (_, i) => [`layer-${i}`, { bytes: layerBytes }])),
  };

  // Case 1: Adapter advertises subgroup_matrix f32 8x8x8, but requestDevice rejects it.
  // Must retry once with forceCore=true (no subgroup_matrix feature or 32 KiB workgroup limit).
  const sgmCalls = [];
  const sgmAdapter = {
    features: new Set(['subgroups', 'chromium-experimental-subgroup-matrix']),
    limits: {
      maxComputeWorkgroupStorageSize: 32768,
      maxStorageBufferBindingSize: 256 * 1024 * 1024,
      maxBufferSize: 256 * 1024 * 1024,
    },
    info: {
      subgroupMinSize: 32,
      subgroupMaxSize: 32,
      subgroupMatrixConfigs: [{ componentType: 'f32', resultComponentType: 'f32', M: 8, N: 8, K: 8 }],
    },
    async requestDevice(opts) {
      sgmCalls.push(opts);
      if (opts.requiredFeatures.includes('chromium-experimental-subgroup-matrix')) {
        throw new Error('subgroup_matrix driver refused');
      }
      throw new Error('core_fallback_invoked');
    },
  };
  assert.equal(adapterSupportsSgmF32(sgmAdapter), true);
  // Reject non-32 subgroup sizes (Intel 8/16, AMD Wave64, or unreported sizes) because kernels hardcode @workgroup_size(32).
  for (const badInfo of [
    { subgroupMinSize: 16, subgroupMaxSize: 32, subgroupMatrixConfigs: sgmAdapter.info.subgroupMatrixConfigs },
    { subgroupMinSize: 32, subgroupMaxSize: 64, subgroupMatrixConfigs: sgmAdapter.info.subgroupMatrixConfigs },
    { subgroupMatrixConfigs: sgmAdapter.info.subgroupMatrixConfigs },
  ]) {
    assert.equal(adapterSupportsSgmF32({ ...sgmAdapter, info: badInfo }), false);
  }
  await assert.rejects(
    prepareWgslPredictor({}, sgmAdapter, validManifest, async () => new Uint8Array(0)),
    /core_fallback_invoked/,
  );
  assert.equal(sgmCalls.length, 2);
  assert.ok(sgmCalls[0].requiredFeatures.includes('chromium-experimental-subgroup-matrix'));
  assert.equal(sgmCalls[0].requiredLimits.maxComputeWorkgroupStorageSize, 32768);
  assert.deepEqual(sgmCalls[1].requiredFeatures, []);
  assert.equal(sgmCalls[1].requiredLimits.maxComputeWorkgroupStorageSize, undefined);

  // Case 2 (negative control): Core-only adapter rejecting requestDevice must NOT retry redundantly.
  const coreCalls = [];
  const coreAdapter = {
    features: new Set(),
    limits: {
      maxComputeWorkgroupStorageSize: 16384,
      maxStorageBufferBindingSize: 128 * 1024 * 1024,
      maxBufferSize: 128 * 1024 * 1024,
    },
    info: {},
    async requestDevice(opts) {
      coreCalls.push(opts);
      throw new Error('core_device_refused');
    },
  };
  assert.equal(adapterSupportsSgmF32(coreAdapter), false);
  await assert.rejects(
    prepareWgslPredictor({}, coreAdapter, validManifest, async () => new Uint8Array(0)),
    /core_device_refused/,
  );
  assert.equal(coreCalls.length, 1);
});

test('createWgslEncoder frees buffers on partial-init throw and prepareWgslPredictor destroys failed fallback GPUDevice', async () => {
  const prevUsage = globalThis.GPUBufferUsage;
  globalThis.GPUBufferUsage = {
    MAP_READ: 0x0001,
    COPY_SRC: 0x0004,
    COPY_DST: 0x0008,
    UNIFORM: 0x0040,
    STORAGE: 0x0080,
  };
  try {
    const makeFakeDevice = (failBindGroupAt) => {
      let createdBuffers = 0;
      let destroyedBuffers = 0;
      let deviceDestroyed = 0;
      let bindGroupCount = 0;
      const device = {
        limits: {
          maxStorageBufferBindingSize: 256 * 1024 * 1024,
          maxBufferSize: 256 * 1024 * 1024,
        },
        createShaderModule: () => ({ getCompilationInfo: async () => ({ messages: [] }) }),
        createComputePipelineAsync: async () => ({ getBindGroupLayout: () => ({}) }),
        createBuffer: ({ size, mappedAtCreation }) => {
          createdBuffers++;
          let destroyed = false;
          const ab = mappedAtCreation ? new ArrayBuffer(size) : null;
          return {
            getMappedRange: () => ab,
            unmap: () => {},
            destroy: () => {
              if (!destroyed) {
                destroyed = true;
                destroyedBuffers++;
              }
            },
          };
        },
        createBindGroup: () => {
          if (++bindGroupCount === failBindGroupAt) throw new Error('bind_group_oom');
          return {};
        },
        destroy: () => { deviceDestroyed++; },
      };
      return {
        device,
        stats: () => ({ createdBuffers, destroyedBuffers, deviceDestroyed }),
      };
    };

    // 1. Direct createWgslEncoder failure after buffer allocations must destroy every created buffer.
    const direct = makeFakeDevice(2);
    await assert.rejects(
      createWgslEncoder(direct.device, { layerBits: 7, useSgmF32: false, maxBatch: 1 }),
      /bind_group_oom/,
    );
    const dStats = direct.stats();
    assert.ok(dStats.createdBuffers >= 10);
    assert.equal(dStats.destroyedBuffers, dStats.createdBuffers);

    // 2. prepareWgslPredictor fallback from rejected SGM device to core device that throws in createWgslEncoder
    //    must destroy the fallback core GPUDevice AND all of its partially allocated buffers.
    const fallback = makeFakeDevice(1);
    const layerBytes = layerPackedBytes(7);
    const validManifest = {
      bits: 7,
      block: 128,
      precision: 'wgsl-q7a128-f32',
      graphs: Object.fromEntries(Array.from({ length: 40 }, (_, i) => [`layer-${i}`, { bytes: layerBytes }])),
    };
    const sgmAdapter = {
      features: new Set(['subgroups', 'chromium-experimental-subgroup-matrix']),
      limits: {
        maxComputeWorkgroupStorageSize: 32768,
        maxStorageBufferBindingSize: 256 * 1024 * 1024,
        maxBufferSize: 256 * 1024 * 1024,
      },
      info: {
        subgroupMinSize: 32,
        subgroupMaxSize: 32,
        subgroupMatrixConfigs: [{ componentType: 'f32', resultComponentType: 'f32', M: 8, N: 8, K: 8 }],
      },
      async requestDevice(opts) {
        if (opts.requiredFeatures.includes('chromium-experimental-subgroup-matrix')) {
          throw new Error('sgm_refused');
        }
        return fallback.device;
      },
    };
    await assert.rejects(
      prepareWgslPredictor({}, sgmAdapter, validManifest, async () => new Uint8Array(0), () => {}, { maxBatch: 1 }),
      /bind_group_oom/,
    );
    const fStats = fallback.stats();
    assert.equal(fStats.deviceDestroyed, 1);
    assert.ok(fStats.createdBuffers >= 10);
    assert.equal(fStats.destroyedBuffers, fStats.createdBuffers);
  } finally {
    if (prevUsage === undefined) delete globalThis.GPUBufferUsage;
    else globalThis.GPUBufferUsage = prevUsage;
  }
});

test('createCrewScheduler closes predictBatch on inference error without masking the original error', async () => {
  let predictCalls = 0;
  let closeCalls = 0;
  let failedError = null;
  const predict = async () => {
    predictCalls++;
    throw new Error('gpu_inference_fault');
  };
  predict.close = async () => {
    closeCalls++;
    throw new Error('secondary_close_fault');
  };
  let resolveFail;
  const failed = new Promise((r) => { resolveFail = r; });
  const scheduler = createCrewScheduler(
    predict,
    () => {},
    (err) => {
      failedError = err;
      resolveFail();
    },
  );
  scheduler(track('a'));
  for (let i = 1; i <= 16; i++) scheduler(frame('a', i));
  await failed;
  assert.equal(predictCalls, 1);
  assert.equal(closeCalls, 1);
  assert.equal(failedError?.message, 'gpu_inference_fault');
  // Subsequent frames after failure are ignored and do not re-invoke predict or close.
  for (let i = 17; i <= 32; i++) scheduler(frame('a', i));
  await nextTurn();
  assert.equal(predictCalls, 1);
  assert.equal(closeCalls, 1);
});
