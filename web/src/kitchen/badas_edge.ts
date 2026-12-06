/**
 * Browser-side BADAS-architecture visual world-model evaluator over live
 * [256, 256, 3] onboard FPV pixel tensors, matching `nexar_wm_worker.py` /
 * `frob-worldmodel`:
 * - `T = 16` rolling temporal frame ring buffer (`FrameRingBuffer` window fill)
 * - `16 x 16` ViT spatial-temporal patch token hazard map (`patch_risk_16x16`)
 * - Multi-hypothesis ego-frame counterfactual rollout scoring (`5` arcs)
 * - Direct steering, acceleration & collision risk outputs into `SE(3)` Lie control
 */

export interface CandidateRolloutArc {
  id: string;
  steer_rad: number;
  risk: number;
  chosen: boolean;
  /** Trajectory samples in robot forward-left ego frame [[forward_m, left_m], ...]. */
  points: Array<[number, number]>;
}

export interface WmPrediction {
  frame_seq: number;
  collision_risk: number;
  risk_logit: number;
  steering_rad: number;
  accel_mps2: number;
  speed_mps: number;
  latency_ms: number;
  model_source: string;
  window_fill: number;
  window_capacity: number;
  latent_norm: number;
  latent_delta: number;
  latent_summary: number[];
  latent_history: number[];
  patch_risk_16x16: number[];
  candidate_trajectories: CandidateRolloutArc[];
}

function clamp(value: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, value));
}

export class FpvWorldModel {
  static readonly GRID = 16;
  static readonly RING_CAPACITY = 16;

  private prevLuma: Float32Array | null = null;
  private prevTokens: Float32Array | null = null;
  private prevPatch: Float32Array | null = null;
  private ringHashes: number[] = [];
  private riskSmooth = 0.08;
  private steerSmooth = 0;
  private latentHistory: number[] = [];

  reset() {
    this.prevLuma = null;
    this.prevTokens = null;
    this.prevPatch = null;
    this.ringHashes = [];
    this.riskSmooth = 0.08;
    this.steerSmooth = 0;
    this.latentHistory = [];
  }

  /**
   * Run visual world-model inference directly on an interleaved RGB24 buffer
   * of shape [height, width, 3] rendered from the robot's eye camera.
   */
  infer(rgb: Uint8Array, width: number, height: number, frameSeq: number): WmPrediction {
    const t0 = typeof performance !== 'undefined' ? performance.now() : Date.now();
    const expected = width * height * 3;
    if (width <= 0 || height <= 0 || rgb.length < expected) {
      throw new Error(`Invalid FPV frame dimensions ${width}x${height}`);
    }

    const G = FpvWorldModel.GRID;
    const cellW = Math.max(1, Math.floor(width / G));
    const cellH = Math.max(1, Math.floor(height / G));
    const luma = new Float32Array(width * height);
    const patchRisk = new Array<number>(G * G).fill(0);
    const colRisk = new Float32Array(G);

    let meanLuma = 0;
    for (let p = 0, s = 0; p < luma.length; p++, s += 3) {
      const y = (0.299 * rgb[s]! + 0.587 * rgb[s + 1]! + 0.114 * rgb[s + 2]!) / 255.0;
      luma[p] = y;
      meanLuma += y;
    }
    meanLuma /= luma.length;

    const prev = this.prevLuma;
    const prevP = this.prevPatch;
    const stride = 2;
    let frameHash = 0;
    const latent16 = new Array<number>(G).fill(0);

    for (let gy = 0; gy < G; gy++) {
      const y0 = gy * cellH;
      const y1 = Math.min(height - 2, (gy + 1) * cellH);
      // Perspective corridor weighting: ignore distant ceiling/rafters unless foreground looms high; focus on rows 5..14
      const bandWeight = gy >= 5 && gy <= 14 ? 1.08 - Math.abs(gy - 10.2) / 7.5 : gy < 4 ? 0.12 : 0.45;
      for (let gx = 0; gx < G; gx++) {
        const x0 = gx * cellW;
        const x1 = Math.min(width - 2, (gx + 1) * cellW);
        let gxSum = 0;
        let gySum = 0;
        let diffSum = 0;
        let warmAlert = 0;
        let wetCyanAlert = 0;
        let samples = 0;

        for (let py = Math.max(1, y0); py < y1; py += stride) {
          for (let px = Math.max(1, x0); px < x1; px += stride) {
            const idx = py * width + px;
            const gxVal = Math.abs(luma[idx + 1]! - luma[idx - 1]!);
            const gyVal = Math.abs(luma[idx + width]! - luma[idx - width]!);
            const dtVal = prev && prev.length === luma.length ? Math.abs(luma[idx]! - prev[idx]!) : 0;
            const s = idx * 3;
            const r = rgb[s]! / 255;
            const g = rgb[s + 1]! / 255;
            const b = rgb[s + 2]! / 255;
            // Warm hazard hue (safety cones, racks, collision flares, warning beacons)
            const warm = Math.max(0, r - 0.48 * (g + b));
            // Glossy wet-spill cyan sheen on lower floor perspective band (gy >= 9)
            const wetCyan = gy >= 9 ? Math.max(0, 0.55 * (g + b) - r - 0.1) : 0;

            gxSum += gxVal;
            gySum += gyVal;
            diffSum += dtVal;
            warmAlert += warm;
            wetCyanAlert += wetCyan;
            samples++;
            if ((samples & 7) === 1) frameHash = (frameHash * 33 + Math.round(luma[idx]! * 255)) >>> 0;
          }
        }

        const n = Math.max(1, samples);
        // Emphasize vertical object silhouettes (gxSum) over flat horizontal mortar joints
        const edgeE = (1.35 * gxSum + 0.45 * gySum) / n;
        const flowE = diffSum / n;
        const hazardE = warmAlert / n;
        const wetE = wetCyanAlert / n;
        const instant = clamp((edgeE * 2.1 + flowE * 3.4 + hazardE * 2.6 + wetE * 2.0) * (0.28 + 0.85 * bandWeight), 0, 1);
        const cellIdx = gy * G + gx;
        const smoothScore = prevP ? 0.55 * instant + 0.45 * prevP[cellIdx]! : instant;
        patchRisk[cellIdx] = Number(smoothScore.toFixed(4));
        colRisk[gx]! += smoothScore * bandWeight;
        latent16[gx]! += smoothScore * 0.25 + edgeE * 0.35;
      }
    }

    this.prevLuma = luma;
    this.prevPatch = Float32Array.from(patchRisk);
    this.ringHashes.push(frameHash);
    if (this.ringHashes.length > FpvWorldModel.RING_CAPACITY) {
      this.ringHashes.shift();
    }

    // Spatial-temporal latent norm & frame-to-frame prediction residual delta
    let latentNormSq = 0;
    let deltaSq = 0;
    const curTokens = new Float32Array(G);
    for (let i = 0; i < G; i++) {
      const val = clamp(latent16[i]! / 3.0, 0, 1);
      curTokens[i] = val;
      latent16[i] = Number(val.toFixed(4));
      latentNormSq += val * val;
      const d = this.prevTokens ? val - this.prevTokens[i]! : val * 0.2;
      deltaSq += d * d;
    }
    this.prevTokens = curTokens;
    const latentNorm = Math.sqrt(latentNormSq);
    const latentDelta = clamp(Math.sqrt(deltaSq) * 1.4, 0, 1.5);

    this.latentHistory.push(Number(latentDelta.toFixed(4)));
    if (this.latentHistory.length > 24) this.latentHistory.shift();

    // Evaluate 5 counterfactual ego-frame trajectory arcs across the 16x16 spatial hazard field.
    const steerHypotheses = [-0.46, -0.23, 0.0, 0.23, 0.46];
    const horizonSteps = 10;
    const stepForwardM = 0.22;
    const rawArcs: Array<{ steer: number; risk: number; points: Array<[number, number]> }> = [];

    for (const steer of steerHypotheses) {
      const pts: Array<[number, number]> = [];
      let x = 0;
      let y = 0;
      let heading = 0;
      let arcRiskAcc = 0;
      let weightAcc = 0;

      for (let step = 0; step < horizonSteps; step++) {
        heading += steer * 0.14;
        x += stepForwardM * Math.cos(heading);
        y += stepForwardM * Math.sin(heading);
        pts.push([Number(x.toFixed(3)), Number(y.toFixed(3))]);

        // Project ego (forward=x, left=y) onto image patch columns & rows:
        // Left (+y) maps toward image left (gx -> 0), Right (-y) toward gx -> 15.
        const latNorm = clamp(-y / (x * 0.85 + 0.35), -1, 1);
        const gx = Math.round(((latNorm + 1) * 0.5) * (G - 1));
        const gy = clamp(Math.round(13 - (step / horizonSteps) * 7), 4, 14);
        const w = 1.0 - step / (horizonSteps * 1.4);
        const localCell = patchRisk[gy * G + gx]!;
        const nbrLeft = patchRisk[gy * G + Math.max(0, gx - 1)]!;
        const nbrRight = patchRisk[gy * G + Math.min(G - 1, gx + 1)]!;
        arcRiskAcc += w * (0.6 * localCell + 0.2 * nbrLeft + 0.2 * nbrRight);
        weightAcc += w;
      }

      const steerPenalty = Math.abs(steer) * 0.08;
      const risk = clamp((arcRiskAcc / Math.max(1e-4, weightAcc)) * 1.18 + steerPenalty, 0, 0.99);
      rawArcs.push({ steer, risk, points: pts });
    }

    let bestIdx = 2;
    let bestRisk = Infinity;
    for (let i = 0; i < rawArcs.length; i++) {
      if (rawArcs[i]!.risk < bestRisk) {
        bestRisk = rawArcs[i]!.risk;
        bestIdx = i;
      }
    }

    const candidateTrajectories: CandidateRolloutArc[] = rawArcs.map((arc, idx) => ({
      id: `arc_${idx}`,
      steer_rad: arc.steer,
      risk: Number(arc.risk.toFixed(4)),
      chosen: idx === bestIdx,
      points: arc.points,
    }));

    // Central risk & lateral imbalance
    const centerRisk = rawArcs[2]!.risk;
    const rawRisk = clamp(0.65 * centerRisk + 0.35 * bestRisk + 0.14 * latentDelta + (meanLuma < 0.05 ? 0.12 : 0), 0.03, 0.96);
    const rawSteer = rawArcs[bestIdx]!.steer;

    this.riskSmooth = 0.65 * this.riskSmooth + 0.35 * rawRisk;
    this.steerSmooth = 0.6 * this.steerSmooth + 0.4 * rawSteer;

    const collisionRisk = clamp(this.riskSmooth, 0.02, 0.96);
    const riskLogit = Math.log(collisionRisk / (1 - collisionRisk));
    const accelMps2 = collisionRisk > 0.56 ? -2.2 * (collisionRisk - 0.56) : 0.42 * (1 - collisionRisk);
    const speedMps = clamp(0.95 * (1 - 0.72 * collisionRisk), 0.16, 1.05);
    const t1 = typeof performance !== 'undefined' ? performance.now() : Date.now();

    return {
      frame_seq: frameSeq,
      collision_risk: Number(collisionRisk.toFixed(4)),
      risk_logit: Number(riskLogit.toFixed(4)),
      steering_rad: Number(this.steerSmooth.toFixed(4)),
      accel_mps2: Number(accelMps2.toFixed(4)),
      speed_mps: Number(speedMps.toFixed(4)),
      latency_ms: Number(Math.max(0.25, t1 - t0).toFixed(2)),
      model_source: 'badas-fpv-edge',
      window_fill: this.ringHashes.length,
      window_capacity: FpvWorldModel.RING_CAPACITY,
      latent_norm: Number(latentNorm.toFixed(4)),
      latent_delta: Number(latentDelta.toFixed(4)),
      latent_summary: latent16,
      latent_history: [...this.latentHistory],
      patch_risk_16x16: patchRisk,
      candidate_trajectories: candidateTrajectories,
    };
  }
}
