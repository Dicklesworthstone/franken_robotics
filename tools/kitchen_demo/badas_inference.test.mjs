import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createBatchPredictor, decodeHeads } from '../../web/static/kitchen/badas_webgpu_worker.mjs';

// Count ownership at the ORT boundary; these are lifecycle tests, not WebGPU
// numerical-parity tests or evidence of a trained checkpoint running.
function runtime(hooks = {}) {
  const tensors = [], sessions = [], loads = [], runs = [], progress = [];
  class Tensor {
    constructor(type, data, dims) {
      hooks.construct?.(type, data, dims);
      Object.assign(this, { type, data, dims, disposals: 0 });
      tensors.push(this);
    }
    async getData() {
      assert.equal(this.disposals, 0, 'read of a disposed tensor');
      await hooks.read?.(this);
      return this.data;
    }
    dispose() {
      assert.equal(++this.disposals, 1, 'tensor disposed more than once');
      this.data = undefined;
    }
  }
  const ort = {
    Tensor,
    InferenceSession: {
      async create(name) {
        await hooks.create?.(name);
        const session = {
          name, releases: 0,
          async run(inputs) {
            for (const value of Object.values(inputs))
              assert.equal(value.disposals, 0, 'inference used a disposed tensor');
            runs.push(name);
            await hooks.run?.(name, inputs);
            if (name !== 'heads.onnx') {
              const value = (inputs.tokens ?? inputs.rgb).data[0];
              return { tokens: new Tensor('float32', Float32Array.of(value), [1, 1]) };
            }
            const heads = headValues(inputs.tokens.data[0]);
            hooks.heads?.(heads);
            return Object.fromEntries(Object.entries(heads).map(([key, data]) =>
              [key, new Tensor('float32', data, [data.length])]));
          },
          async release() {
            await hooks.release?.(name);
            assert.equal(++session.releases, 1, 'session released more than once');
          },
        };
        sessions.push(session);
        return session;
      },
    },
  };
  const graphBytes = async (name) => {
    loads.push(name);
    await hooks.load?.(name);
    return name;
  };
  const blake3 = {
    create() {
      return { update() { return this; }, digest() { return new Uint8Array(32); } };
    },
  };
  return {
    ort, blake3,
    predict: createBatchPredictor(ort, graphBytes, blake3, (packet) => progress.push(packet)),
    tensors, sessions, loads, runs, progress,
    clean() {
      assert.ok(tensors.every((tensor) => tensor.disposals === 1), 'all tensors must be disposed');
      assert.ok(sessions.every((session) => session.releases === 1), 'all sessions must be released');
    },
  };
}

function headValues(value) {
  const controls = new Float32Array(6 * 64 * 2);
  for (let i = 0; i < 64; i++) {
    controls[2 * (3 * 64 + i)] = -0.25;
    controls[2 * (3 * 64 + i) + 1] = 0.125;
  }
  return {
    logits: Float32Array.of(0, 0, 0, 3, 0, 0),
    controls,
    risk_logit: Float32Array.of(0),
    visual_speed: Float32Array.of(2),
    latent: new Float32Array(1408).fill(value),
  };
}

function clip(value = 37, speed = 0.375) {
  const rgb = new Uint8Array(256 * 256 * 3).fill(value);
  const sample = {
    frames: Array.from({ length: 16 }, () => ({ rgb, speed })),
    previous: new Float32Array(1408),
    current: () => sample.active,
    active: true,
  };
  return sample;
}
const nextTurn = () => new Promise((resolve) => setTimeout(resolve, 0));
function deferred() {
  let resolve;
  const promise = new Promise((done) => { resolve = done; });
  return { promise, resolve };
}

test('resident encoder reuses three sessions and only downloads final heads', async () => {
  let reads = 0, drains = 0;
  const rt = runtime({read: () => { reads++; }});
  const sessions = await Promise.all(['stem.onnx', 'encoder.onnx', 'heads.onnx']
    .map(name => rt.ort.InferenceSession.create(name)));
  const layerNumbers = [];
  const resident = {
    prepare(i) {
      layerNumbers.push(i);
      return {session: sessions[i === 0 ? 0 : i === 41 ? 2 : 1]};
    },
    async drain() { drains++; },
  };
  const predict = createBatchPredictor(rt.ort, null, rt.blake3, undefined, resident);
  for (let batch = 0; batch < 2; batch++) {
    const results = await predict([clip(37), clip(91)]);
    assert.notEqual(results[0].channels[0], results[1].channels[0]);
    assert.ok(rt.tensors.every(t => t.disposals === 1));
  }
  assert.equal(reads, 2 * 2 * 5);
  assert.equal(rt.sessions.length, 3);
  assert.equal(rt.runs.filter(name => name === 'encoder.onnx').length, 2 * 2 * 40);
  assert.equal(drains, 84);
  assert.deepEqual(layerNumbers, Array.from({length: 84}, (_, i) => i % 42));
  for (const session of sessions) await session.release();
  rt.clean();
});

test('a resident layer failure disposes every outstanding camera activation', async () => {
  const rt = runtime({run: name => { if (name === 'encoder.onnx') throw Error('device lost'); }});
  const stem = await rt.ort.InferenceSession.create('stem.onnx');
  const layer = await rt.ort.InferenceSession.create('encoder.onnx');
  const predict = createBatchPredictor(rt.ort, null, rt.blake3, undefined, {
    prepare: i => ({session: i === 0 ? stem : layer}), drain: async () => {},
  });
  await assert.rejects(predict([clip(), clip()]), /device lost/);
  await stem.release();
  await layer.release();
  rt.clean();
});

test('a complete shared pass preserves each camera output and releases every ORT resource', async () => {
  const rt = runtime(), first = clip(37, 0.375), second = clip(91, 0.7);
  const results = await rt.predict([first, second]);
  assert.equal(rt.sessions.length, 42);
  assert.equal(rt.runs.length, 84);
  assert.deepEqual(rt.loads, ['stem.onnx', ...Array.from({ length: 40 }, (_, i) => 'layer-' + i + '.onnx'), 'heads.onnx']);
  assert.deepEqual(rt.progress[0], { type: 'checkpoint_progress', phase: 'inference', stage: 'batch-start' });
  assert.deepEqual(rt.progress.at(-1), { type: 'checkpoint_progress', phase: 'inference', stage: 'batch-end' });
  for (const stage of ['graph-read', 'session-create', 'release'])
    assert.deepEqual(rt.progress.filter((p) => p.stage === stage).map((p) => p.graph), rt.loads);
  assert.equal(rt.progress.filter((p) => p.stage === 'run').length, 84);
  for (const [i, sample] of [first, second].entries()) {
    const value = Math.fround((sample.frames[0].rgb[0] / 255 - 0.485) / 0.229);
    const expected = decodeHeads(headValues(value), Math.fround(sample.frames[0].speed), sample.previous);
    assert.deepEqual(results[i], { clipHash: '0'.repeat(64), ...expected });
  }
  rt.clean();
});

test('cancellation between graph layers releases the unconsumed camera activation', async () => {
  const sample = clip();
  const rt = runtime({ release(name) { if (name === 'stem.onnx') sample.active = false; } });
  assert.deepEqual(await rt.predict([sample]), [undefined]);
  assert.equal(rt.sessions.length, 1);
  rt.clean();
});

test('cancellation during inference never reads or retains stale outputs', async () => {
  const sample = clip();
  let reads = 0;
  const rt = runtime({
    run() { sample.active = false; },
    read() { reads++; },
  });
  assert.deepEqual(await rt.predict([sample]), [undefined]);
  assert.equal(reads, 0);
  assert.equal(rt.tensors.length, 2);
  rt.clean();
});

test('cancellation during asynchronous readback does not allocate a replacement activation', async () => {
  const sample = clip();
  const rt = runtime({ read() { sample.active = false; } });
  assert.deepEqual(await rt.predict([sample]), [undefined]);
  assert.equal(rt.tensors.length, 2);
  rt.clean();
});

test('cancelling one camera leaves the other camera able to complete its full graph pass', async () => {
  const first = clip(), second = clip(91, 0.5);
  const rt = runtime({ release(name) { if (name === 'stem.onnx') first.active = false; } });
  const results = await rt.predict([first, second]);
  assert.equal(results[0], undefined);
  assert.equal(results[1].prediction.speed_mps, 0.5);
  assert.equal(rt.sessions.length, 42);
  assert.equal(rt.runs.length, 43);
  rt.clean();
});

test('a failed prefetch waits for pending inference and session release before rejecting', async () => {
  const infer = deferred(), release = deferred();
  let started = false, releasing = false, settled = false;
  const rt = runtime({
    async run() { started = true; await infer.promise; },
    async release() { releasing = true; await release.promise; },
    load(name) { if (name === 'layer-0.onnx') throw Error('prefetch evicted'); },
  });
  const prediction = rt.predict([clip()]);
  const observed = prediction.then(
    () => { settled = true; return null; },
    (error) => { settled = true; return error; },
  );
  await nextTurn();
  const duringInference = { started, settled };
  assert.equal(rt.progress.some((p) => p.stage === 'batch-end'), false);
  infer.resolve();
  await nextTurn();
  const duringRelease = { releasing, settled };
  assert.equal(rt.progress.some((p) => p.stage === 'batch-end'), false);
  release.resolve();
  const error = await observed;
  assert.deepEqual(duringInference, { started: true, settled: false });
  assert.deepEqual(duringRelease, { releasing: true, settled: false });
  assert.match(error.message, /prefetch evicted/);
  assert.equal(rt.progress.at(-1).stage, 'batch-end');
  rt.clean();
});

test('a layer failure drains a pending graph read and takes deterministic error precedence', async () => {
  const prefetch = deferred();
  let settled = false;
  const rt = runtime({
    run() { throw Error('inference failed'); },
    async load(name) {
      if (name === 'layer-0.onnx') {
        await prefetch.promise;
        throw Error('prefetch failed');
      }
    },
  });
  const observed = rt.predict([clip()]).then(
    () => { settled = true; return null; },
    (error) => { settled = true; return error; },
  );
  await nextTurn();
  const beforeDrain = settled;
  assert.equal(rt.progress.some((p) => p.stage === 'batch-end'), false);
  prefetch.resolve();
  const error = await observed;
  assert.equal(beforeDrain, false);
  assert.equal(error.message, 'inference failed');
  assert.equal(rt.progress.at(-1).stage, 'batch-end');
  rt.clean();
});

test('failed session creation releases activations retained by the preceding layer', async () => {
  const rt = runtime({ create(name) { if (name === 'layer-0.onnx') throw Error('session creation failed'); } });
  await assert.rejects(rt.predict([clip(), clip(91)]), /session creation failed/);
  assert.equal(rt.sessions.length, 1);
  rt.clean();
});

test('input construction, output readback, invalid heads and release failures all clean up', async () => {
  const cases = [
    { construct(type, data, dims) { if (dims.length === 1) throw Error('sensor allocation failed'); } },
    { read() { throw Error('readback failed'); } },
    { heads(values) { values.latent = Float32Array.of(1); } },
    { release(name) { if (name === 'layer-0.onnx') throw Error('release failed'); } },
  ];
  for (const [i, hooks] of cases.entries()) {
    const rt = runtime(hooks);
    await assert.rejects(rt.predict([clip(), clip(91)]),
      [/sensor allocation failed/, /readback failed/, /Invalid checkpoint output latent/, /release failed/][i]);
    assert.ok(rt.tensors.every((tensor) => tensor.disposals === 1), 'failure must not leave live tensors');
    if (i !== 3) rt.clean();
    else {
      assert.equal(rt.sessions[0].releases, 1);
      assert.equal(rt.sessions.length, 2);
    }
  }
});

test('empty and already-cancelled batches never load a graph or create an ORT session', async () => {
  const rt = runtime(), sample = clip();
  sample.active = false;
  assert.deepEqual(await rt.predict([]), []);
  assert.deepEqual(await rt.predict([sample]), [undefined]);
  assert.deepEqual(rt.loads, []);
  rt.clean();
});

test('a synchronously throwing graph reader also drains the started inference', async () => {
  const infer = deferred();
  let started = false, settled = false;
  const rt = runtime({ async run() { started = true; await infer.promise; } });
  const predict = createBatchPredictor(rt.ort, (name) => {
    if (name === 'layer-0.onnx') throw Error('synchronous graph failure');
    return name;
  }, rt.blake3);
  const observed = predict([clip()]).then(
    () => { settled = true; return null; },
    (error) => { settled = true; return error; },
  );
  await nextTurn();
  const beforeDrain = { started, settled };
  infer.resolve();
  const error = await observed;
  await nextTurn();
  assert.deepEqual(beforeDrain, { started: true, settled: false });
  assert.equal(error.message, 'synchronous graph failure');
  rt.clean();
});

test('a stalled operation sends no artificial progress and cancellation waits for its drain', async () => {
  for (const [hook, stage] of [
    ['load', 'graph-read'], ['create', 'session-create'], ['run', 'run'],
    ['read', 'readback'], ['release', 'release'],
  ]) {
    const pending = deferred(), sample = clip();
    let reached = false, settled = false;
    const rt = runtime({
      async [hook]() {
        if (reached) return;
        reached = true;
        await pending.promise;
      },
    });
    const prediction = rt.predict([sample]).finally(() => { settled = true; });
    try {
      await nextTurn();
      assert.equal(reached, true, hook + ' reached the controlled stall');
      assert.ok(rt.progress.some((p) => p.stage === stage), hook + ' reported its operation');
      const count = rt.progress.length;
      await nextTurn();
      assert.equal(rt.progress.length, count, hook + ' must not emit a heartbeat');
      sample.active = false;
      await nextTurn();
      assert.equal(settled, false, hook + ' still owns its pending operation');
      assert.equal(rt.progress.some((p) => p.stage === 'batch-end'), false);
    } finally {
      sample.active = false;
      pending.resolve();
    }
    assert.deepEqual(await prediction, [undefined]);
    assert.equal(rt.progress.at(-1).stage, 'batch-end');
    rt.clean();
  }
});
