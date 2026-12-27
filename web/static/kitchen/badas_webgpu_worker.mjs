/** Dedicated on-device BADAS 3.10.0 worker. init supplies a pinned same-origin manifest, followed by frob.kitchen.crew/1 packets. */
import {checkEncoder, prepareEncoder} from './badas_encoder.mjs';
import {
  WGSL_GRAPH_NAMES,
  WGSL_SCHEMA,
  checkWgslManifest,
  prepareWgslPredictor,
} from './badas_wgsl_engine.mjs';

const CHECKPOINT = 'ef0e12517cbea460e644e8aa6153f52923306b1cc7651fc74ed5551688c011c7';
const FP32_MANIFEST = '18889600c80a136f3fc54ce32e39c4151d37d20e89d4ffb3ae6c7dc9330320d6';
const MODEL = 'empiricearth/badas-3.0@3.10.0';
const PIXELS = 256 * 256,
  FRAME_BYTES = 3 * PIXELS,
  CLIP = 16;
const GRAPH_NAMES = [
  'stem.onnx',
  ...Array.from({ length: 40 }, (_, i) => 'layer-' + i + '.onnx'),
  'heads.onnx',
];
const PACKED_NAMES = [
  'stem.onnx', 'heads.onnx', 'encoder.onnx', 'encoder-f16.onnx',
  ...Array.from({length: 40}, (_, i) => 'layer-' + i),
];
const SHA = /^[a-f0-9]{64}$/;
const finite = Number.isFinite;
const integer = Number.isSafeInteger;
const hex = (bytes) => Array.from(bytes, (n) => n.toString(16).padStart(2, '0')).join('');
const hash = async (bytes) => hex(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)));

function progress(post, phase, stage, graph, robotId) {
  post({ type: 'checkpoint_progress', phase, stage,
    ...(graph && { graph }), ...(robotId && { robot_id: robotId }) });
}

function sameOrigin(path, base) {
  const u = new URL(path, base);
  if (u.origin !== new URL(base).origin || u.username || u.password)
    throw Error('Expected a same-origin model asset');
  return u.href;
}

class InvalidAsset extends Error {}

async function download(url, limit, exact, label, signal, progress, idleMs = 120_000) {
  const bytes = new Uint8Array(limit);
  let offset = 0, reported = 0;
  for (let attempt = 0; ; attempt++) {
    signal?.throwIfAborted();
    const start = exact && offset < limit ? offset : 0;
    let delayMs = 250 * 2 ** attempt;
    // A 24 MiB piece can take longer than two minutes. A wall-clock
    // timeout would repeatedly restart a healthy transfer on a server
    // without Range support. Keep just one timer per active request.
    const timeout = new AbortController();
    let lastByte = performance.now();
    let timer = setTimeout(function checkIdle() {
      const remaining = lastByte + idleMs - performance.now();
      if (remaining > 0) timer = setTimeout(checkIdle, remaining);
      else timeout.abort(new DOMException('Model download stalled', 'TimeoutError'));
    }, idleMs);
    try {
      const response = await fetch(url, {
        redirect: 'error',
        credentials: 'omit',
        signal: signal ? AbortSignal.any([signal, timeout.signal]) : timeout.signal,
        headers: start ? { Range: 'bytes=' + start + '-' } : {},
      });
      const range = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(response.headers.get('Content-Range') ?? '');
      if (
        response.status === 206 &&
        exact &&
        range &&
        Number(range[1]) === start &&
        Number(range[2]) === limit - 1 &&
        Number(range[3]) === limit
      ) {
        offset = start;
      } else if (response.status === 200) {
        // Some static hosts ignore Range and return a complete fresh copy.
        offset = 0;
      } else {
        await response.body?.cancel();
        if ([408, 425, 429].includes(response.status) || response.status >= 500) {
          const retryAfter = response.headers.get('Retry-After');
          if (retryAfter && /^\d+$/.test(retryAfter))
            delayMs = Math.max(delayMs, Math.min(8000, Number(retryAfter) * 1000));
          throw Error('HTTP ' + response.status);
        }
        throw new InvalidAsset(response.status === 206 ? 'Invalid Content-Range' : 'HTTP ' + response.status);
      }
      if (!response.body) throw Error('Response has no body');
      const reader = response.body.getReader();
      try {
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          if (value.length > limit - offset) {
            await reader.cancel();
            throw new InvalidAsset('Oversized asset');
          }
          bytes.set(value, offset);
          offset += value.length;
          if (value.length) lastByte = performance.now();
          // A packed layer can take minutes on a slow connection. Send
          // bounded progress even if a server ignores a retried Range.
          if (progress && offset < limit && offset - reported >= 1024 * 1024) {
            reported = offset;
            progress(offset);
          }
        }
      } finally {
        reader.releaseLock();
      }
      if (exact && offset !== limit) throw Error('Incomplete response: ' + offset + '/' + limit + ' bytes');
      return bytes.subarray(0, offset);
    } catch (error) {
      signal?.throwIfAborted();
      if (error instanceof InvalidAsset || attempt >= 3)
        throw Error(label + ' (' + new URL(url).pathname + '): ' + error.message, { cause: error });
      await new Promise((resolve) => setTimeout(resolve, delayMs));
    } finally {
      clearTimeout(timer);
    }
  }
}

export async function downloadGraph(g, name, url, progress, idleMs) {
  // Most packed layers are already one part. Transfer ownership of that
  // allocation directly, avoiding another layer-sized copy.
  let graph = g.parts.length === 1 ? undefined : new Uint8Array(g.bytes);
  const group = new AbortController();
  let offset = 0, reported = 0;
  function report(n) {
    if (n <= reported) return;
    reported = n;
    progress(n);
  }
  // Keep at most two 24 MiB network pieces beside the one graph being assembled.
  for (let i = 0; i < g.parts.length; i += 2) {
    const pending = [0, 0];
    const chunks = await Promise.all(
      g.parts
        .slice(i, i + 2)
        .map((part, j) =>
          download(
            sameOrigin(part.url, url),
            part.bytes,
            true,
            name + ' part ' + (i + j + 1) + '/' + g.parts.length,
            group.signal,
            n => {
              pending[j] = n;
              report(offset + pending[0] + pending[1]);
            },
            idleMs,
          ),
        ),
    ).catch((error) => {
      group.abort(error);
      throw error;
    });
    for (const chunk of chunks) {
      if (graph) graph.set(chunk, offset);
      else graph = chunk;
      offset += chunk.length;
      report(offset);
    }
  }
  if (offset !== g.bytes || (await hash(graph)) !== g.sha256) throw Error('Model weights failed SHA-256 for ' + name);
  return graph;
}

export function validateManifest(m) {
  const wgsl = m?.schema === WGSL_SCHEMA;
  const packed = m?.schema === 'frob.badas.webgpu/2';
  const names = wgsl ? WGSL_GRAPH_NAMES : packed ? PACKED_NAMES : GRAPH_NAMES;
  if (
    (wgsl || packed
      ? m.source_sha256 !== FP32_MANIFEST
      : m?.schema !== 'frob.badas.webgpu/1' || m.precision !== 'fp32') ||
    m.model_id !== MODEL ||
    m.checkpoint_sha256 !== CHECKPOINT ||
    !m.graphs ||
    Object.keys(m.graphs).length !== names.length
  )
    throw Error('Expected the released FP32 BADAS 3.10.0 graph set or its pinned quantized export');
  if (wgsl) checkWgslManifest(m);
  else if (packed) checkEncoder(m);
  for (const name of names) {
    const g = m.graphs[name];
    if (
      !g ||
      !SHA.test(g.sha256) ||
      !integer(g.bytes) ||
      g.bytes <= 0 ||
      g.bytes > 128 * 1024 ** 2 ||
      !Array.isArray(g.parts) ||
      !g.parts.length ||
      g.parts.length > 128 ||
      g.parts.some(
        (p) =>
          !p || typeof p.url !== 'string' || !integer(p.bytes) || p.bytes < 1 || p.bytes > 24 * 1024 ** 2,
      ) ||
      g.parts.reduce((sum, p) => sum + p.bytes, 0) !== g.bytes
    )
      throw Error('Invalid model graph ' + name);
  }
  return m;
}

export async function loadModel(message, post) {
  if (!SHA.test(message.manifest_sha256) || typeof message.manifest_url !== 'string')
    throw Error('A pinned browser model manifest is required');
  const url = sameOrigin(message.manifest_url, self.location.href);
  progress(post, 'loading', 'manifest');
  const manifestBytes = await download(url, 1024 * 1024, false, 'Model manifest');
  if ((await hash(manifestBytes)) !== message.manifest_sha256) throw Error('Model manifest SHA-256 mismatch');
  const manifest = validateManifest(JSON.parse(new TextDecoder().decode(manifestBytes)));
  const {graphs} = manifest;
  const wgsl = manifest.schema === WGSL_SCHEMA;
  const packed = manifest.schema === 'frob.badas.webgpu/2';
  progress(post, 'loading', 'adapter');
  const adapter = await navigator.gpu?.requestAdapter({powerPreference: 'high-performance'});
  if (!adapter) throw Error('This browser did not provide a WebGPU adapter');
  progress(post, 'loading', 'runtime');
  const runtime = new URL('./badas-runtime/', import.meta.url);
  const ort = await import(new URL('ort.webgpu.min.mjs', runtime).href);
  const { blake3 } = await import(new URL('blake3.mjs', runtime).href);
  const { loadRuntimeWasm } = await import(new URL('load-wasm.mjs', runtime).href);
  ort.env.wasm.wasmPaths = runtime.href;
  ort.env.wasm.wasmBinary = await loadRuntimeWasm();
  ort.env.wasm.numThreads = 1;
  if (typeof caches === 'undefined') {
    throw Error('Browser Cache Storage is unavailable in this context — BADAS 3.0 needs persistent site storage.');
  }
  let cache;
  try {
    progress(post, 'loading', 'cache-open');
    cache = await caches.open('frob-badas-webgpu-v1');
  } catch (error) {
    throw Error(
      `Browser Cache Storage could not be opened: ${error && typeof error === 'object' && 'message' in error ? error.message : String(error)}`,
      { cause: error },
    );
  }
  const cacheKey = (g) => new URL('./.badas-graphs/' + g.sha256, self.location.href).href;
  let total = Object.values(graphs).reduce((n, graph) => n + graph.bytes, 0);
  let received = 0;
  async function acquire(name) {
    // The two small encoder templates are alternatives, chosen by device.
    if (name === 'encoder.onnx' || name === 'encoder-f16.onnx')
      total -= graphs[name === 'encoder.onnx' ? 'encoder-f16.onnx' : 'encoder.onnx'].bytes;
    const g = graphs[name],
      key = cacheKey(g);
    let previous = 0;
    const reportBytes = offset => {
      if (offset === previous) return;
      received += offset - previous;
      previous = offset;
      post({type: 'loading', graph: name, loaded_bytes: received, total_bytes: total});
    };
    progress(post, 'loading', 'cache-check', name);
    const cached = await cache.match(key);
    let graph;
    if (cached) {
      const stored = await cached.arrayBuffer();
      if (stored.byteLength === g.bytes && (await hash(stored)) === g.sha256)
        graph = new Uint8Array(stored);
    }
    if (!graph) {
      progress(post, 'loading', 'download', name);
      graph = await downloadGraph(g, name, url, reportBytes);
      try {
        progress(post, 'loading', 'cache-write', name);
        await cache.put(key, new Response(graph));
      } catch (error) {
        const isQuota = Boolean(error && typeof error === 'object' && error.name === 'QuotaExceededError');
        const detail = error && typeof error === 'object' && 'message' in error ? error.message : String(error);
        const message = isQuota
          ? `Browser storage is full. BADAS 3.0 needs ${(total / 1e9).toFixed(2)} GB of site storage. Continue with nominal SE(3) control or open on desktop.`
          : `Could not cache ${name} in browser storage: ${detail}`;
        throw Error(message, { cause: error });
      }
    }
    reportBytes(g.bytes);
    return graph;
  }

  if (wgsl) {
    const predictor = await prepareWgslPredictor(
      ort, adapter, manifest, acquire,
      (stage, graph) => progress(post, 'loading', stage, graph),
      {maxBatch: message.realtime === true ? 1 : 4},
    );
    const report = (stage, graph, robotId) => progress(post, 'inference', stage, graph, robotId);
    const predict = async (clips) => {
      const jobs = clips.map((clip) => ({ ...clip, speed: Math.fround(clip.frames.at(-1).speed) }));
      report('batch-start');
      try {
        if (!jobs.some((job) => job.current())) return jobs.map(() => undefined);
        return await predictor.runBatch(jobs, {
          normalize, clipBlake3, decodeHeads, blake3, onStage: report,
        });
      } finally {
        report('batch-end');
      }
    };
    predict.close = predictor.close;
    predict.precision = predictor.precision;
    return predict;
  }
  if (packed) {
    const resident = await prepareEncoder(ort, manifest, acquire,
      (stage, graph) => progress(post, 'loading', stage, graph), message.arithmetic === 'f16');
    const predict = createBatchPredictor(ort, null, blake3, post, resident);
    predict.close = resident.close;
    predict.precision = resident.precision;
    return predict;
  }
  for (const name of GRAPH_NAMES) await acquire(name);

  async function graphBytes(name) {
    const cached = await cache.match(cacheKey(graphs[name]));
    if (!cached) throw Error('Browser storage evicted ' + name + '. Reload the model to continue.');
    const bytes = await cached.arrayBuffer();
    if (bytes.byteLength !== graphs[name].bytes || (await hash(bytes)) !== graphs[name].sha256)
      throw Error('Cached model weights failed SHA-256 for ' + name);
    return new Uint8Array(bytes);
  }

  return createBatchPredictor(ort, graphBytes, blake3, post);
}

/** Run a shared graph pass while retaining ownership of every camera activation. */
export function createBatchPredictor(ort, graphBytes, blake3, post = () => {}, resident) {
  const report = (stage, graph, robotId) => progress(post, 'inference', stage, graph, robotId);
  async function readGraph(name) {
    report('graph-read', name);
    return graphBytes(name);
  }

  function releaseTokens(job) {
    const tokens = job.tokens;
    job.tokens = undefined;
    tokens?.dispose();
  }

  // A graph is much larger than its activations. Read and verify each set of
  // weights once, then run every ready camera through that session separately.
  async function runLayer(bytes, name, jobs, prepared) {
    if (!prepared) report('session-create', name);
    const session = prepared?.session ?? await ort.InferenceSession.create(bytes, {
      executionProviders: ['webgpu'],
      graphOptimizationLevel: 'all',
    });
    try {
      for (const job of jobs) {
        if (!job.current()) {
          releaseTokens(job);
          continue;
        }
        const inputs = {};
        let values;
        try {
          if (job.tokens) {
            inputs.tokens = job.tokens;
            job.tokens = undefined;
          } else {
            inputs.rgb = new ort.Tensor('float32', normalize(job.frames), [1, 3, 16, 256, 256]);
          }
          if (name === 'heads.onnx') {
            inputs.sensor_speed = new ort.Tensor('float32', Float32Array.of(job.speed), [1]);
          }
          report('run', name, job.camera?.id);
          values = await session.run(prepared?.inputs ? {...prepared.inputs, ...inputs} : inputs);
          if (!job.current()) continue;
          if (name === 'heads.onnx') {
            const heads = {};
            for (const [key, tensor] of Object.entries(values)) {
              report('readback', name, job.camera?.id);
              heads[key] = (await tensor.getData()).slice();
            }
            if (job.current()) {
              job.result = {
                clipHash: clipBlake3(job.frames, blake3),
                ...decodeHeads(heads, job.speed, job.previous),
              };
            }
          } else if (prepared) {
            // Ownership moves to this camera until its next layer consumes
            // the tensor. No CPU readback of the 2048 x 1408 tokens.
            job.tokens = values.tokens ?? values.next;
            if (!job.tokens) throw Error('Missing BADAS activation at ' + name);
          } else {
            const tokens = values.tokens ?? values.next;
            report('readback', name, job.camera?.id);
            const data = await tokens.getData();
            if (job.current()) job.tokens = new ort.Tensor(tokens.type, data.slice(), tokens.dims);
          }
        } finally {
          for (const tensor of new Set([...Object.values(inputs), ...Object.values(values ?? {})]))
            if (tensor !== job.tokens) tensor.dispose();
        }
      }
    } finally {
      if (!prepared) {
        report('release', name);
        await session.release();
      }
    }
  }

  return async (clips) => {
    const jobs = clips.map((clip) => ({ ...clip, speed: Math.fround(clip.frames.at(-1).speed) }));
    report('batch-start');
    try {
      if (!jobs.some((job) => job.current())) return jobs.map(() => undefined);
      let bytes = resident ? undefined : await readGraph(GRAPH_NAMES[0]);
      for (const [i, name] of GRAPH_NAMES.entries()) {
        if (!jobs.some((job) => job.current())) break;
        if (resident) {
          await runLayer(undefined, name, jobs, resident.prepare(i));
          await resident.drain();
          continue;
        }
        const next = GRAPH_NAMES[i + 1];
        // A failed prefetch must not return control to the scheduler while the
        // current session still owns GPU work or input/output tensors.
        const [ran, loaded] = await Promise.allSettled([
          runLayer(bytes, name, jobs),
          next ? Promise.resolve().then(() => readGraph(next)) : undefined,
        ]);
        if (ran.status === 'rejected') throw ran.reason;
        if (loaded.status === 'rejected') throw loaded.reason;
        bytes = loaded.value;
      }
      return jobs.map((job) => job.result);
    } finally {
      // Cancellation between layers, failed session creation and failed
      // prefetches can all leave an unconsumed activation on a camera.
      for (const job of jobs) releaseTokens(job);
      report('batch-end');
    }
  };
}

function normalize(frames) {
  const x = new Float32Array(CLIP * FRAME_BYTES),
    means = [0.485, 0.456, 0.406],
    std = [0.229, 0.224, 0.225];
  for (let t = 0; t < CLIP; t++)
    for (let c = 0; c < 3; c++) {
      const offset = (c * CLIP + t) * PIXELS,
        pixels = frames[t].rgb;
      for (let i = 0; i < PIXELS; i++) x[offset + i] = (pixels[3 * i + c] / 255 - means[c]) / std[c];
    }
  return x;
}

/** Match the released worker's BLAKE3 of the uint8 (16,256,256,3) NPY, including its v1 header. */
export function clipBlake3(frames, blake3) {
  const dict = "{'descr': '|u1', 'fortran_order': False, 'shape': (16, 256, 256, 3), }";
  const padding = (64 - ((10 + dict.length + 1) % 64)) % 64,
    header = new Uint8Array(10 + dict.length + padding + 1);
  header.set([0x93, 78, 85, 77, 80, 89, 1, 0, header.length - 10, 0]);
  header.set(new TextEncoder().encode(dict + ' '.repeat(padding) + '\n'), 10);
  const digest = blake3.create().update(header);
  for (const f of frames) digest.update(f.rgb);
  return hex(digest.digest());
}

export function decodeHeads(out, speed, previous) {
  for (const [key, size] of Object.entries({
    logits: 6,
    controls: 6 * 64 * 2,
    risk_logit: 1,
    visual_speed: 1,
    latent: 1408,
  })) {
    if (out[key]?.length !== size || !out[key].every(finite)) throw Error('Invalid checkpoint output ' + key);
  }
  const max = Math.max(...out.logits),
    mode = out.logits.indexOf(max);
  const weights = Array.from(out.logits, (l) => Math.exp(l - max)),
    total = weights.reduce((a, b) => a + b, 0);
  const controlPlan = [];
  const paths = Array.from({ length: 6 }, (_, k) => {
    let x = 0,
      y = 0,
      h = 0,
      v = speed;
    return Array.from({ length: 64 }, (_, t) => {
      const i = 2 * (k * 64 + t),
        a = out.controls[i],
        kappa = out.controls[i + 1];
      x += 0.1 * v * Math.cos(h);
      y += 0.1 * v * Math.sin(h);
      const steering = 0.1 * v * kappa;
      h += steering;
      v = Math.max(0, v + 0.1 * a);
      if (k === mode)
        controlPlan.push({
          accel_mps2: a,
          curvature_inv_m: kappa,
          steering_rad: steering,
          target_speed_mps: v,
        });
      return [x, y];
    });
  });
  const channels = out.latent,
    groups = Array(16).fill(0);
  let sum = 0,
    squares = 0,
    delta = 0;
  for (let i = 0; i < channels.length; i++) {
    const v = channels[i];
    sum += v;
    squares += v * v;
    groups[Math.floor(i / 88)] += v * v;
    if (previous) delta += (v - previous[i]) ** 2;
  }
  return {
    channels,
    prediction: {
      model_source: 'badas3-webgpu',
      model_id: MODEL,
      device: 'webgpu',
      risk_logit: out.risk_logit[0],
      collision_risk: 1 / (1 + Math.exp(-out.risk_logit[0])),
      speed_source: 'sensor',
      speed_mps: speed,
      visual_speed_mps: out.visual_speed[0],
      trajectory_xy: paths,
      trajectory_mode_probs: weights.map((w) => w / total),
      trajectory_best_mode: mode,
      control_plan: controlPlan,
      control_dt_s: 0.1,
      steering_rad: controlPlan[0].steering_rad,
      accel_mps2: controlPlan[0].accel_mps2,
      latent_norm: Math.sqrt(squares),
      latent_delta: Math.sqrt(delta),
      latent_groups: groups.map((s) => Math.sqrt(s / 88)),
      latent_summary: {
        tap: 'pool',
        count: 1408,
        mean: sum / 1408,
        rms: Math.sqrt(squares / 1408),
        min: Math.min(...channels),
        max: Math.max(...channels),
      },
    },
  };
}

/** One waiting window per robot. Replacing a queued window keeps its turn. */
export function createCrewScheduler(predictBatch, post, fail, {realtime = false, manifestSha256} = {}) {
  const cameras = new Map(),
    generations = new Map(),
    queue = new Set();
  let running = false,
    failed = false,
    inferenceCount = 0,
    lastServed,
    joinTimer;

  function schedule() {
    if (running || failed) return;
    // Eye readbacks for one exposure can complete on different event turns.
    // Never hold a complete clip indefinitely for a paused or removed camera.
    if (!realtime && Array.from(cameras.values()).some((c) => !c.pending && c.frames.length === CLIP - 1)) {
      joinTimer ??= setTimeout(drain, 400);
    } else {
      void drain();
    }
  }

  function takeClip(camera) {
    const { frames: completed, completedAt } = camera.pending;
    // A live eye can acquire more exposures while a peer uses the GPU.
    // Carry its turn forward to the newest consecutive window. The pending
    // and partial windows are both discarded on any clock or identity gap.
    const frames = realtime && camera.frames.length
      ? completed.slice(camera.frames.length).concat(camera.frames) : completed;
    camera.pending = null;
    queue.delete(camera);
    const current = () => cameras.get(camera.id) === camera && frames[0].seq > camera.interrupted;
    return { camera, frames, completedAt, current, previous: camera.previous };
  }

  async function drain() {
    clearTimeout(joinTimer);
    joinTimer = undefined;
    if (running || failed) return;
    running = true;
    try {
      while (queue.size) {
        const roster = Array.from(cameras.values());
        const start = roster.indexOf(lastServed) + 1;
        const ready = [...roster.slice(start), ...roster.slice(0, start)].filter(camera => queue.has(camera));
        // With resident weights a live camera can return immediately after
        // its own pass. Lockstep keeps the full synchronized crew batch.
        const clips = (realtime ? ready.slice(0, 1) : ready).map(takeClip);
        lastServed = clips.at(-1).camera;
        const started = performance.now();
        const results = await predictBatch(clips);
        for (const [i, clip] of clips.entries()) {
          if (!clip.current()) continue;
          const result = results[i];
          if (!result) throw Error('Missing BADAS prediction for ' + clip.camera.id);
          const { camera, frames } = clip;
          const first = frames[0],
            last = frames.at(-1);
          camera.previous = result.channels;
          camera.count++;
          post({
            type: 'crew_prediction',
            robot_id: camera.id,
            generation: camera.generation,
            prediction: {
              ...result.prediction,
              ...(manifestSha256 && {manifest_sha256: manifestSha256, precision: predictBatch.precision ?? 'fp32'}),
              clip_blake3: result.clipHash,
              frame_seq: last.seq,
              capture_time_s: last.time,
              exposure_tick: last.tick,
              window_first_seq: first.seq,
              window_start_s: first.time,
              window_first_exposure_tick: first.tick,
              window_fill: CLIP,
              batch_size: clips.length,
              latency_ms: performance.now() - started,
              queue_ms: started - clip.completedAt,
              robot_inference_count: camera.count,
              inference_count: ++inferenceCount,
            },
          });
        }
      }
    } catch (error) {
      failed = true;
      queue.clear();
      cameras.clear();
      await Promise.resolve(predictBatch.close?.()).catch(() => {});
      fail(error);
    } finally {
      running = false;
    }
  }

  return (message) => {
    if (failed) return;
    const id = message?.robot_id,
      gen = message?.generation,
      seq = message?.frame_seq;
    const reject = (reason) =>
      post({ type: 'crew_reject', robot_id: id, generation: gen, frame_seq: seq, reason });
    if (typeof id !== 'string' || !/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,95}$/.test(id) || !integer(gen) || gen < 1)
      return reject('invalid');
    const camera = cameras.get(id);
    if (message.type === 'crew_track') {
      if (camera?.generation === gen) return;
      if (gen <= (generations.get(id) ?? 0)) return reject('late');
      if (!camera && cameras.size >= 8) return reject('capacity');
      if (camera) queue.delete(camera);
      generations.set(id, gen);
      cameras.set(id, {
        id,
        generation: gen,
        frames: [],
        pending: null,
        previous: null,
        last: null,
        interrupted: 0,
        count: 0,
      });
      return;
    }
    if (!camera) return reject('untracked');
    if (camera.generation !== gen) return reject(gen < camera.generation ? 'late' : 'mixed');
    if (message.type === 'crew_untrack') {
      cameras.delete(id);
      queue.delete(camera);
      return;
    }
    const time = message.capture_time_s,
      tick = message.exposure_tick,
      speed = message.sensor_speed_mps;
    if (
      message.type !== 'crew_fpv' ||
      !integer(seq) ||
      seq < 1 ||
      !finite(time) ||
      time < 0 ||
      !integer(tick) ||
      tick < 0 ||
      !finite(speed) ||
      speed < 0 ||
      speed > 8 ||
      message.width !== 256 ||
      message.height !== 256 ||
      typeof message.rgb_base64 !== 'string' ||
      message.rgb_base64.length !== (FRAME_BYTES * 4) / 3
    )
      return reject('invalid');
    const last = camera.last;
    if (last && (seq <= last.seq || time < last.time || tick < last.tick)) return reject('late');
    let rgb;
    try {
      if (typeof Uint8Array.fromBase64 === 'function') {
        rgb = Uint8Array.fromBase64(message.rgb_base64);
      } else {
        const binary = atob(message.rgb_base64);
        rgb = new Uint8Array(binary.length);
        for (let i = 0; i < rgb.length; i++) rgb[i] = binary.charCodeAt(i);
      }
    } catch {
      return reject('invalid');
    }
    if (rgb.length !== FRAME_BYTES) return reject('invalid');
    camera.last = { seq, time, tick };
    if (last && (last.time === time || last.tick === tick)) {
      camera.frames = [];
      camera.pending = null;
      camera.previous = null;
      queue.delete(camera);
      camera.interrupted = seq;
      return reject('frozen');
    }
    if (
      last &&
      (seq !== last.seq + 1 || tick !== last.tick + 4 || Math.abs(time - last.time - 0.125) > 1e-6)
    ) {
      camera.frames = [];
      camera.pending = null;
      camera.previous = null;
      queue.delete(camera);
      camera.interrupted = seq - 1;
      post({ type: 'crew_restart', robot_id: id, generation: gen, frame_seq: seq });
    }
    camera.frames.push({ rgb, seq, time, tick, speed });
    if (camera.frames.length !== CLIP) return;
    if (camera.pending)
      post({
        type: 'crew_drop',
        robot_id: id,
        generation: gen,
        frame_seq: camera.pending.frames.at(-1).seq,
        reason: 'stale',
      });
    camera.pending = { frames: camera.frames, completedAt: performance.now() };
    camera.frames = [];
    queue.add(camera);
    schedule();
  };
}

if (typeof DedicatedWorkerGlobalScope !== 'undefined' && self instanceof DedicatedWorkerGlobalScope) {
  let state = 'cold',
    handle;
  const post = (p) => self.postMessage(p);
  const fail = (error) => {
    state = 'failed';
    post({ type: 'error', error: error instanceof Error ? error.message : String(error) });
  };
  self.onmessage = (event) => {
    const packet = event.data;
    if (packet?.type === 'init') {
      if (state !== 'cold') return;
      state = 'loading';
      loadModel(packet, post)
        .then((predict) => {
          handle = createCrewScheduler(predict, post, fail, {
            realtime: packet.realtime === true && !!predict.precision,
            manifestSha256: packet.manifest_sha256,
          });
          state = 'ready';
          post({
            type: 'ready',
            mode: 'nexar-hf',
            model_source: 'badas3-webgpu',
            model_id: MODEL,
            device: 'webgpu',
            precision: predict.precision ?? 'fp32',
            manifest_sha256: packet.manifest_sha256,
            checkpoint_sha256: CHECKPOINT,
            crew: {
              protocol: 'frob.kitchen.crew/1',
              window_frames: 16,
              fps: 8,
              width: 256,
              height: 256,
              max_robots: 8,
            },
          });
        })
        .catch(fail);
    } else if (state === 'ready') handle(packet);
  };
}
