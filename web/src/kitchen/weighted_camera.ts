import type {WmPrediction} from './badas_edge';

export const CLIP_FRAMES = 16;
export const FRAME_PERIOD_S = 1 / 8;
export type WorkerMode = 'nexar-hf' | 'synthetic';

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

export interface CameraPrediction extends WmPrediction {
  robot_id: string;
  generation: number;
  capture_time_s: number;
  latent_channels: number;
  mode_probabilities: number[];
}

/** One selected optical frame, including body swaps that reuse the same robot ID. */
export class WeightedCamera {
  robot = '';
  generation = 0;
  sent = 0;
  latest: CameraPrediction | null = null;

  focus(robot: string) {
    this.robot = robot;
    this.generation++;
    this.sent = 0;
    this.latest = null;
    return {type: 'focus', robot_id: robot, generation: this.generation};
  }

  get waiting() {
    return this.sent - this.sent % CLIP_FRAMES > (this.latest?.frame_seq ?? 0);
  }

  get windowFill() {
    return this.sent % CLIP_FRAMES || (this.waiting ? CLIP_FRAMES : 0);
  }

  frame(rgbBase64: string) {
    if (!this.robot) throw new Error('Select a robot before submitting camera frames');
    return {
      type: 'fpv', robot_id: this.robot, generation: this.generation, frame_seq: ++this.sent,
      width: 256, height: 256, rgb_base64: rgbBase64,
    };
  }

  accept(packet: unknown, mode: WorkerMode): CameraPrediction | null {
    if (!record(packet) || packet.type !== 'prediction' || packet.robot_id !== this.robot ||
        packet.generation !== this.generation || !this.waiting) return null;
    const p = packet.prediction;
    if (!record(p)) return null;
    const seq = p.frame_seq;
    if (!finite(seq) || !Number.isSafeInteger(seq) || seq % CLIP_FRAMES !== 0 ||
        seq <= (this.latest?.frame_seq ?? 0) || seq > this.sent) return null;
    const {collision_risk, steering_rad, speed_mps, accel_mps2, latency_ms, latent_norm, latent_delta, capture_time_s} = p;
    const summary = p.latent_summary;
    const groups = p.latent_groups;
    const weighted = mode === 'nexar-hf';
    const source = weighted ? 'badas3-mps' : 'synthetic';
    if (p.model_source !== source || capture_time_s !== (seq - 1) * FRAME_PERIOD_S ||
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
          !vector(probs, 6) || probs.some(v => v < 0 || v > 1) || Math.abs(probs.reduce((a, b) => a + b, 0) - 1) > 1e-4 ||
          !finite(best) || !Number.isInteger(best) || best < 0 || best >= paths.length) {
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
      model_source: source, collision_risk, risk_logit: riskLogit, steering_rad, speed_mps, accel_mps2,
      latency_ms, window_fill: CLIP_FRAMES, window_capacity: CLIP_FRAMES,
      latent_norm, latent_delta, latent_summary: groups, latent_channels: summary.count, latent_history: history,
      patch_risk_16x16: [], candidate_trajectories: arcs, mode_probabilities: probabilities,
    };
    return this.latest;
  }
}
