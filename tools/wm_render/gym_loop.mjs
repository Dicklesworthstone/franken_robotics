#!/usr/bin/env node
/**
 * Live closed-loop WebGL2 (scene.mjs) -> Track-A World Model (nexar_wm_worker.py / BADAS 3.0)
 * -> Ackermann Virtual Robot Gym runner.
 *
 * At each tick:
 *   1. Renders the current robot ego pose + road actors in offline zero-network WebGL2 (Chromium/Firefox).
 *   2. Pushes the rendered RGB frame into a rolling window and writes a content-hashed .npy clip.
 *   3. Sends a binary frob.wm.ipc/1 "infer" job to nexar_wm_worker.py (synthetic or live BADAS 3.0).
 *   4. Feeds predicted trajectory / speed / collision_risk into a shielded Ackermann controller.
 *   5. Integrates the planar Ackermann bicycle plant to produce the next robot pose for WebGL2.
 */
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '../..');
const DEFAULT_CAPTURE_SCRIPT = path.join(__dirname, 'capture.mjs');
const DEFAULT_WORKER_SCRIPT = path.join(REPO_ROOT, 'scripts/workers/nexar_wm_worker.py');
const DEFAULT_UV_PYTHON = '/Users/jemanuel/projects/badas3/.venv/bin/python';
const GRAVITY_MPS2 = 9.80665;
const IPC_SCHEMA = 'frob.wm.ipc/1';
const MAX_IPC_BYTES = 16 * 1024 * 1024;
// Match frob-worldmodel's controller and nexar_wm_worker.py's on-disk input cap.
const MAX_ROLLOUT_TICKS = 1_000_000;
const MAX_ARRAY_BYTES = 256 * 1024 * 1024;
const FEATURE_FRAMES = 8;
const NO_AUTHORITY = Object.freeze({
  execution_authorized: false,
  hardware_safety_signoff: false,
  sim_to_real_certified: false,
});
const DEFAULTS = Object.freeze({
  mode: 'synthetic', modelDir: '', device: 'auto', browser: 'chromium',
  ticks: 6, dtSec: 0.1, latentDim: 16, initialSpeedMps: 4, targetSpeedMps: 6,
  wheelbaseM: 2.75, mu: 0.85, outJson: '',
});

function parseArgs(argv) {
  const flags = {
    '--mode': 'mode', '--model-dir': 'modelDir', '--device': 'device', '--browser': 'browser',
    '--ticks': 'ticks', '--dt': 'dtSec', '--latent-dim': 'latentDim', '--speed': 'initialSpeedMps',
    '--target-speed': 'targetSpeedMps', '--out': 'outJson',
  };
  const opts = {};
  for (let i = 0; i < argv.length; i += 2) {
    const flag = argv[i], value = argv[i + 1];
    assert.ok(Object.hasOwn(flags, flag), `unknown option: ${flag}`);
    const key = flags[flag];
    assert.ok(!Object.hasOwn(opts, key), `duplicate option: ${flag}`);
    assert.ok(value?.trim() && !value.startsWith('--'), `missing value for ${flag}`);
    if (key === 'ticks' || key === 'latentDim') {
      assert.match(value, /^\d+$/, `${flag} must be a positive integer`);
    }
    opts[key] = typeof DEFAULTS[key] === 'number' ? Number(value) : value;
  }
  return opts;
}

function checkedOptions(options) {
  assert.ok(options && typeof options === 'object' && !Array.isArray(options), 'expected gym options');
  const opts = { ...DEFAULTS, ...options };
  for (const key of Object.keys(opts)) assert.ok(Object.hasOwn(DEFAULTS, key), `unknown gym option: ${key}`);
  assert.ok(['synthetic', 'nexar-hf'].includes(opts.mode), '--mode must be synthetic or nexar-hf');
  assert.ok(['chromium', 'firefox'].includes(opts.browser), '--browser must be chromium or firefox');
  assert.equal(typeof opts.modelDir, 'string', 'invalid --model-dir');
  if (opts.mode === 'nexar-hf') {
    assert.ok(opts.modelDir.trim() && fs.statSync(opts.modelDir, { throwIfNoEntry: false })?.isDirectory(),
      '--model-dir must be a local directory for --mode nexar-hf');
    assert.match(opts.device, /^(?:auto|cpu|mps|cuda(?::\d+)?)$/, 'invalid --device');
  } else {
    assert.equal(opts.modelDir, '', '--model-dir requires --mode nexar-hf');
    assert.ok(['auto', 'cpu'].includes(opts.device), 'synthetic --device must be auto or cpu');
  }
  assert.ok(Number.isSafeInteger(opts.ticks) && opts.ticks > 0 && opts.ticks <= MAX_ROLLOUT_TICKS,
    `--ticks must be an integer in 1..${MAX_ROLLOUT_TICKS}`);
  assert.ok(Number.isSafeInteger(opts.latentDim) && opts.latentDim > 0, '--latent-dim must be a positive integer');
  checkWindowBytes([FEATURE_FRAMES, opts.latentDim], '<f8', 8);
  for (const [name, value] of [['--dt', opts.dtSec], ['wheelbaseM', opts.wheelbaseM], ['mu', opts.mu]]) {
    assert.ok(Number.isFinite(value) && value > 0, `${name} must be finite and positive`);
  }
  for (const [name, value] of [['--speed', opts.initialSpeedMps], ['--target-speed', opts.targetSpeedMps]]) {
    assert.ok(Number.isFinite(value) && value >= 0, `${name} must be finite and nonnegative`);
  }
  return opts;
}

function checkWindowBytes(shape, dtype, itemSize) {
  const header = encodeNpy(shape, dtype, Buffer.alloc(0));
  const bytes = shape.reduce((size, dim) => size * dim, itemSize);
  assert.ok(header.length + bytes <= MAX_ARRAY_BYTES, 'frame window exceeds worker array limit');
}

function encodeNpy(shape, descr, typedBufferBytes) {
  const shapeStr = shape.length === 1 ? `(${shape[0]},)` : `(${shape.join(', ')})`;
  const dict = `{'descr': '${descr}', 'fortran_order': False, 'shape': ${shapeStr}, }`;
  const pad = (64 - ((10 + dict.length + 1) % 64)) % 64;
  const hdr = Buffer.from(`${dict}${' '.repeat(pad)}\n`, 'ascii');
  const preamble = Buffer.allocUnsafe(10);
  preamble.write('\x93NUMPY', 0, 'latin1');
  preamble[6] = 1;
  preamble[7] = 0;
  preamble.writeUInt16LE(hdr.length, 8);
  return Buffer.concat([preamble, hdr, typedBufferBytes]);
}

function encodeRgbWindowNpyF32(rgbFrames, height, width) {
  const T = rgbFrames.length;
  const totalFloats = T * height * width * 3;
  const f32 = new Float32Array(totalFloats);
  let dst = 0;
  for (const frame of rgbFrames) {
    assert.equal(frame.length, height * width * 3);
    for (let i = 0; i < frame.length; i++) {
      f32[dst++] = frame[i];
    }
  }
  const bytes = Buffer.from(f32.buffer, f32.byteOffset, f32.byteLength);
  return encodeNpy([T, height, width, 3], '<f4', bytes);
}

function encodeSyntheticWindowNpyF64(rgbFrames, latentDim) {
  const T = rgbFrames.length;
  const f64 = new Float64Array(T * latentDim);
  for (let t = 0; t < T; t++) {
    const rgb = rgbFrames[t];
    const sums = new Float64Array(latentDim);
    const counts = new Uint32Array(latentDim);
    for (let i = 0; i < rgb.length; i++) {
      const slot = i % latentDim;
      sums[slot] += rgb[i] / 255.0;
      counts[slot] += 1;
    }
    for (let j = 0; j < latentDim; j++) {
      f64[t * latentDim + j] = counts[j] > 0 ? sums[j] / counts[j] : 0.0;
    }
  }
  const bytes = Buffer.from(f64.buffer, f64.byteOffset, f64.byteLength);
  return encodeNpy([T, latentDim], '<f8', bytes);
}

function blake3Hex(filePath) {
  return execFileSync('b3sum', ['--no-names', filePath], { encoding: 'utf8' }).trim().toLowerCase();
}

function wrapAngle(a) {
  let x = (a + Math.PI) % (2 * Math.PI);
  if (x < 0) x += 2 * Math.PI;
  return x - Math.PI;
}

function rgbaToRgbBytes(rgba) {
  const pixelCount = Math.floor(rgba.length / 4);
  const rgb = new Uint8Array(pixelCount * 3);
  for (let i = 0, j = 0; i < pixelCount; i++, j += 3) {
    const p = i * 4;
    rgb[j] = rgba[p];
    rgb[j + 1] = rgba[p + 1];
    rgb[j + 2] = rgba[p + 2];
  }
  return rgb;
}

class GymPeer {
  constructor(proc, name) {
    this.proc = proc;
    this.name = name;
    this.waiters = [];
    this.closing = false;
    let stderr = '';
    proc.stderr.on('data', chunk => { stderr = (stderr + chunk.toString('utf8')).slice(-1500); });
    for (const stream of [proc, proc.stdin, proc.stdout, proc.stderr]) {
      stream.on('error', error => this.fail(error));
    }
    // 'close' follows delivery of the last stdout bytes. A successful final
    // reply alone says nothing about the exit status or trailing output.
    this.finished = new Promise(resolve => {
      proc.once('close', (code, signal) => {
        if (!this.closing || this.waiters.length || code !== 0 || signal) {
          this.fail(new Error(`${name} exited (${code}/${signal}); stderr:\n${stderr}`));
        }
        resolve();
      });
    });
  }

  fail(error) {
    this.failure ??= error;
    for (const waiter of this.waiters.splice(0)) waiter.reject(this.failure);
  }

  send(frame) {
    if (this.failure) return Promise.reject(this.failure);
    return new Promise((resolve, reject) => {
      this.waiters.push({ resolve, reject });
      this.proc.stdin.write(frame);
    });
  }

  async finish(handshake, completed) {
    this.closing = true;
    const timer = setTimeout(() => {
      this.fail(new Error(`${this.name} shutdown timed out`));
      if (this.proc.exitCode === null && this.proc.signalCode === null) this.proc.kill('SIGKILL');
      // Descendants may still hold a pipe after the direct child exits.
      for (const stream of [this.proc.stdin, this.proc.stdout, this.proc.stderr]) stream.destroy();
    }, 30_000);
    try {
      try {
        await handshake();
      } catch (error) {
        this.fail(error);
      }
      this.proc.stdin.end();
      await this.finished;
      // If the rollout itself failed, keep the original diagnostic.
      if (completed && this.failure) throw this.failure;
    } finally {
      clearTimeout(timer);
    }
  }
}

class IpcWorkerClient extends GymPeer {
  constructor(proc) {
    super(proc, 'nexar_wm_worker');
    this.buf = Buffer.alloc(0);
    proc.stdout.on('data', (chunk) => {
      if (this.failure) return;
      this.buf = Buffer.concat([this.buf, chunk]);
      try {
        this.#drain();
        if (!this.waiters.length && this.buf.length) throw new Error('unexpected worker output');
      } catch (error) {
        this.fail(error);
      }
    });
  }

  #drain() {
    while (this.waiters.length > 0 && this.buf.length >= 4) {
      const frameLen = this.buf.readUInt32LE(0);
      assert.ok(frameLen > 0 && frameLen <= MAX_IPC_BYTES, `invalid IPC frame len ${frameLen}`);
      if (this.buf.length < 4 + frameLen) return;
      const jsonBytes = this.buf.subarray(4, 4 + frameLen);
      this.buf = this.buf.subarray(4 + frameLen);
      const msg = JSON.parse(jsonBytes.toString('utf8'));
      const waiter = this.waiters.shift();
      waiter.resolve(msg);
    }
  }

  async request(obj, expectedMode) {
    const payload = Buffer.from(JSON.stringify(obj), 'utf8');
    const hdr = Buffer.allocUnsafe(4);
    hdr.writeUInt32LE(payload.length, 0);
    const reply = await this.send(Buffer.concat([hdr, payload]));
    assert.equal(reply.schema, IPC_SCHEMA);
    assert.equal(reply.job, obj.job);
    assert.equal(reply.job_id, obj.job_id);
    assert.equal(reply.status, 'ok', `${obj.job_id} failed: ${reply.error?.message ?? reply.status}`);
    assert.equal(reply.model_mode, expectedMode, `${obj.job_id} worker mode mismatch`);
    assert.deepEqual(reply.authorization, NO_AUTHORITY);
    return reply;
  }
}

class ServeGymClient extends GymPeer {
  constructor({ browser, width, height }) {
    super(spawn(
      process.execPath,
      [DEFAULT_CAPTURE_SCRIPT, 'serve-gym', browser, String(width), String(height)],
      { stdio: ['pipe', 'pipe', 'pipe'] }
    ), 'capture.mjs serve-gym');
    this.readyPromise = new Promise((resolve, reject) => {
      this.waiters.push({ resolve, reject });
    });

    const rl = readline.createInterface({ input: this.proc.stdout, crlfDelay: Infinity });
    rl.on('error', error => this.fail(error));
    rl.on('line', (raw) => {
      const line = raw.trim();
      if (!line) return;
      const waiter = this.waiters.shift();
      if (!waiter) return this.fail(new Error('unexpected renderer output'));
      try {
        waiter.resolve(JSON.parse(line));
      } catch (err) {
        waiter.reject(err);
        this.fail(err);
      }
    });
  }

  request(obj) {
    return this.send(`${JSON.stringify(obj)}\n`);
  }
}

function spawnWorkerProcess({ mode, modelDir, device, latentDim, scratchDir }) {
  const scriptArgs = [DEFAULT_WORKER_SCRIPT];
  let prog;
  let fullArgs;
  if (mode === 'nexar-hf') {
    scriptArgs.push('--mode', 'nexar-hf', '--model-dir', path.resolve(modelDir), '--device', device, '--serve');
    const py = process.env.FROB_WM_PYTHON || DEFAULT_UV_PYTHON;
    prog = 'uv';
    fullArgs = ['run', '--offline', '--no-project', '--python', py, ...scriptArgs];
  } else {
    assert.equal(mode, 'synthetic');
    scriptArgs.push('--mode', 'synthetic', '--latent-dim', String(latentDim), '--serve');
    prog = process.env.FROB_WM_PYTHON || 'python3';
    fullArgs = scriptArgs;
  }
  return spawn(prog, fullArgs, {
    cwd: scratchDir,
    stdio: ['pipe', 'pipe', 'pipe'],
  });
}

function computeShieldedCommand({ pose, wmResp, targetSpeedMps, wheelbaseM, maxSteerRad = 0.45 }) {
  // Base pure-pursuit lane keeper along x axis (y=0 centerline)
  let desiredSteer = -0.25 * pose.y_m - 0.7 * wrapAngle(pose.yaw_rad);
  // If live BADAS3 predicted future ego-frame waypoints, track lookahead waypoint gently
  if (Array.isArray(wmResp.trajectory_best_xy) && wmResp.trajectory_best_xy.length >= 6) {
    const wp = wmResp.trajectory_best_xy[Math.min(12, wmResp.trajectory_best_xy.length - 1)];
    if (Array.isArray(wp) && Number.isFinite(wp[0]) && Number.isFinite(wp[1])) {
      const ld = Math.hypot(wp[0], wp[1]);
      if (ld > 1.5 && wp[0] > 0.5) {
        const alpha = Math.atan2(wp[1], wp[0]);
        const ppSteer = Math.atan((2 * wheelbaseM * Math.sin(alpha)) / ld);
        desiredSteer = 0.65 * desiredSteer + 0.35 * ppSteer;
      }
    }
  }
  const shieldedSteer = Math.max(-maxSteerRad, Math.min(maxSteerRad, desiredSteer));
  const risk = wmResp.collision_risk;
  const predictedSpeed = wmResp.speed_mps;
  assert.ok(Number.isFinite(risk) && Number.isFinite(predictedSpeed), 'invalid worker prediction');
  const blendedErr = targetSpeedMps - (0.7 * pose.speed_mps + 0.3 * predictedSpeed);

  let throttle = 0.0;
  let brake = 0.0;
  let shieldIntervened = Math.abs(shieldedSteer - desiredSteer) > 1e-12;
  if (risk > 0.35) {
    brake = Math.min(1.0, (risk - 0.35) * 1.5);
    shieldIntervened = true;
  } else if (blendedErr >= 0) {
    throttle = Math.min(1.0, Math.max(0.0, blendedErr * 0.4));
  } else {
    brake = Math.min(1.0, Math.max(0.0, -blendedErr * 0.4));
  }
  return { steer_rad: shieldedSteer, throttle, brake, shield_intervened: shieldIntervened };
}

function stepBicyclePlant(pose, cmd, { dtSec, wheelbaseM, mu }) {
  const accelCap = mu * GRAVITY_MPS2;
  const rawAccel = cmd.throttle * 4.5 - cmd.brake * 8.0;
  const accel = Math.max(-accelCap, Math.min(accelCap, rawAccel));
  const nextSpeed = Math.max(0.0, pose.speed_mps + accel * dtSec);
  const avgSpeed = 0.5 * (pose.speed_mps + nextSpeed);
  const yawRate = (avgSpeed / wheelbaseM) * Math.tan(cmd.steer_rad);
  const midYaw = pose.yaw_rad + 0.5 * yawRate * dtSec;
  return {
    x_m: pose.x_m + avgSpeed * Math.cos(midYaw) * dtSec,
    y_m: pose.y_m + avgSpeed * Math.sin(midYaw) * dtSec,
    yaw_rad: wrapAngle(pose.yaw_rad + yawRate * dtSec),
    speed_mps: nextSpeed,
    t_s: pose.t_s + dtSec,
    actors: pose.actors,
  };
}

export async function runClosedLoopGym(options = {}) {
  const opts = checkedOptions(options);
  const workDir = fs.mkdtempSync(path.join(os.tmpdir(), 'frob-wm-gym-'));
  const scratchDir = path.join(workDir, 'scratch');
  fs.mkdirSync(scratchDir, { recursive: true });

  let ipc;
  let completed = false;
  try {
    ipc = new IpcWorkerClient(spawnWorkerProcess({ ...opts, scratchDir }));
    const report = await runGymSession(opts, scratchDir, ipc);
    completed = true;
    return report;
  } finally {
    try {
      await ipc?.finish(() => ipc.request({
        schema: IPC_SCHEMA,
        job: 'shutdown',
        job_id: 'gym_shutdown',
        inputs: [],
        params: {},
      }, opts.mode), completed);
    } finally {
      fs.rmSync(workDir, { recursive: true, force: true });
    }
  }
}

async function runGymSession(opts, scratchDir, ipc) {
  const descResp = await ipc.request({
    schema: IPC_SCHEMA,
    job: 'describe',
    job_id: 'gym_describe',
    inputs: [],
    params: {},
  }, opts.mode);
  const desc = descResp.description;
  assert.match(desc.device, /^(?:cpu|(?:mps|cuda)(?::\d+)?)$/, 'missing or invalid worker device');
  if (opts.device !== 'auto') {
    assert.ok(desc.device === opts.device || desc.device.startsWith(`${opts.device}:`), 'worker device mismatch');
  }
  if (opts.mode === 'synthetic') assert.equal(desc.latent_dim, opts.latentDim);
  const isBadas3 = opts.mode === 'nexar-hf' && desc.model_type === 'badas3';
  const scalarHeads = opts.mode === 'nexar-hf' && !isBadas3 && desc.heads?.length > 0;
  const numFrames = isBadas3 ? desc.input.num_frames : FEATURE_FRAMES;
  const width = isBadas3 ? desc.input.width : 256;
  const height = isBadas3 ? desc.input.height : 144;
  if (isBadas3) {
    assert.ok(Number.isSafeInteger(numFrames) && numFrames > 0 && numFrames <= 65_536, 'invalid frame count');
    assert.ok([width, height].every(n => Number.isSafeInteger(n) && n >= 16), 'invalid gym render size');
    checkWindowBytes([numFrames, height, width, 3], '<f4', 4);
  }
  const renderer = new ServeGymClient({ browser: opts.browser, width, height });
  let ready;
  const frameRing = [];
  const factors = { sun_elevation: 38.0, fog_density: 0.004, surface_look: 'dry' };
  const actors = [
    { x_m: 38.0, y_m: 1.9, radius_m: 0.9, kind: 'car' },
    { x_m: 55.0, y_m: -2.1, radius_m: 0.5, kind: 'pedestrian' },
  ];
  let pose = {
    x_m: 0.0,
    y_m: 0.35,
    yaw_rad: 0.02,
    speed_mps: opts.initialSpeedMps,
    t_s: 0.0,
    actors,
  };

  const trace = [];
  let completed = false;
  try {
    ready = await renderer.readyPromise;
    assert.equal(ready.ready, true, 'serve-gym handshake failed');
    assert.equal(ready.schema, 'frob.wm.gym_render/1');
    assert.ok(ready.browser.startsWith(`${opts.browser}-`), 'serve-gym browser mismatch');
    assert.equal(ready.width, width);
    assert.equal(ready.height, height);
    for (let tick = 0; tick < opts.ticks; tick++) {
      const renderResp = await renderer.request({
        cmd: 'render',
        pose,
        factors,
        feat_dim: opts.latentDim,
        include_rgba: true,
      });
      assert.equal(renderResp.ok, true, `serve-gym tick ${tick} failed: ${JSON.stringify(renderResp)}`);
      const rgba = Buffer.from(renderResp.rgba_b64, 'base64');
      assert.equal(rgba.length, width * height * 4, 'serve-gym frame size mismatch');
      assert.equal(renderResp.frame_digest, createHash('sha256').update(rgba).digest('hex'));
      const rgb = rgbaToRgbBytes(rgba);
      if (frameRing.length === 0) {
        for (let k = 0; k < numFrames; k++) frameRing.push(rgb);
      } else {
        frameRing.shift();
        frameRing.push(rgb);
      }

      const npyName = `gym_frames_${String(tick).padStart(4, '0')}.npy`;
      const npyPath = path.join(scratchDir, npyName);
      const npyBuf = isBadas3
        ? encodeRgbWindowNpyF32(frameRing, height, width)
        : encodeSyntheticWindowNpyF64(frameRing, opts.latentDim);
      fs.writeFileSync(npyPath, npyBuf);
      const npyB3 = blake3Hex(npyPath);

      const wmResp = await ipc.request({
        schema: IPC_SCHEMA,
        job: 'infer',
        job_id: `gym_tick_${tick}`,
        inputs: [{ name: npyName, blake3: npyB3 }],
        // Control only uses inline speed and risk. Retaining every head or
        // activation file here would grow scratch throughout the rollout.
        params: { seed: tick + 1, tap_layers: [], ...(scalarHeads && { head_sidecars: false }) },
      }, isBadas3 ? 'badas3' : opts.mode);
      assert.equal(wmResp.device, desc.device, 'inference device changed');
      fs.rmSync(npyPath, { force: true });

      const cmd = computeShieldedCommand({
        pose,
        wmResp,
        targetSpeedMps: opts.targetSpeedMps,
        wheelbaseM: opts.wheelbaseM,
      });
      const nextPose = stepBicyclePlant(pose, cmd, {
        dtSec: opts.dtSec,
        wheelbaseM: opts.wheelbaseM,
        mu: opts.mu,
      });
      assert.ok([cmd.steer_rad, cmd.throttle, cmd.brake, nextPose.x_m, nextPose.y_m,
        nextPose.yaw_rad, nextPose.speed_mps, nextPose.t_s].every(Number.isFinite),
      `non-finite gym trajectory at tick ${tick}`);
      trace.push({
        tick,
        frame_digest: renderResp.frame_digest,
        pose: { x_m: pose.x_m, y_m: pose.y_m, yaw_rad: pose.yaw_rad, speed_mps: pose.speed_mps },
        wm: {
          model_mode: wmResp.model_mode,
          speed_mps: wmResp.speed_mps,
          collision_risk: wmResp.collision_risk,
          best_mode: wmResp.trajectory_best_mode ?? null,
        },
        command: cmd,
        next_pose: {
          x_m: nextPose.x_m,
          y_m: nextPose.y_m,
          yaw_rad: nextPose.yaw_rad,
          speed_mps: nextPose.speed_mps,
        },
      });
      pose = nextPose;
    }
    completed = true;
  } finally {
    await renderer.finish(async () => {
      const reply = await renderer.request({ cmd: 'quit' });
      assert.deepEqual(reply, { ok: true, quit: true }, 'invalid renderer shutdown acknowledgement');
    }, completed);
  }

  return {
    schema: 'frob.wm.gym_loop/1',
    mode: opts.mode,
    renderer: ready.renderer,
    browser: opts.browser,
    shader_hash: ready.shader_hash,
    render_size: [width, height],
    num_frames: numFrames,
    ticks_completed: trace.length,
    final_pose: {
      x_m: pose.x_m,
      y_m: pose.y_m,
      yaw_rad: pose.yaw_rad,
      speed_mps: pose.speed_mps,
    },
    network_requests: 0,
    console_errors: 0,
    authorization: NO_AUTHORITY,
    trace,
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const opts = parseArgs(process.argv.slice(2));
  const summary = await runClosedLoopGym(opts);
  const outText = JSON.stringify(summary, null, 2);
  if (opts.outJson) {
    fs.writeFileSync(opts.outJson, outText, 'utf8');
  }
  console.log(outText);
}
