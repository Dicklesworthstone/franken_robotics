import assert from 'node:assert/strict';
import { once } from 'node:events';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { BadasPipe, frameSize, windowSize, selectedControlPlan, validateBadasDevice, predictionSource } from './badas_pipe.mjs';

const pixels = frameSize * frameSize;
const rgbBytes = pixels * 3;

test('native controls integrate speed in m/s and signed heading over each model interval', () => {
  const plan = selectedControlPlan([[-2, .5], [-1, -.5], [2, 1], [0, -.5]], .1, .1);
  assert.deepEqual(plan.map(s => s.target_speed_mps), [0, 0, .2, .2]);
  assert.deepEqual(plan.map(s => s.accel_mps2), [-2,-1,2,0]);
  assert(Math.abs(plan[0].steering_rad - .005) < 1e-12);
  assert.equal(Math.abs(plan[1].steering_rad), 0);
  assert.equal(plan[2].steering_rad, 0);
  assert(Math.abs(plan[3].steering_rad + .01) < 1e-12);
});

test('native inference devices accept explicit backends and reject invalid selectors before startup', async () => {
  for (const device of ['auto', 'cpu', 'mps', 'cuda', 'cuda:0', 'cuda:23', 'cuda:2147483647']) {
    assert.equal(validateBadasDevice(device), device);
  }
  for (const device of ['', 'AUTO', 'vulkan', 'mps:0', 'cuda:-1', 'cuda:01', 'cuda:1.5', 'cuda:2147483648', null, 1]) {
    assert.throws(() => validateBadasDevice(device), /--wm-device/);
    await assert.rejects(BadasPipe.start('synthetic', {device}), /--wm-device/);
  }
});

test('prediction sources follow the actual loaded device without relabeling synthetic output', () => {
  for (const [device, source] of [['cpu', 'badas3-cpu'], ['mps', 'badas3-mps'], ['mps:0', 'badas3-mps'], ['cuda', 'badas3-cuda'], ['cuda:3', 'badas3-cuda']]) {
    assert.equal(predictionSource('nexar-hf', device), source);
  }
  assert.equal(predictionSource('synthetic', 'cpu'), 'synthetic');
  for (const device of ['auto', 'vulkan', 'cuda:-1', 'cuda:01', 'cuda:2147483648', undefined, null, ['cuda:0']]) {
    assert.throws(() => predictionSource('nexar-hf', device), /invalid inference device/);
  }
  assert.throws(() => predictionSource('synthetic', 'mps'), /invalid inference device/);
});

test('shipped Python worker receives selected devices while synthetic inference reports CPU', {timeout: 30_000}, async t => {
  const previous = process.env.BADAS3_DEVICE;
  process.env.BADAS3_DEVICE = 'cuda:3';
  try {
    for (const options of [{}, {device: 'cpu'}]) {
      const pipe = await BadasPipe.start('synthetic', options);
      t.after(() => pipe.close());
      const deadline = performance.now() + 15_000;
      while (pipe.device === null) {
        if (pipe.error) assert.fail(pipe.error);
        assert.ok(performance.now() < deadline, 'worker describe handshake timed out');
        await delay(10);
      }
      const expected = options.device ?? 'cuda:3';
      assert.equal(pipe.requestedDevice, expected);
      const args = pipe.worker.proc.spawnargs;
      assert.equal(args[args.indexOf('--device') + 1], expected);
      assert.equal(pipe.device, 'cpu');
      await pipe.close();
    }
  } finally {
    if (previous === undefined) delete process.env.BADAS3_DEVICE;
    else process.env.BADAS3_DEVICE = previous;
  }
});

function pushFrames(pipe, start, count, firstCaptureS) {
  const rgb = new Uint8Array(rgbBytes);
  for (let i = start; i < start + count; i++) {
    rgb.fill(i);
    const captureTimeS = firstCaptureS === undefined ? undefined : firstCaptureS + (i - start) / 8;
    pipe.pushRgbFrame(rgb, captureTimeS);
  }
  rgb.fill(255); // Mutating the camera's reusable readback must not change a queued frame.
}

async function prediction(pipe, seq) {
  const deadline = performance.now() + 120_000;
  while (pipe.latest?.frame_seq !== seq) {
    if (pipe.error) assert.fail(pipe.error);
    if (performance.now() > deadline) assert.fail(`timed out waiting for camera frame ${seq}`);
    await delay(20);
  }
  return pipe.latest;
}

async function expectClip(pipe, firstByte) {
  const npy = await readFile(join(pipe.scratch, 'frames.npy'));
  const start = 10 + npy.readUInt16LE(8);
  assert.match(npy.toString('ascii', 10, start), /'descr': '\|u1'.*\(16, 256, 256, 3\)/);
  assert.equal(npy.length - start, windowSize * rgbBytes);
  for (let i = 0; i < windowSize; i++) {
    const frame = npy.subarray(start + i * rgbBytes, start + (i + 1) * rgbBytes);
    assert.ok(frame.every((value) => value === firstByte + i), `unexpected RGB data at offset ${i}`);
  }
}

function syntheticChannels(result) {
  // The protocol's deterministic synthetic tap and speed share the same input
  // digest. The returned speed is rounded to six decimals.
  const phase = ((result.speed_mps - 5) / 20) * 6.2831853;
  return Array.from({ length: 16 }, (_, i) => Math.sin(phase + 0.31 * i + 0.0001 * 42));
}

test('first RGB window is complete and ordered; unchanged frames never trigger more jobs', async (t) => {
  const pipe = await BadasPipe.start('synthetic');
  t.after(() => pipe.close());
  await once(pipe.worker.proc.stdout, 'data'); // Real worker's describe handshake.
  const writes = pipe.worker.proc.stdin.bytesWritten;
  pushFrames(pipe, 0, 15);
  await delay(200);
  assert.equal(pipe.latest, null);
  assert.equal(pipe.inferenceCount, 0);
  assert.equal(pipe.worker.proc.stdin.bytesWritten, writes);
  await assert.rejects(readFile(join(pipe.scratch, 'frames.npy')), { code: 'ENOENT' });

  const rgba = new Uint8ClampedArray(pixels * 4).fill(15);
  for (let alpha = 3; alpha < rgba.length; alpha += 4) rgba[alpha] = 223;
  pipe.pushRgbaFrame(rgba);
  const first = await prediction(pipe, 16);
  await expectClip(pipe, 0);
  assert.equal(first.model_source, 'synthetic');
  assert.equal(first.device, 'cpu');
  assert.deepEqual(first.trajectory_xy, []);
  assert.deepEqual(first.trajectory_mode_probs, []);
  assert.equal(first.trajectory_best_mode, null);
  assert.equal(first.risk_logit, null);
  assert.equal(first.latent_delta, 0);
  assert.equal(first.latent_summary.count, 16);
  const firstChannels = syntheticChannels(first);
  assert.ok(Math.abs(first.latent_norm - Math.hypot(...firstChannels)) < 1e-6);
  assert.equal(first.latent_groups.length, 16);
  for (const [i, group] of first.latent_groups.entries()) {
    assert.ok(Math.abs(group - Math.abs(firstChannels[i])) < 1e-6);
  }
  const afterFirst = pipe.worker.proc.stdin.bytesWritten;
  await delay(225);
  assert.equal(pipe.worker.proc.stdin.bytesWritten, afterFirst);
  assert.equal(pipe.inferenceCount, 1);

  pushFrames(pipe, 16, 1);
  const second = await prediction(pipe, 17);
  await expectClip(pipe, 1);
  const delta = syntheticChannels(second).map((value, i) => value - firstChannels[i]);
  assert.ok(Math.abs(second.latent_delta - Math.hypot(...delta)) < 2e-6);
  assert.equal(second.inference_count, 2);
});

test('disjoint windows follow the requested stride and a late result cannot cross a camera reset', async (t) => {
  const pipe = await BadasPipe.start('synthetic', { strideFrames: 16 });
  t.after(() => pipe.close());
  pushFrames(pipe, 16, 16, 0);
  const first = await prediction(pipe, 16);
  assert.equal(first.capture_time_s, 15 / 8);
  const writes = pipe.worker.proc.stdin.bytesWritten;
  pushFrames(pipe, 32, 15, 2);
  await delay(200);
  assert.equal(pipe.worker.proc.stdin.bytesWritten, writes);
  assert.equal(pipe.latest.frame_seq, 16);
  pushFrames(pipe, 47, 1, 31 / 8);
  const second = await prediction(pipe, 32);
  assert.equal(second.inference_count, 2);
  assert.equal(second.capture_time_s - first.capture_time_s, 2);
  await expectClip(pipe, 32);

  // Switch eyes exactly as the old worker's real infer response arrives, before
  // its result can be published. A second switch also retires 15 partial frames.
  const retired = new Promise((resolve) => {
    pipe.worker.proc.stdout.once('data', () => { pipe.resetFrames(); resolve(); });
  });
  pushFrames(pipe, 48, 16);
  await retired;
  pushFrames(pipe, 80, 15);
  await delay(200);
  assert.equal(pipe.latest, null);
  assert.equal(pipe.inferenceCount, 2);
  pipe.resetFrames();
  pushFrames(pipe, 96, 16);
  const firstNew = await prediction(pipe, 16);
  await expectClip(pipe, 96);
  assert.equal(firstNew.inference_count, 3);
  assert.equal(firstNew.latent_delta, 0);
  assert.equal(firstNew.accel_mps2, 0);
});
