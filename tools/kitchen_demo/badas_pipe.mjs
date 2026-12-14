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

export function validateBadasDevice(device) {
  if (typeof device !== 'string' || !/^(auto|cpu|mps|cuda(?::(?:0|[1-9]\d*))?)$/.test(device)
      || (device.startsWith('cuda:') && Number(device.slice(5)) >= 2 ** 31)) {
    throw new Error('--wm-device must be auto, cpu, mps, cuda, or cuda:N');
  }
  return device;
}

/** Prediction provenance follows the worker's resolved device, never the requested default. */
export function predictionSource(mode, device) {
  if (mode === 'synthetic' && device === 'cpu') return 'synthetic';
  // PyTorch reports the sole MPS device as mps:0 on some versions.
  if (mode !== 'nexar-hf' || typeof device !== 'string' || device === 'auto'
      || (device !== 'mps:0' && !['cpu', 'mps', 'cuda'].includes(device) && !/^cuda:(0|[1-9]\d*)$/.test(device))) {
    throw new Error('world-model worker reported an invalid inference device');
  }
  if (device.startsWith('cuda:') && Number(device.slice(5)) >= 2 ** 31) {
    throw new Error('world-model worker reported an invalid inference device');
  }
  return `badas3-${device.split(':')[0]}`;
}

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

/** The worker's clip input: 16 RGB frames as one native-byte .npy. */
export function encodeClip(frames) {
  return Buffer.concat([npyHeader, ...frames]);
}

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

export async function digestClip(path, signal) {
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

  constructor(mode, scratch, device) {
    const args = [workerScript, '--serve', '--device', device, '--mode', mode, '--scratch-dir', scratch];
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

const sixPaths = modes => Array.isArray(modes) && modes.length === 6
  && modes.every(path => Array.isArray(path) && path.length === 64
    && path.every(point => Array.isArray(point) && point.length === 2 && point.every(Number.isFinite)));

function validTrajectoryHeads({ trajectory_xy: modes, trajectory_controls: controls, trajectory_mode_probs: probs, trajectory_best_mode: best }) {
  return sixPaths(modes) && sixPaths(controls)
    && Array.isArray(probs) && probs.length === modes.length
    && probs.every((p) => Number.isFinite(p) && p >= 0 && p <= 1)
    && Math.abs(probs.reduce((sum, p) => sum + p, 0) - 1) < 1e-5
    && Number.isInteger(best) && best >= 0 && best < modes.length;
}

// BADAS advances heading with the incoming speed and clamps speed at zero after braking.
// Retain the native controls and their derived forward reference for each 100 ms interval.
export function selectedControlPlan(controls, speed, dt) {
  return controls.map(([accel_mps2, curvature_inv_m]) => {
    const steering_rad = speed * curvature_inv_m * dt;
    speed = Math.max(0, speed + accel_mps2 * dt);
    return {accel_mps2, curvature_inv_m, steering_rad, target_speed_mps: speed};
  });
}

export const validSpeed = speed => speed === undefined ||
  (Number.isFinite(speed) && Number.isFinite(Math.fround(speed)) && speed >= 0);

/** Most robots a camera socket may track at once (`crew_track`). */
export const crewLimit = 8;
/** The checkpoint's camera clock: one frame every 1/8 s. */
export const framePeriodS = 1 / 8;
const captureToleranceS = 1e-6;
const robotIdPattern = /^[A-Za-z0-9][A-Za-z0-9._-]{0,95}$/;
const servedLogLimit = 256;
const validCamera = (robotId, generation) => typeof robotId === 'string' && robotIdPattern.test(robotId)
  && Number.isSafeInteger(generation) && generation >= 1;

function sameBytes(a, b) {
  return a.length === b.length && Buffer.from(a.buffer, a.byteOffset, a.length).equals(Buffer.from(b.buffer, b.byteOffset, b.length));
}

/**
 * One camera's history: a ring of the last 16 frames of its current contiguous run, at most one complete clip
 * waiting for the worker (the newest), and its own latest result. `stride` frames between clips (16: disjoint).
 */
class CameraHistory {
  frames = new Array(windowSize);
  next = 0;
  run = 0;
  pending;
  previous;
  latest = null;
  inferenceCount = 0;
  dropped = 0;
  restarts = 0;
  published = 0;
  closed = false;
  // Crew sequence and clocks include a frozen observation; its RGB never enters the clip.
  lastSeq = 0;
  lastCapture = -Infinity;
  lastRgb;
  // Whether this generation's frames carry the renderer's exposure tick (fixed by its first frame), and the last one.
  exposed;
  lastExposure = -1;

  constructor(key, robotId, generation, stride, crew) {
    this.key = key;
    this.robotId = robotId;
    this.generation = generation;
    this.stride = stride;
    this.crew = crew;
  }

  clear() {
    this.frames.fill(undefined);
    this.next = 0;
    this.run = 0;
    this.pending = undefined;
  }

  /** Frames of the current run not yet in a complete clip. */
  get partial() {
    return this.run < windowSize ? this.run : (this.run - windowSize) % this.stride;
  }

  /** Discard the partial window: the next accepted frame starts a new one. True when frames were discarded. */
  restart() {
    const discarded = this.partial > 0;
    if (discarded) this.restarts++;
    this.run = 0;
    return discarded;
  }

  /** Appends a frame of the current run; returns the clip it completes, if any (and the waiting clip it replaced). */
  append(rgb, frameSeq, captureTimeS, exposureTick, sensorSpeed) {
    this.frames[this.next] = { rgb, frameSeq, captureTimeS, exposureTick };
    this.next = (this.next + 1) % windowSize;
    this.run++;
    if (this.run < windowSize || (this.run - windowSize) % this.stride !== 0) return {};
    // References stay valid when later frames replace their ring slots while the worker runs an older clip.
    const window = this.frames.slice(this.next).concat(this.frames.slice(0, this.next));
    const replaced = this.pending;
    if (replaced) this.dropped++;
    this.pending = {
      frames: window.map((f) => f.rgb),
      firstSeq: window[0].frameSeq,
      firstExposure: window[0].exposureTick,
      exposureTick,
      frameSeq: frameSeq,
      startS: window[0].captureTimeS,
      captureTimeS,
      sensorSpeed,
      generation: this.generation,
      completedAt: performance.now(),
    };
    return { completed: this.pending, replaced };
  }
}

export class BadasPipe {
  #selected;
  #crew = new Map();
  #crewGenerations = new Map();
  #order = [];
  #cursor = 0;
  #wake;
  #abort = new AbortController();
  #closing;

  static async start(requestedMode = 'auto', { strideFrames = 1, device = process.env.BADAS3_DEVICE || 'auto' } = {}) {
    if (!Number.isSafeInteger(strideFrames) || strideFrames < 1) throw new RangeError('strideFrames must be a positive integer');
    validateBadasDevice(device);
    const mode = await chooseMode(requestedMode);
    const scratch = await mkdtemp(join(process.env.BIG_SCRATCH || tmpdir(), 'frob-kitchen-wm-'));
    return new BadasPipe(mode, scratch, strideFrames, device);
  }

  constructor(mode, scratch, strideFrames = 1, device = process.env.BADAS3_DEVICE || 'auto') {
    this.mode = mode;
    this.requestedDevice = validateBadasDevice(device);
    this.device = null;
    this.scratch = scratch;
    this.inferenceCount = 0;
    /** The last inferences served, oldest first: which camera, which clip, how long it waited and ran. */
    this.served = [];
    this.#selected = new CameraHistory('selected', null, 0, strideFrames, false);
    this.#order.push(this.#selected);
    this.worker = new WorkerClient(mode, scratch, this.requestedDevice);
    this.killOnExit = () => this.worker.proc.kill();
    process.once('exit', this.killOnExit);
    this.loop = this.#infer().catch((error) => {
      if (this.#abort.signal.aborted) return;
      this.error = error.message;
      for (const history of this.#order) history.latest = null;
      console.error(`[kitchen wm] ${this.error}`);
      this.worker.proc.kill();
    });
    this.worker.proc.once('close', () => this.#wake?.());
  }

  /* ---------- The selected camera (legacy protocol) ---------- */

  /** The selected camera's latest prediction. */
  get latest() {
    return this.#selected.latest;
  }

  resetFrames() {
    const h = this.#selected;
    h.clear();
    h.generation++;
    h.previous = undefined;
    h.latest = null;
    h.lastSeq = 0;
  }

  pushRgbFrame(rgb, captureTimeS = performance.now() / 1000, sensorSpeed) {
    if (!(rgb instanceof Uint8Array) || rgb.length !== rgbBytes) {
      throw new TypeError('expected a 256×256 RGB Uint8Array');
    }
    this.#pushSelected(Uint8Array.from(rgb), captureTimeS, sensorSpeed);
  }

  pushRgbaFrame(rgba, captureTimeS = performance.now() / 1000, sensorSpeed) {
    if (!(rgba instanceof Uint8Array || rgba instanceof Uint8ClampedArray) || rgba.length !== pixels * 4) {
      throw new TypeError('expected 256×256 RGBA bytes');
    }
    const rgb = new Uint8Array(rgbBytes);
    for (let src = 0, dst = 0; dst < rgbBytes; src += 4, dst += 3) {
      rgb[dst] = rgba[src];
      rgb[dst + 1] = rgba[src + 1];
      rgb[dst + 2] = rgba[src + 2];
    }
    this.#pushSelected(rgb, captureTimeS, sensorSpeed);
  }

  #pushSelected(rgb, captureTimeS, sensorSpeed) {
    if (!validSpeed(sensorSpeed)) throw new RangeError('Expected finite nonnegative sensor speed');
    if (!Number.isFinite(captureTimeS)) throw new RangeError('camera capture time must be finite seconds');
    const h = this.#selected;
    const { completed } = h.append(rgb, ++h.lastSeq, captureTimeS, undefined, sensorSpeed);
    if (completed) this.#poke();
  }

  /* ---------- Crew cameras: one independent history per robot ---------- */

  /**
   * Start (or restart, with a newer generation) the robot's own camera history. Other robots and the selected camera
   * are untouched; a clip or result of the robot's earlier generation is discarded.
   */
  trackCrew(robotId, generation) {
    if (!validCamera(robotId, generation)) return { ok: false, reason: 'invalid' };
    if (generation <= (this.#crewGenerations.get(robotId) ?? 0)) return { ok: false, reason: 'late' };
    const old = this.#crew.get(robotId);
    if (!old && this.#crew.size >= crewLimit) return { ok: false, reason: 'capacity' };
    if (old) this.#remove(old);
    const h = new CameraHistory(`crew:${robotId}`, robotId, generation, windowSize, true);
    this.#crew.set(robotId, h);
    this.#crewGenerations.set(robotId, generation);
    this.#order.push(h);
    return { ok: true };
  }

  untrackCrew(robotId, generation) {
    if (!validCamera(robotId, generation)) return { ok: false, reason: 'invalid' };
    const h = this.#crew.get(robotId);
    if (!h) return { ok: false, reason: 'untracked' };
    if (generation !== h.generation) return { ok: false, reason: generation < h.generation ? 'late' : 'mixed' };
    this.#remove(h);
    this.#crew.delete(robotId);
    return { ok: true };
  }

  /** Forget every crew camera (the camera socket closed); generations start afresh. */
  resetCrew() {
    for (const h of this.#crew.values()) this.#remove(h);
    this.#crew.clear();
    this.#crewGenerations.clear();
  }

  /**
   * One crew frame. Accepted only as the next frame of the robot's current generation: frame_seq after the last
   * accepted one and its capture time 1/8 s on (a forward jump starts a new window). Late (older generation, earlier
   * sequence, time or exposure tick), mixed (a generation not tracked) and frozen frames are rejected and never
   * buffered; a frozen one also discards the partial window. Frozen: the same capture time or exposure tick as the last
   * frame, or, for a camera that sends no exposure ticks, the same bytes. With a strictly increasing exposure tick an
   * unchanged image is a fresh observation of a still scene. A generation either always sends `exposure_tick` (a
   * non-negative integer, the simulation tick the frame was rendered at) or never does.
   * @returns {{accepted: boolean, reason?: string, restarted?: boolean, windowStartSeq?: number, dropped?: {frame_seq: number}}}
   */
  pushCrewFrame(robotId, generation, frameSeq, captureTimeS, rgb, exposureTick, sensorSpeed) {
    if (!validCamera(robotId, generation)) return { accepted: false, reason: 'invalid' };
    const h = this.#crew.get(robotId);
    if (!h) return { accepted: false, reason: 'untracked' };
    if (generation !== h.generation) return { accepted: false, reason: generation < h.generation ? 'late' : 'mixed' };
    if (!Number.isSafeInteger(frameSeq) || frameSeq < 1 || !Number.isFinite(captureTimeS) || captureTimeS < 0
        || !validSpeed(sensorSpeed) || !(rgb instanceof Uint8Array) || rgb.length !== rgbBytes) {
      return { accepted: false, reason: 'invalid' };
    }
    const exposed = exposureTick !== undefined;
    if ((exposed && (!Number.isSafeInteger(exposureTick) || exposureTick < 0)) || (h.lastSeq > 0 && exposed !== h.exposed)) {
      return { accepted: false, reason: 'invalid' };
    }
    let restarted = false, windowStartSeq;
    if (h.lastSeq > 0) {
      if (frameSeq <= h.lastSeq || captureTimeS < h.lastCapture || (exposed && exposureTick < h.lastExposure)) {
        return { accepted: false, reason: 'late' };
      }
      const frozen = captureTimeS === h.lastCapture
        || (exposed ? exposureTick === h.lastExposure : sameBytes(rgb, h.lastRgb));
      if (frozen) {
        // A stalled camera: the clip would hold a repeated sample. Its window starts again after it.
        h.restart();
        h.lastSeq = frameSeq;
        h.lastCapture = captureTimeS;
        if (exposed) h.lastExposure = exposureTick;
        return { accepted: false, reason: 'frozen' };
      }
      const contiguous = frameSeq === h.lastSeq + 1 && Math.abs(captureTimeS - h.lastCapture - framePeriodS) <= captureToleranceS;
      if (!contiguous) {
        restarted = h.restart();
        windowStartSeq = frameSeq;
      }
    }
    const copy = Uint8Array.from(rgb);
    h.lastSeq = frameSeq;
    h.lastCapture = captureTimeS;
    h.lastRgb = copy;
    h.exposed = exposed;
    if (exposed) h.lastExposure = exposureTick;
    const { completed, replaced } = h.append(copy, frameSeq, captureTimeS, exposureTick, sensorSpeed);
    if (completed) this.#poke();
    return { accepted: true, restarted, ...(windowStartSeq && { windowStartSeq }),
      ...(replaced ? { dropped: { frame_seq: replaced.frameSeq } } : {}) };
  }

  /** Crew predictions not yet taken, in robot track order. */
  takeCrewPredictions() {
    const out = [];
    for (const h of this.#crew.values()) {
      if (!h.latest || h.latest.frame_seq <= h.published) continue;
      h.published = h.latest.frame_seq;
      out.push({ robot_id: h.robotId, generation: h.generation, prediction: h.latest });
    }
    return out;
  }

  /** Per-robot counters, for receipts. */
  crewStats() {
    return [...this.#crew.values()].map((h) => ({
      robot_id: h.robotId, generation: h.generation, last_seq: h.lastSeq, inferences: h.inferenceCount,
      dropped: h.dropped, restarts: h.restarts, waiting: Boolean(h.pending), latest_seq: h.latest?.frame_seq ?? null,
    }));
  }

  #remove(h) {
    h.closed = true;
    h.pending = undefined;
    const index = this.#order.indexOf(h);
    if (index < 0) return;
    this.#order.splice(index, 1);
    if (index < this.#cursor) this.#cursor--;
    if (this.#cursor >= this.#order.length) this.#cursor = 0;
  }

  #poke() {
    this.#wake?.();
    this.#wake = undefined;
  }

  /** Round robin: the first camera at or after the cursor with a waiting clip; the cursor moves past it. */
  #nextClip() {
    const n = this.#order.length;
    for (let i = 0; i < n; i++) {
      const index = (this.#cursor + i) % n;
      const history = this.#order[index];
      if (!history.pending) continue;
      const clip = history.pending;
      history.pending = undefined;
      this.#cursor = (index + 1) % n;
      return { history, clip };
    }
    return null;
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
    const modelSource = predictionSource(this.mode, description?.device);
    this.device = description.device;
    const tap = live ? 'pool' : 'kitchen-summary';
    const id = 'kitchen-infer';
    const clipName = 'frames.npy';
    const clipPath = join(this.scratch, clipName);
    const latentPath = join(this.scratch, `${id}.${tap}.npy`);
    // A clip whose camera was reset, re-tracked or untracked meanwhile is never inferred or published.
    const stale = (history, clip) => history.closed || clip.generation !== history.generation;
    while (!signal.aborted) {
      if (this.worker.error) throw this.worker.error;
      const next = this.#nextClip();
      if (!next) {
        await new Promise((resolve) => { this.#wake = resolve; });
        continue;
      }
      const { history, clip } = next;
      const started = performance.now();
      await writeFile(clipPath, encodeClip(clip.frames), { signal });
      const digest = await digestClip(clipPath, signal);
      signal.throwIfAborted();
      if (stale(history, clip)) continue;
      const reply = await this.worker.request('infer', id, {
        inputs: [{ name: clipName, blake3: digest }],
        params: { seed: 42, tap_layers: [tap], pool_tokens: true,
          ...(live && clip.sensorSpeed !== undefined && {sensor_speed_mps: clip.sensorSpeed}) },
        output_quota_bytes: 1024 * 1024,
      });
      const npy = await readFile(latentPath);
      await rm(latentPath);
      if (stale(history, clip) || signal.aborted) continue;
      if (reply.model_mode !== (live ? 'badas3' : 'synthetic')
          || reply.device !== this.device
          || !Number.isFinite(reply.collision_risk) || !Number.isFinite(reply.speed_mps)) {
        throw new Error('world-model result has an unexpected model/device or non-finite risk or speed');
      }
      if (live && (!Number.isFinite(reply.risk_logit) || !validTrajectoryHeads(reply)
          || reply.trajectory_dt_s !== 0.1 || reply.speed_source !== (clip.sensorSpeed === undefined ? 'head' : 'sensor')
          || (clip.sensorSpeed !== undefined && Math.abs(reply.speed_mps - Math.fround(clip.sensorSpeed)) > 1e-5))) {
        throw new Error('invalid BADAS3 risk logit or trajectory heads');
      }
      const { channels, ...latent } = readPooledChannels(npy, tap, history.previous?.channels);
      const plan = live ? selectedControlPlan(reply.trajectory_controls[reply.trajectory_best_mode], reply.speed_mps, reply.trajectory_dt_s) : [];
      history.previous = { channels };
      this.inferenceCount++;
      history.inferenceCount++;
      const finished = performance.now();
      const prediction = {
        collision_risk: reply.collision_risk,
        risk_logit: live ? reply.risk_logit : null,
        steering_rad: plan[0]?.steering_rad ?? 0,
        accel_mps2: plan[0]?.accel_mps2 ?? 0,
        ...(live && {speed_source: reply.speed_source, control_plan: plan, control_dt_s: reply.trajectory_dt_s}),
        speed_mps: reply.speed_mps,
        trajectory_xy: live ? reply.trajectory_xy : [],
        trajectory_mode_probs: live ? reply.trajectory_mode_probs : [],
        trajectory_best_mode: live ? reply.trajectory_best_mode : null,
        ...latent,
        latency_ms: finished - started,
        inference_count: this.inferenceCount,
        model_source: modelSource,
        device: this.device,
        frame_seq: clip.frameSeq,
        capture_time_s: clip.captureTimeS,
      };
      if (history.crew) {
        Object.assign(prediction, {
          window_first_seq: clip.firstSeq,
          window_start_s: clip.startS,
          clip_blake3: digest,
          robot_inference_count: history.inferenceCount,
          queue_ms: started - clip.completedAt,
          ...(clip.exposureTick === undefined ? {} : { window_first_exposure_tick: clip.firstExposure, exposure_tick: clip.exposureTick }),
        });
      }
      history.latest = prediction;
      this.served.push({
        camera: history.key, generation: clip.generation, frame_seq: clip.frameSeq, clip_blake3: digest,
        queue_ms: started - clip.completedAt, latency_ms: finished - started, inference_count: this.inferenceCount,
        collision_risk: reply.collision_risk,
      });
      if (this.served.length > servedLogLimit) this.served.shift();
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
