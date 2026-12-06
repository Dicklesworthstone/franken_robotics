import { execFile, spawn } from 'node:child_process';
import { constants } from 'node:fs';
import { access, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

const runFile = promisify(execFile);
const workerScript = fileURLToPath(new URL('../../scripts/workers/nexar_wm_worker.py', import.meta.url));
const blake3Ref = fileURLToPath(new URL('../../tools/oracle/design_canon/blake3_ref.py', import.meta.url));
const livePython = process.env.BADAS3_PYTHON || fileURLToPath(new URL('../../../badas3/.venv/bin/python', import.meta.url));
const modelDir = process.env.BADAS3_MODEL || '/Volumes/SANDISK_SSD/scratch/badas3-3.10.0';
const schema = 'frob.wm.ipc/1';
const ipcLimit = 1024 * 1024;
const timeoutMs = 120_000;
export const windowSize = 16;
export const frameSize = 256;
const pixels = frameSize * frameSize;
const rgbBytes = pixels * 3;
const latentGroupCount = 16;
const clamp = (value, min, max) => Math.max(min, Math.min(max, value));

function makeNpyHeader() {
  // The checkpoint's video processor accepts native RGB bytes. Keeping that dtype
  // also distinguishes near-black 0..1 byte values from normalized floats.
  const dict = `{'descr': '|u1', 'fortran_order': False, 'shape': (${windowSize}, ${frameSize}, ${frameSize}, 3), }`;
  const padding = (64 - (10 + dict.length + 1) % 64) % 64;
  const header = Buffer.from(`\x93NUMPY\x01\x00\x00\x00${dict}${' '.repeat(padding)}\n`, 'latin1');
  header.writeUInt16LE(header.length - 10, 8);
  return header;
}

const npyHeader = makeNpyHeader();

async function chooseMode(requestedMode) {
  if (!['auto', 'synthetic', 'nexar-hf'].includes(requestedMode)) {
    throw new Error('--wm-mode must be auto, nexar-hf, or synthetic');
  }
  if (requestedMode === 'synthetic') return requestedMode;

  try {
    await access(livePython, constants.X_OK);
    if (!(await stat(modelDir)).isDirectory()) throw new Error('checkpoint path is not a directory');
    return 'nexar-hf';
  } catch (error) {
    if (requestedMode === 'auto') return 'synthetic';
    throw new Error(`nexar-hf requires ${livePython} and ${modelDir}: ${error.message}`);
  }
}

async function digestClip(path, signal) {
  const options = { signal, timeout: timeoutMs };
  let result;
  try {
    result = await runFile('b3sum', ['--num-threads', '1', '--no-names', path], options);
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
    const reference = 'import runpy, sys; from pathlib import Path; '
      + 'print(runpy.run_path(sys.argv[1])["hash_hex"](Path(sys.argv[2]).read_bytes()))';
    result = await runFile('python3', ['-B', '-c', reference, blake3Ref, path], options);
  }
  const digest = result.stdout.trim();
  if (!/^[a-f0-9]{64}$/.test(digest)) throw new Error('invalid BLAKE3 digest');
  return digest;
}

class WorkerClient {
  #pending;
  #buffer = Buffer.alloc(0);

  constructor(mode, scratch) {
    const args = [workerScript, '--serve', '--device', 'mps', '--mode', mode, '--scratch-dir', scratch];
    if (mode === 'nexar-hf') args.push('--model-dir', modelDir);
    this.proc = spawn(mode === 'nexar-hf' ? livePython : 'python3', args, {
      cwd: scratch,
      stdio: ['pipe', 'pipe', 'inherit'],
      env: {
        ...process.env,
        PYTHONDONTWRITEBYTECODE: '1',
        HF_HUB_OFFLINE: '1',
        TRANSFORMERS_OFFLINE: '1',
        OMP_NUM_THREADS: '1',
        VECLIB_MAXIMUM_THREADS: '1',
      },
    });
    this.proc.stdout.on('data', (chunk) => this.#receive(chunk));
    this.proc.stdin.on('error', (error) => this.#fail(error));
    this.proc.on('error', (error) => this.#fail(error));
    this.exited = new Promise((resolve) => {
      this.proc.once('close', (code, signal) => {
        this.#fail(new Error(`world-model worker exited (${signal ?? code})`));
        resolve();
      });
    });
  }

  #fail(error) {
    this.error ??= error;
    this.#pending?.reject(this.error);
  }

  #receive(chunk) {
    try {
      this.#buffer = Buffer.concat([this.#buffer, chunk]);
      if (this.#buffer.length < 4) return;
      const length = this.#buffer.readUInt32LE(0);
      if (length === 0 || length > ipcLimit) throw new Error('invalid worker frame length');
      if (this.#buffer.length < 4 + length) return;
      const reply = JSON.parse(this.#buffer.toString('utf8', 4, 4 + length));
      const request = this.#pending;
      if (this.#buffer.length !== 4 + length || !request || reply.schema !== schema
          || reply.job !== request.job || reply.job_id !== request.id) {
        throw new Error('unexpected worker reply');
      }
      this.#buffer = Buffer.alloc(0);
      if (reply.status !== 'ok') {
        request.reject(new Error(`${reply.status}: ${reply.error?.message ?? 'world-model job failed'}`));
      } else {
        request.resolve(reply);
      }
    } catch (error) {
      this.#fail(error);
      this.proc.kill();
    }
  }

  async request(job, id, fields = {}) {
    if (this.error) throw this.error;
    if (this.#pending) throw new Error('world-model job already in flight');

    const payload = Buffer.from(JSON.stringify({ schema, job, job_id: id, ...fields }));
    const prefix = Buffer.alloc(4);
    prefix.writeUInt32LE(payload.length);
    let timer;
    try {
      return await new Promise((resolve, reject) => {
        this.#pending = { job, id, resolve, reject };
        timer = setTimeout(() => {
          this.#fail(new Error(`world-model ${job} timed out`));
          this.proc.kill();
        }, timeoutMs);
        this.proc.stdin.write(Buffer.concat([prefix, payload]));
      });
    } finally {
      clearTimeout(timer);
      this.#pending = undefined;
    }
  }

  async close() {
    this.proc.stdin.end();
    if (this.#pending) this.proc.kill();
    const force = setTimeout(() => this.proc.kill('SIGKILL'), 1500);
    try {
      await this.exited;
    } finally {
      clearTimeout(force);
    }
  }
}

function readPooledChannels(npy, tap, previous) {
  if (npy.length < 10 || npy.toString('latin1', 0, 8) !== '\x93NUMPY\x01\x00') {
    throw new Error('invalid latent .npy header');
  }
  const start = 10 + npy.readUInt16LE(8);
  const byteLength = npy.length - start;
  const header = npy.toString('ascii', 10, start);
  const shape = /'shape':\s*\(1,\s*(\d+)\s*\)/.exec(header);
  const count = Number(shape?.[1]);
  if (!Number.isSafeInteger(count) || count < latentGroupCount || byteLength !== count * 8 || !header.includes("'descr': '<f8'")) {
    throw new Error('expected one pooled float64 channel vector');
  }
  if (previous && previous.length !== count) throw new Error('pooled channel count changed');
  const channels = new Float64Array(count);
  const bins = new Float64Array(latentGroupCount);
  const binSizes = new Uint32Array(bins.length);
  let sum = 0;
  let sumSquares = 0;
  let deltaSquares = 0;
  let min = Infinity;
  let max = -Infinity;
  for (let i = 0; i < count; i++) {
    const value = npy.readDoubleLE(start + 8 * i);
    if (!Number.isFinite(value)) throw new Error('non-finite pooled activation');
    channels[i] = value;
    const bin = Math.floor(i * bins.length / count);
    bins[bin] += value * value;
    binSizes[bin]++;
    if (previous) deltaSquares += (value - previous[i]) ** 2;
    sum += value;
    sumSquares += value * value;
    min = Math.min(min, value);
    max = Math.max(max, value);
  }
  return {
    channels,
    latent_summary: { tap, count, mean: sum / count, rms: Math.sqrt(sumSquares / count), min, max },
    latent_norm: Math.sqrt(sumSquares),
    latent_delta: Math.sqrt(deltaSquares),
    latent_groups: Array.from(bins, (squareSum, bin) => Math.sqrt(squareSum / binSizes[bin])),
  };
}

function validTrajectoryHeads({ trajectory_xy: modes, trajectory_mode_probs: probs, trajectory_best_mode: best }) {
  return Array.isArray(modes) && modes.length === 6
    && modes.every((path) => Array.isArray(path) && path.length === 64
      && path.every((point) => Array.isArray(point) && point.length === 2 && point.every(Number.isFinite)))
    && Array.isArray(probs) && probs.length === modes.length
    && probs.every((p) => Number.isFinite(p) && p >= 0 && p <= 1)
    && Math.abs(probs.reduce((sum, p) => sum + p, 0) - 1) < 1e-5
    && Number.isInteger(best) && best >= 0 && best < modes.length;
}

export class BadasPipe {
  #frames = new Array(windowSize);
  #next = 0;
  #frameSeq = 0;
  #generation = 0;
  #strideFrames;
  #pendingWindow;
  #wake;
  #previous;
  #abort = new AbortController();
  #closing;

  static async start(requestedMode = 'auto', { strideFrames = 1 } = {}) {
    if (!Number.isSafeInteger(strideFrames) || strideFrames < 1) throw new RangeError('strideFrames must be a positive integer');
    const mode = await chooseMode(requestedMode);
    const scratch = await mkdtemp(join(process.env.BIG_SCRATCH || tmpdir(), 'frob-kitchen-wm-'));
    return new BadasPipe(mode, scratch, strideFrames);
  }

  constructor(mode, scratch, strideFrames = 1) {
    this.#strideFrames = strideFrames;
    this.mode = mode;
    this.scratch = scratch;
    this.latest = null;
    this.inferenceCount = 0;
    this.worker = new WorkerClient(mode, scratch);
    this.killOnExit = () => this.worker.proc.kill();
    process.once('exit', this.killOnExit);
    this.loop = this.#infer().catch((error) => {
      if (this.#abort.signal.aborted) return;
      this.error = error.message;
      this.latest = null;
      console.error(`[kitchen wm] ${this.error}`);
      this.worker.proc.kill();
    });
    this.worker.proc.once('close', () => this.#wake?.());
  }

  resetFrames() {
    this.#frames.fill(undefined);
    this.#next = 0;
    this.#frameSeq = 0;
    this.#generation++;
    this.#pendingWindow = undefined;
    this.#previous = undefined;
    this.latest = null;
  }

  pushRgbFrame(rgb, captureTimeS = performance.now() / 1000) {
    if (!(rgb instanceof Uint8Array) || rgb.length !== rgbBytes) {
      throw new TypeError('expected a 256×256 RGB Uint8Array');
    }
    this.#pushFrame(Uint8Array.from(rgb), captureTimeS);
  }

  pushRgbaFrame(rgba, captureTimeS = performance.now() / 1000) {
    if (!(rgba instanceof Uint8Array || rgba instanceof Uint8ClampedArray) || rgba.length !== pixels * 4) {
      throw new TypeError('expected 256×256 RGBA bytes');
    }
    const rgb = new Uint8Array(rgbBytes);
    for (let src = 0, dst = 0; dst < rgbBytes; src += 4, dst += 3) {
      rgb[dst] = rgba[src];
      rgb[dst + 1] = rgba[src + 1];
      rgb[dst + 2] = rgba[src + 2];
    }
    this.#pushFrame(rgb, captureTimeS);
  }

  #pushFrame(rgb, captureTimeS) {
    if (!Number.isFinite(captureTimeS)) throw new RangeError('camera capture time must be finite seconds');
    this.#frames[this.#next] = rgb;
    this.#next = (this.#next + 1) % windowSize;
    this.#frameSeq++;
    if (this.#frameSeq < windowSize || (this.#frameSeq - windowSize) % this.#strideFrames !== 0) return;
    // Keep at most one waiting clip. References stay valid when later RGB frames
    // replace their ring slots while the worker finishes an older prediction.
    this.#pendingWindow = {
      frames: this.#frames.slice(this.#next).concat(this.#frames.slice(0, this.#next)),
      frameSeq: this.#frameSeq,
      generation: this.#generation,
      captureTimeS,
    };
    this.#wake?.();
    this.#wake = undefined;
  }

  async #infer() {
    const signal = this.#abort.signal;
    const { description } = await this.worker.request('describe', 'kitchen-describe');
    const live = this.mode === 'nexar-hf';
    if (live && (description?.model_type !== 'badas3' || description.input?.num_frames !== windowSize
        || description.input.width !== frameSize || description.input.height !== frameSize
        || description.input.fps_num !== 8 || description.input.fps_den !== 1)) {
      throw new Error('checkpoint must accept 16 BADAS 3.0 frames at 256×256 and 8 Hz');
    }
    const tap = live ? 'pool' : 'kitchen-summary';
    const id = 'kitchen-infer';
    const clipName = 'frames.npy';
    const clipPath = join(this.scratch, clipName);
    const latentPath = join(this.scratch, `${id}.${tap}.npy`);
    while (!signal.aborted) {
      if (this.worker.error) throw this.worker.error;
      if (!this.#pendingWindow) {
        await new Promise((resolve) => { this.#wake = resolve; });
        continue;
      }
      const { frames, frameSeq, generation, captureTimeS } = this.#pendingWindow;
      this.#pendingWindow = undefined;
      const started = performance.now();
      await writeFile(clipPath, Buffer.concat([npyHeader, ...frames]), { signal });
      const digest = await digestClip(clipPath, signal);
      signal.throwIfAborted();
      if (generation !== this.#generation) continue;
      const reply = await this.worker.request('infer', id, {
        inputs: [{ name: clipName, blake3: digest }],
        params: { seed: 42, tap_layers: [tap], pool_tokens: true },
        output_quota_bytes: 1024 * 1024,
      });
      const npy = await readFile(latentPath);
      await rm(latentPath);
      if (generation !== this.#generation || signal.aborted) continue;
      if (reply.model_mode !== (live ? 'badas3' : 'synthetic')
          || !Number.isFinite(reply.collision_risk) || !Number.isFinite(reply.speed_mps)) {
        throw new Error('world-model result has an unexpected model or non-finite risk or speed');
      }
      if (live && (!Number.isFinite(reply.risk_logit) || !validTrajectoryHeads(reply))) {
        throw new Error('invalid BADAS3 risk logit or trajectory heads');
      }
      const { channels, ...latent } = readPooledChannels(npy, tap, this.#previous?.channels);
      const point = live ? reply.trajectory_xy[reply.trajectory_best_mode][12] : null;
      const steering = point?.[0] > 0 ? clamp(Math.atan2(point[1], point[0]), -0.45, 0.45) : 0;
      const elapsed = this.#previous ? captureTimeS - this.#previous.captureTimeS : 0;
      // Acceleration is derived from successive observed speeds at the camera times.
      const accel = live && elapsed > 0 ? (reply.speed_mps - this.#previous.speed) / elapsed : 0;
      this.#previous = { channels, captureTimeS, speed: reply.speed_mps };
      this.inferenceCount++;
      this.latest = {
        collision_risk: reply.collision_risk,
        risk_logit: live ? reply.risk_logit : null,
        steering_rad: steering,
        accel_mps2: accel,
        speed_mps: reply.speed_mps,
        trajectory_xy: live ? reply.trajectory_xy : [],
        trajectory_mode_probs: live ? reply.trajectory_mode_probs : [],
        trajectory_best_mode: live ? reply.trajectory_best_mode : null,
        ...latent,
        latency_ms: performance.now() - started,
        inference_count: this.inferenceCount,
        model_source: live ? 'badas3-mps' : 'synthetic',
        frame_seq: frameSeq,
        capture_time_s: captureTimeS,
      };
    }
  }

  close() {
    this.#closing ??= this.#stop();
    return this.#closing;
  }

  async #stop() {
    this.#abort.abort();
    this.#wake?.();
    await Promise.all([this.worker.close(), this.loop]);
    process.removeListener('exit', this.killOnExit);
    await rm(this.scratch, { recursive: true, force: true });
  }
}
