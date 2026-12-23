import {isTrainedBadasSource, type BadasControl, type WmPrediction} from './badas_edge';
import type {WmStepInput} from './lie_fleet';

export const CLIP_FRAMES = 16;
export const MAX_CONTROL_LAG_FRAMES = 2 * CLIP_FRAMES;
export const FRAME_PERIOD_S = 1 / 8;
export const OPTICAL_STEP_S = FRAME_PERIOD_S / 4;
export const BADAS_CHECKPOINT_SHA256 = 'ef0e12517cbea460e644e8aa6153f52923306b1cc7651fc74ed5551688c011c7';
export const BADAS_COMPACT = {
  schema: 'frob.badas.webgpu/3',
  bits: 7, block: 128, bytes: 935_772_293, download: 935_740_312,
  digest: '5890b031a0a536750b1068a6d7728e5c491af0486b471dd15ea87b50faaac44e',
  precision: 'wgsl-q7a128-f32',
} as const;
const BADAS_REFERENCE = {
  download: 4_114_094_731,
  digest: '18889600c80a136f3fc54ce32e39c4151d37d20e89d4ffb3ae6c7dc9330320d6',
  precision: 'fp32',
} as const;

/** Historical evaluation URLs keep their FP32 reference. Request the live
 * model explicitly with badas=webgpu when evaluating the compact export. */
export function browserCheckpoint(query: URLSearchParams) {
  const request = query.get('badas')?.toLowerCase();
  return request === 'fp32' || (query.get('evaluation') === 'lockstep' && request !== 'webgpu')
    ? BADAS_REFERENCE : BADAS_COMPACT;
}

/** The site and local launcher use the same released weights and camera protocol. */
export function requireKitchenCheckpoint(packet: unknown, expected: ReturnType<typeof browserCheckpoint>) {
  if (!record(packet) || packet.type !== 'ready' || packet.mode !== 'nexar-hf' ||
      packet.manifest_sha256 !== expected.digest || packet.precision !== expected.precision ||
      packet.model_id !== 'empiricearth/badas-3.0@3.10.0' ||
      packet.model_source !== 'badas3-webgpu' || packet.checkpoint_sha256 !== BADAS_CHECKPOINT_SHA256 || !record(packet.crew) ||
      packet.crew.protocol !== 'frob.kitchen.crew/1' || packet.crew.window_frames !== CLIP_FRAMES ||
      packet.crew.fps !== 8) {
    throw new Error('The kitchen requires the trained BADAS 3.0 checkpoint and per-robot cameras.');
  }
}

/** Consume whole mechanics ticks. A pending exposure owns its physical pose until the camera reads it. */
export function fixedMechanicsSteps(elapsedS: number, stepS: number, untilExposureS = Infinity) {
  const elapsedTicks = Math.floor((elapsedS + 1e-9) / stepS);
  const availableTicks = Math.max(0, Math.floor((untilExposureS + 1e-9) / stepS));
  return {
    steps: Math.min(elapsedTicks, availableTicks),
    // A slow sensor can drop wall time, but cannot create a backlog of physical steps.
    remainderS: Math.max(0, elapsedS - elapsedTicks * stepS),
  };
}

export type WorkerMode = 'webgpu' | 'nexar-hf' | 'synthetic';
export interface CameraExposure {
  tick: number;
  timeS: number;
  speedMps?: number;
}

interface CameraFrame {
  type: 'fpv';
  robot_id: string;
  generation: number;
  frame_seq: number;
  exposure_tick?: number;
  capture_time_s?: number;
  width: number;
  height: number;
  rgb_base64: string;
  sensor_speed_mps?: number;
}

/** Encode the captured RGB view for the checkpoint worker and exposure recorder. */
export function encodeCameraRgb(rgb: Uint8Array): string {
  if (typeof rgb.toBase64 === 'function') return rgb.toBase64();
  let bytes = '';
  for (let i = 0; i < rgb.length; i += 8192) bytes += String.fromCharCode(...rgb.subarray(i, i + 8192));
  return btoa(bytes);
}

/** Restore the exact top-down RGB sent on the wire into the inspector's opaque canvas. */
export function restoreCameraImage(rgbBase64: string, rgba: Uint8ClampedArray) {
  const bytes = atob(rgbBase64);
  if (rgba.length % 4 !== 0 || bytes.length !== rgba.length / 4 * 3) throw new RangeError('Camera image size mismatch');
  for (let src = 0, dest = 0; dest < rgba.length; src += 3, dest += 4) {
    rgba[dest] = bytes.charCodeAt(src);
    rgba[dest + 1] = bytes.charCodeAt(src + 1);
    rgba[dest + 2] = bytes.charCodeAt(src + 2);
    rgba[dest + 3] = 255;
  }
}

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function finite(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

function vector(value: unknown, length: number): value is number[] {
  return Array.isArray(value) && value.length === length && value.every(finite);
}

function trajectory(value: unknown): value is [number, number][] {
  return Array.isArray(value) && value.length === 64 && value.every(point => vector(point, 2));
}

function control(value: unknown): value is BadasControl {
  return record(value) && finite(value.accel_mps2) && finite(value.curvature_inv_m) &&
    finite(value.steering_rad) && finite(value.target_speed_mps) && value.target_speed_mps >= 0;
}

/** Forecast time starts at exposure, including time spent queueing or running inference. */
export function badasControlAt(p: WmPrediction, nowS: number) {
  if (!p.control_plan || p.capture_time_s === undefined) return undefined;
  const elapsed = nowS - p.capture_time_s;
  if (!Number.isFinite(elapsed) || elapsed < 0) return undefined;
  const index = Math.floor((elapsed + 1e-9) / 0.1);
  const sample = p.control_plan[index];
  return sample && {...sample, index};
}

export function cameraCommand(p: (WmPrediction & {mode_probabilities?: number[]}) | null, nowS: number): WmStepInput {
  const sample = p && badasControlAt(p, nowS);
  if (p && isTrainedBadasSource(p.model_source) && !sample) p = null;
  const mode = p?.candidate_trajectories.findIndex(arc => arc.chosen) ?? -1;
  const weight = p?.mode_probabilities?.[mode];
  return {
    ...(sample && p?.speed_source === 'sensor' && {sensor_speed_mps: p.speed_mps}),
    ...(sample && weight !== undefined && {selected_mode_probability: weight}),
    collision_risk: p?.collision_risk ?? 0, steering_rad: sample?.steering_rad ?? p?.steering_rad ?? 0,
    accel_mps2: sample?.accel_mps2 ?? p?.accel_mps2 ?? 0,
    speed_mps: sample?.target_speed_mps ?? p?.speed_mps ?? 0,
    source: p?.model_source ?? 'idle', frame_seq: p?.frame_seq ?? 0, latency_ms: p?.latency_ms ?? 0,
  };
}

/** The controller's ceiling on a camera speed reference [m/s] (lie_fleet clamps the camera's speed to it). */
export const NEGATIVE_CONTROL_SPEED_MPS = 2.5;

/** The paired study's negative control: whenever a trained reply would steer the robot, it instead commands the
 * maximum allowed speed with no risk and no steering. It acts on the reply's schedule, so every arm sees the same
 * first clip, and the controller ignores risk for this source (see `lie_fleet.ts`). */
export function negativeControlCommand(p: (WmPrediction & {mode_probabilities?: number[]}) | null, nowS: number): WmStepInput {
  const replaced = cameraCommand(p, nowS);
  if (replaced.source === 'idle') return replaced;
  return {collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: NEGATIVE_CONTROL_SPEED_MPS,
    source: 'negative-control', frame_seq: replaced.frame_seq, latency_ms: replaced.latency_ms};
}

export interface CameraPrediction extends WmPrediction {
  robot_id: string;
  generation: number;
  capture_time_s: number;
  exposure_tick?: number;
  clip_blake3?: string;
  latent_channels: number;
  mode_probabilities: number[];
}

/** One selected optical frame, including body swaps that reuse the same robot ID. */
export class WeightedCamera {
  robot = '';
  generation = 0;
  sent = 0;
  lastInterrupted = 0;
  latest: CameraPrediction | null = null;
  lastSubmission: {frame: CameraFrame; atMs: number} | null = null;
  private readonly exposures = new Map<number, CameraExposure>();

  focus(robot: string, generation = this.generation + 1) {
    if (!Number.isSafeInteger(generation) || generation <= this.generation) throw new RangeError('Stale camera generation');
    this.robot = robot;
    this.generation = generation;
    this.sent = 0;
    this.lastInterrupted = 0;
    this.latest = null;
    this.lastSubmission = null;
    this.exposures.clear();
    return {type: 'focus', robot_id: robot, generation: this.generation};
  }

  get waiting() {
    const fresh = this.sent - this.lastInterrupted;
    return this.lastInterrupted + fresh - fresh % CLIP_FRAMES > Math.max(this.latest?.frame_seq ?? 0, this.lastInterrupted);
  }

  get inferenceBacklogFull() {
    const since = Math.max(this.latest?.frame_seq ?? 0, this.lastInterrupted);
    return this.sent - since >= MAX_CONTROL_LAG_FRAMES;
  }

  get controlPrediction() {
    const p = this.latest;
    return p && p.frame_seq > this.lastInterrupted && this.sent - p.frame_seq <= MAX_CONTROL_LAG_FRAMES ? p : null;
  }

  get windowFill() {
    return (this.sent - this.lastInterrupted) % CLIP_FRAMES || (this.waiting ? CLIP_FRAMES : 0);
  }

  /** A delayed GPU copy belongs to its original sensor and can advance it only once. */
  ownsReadback(generation: number, exposure: CameraExposure) {
    const last = this.exposures.get(this.sent);
    return generation === this.generation && (!last || (exposure.tick > last.tick && exposure.timeS > last.timeS));
  }

  frame(rgbBase64: string, exposure?: CameraExposure, send?: (frame: CameraFrame) => void): CameraFrame {
    if (!this.robot) throw new Error('Select a robot before submitting camera frames');
    if (exposure && (!Number.isSafeInteger(exposure.tick) || exposure.tick < 0 ||
        !Number.isFinite(exposure.timeS) || exposure.timeS < 0 || (exposure.speedMps !== undefined &&
          (!Number.isFinite(exposure.speedMps) || exposure.speedMps < 0)))) throw new RangeError('Invalid camera exposure');
    if (this.sent && Boolean(exposure) !== this.exposures.has(this.sent)) throw new Error('Camera exposure clock changed');
    if (exposure && !this.ownsReadback(this.generation, exposure)) throw new Error('Out-of-order camera exposure');
    const seq = this.sent + 1;
    const frame: CameraFrame = {
      type: 'fpv', robot_id: this.robot, generation: this.generation, frame_seq: seq,
      ...(exposure && {exposure_tick: exposure.tick, capture_time_s: exposure.timeS}),
      ...(exposure?.speedMps !== undefined && {sensor_speed_mps: exposure.speedMps}),
      width: 256, height: 256, rgb_base64: rgbBase64,
    };
    if (send) {
      send(frame);
      // The immutable wire string already exists. Keep only the last successful submission for this body.
      this.lastSubmission = {frame, atMs: performance.now()};
    }
    this.sent = seq;
    if (exposure) {
      this.exposures.set(seq, {tick: exposure.tick, timeS: exposure.timeS, speedMps: exposure.speedMps});
      // Keep both ends of every clip that can still drive the controller.
      this.exposures.delete(seq - MAX_CONTROL_LAG_FRAMES - CLIP_FRAMES);
    }
    return frame;
  }

  accept(packet: unknown, mode: WorkerMode, crew = false): CameraPrediction | null {
    if (!record(packet) || packet.type !== (crew ? 'crew_prediction' : 'prediction') || packet.robot_id !== this.robot ||
        packet.generation !== this.generation || (!crew && !this.waiting)) return null;
    const p = packet.prediction;
    if (!record(p)) return null;
    const seq = p.frame_seq;
    if (!finite(seq) || !Number.isSafeInteger(seq) || seq < CLIP_FRAMES || (!crew && seq % CLIP_FRAMES !== 0) ||
        seq <= (this.latest?.frame_seq ?? 0) || seq > this.sent) return null;
    const firstSeq = seq - CLIP_FRAMES + 1;
    // A completed clip can arrive after the server reports a frozen exposure.
    if (firstSeq <= this.lastInterrupted) return null;
    const first = this.exposures.get(firstSeq), last = this.exposures.get(seq);
    if (this.exposures.size && (!first || !last)) return null;
    if (crew && (p.window_first_seq !== firstSeq ||
        p.window_start_s !== (first?.timeS ?? (firstSeq - 1) * FRAME_PERIOD_S) ||
        (first && p.window_first_exposure_tick !== first.tick) || (last && p.exposure_tick !== last.tick) ||
        typeof p.clip_blake3 !== 'string' || !/^[0-9a-f]{64}$/.test(p.clip_blake3))) {
      throw new Error('Invalid crew camera clip identity');
    }
    const {collision_risk, steering_rad, speed_mps, accel_mps2, latency_ms, latent_norm, latent_delta, capture_time_s} = p;
    const summary = p.latent_summary;
    const groups = p.latent_groups;
    const weighted = mode !== 'synthetic';
    const source = p.model_source;
    if (typeof source !== 'string' || (weighted ? !isTrainedBadasSource(source) : source !== 'synthetic') ||
        (mode === 'webgpu' && (source !== 'badas3-webgpu' || last?.speedMps === undefined)) ||
        capture_time_s !== (last?.timeS ?? (seq - 1) * FRAME_PERIOD_S) ||
        !finite(collision_risk) || collision_risk < 0 || collision_risk > 1 ||
        !finite(steering_rad) || !finite(speed_mps) || !finite(accel_mps2) || !finite(latency_ms) || latency_ms < 0 ||
        !finite(latent_norm) || !finite(latent_delta) || latent_norm < 0 || latent_delta < 0 ||
        !record(summary) || !finite(summary.count) || !Number.isSafeInteger(summary.count) || summary.count <= 0 ||
        (weighted && (summary.tap !== 'pool' || summary.count !== 1408)) ||
        !vector(groups, 16) || groups.some(v => v < 0)) throw new Error('Invalid kitchen worker output');

    let riskLogit: number;
    const arcs: WmPrediction['candidate_trajectories'] = [];
    let probabilities: number[] = [];
    if (weighted) {
      const paths = p.trajectory_xy;
      const probs = p.trajectory_mode_probs;
      const best = p.trajectory_best_mode;
      if (!finite(p.risk_logit) || !Array.isArray(paths) || paths.length !== 6 || !paths.every(trajectory) ||
          p.speed_source !== (last?.speedMps === undefined ? 'head' : 'sensor') ||
          (last?.speedMps !== undefined && Math.abs(speed_mps - Math.fround(last.speedMps)) > 1e-5) ||
          p.control_dt_s !== 0.1 || !Array.isArray(p.control_plan) || p.control_plan.length !== 64 ||
          !p.control_plan.every(control) || p.control_plan[0]?.accel_mps2 !== accel_mps2 ||
          p.control_plan[0]?.steering_rad !== steering_rad ||
          !vector(probs, 6) || probs.some(v => v < 0 || v > 1) || Math.abs(probs.reduce((a, b) => a + b, 0) - 1) > 1e-4 ||
          !finite(best) || !Number.isInteger(best) || best < 0 || best >= paths.length ||
          probs[best] !== Math.max(...probs)) {
        throw new Error('Invalid BADAS trajectory heads');
      }
      riskLogit = p.risk_logit;
      probabilities = probs;
      for (const [i, points] of paths.entries()) {
        const [forward, left] = points[12]!;
        // The model emits one clip risk. Per-mode scores are selection probabilities.
        arcs.push({id: 'mode_' + i, steer_rad: forward > 0 ? Math.atan2(left, forward) : 0,
          risk: collision_risk, chosen: i === best, points});
      }
    } else {
      const probability = Math.max(1e-8, Math.min(1 - 1e-8, collision_risk));
      riskLogit = Math.log(probability / (1 - probability));
    }
    const history = [...(this.latest?.latent_history ?? []), latent_delta].slice(-24);
    this.latest = {
      robot_id: this.robot, generation: this.generation, frame_seq: seq, capture_time_s,
      ...(last && {exposure_tick: last.tick}),
      ...(crew && {clip_blake3: p.clip_blake3 as string}),
      model_source: source, collision_risk, risk_logit: riskLogit, steering_rad, speed_mps, accel_mps2,
      ...(weighted && {speed_source: p.speed_source as 'sensor' | 'head', control_plan: p.control_plan as BadasControl[]}),
      latency_ms, window_fill: CLIP_FRAMES, window_capacity: CLIP_FRAMES,
      latent_norm, latent_delta, latent_summary: groups, latent_channels: summary.count, latent_history: history,
      patch_risk_16x16: [], candidate_trajectories: arcs, mode_probabilities: probabilities,
    };
    return this.latest;
  }
}

export interface AppliedPrediction {
  robot_id: string;
  generation: number;
  frame_seq: number;
  exposure_tick?: number;
  capture_time_s?: number;
  received_tick: number;
  tick: number;
  source: string;
}

export interface CrewCamera {
  camera: WeightedCamera;
  nextSampleS: number;
  receivedTick: number;
  inferences: number;
  applied: AppliedPrediction | null;
}

/** A changed body gets new optics even if it keeps its old fleet ID. Inspecting a robot leaves all clips running. */
export class CrewCameras {
  readonly streams = new Map<string, CrewCamera>();
  private generation = 0;

  roster(ids: readonly string[], nowS: number, renew: true | string | false = false) {
    const wanted = new Set(ids);
    let changed = false;
    for (const id of this.streams.keys()) {
      if (!wanted.has(id)) {
        this.streams.delete(id);
        changed = true;
      }
    }
    for (const id of wanted) {
      if (this.streams.has(id) && renew !== true && renew !== id) continue;
      const camera = new WeightedCamera();
      camera.focus(id, ++this.generation);
      this.streams.set(id, {camera, nextSampleS: nowS, receivedTick: 0, inferences: 0, applied: null});
      changed = true;
    }
    return changed ? [...this.streams.values()].map(({camera}) => ({robot_id: camera.robot, generation: camera.generation})) : null;
  }

  accept(packet: unknown, mode: WorkerMode, tick: number) {
    if (!record(packet) || typeof packet.robot_id !== 'string') return null;
    const stream = this.streams.get(packet.robot_id);
    const prediction = stream?.camera.accept(packet, mode, true);
    if (!stream || !prediction) return null;
    stream.receivedTick = tick;
    stream.inferences++;
    return prediction;
  }

  /** Re-arm this camera's backlog at the first exposure the worker will use after a gap or frozen frame. */
  updateWindow(packet: unknown) {
    if (!record(packet) || typeof packet.robot_id !== 'string') return;
    const camera = this.streams.get(packet.robot_id)?.camera;
    if (!camera || camera.generation !== packet.generation) return;
    const accepted = packet.type === 'crew_restart';
    if (!accepted) {
      if (packet.type !== 'crew_reject' || packet.reason === 'late') return;
      if (packet.reason !== 'frozen') throw new Error(`Camera ${camera.robot}: ${packet.reason}`);
    }
    const seq = packet.frame_seq;
    if (!finite(seq) || !Number.isSafeInteger(seq) || seq < 1 || seq > camera.sent) {
      throw new Error('Invalid crew camera window boundary');
    }
    // A forward jump includes this exposure. A frozen exposure was rejected.
    camera.lastInterrupted = Math.max(camera.lastInterrupted, accepted ? seq - 1 : seq);
  }

  get nextSampleS() {
    let next = Infinity;
    for (const stream of this.streams.values()) next = Math.min(next, stream.nextSampleS);
    return next;
  }

  get inferenceBacklogFull() {
    for (const {camera} of this.streams.values()) if (camera.inferenceBacklogFull) return true;
    return false;
  }

  /** Only a repeatable evaluation waits for every camera. Live control already
   * expires stale forecasts and falls back to the nominal route each tick. */
  clockHold(lockstep: boolean, connected: boolean) {
    if (!lockstep) return null;
    if (!connected) return 'connection';
    for (const {camera} of this.streams.values()) if (camera.waiting) return 'inference';
    return null;
  }
}
