/**
 * Browser vision preview for the selected robot's RGB or RGBA camera.
 * The Rust WASM kernel and TypeScript fallback use fixed image features on a
 * 16×16 grid and score six acceleration/curvature candidates against recent
 * frames. This reference is used by offline comparisons. The kitchen uses the
 * trained BADAS checkpoint for its camera predictions.
 */

export function isTrainedBadasSource(source: unknown): source is 'badas3-webgpu' | 'badas3-mps' | 'badas3-cpu' | 'badas3-cuda' {
  return source === 'badas3-webgpu' || source === 'badas3-mps' || source === 'badas3-cpu' || source === 'badas3-cuda';
}

export interface CandidateRolloutArc {
  id: string;
  steer_rad: number;
  accel_mps2?: number;
  kappa_inv_m?: number;
  prob?: number;
  ka266_lawful?: boolean;
  risk: number;
  chosen: boolean;
  /** Trajectory samples in robot forward-left ego frame [[forward_m, left_m], ...]. */
  points: Array<[number, number]>;
}

export interface BadasControl {
  accel_mps2: number;
  curvature_inv_m: number;
  steering_rad: number;
  target_speed_mps: number;
}

export interface WmPrediction {
  frame_seq: number;
  collision_risk: number;
  risk_logit: number;
  steering_rad: number;
  accel_mps2: number;
  speed_mps: number;
  speed_source?: 'sensor' | 'head';
  control_plan?: BadasControl[];
  capture_time_s?: number;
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

export interface KitchenWasmBindings {
  kitchen_door_exchange?(widthM: number, heightM: number, aperture: number, curtain: number,
    pressurePa: number, ambientK: number, ambientRh: number, enclosureK: number, enclosureRh: number): Float64Array;
  WasmKitchenPhysics: new () => {
    set_obstacles(data: Float64Array): void;
    set_spill_offset(xM: number, yM: number): void;
    set_contact_heights(bodyHeights: Float64Array, obstacleBases: Float64Array): void;
    set_peer_footprints?(outlines: Float64Array): void;
    last_drive_effort(): Float64Array;
    clear_state(): void;
    save_suspensions(): void;
    restore_suspensions(): void;
    accept_stopped_suspension(bodyId: number, heaveM: number, pitchRad: number, rollRad: number): boolean;
    step_fleet(room_w: number, room_d: number, dt_s: number, wet_floor: boolean, body_inputs: Float64Array): Float64Array;
    free?: () => void;
  };
  WasmBadasKernel: new () => {
    reset(): void;
    infer_rgba(
      pixels: Uint8Array,
      channels: number,
      width: number,
      height: number,
      frame_seq: number,
      ego_speed_mps: number,
      mu_est: number,
      wheelbase_m: number,
      max_steer_rad: number,
    ): Float64Array;
    free?: () => void;
  };
}

let cachedWasmBindings: KitchenWasmBindings | null = null;
let wasmInitPromise: Promise<KitchenWasmBindings | null> | null = null;

export function isKitchenWasmReady(): boolean {
  return cachedWasmBindings !== null;
}

export function getKitchenWasmBindings(): KitchenWasmBindings | null {
  return cachedWasmBindings;
}

/** Initialize one generated wasm-bindgen package from the same assets on the site and in native replay. */
async function loadKitchenPackage<T>(path: string): Promise<T> {
  const browser = typeof window !== 'undefined';
  const root = browser ? new URL('/kitchen/', location.href) : new URL('../../static/kitchen/', import.meta.url);
  const script = new URL(path + '.js', root).href, wasm = new URL(path + '_bg.wasm', root);
  const bindings = await import(/* @vite-ignore */ script) as T & {
    default: (input: {module_or_path: URL | BufferSource}) => Promise<unknown>;
  };
  const bytes = browser ? wasm : await (await import('node:fs/promises')).readFile(wasm);
  await bindings.default({module_or_path: bytes});
  return bindings;
}

/** Lazily load and initialize compiled Rust WASM hyper-kernel + Delassus solver in browser or Bun. */
export function initKitchenWasm(): Promise<KitchenWasmBindings | null> {
  if (wasmInitPromise) return wasmInitPromise;
  wasmInitPromise = (async () => {
    try {
      let bindings = await loadKitchenPackage<KitchenWasmBindings>('pkg/frob_kitchen_wasm');
      if (!bindings.WasmKitchenPhysics) {
        wasmInitPromise = null;
        return null;
      }
      if (typeof bindings.kitchen_door_exchange !== 'function') {
        // Previously distributed fleet bundles can load the same native doorway solver independently.
        try {
          const air = await loadKitchenPackage<Pick<KitchenWasmBindings, 'kitchen_door_exchange'>>('thermal/frob_kitchen_airflow');
          if (typeof air.kitchen_door_exchange === 'function') bindings = {...bindings, kitchen_door_exchange: air.kitchen_door_exchange};
        } catch {
          // Patrol can still use its native chassis and camera. The service workcell checks its thermal dependency.
        }
      }
      cachedWasmBindings = bindings;
      return cachedWasmBindings;
    } catch {
      // Fallback cleanly to synchronous TS engine if WASM binary is unavailable or blocked.
      wasmInitPromise = null;
    }
    return null;
  })();
  return wasmInitPromise;
}

function clamp(value: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, value));
}

const GRAVITY_MPS2 = 9.80665;
const MODES_AK: ReadonlyArray<[number, number]> = [
  [0.42, -0.58],
  [0.35, -0.28],
  [0.52, 0.0],
  [0.35, 0.28],
  [0.42, 0.58],
  [-1.45, 0.0],
];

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
  private wasmKernel: InstanceType<KitchenWasmBindings['WasmBadasKernel']> | null = null;
  private disposed = false;

  constructor() {
    void initKitchenWasm();
  }

  dispose() {
    this.disposed = true;
    this.wasmKernel?.free?.();
    this.wasmKernel = null;
    this.reset();
  }

  reset() {
    this.prevLuma = null;
    this.prevTokens = null;
    this.prevPatch = null;
    this.ringHashes = [];
    this.riskSmooth = 0.08;
    this.steerSmooth = 0;
    this.latentHistory = [];
    if (this.wasmKernel) this.wasmKernel.reset();
  }

  /**
   * Score an interleaved RGB24 or RGBA frame rendered from the focal robot's eye camera.
   */
  infer(
    rgb: Uint8Array,
    width: number,
    height: number,
    frameSeq: number,
    channels = 3,
    egoSpeedMps = 0.85,
    muEst = 0.72,
    wheelbaseM = 0.65,
    maxSteerRad = 0.52,
  ): WmPrediction {
    const t0 = typeof performance !== 'undefined' ? performance.now() : Date.now();
    if (this.disposed) throw new Error('FpvWorldModel has been disposed');
    const ch = channels === 4 ? 4 : 3;
    const expected = width * height * ch;
    if (width <= 0 || height <= 0 || rgb.length < expected) {
      throw new Error(`Invalid FPV frame dimensions ${width}x${height}x${ch}`);
    }

    // Fast path: compiled Rust WASM zero-alloc fused hyper-kernel
    if (!this.wasmKernel && cachedWasmBindings?.WasmBadasKernel) {
      try {
        this.wasmKernel = new cachedWasmBindings.WasmBadasKernel();
      } catch {
        this.wasmKernel = null;
      }
    }
    if (this.wasmKernel) {
      const flat = this.wasmKernel.infer_rgba(
        rgb,
        ch,
        width,
        height,
        frameSeq >>> 0,
        egoSpeedMps,
        muEst,
        wheelbaseM,
        maxSteerRad,
      );
      const collisionRisk = clamp(flat[0] ?? 0.08, 0.02, 0.96);
      const riskLogit = flat[1] ?? Math.log(collisionRisk / (1 - collisionRisk));
      const steeringRad = flat[2] ?? 0;
      const accelMps2 = flat[3] ?? 0;
      const speedMps = flat[4] ?? egoSpeedMps;
      const windowFill = Math.round(flat[5] ?? 1);
      const latentNorm = flat[6] ?? 0;
      const latentDelta = flat[7] ?? 0;
      this.latentHistory.push(Number(latentDelta.toFixed(4)));
      if (this.latentHistory.length > 24) this.latentHistory.shift();

      const patchRisk = new Array<number>(256);
      for (let i = 0; i < 256; i++) patchRisk[i] = Number((flat[8 + i] ?? 0).toFixed(4));
      const latent16 = new Array<number>(16).fill(0);
      for (let gx = 0; gx < 16; gx++) {
        let sum = 0;
        for (let gy = 5; gy <= 14; gy++) sum += patchRisk[gy * 16 + gx] ?? 0;
        latent16[gx] = Number((sum / 10).toFixed(4));
      }

      const candidateTrajectories: CandidateRolloutArc[] = [];
      let ptr = 8 + 256;
      const HORIZON = 16;
      for (let m = 0; m < 6 && ptr + 8 + HORIZON * 2 <= flat.length; m++) {
        const accel = flat[ptr + 1] ?? 0;
        const kappa = flat[ptr + 2] ?? 0;
        const steer = flat[ptr + 3] ?? 0;
        const risk = flat[ptr + 4] ?? 0;
        const prob = flat[ptr + 5] ?? 0;
        const chosen = (flat[ptr + 6] ?? 0) > 0.5;
        const lawful = (flat[ptr + 7] ?? 1) > 0.5;
        ptr += 8;
        const points: Array<[number, number]> = [];
        for (let s = 0; s < HORIZON; s++) {
          points.push([Number((flat[ptr++] ?? 0).toFixed(3)), Number((flat[ptr++] ?? 0).toFixed(3))]);
        }
        candidateTrajectories.push({
          id: `mode_${m}`,
          steer_rad: Number(steer.toFixed(4)),
          accel_mps2: Number(accel.toFixed(3)),
          kappa_inv_m: Number(kappa.toFixed(3)),
          prob: Number(prob.toFixed(4)),
          ka266_lawful: lawful,
          risk: Number(risk.toFixed(4)),
          chosen,
          points,
        });
      }
      const t1 = typeof performance !== 'undefined' ? performance.now() : Date.now();
      return {
        frame_seq: frameSeq,
        collision_risk: Number(collisionRisk.toFixed(4)),
        risk_logit: Number(riskLogit.toFixed(4)),
        steering_rad: Number(steeringRad.toFixed(4)),
        accel_mps2: Number(accelMps2.toFixed(4)),
        speed_mps: Number(speedMps.toFixed(4)),
        latency_ms: Number(Math.max(0.08, t1 - t0).toFixed(2)),
        model_source: 'badas-rust-wasm-hyper-kernel',
        window_fill: windowFill,
        window_capacity: FpvWorldModel.RING_CAPACITY,
        latent_norm: Number(latentNorm.toFixed(4)),
        latent_delta: Number(latentDelta.toFixed(4)),
        latent_summary: latent16,
        latent_history: [...this.latentHistory],
        patch_risk_16x16: patchRisk,
        candidate_trajectories: candidateTrajectories,
      };
    }

    const G = FpvWorldModel.GRID;
    const cellW = Math.max(1, Math.floor(width / G));
    const cellH = Math.max(1, Math.floor(height / G));
    const luma = new Float32Array(width * height);
    const patchRisk = new Array<number>(G * G).fill(0);
    const colRisk = new Float32Array(G);

    let meanLuma = 0;
    for (let p = 0, s = 0; p < luma.length; p++, s += ch) {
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
            const s = idx * ch;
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

    // Evaluate 6 BADAS (a, kappa) counterfactual modes with closed-form stopping. `ka266Lawful` combines two checks:
    // the steering limit from KA-266, the plan's Ackermann known answer (turning radius L / tan δ, so
    // |κ| <= tan δ_max / L), and a separate friction-circle check, |(a, v²κ)| <= μ g. KA-266 is not a friction check.
    const rawArcs: Array<{
      accel: number;
      kappa: number;
      steer: number;
      risk: number;
      ka266Lawful: boolean;
      points: Array<[number, number]>;
    }> = [];
    const kappaMax = Math.tan(clamp(maxSteerRad, 0.15, 0.72)) / Math.max(0.25, wheelbaseM);
    const aMax = Math.max(0.15, muEst) * GRAVITY_MPS2;
    const v0 = Math.max(0.05, Math.abs(egoSpeedMps));
    const dtC = 0.1;

    for (const [aCmd, kRaw] of MODES_AK) {
      const kappa = clamp(kRaw, -kappaMax * 1.15, kappaMax * 1.15);
      const ka266Lawful =
        Math.abs(kappa) <= kappaMax + 1e-4 && Math.hypot(aCmd, v0 * v0 * kappa) <= aMax + 1e-4;
      const steer = clamp(Math.atan(kappa * wheelbaseM), -maxSteerRad, maxSteerRad);
      const pts: Array<[number, number]> = [];
      let x = 0;
      let y = 0;
      let arcRiskAcc = 0;
      let weightAcc = 0;
      let prevS = 0;
      let minS = 0;

      for (let step = 1; step <= 16; step++) {
        const tS = step * dtC;
        const sUnclamped = v0 * tS + 0.5 * aCmd * tS * tS;
        minS = Math.min(minS, sUnclamped);
        const sStop = sUnclamped - minS;
        const ds = Math.max(0, sStop - prevS);
        prevS = sStop;
        const heading = kappa * sStop;
        x += ds * Math.cos(heading);
        y += ds * Math.sin(heading);
        pts.push([Number(x.toFixed(3)), Number(y.toFixed(3))]);

        const latNorm = clamp(-y / (x * 0.85 + 0.35), -1, 1);
        const gx = Math.round(((latNorm + 1) * 0.5) * (G - 1));
        const gy = clamp(Math.round(13 - (step / 16) * 7), 4, 14);
        const w = 1.0 - step / 22.4;
        const localCell = patchRisk[gy * G + gx]!;
        const nbrLeft = patchRisk[gy * G + Math.max(0, gx - 1)]!;
        const nbrRight = patchRisk[gy * G + Math.min(G - 1, gx + 1)]!;
        arcRiskAcc += w * (0.6 * localCell + 0.2 * nbrLeft + 0.2 * nbrRight);
        weightAcc += w;
      }

      const steerPenalty = Math.abs(steer) * 0.08 + (aCmd < 0 ? 0.04 : 0) + (ka266Lawful ? 0 : 0.24);
      const risk = clamp((arcRiskAcc / Math.max(1e-4, weightAcc)) * 1.18 + steerPenalty, 0, 0.99);
      rawArcs.push({ accel: aCmd, kappa, steer, risk, ka266Lawful, points: pts });
    }

    let minR = Infinity;
    for (const a of rawArcs) if (a.risk < minR) minR = a.risk;
    const weights = rawArcs.map((a) => Math.exp(-(a.risk - minR) * 4.5));
    const wSum = weights.reduce((s, v) => s + v, 0) || 1;

    let bestIdx = 2;
    let bestRisk = Infinity;
    for (let i = 0; i < rawArcs.length; i++) {
      const rVal = rawArcs[i]!.risk + (rawArcs[i]!.ka266Lawful ? 0 : 0.35);
      if (rVal < bestRisk) {
        bestRisk = rVal;
        bestIdx = i;
      }
    }

    const candidateTrajectories: CandidateRolloutArc[] = rawArcs.map((arc, idx) => ({
      id: `mode_${idx}`,
      steer_rad: Number(arc.steer.toFixed(4)),
      accel_mps2: arc.accel,
      kappa_inv_m: Number(arc.kappa.toFixed(3)),
      prob: Number((weights[idx]! / wSum).toFixed(4)),
      ka266_lawful: arc.ka266Lawful,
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
    const accelMps2 = collisionRisk > 0.56 ? -2.2 * (collisionRisk - 0.56) : rawArcs[bestIdx]!.accel;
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
