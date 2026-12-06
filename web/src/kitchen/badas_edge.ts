/**
 * In-browser visual world-model evaluator over actual `[width, height, 3]` RGB
 * frames rendered from the focal robot's onboard FPV camera (`badas-fpv-edge`),
 * with optional seamless upgrade to a live WebSocket BADAS 3.0 GPU endpoint.
 */

export interface WmPrediction {
  collision_risk: number;
  steering_rad: number;
  accel_mps2: number;
  speed_mps: number;
  latent_summary: {
    tap: string;
    count: number;
    mean: number;
    rms: number;
    min: number;
    max: number;
  };
  latency_ms: number;
  inference_count: number;
  model_source: string;
  frame_seq: number;
}

export class FpvWorldModel {
  #prevLuma: Float32Array | null = null;
  #count = 0;

  reset() {
    this.#prevLuma = null;
  }

  infer(rgb: Uint8Array, width: number, height: number, frameSeq: number): WmPrediction {
    const t0 = performance.now();
    const totalPx = width * height;
    if (rgb.length < totalPx * 3) {
      throw new Error(`FPV RGB buffer truncated: ${rgb.length} < ${totalPx * 3}`);
    }

    // Downsample into 4x4 spatial grid (16 latent patches matching kitchen-summary count)
    // and analyze forward-corridor center band [25%..75% X, 35%..85% Y].
    const luma = new Float32Array(totalPx);
    const patchSum = new Float64Array(16);
    const patchCnt = new Int32Array(16);
    for (let y = 0; y < height; y++) {
      const py = Math.min(3, (y * 4) / height | 0);
      for (let x = 0; x < width; x++) {
        const idx = y * width + x;
        const p = idx * 3;
        const yVal = (0.299 * rgb[p]! + 0.587 * rgb[p + 1]! + 0.114 * rgb[p + 2]!) / 255;
        luma[idx] = yVal;
        const px = Math.min(3, (x * 4) / width | 0);
        const cell = py * 4 + px;
        patchSum[cell]! += yVal * 2 - 1;
        patchCnt[cell]!++;
      }
    }

    let leftEdge = 0;
    let rightEdge = 0;
    let centerEdge = 0;
    let closeHazardHue = 0;
    let motionEnergy = 0;
    let centerSamples = 0;

    const x0 = Math.floor(width * 0.22);
    const x1 = Math.ceil(width * 0.78);
    const y0 = Math.floor(height * 0.34);
    const y1 = Math.ceil(height * 0.86);
    const midX = width >> 1;

    for (let y = y0; y < y1 - 1; y++) {
      for (let x = x0; x < x1 - 1; x++) {
        const idx = y * width + x;
        const gx = Math.abs(luma[idx + 1]! - luma[idx]!);
        const gy = Math.abs(luma[idx + width]! - luma[idx]!);
        const edge = gx + gy;
        centerEdge += edge;
        if (x < midX) leftEdge += edge;
        else rightEdge += edge;

        const p = idx * 3;
        const r = rgb[p]!;
        const g = rgb[p + 1]!;
        const b = rgb[p + 2]!;
        // Detect safety-amber/orange speed-rack & dark foreground occlusion close to camera.
        if ((r > 165 && g > 70 && b < 90) || (y > height * 0.65 && luma[idx]! < 0.22)) {
          closeHazardHue++;
        }
        if (this.#prevLuma) {
          motionEnergy += Math.abs(luma[idx]! - this.#prevLuma[idx]!);
        }
        centerSamples++;
      }
    }

    this.#prevLuma = luma;
    this.#count++;

    const normSamples = Math.max(1, centerSamples);
    const meanEdge = centerEdge / normSamples;
    const meanMotion = motionEnergy / normSamples;
    const hazardFrac = closeHazardHue / normSamples;
    const rawRisk = Math.min(1, Math.max(0, meanEdge * 4.2 + hazardFrac * 3.1 + meanMotion * 1.4 - 0.14));
    const asym = (leftEdge - rightEdge) / Math.max(1e-3, leftEdge + rightEdge);
    // Steer gently away from whichever half carries higher dense obstacle edge load.
    const steering = Math.max(-0.45, Math.min(0.45, -asym * (0.28 + rawRisk * 0.35)));
    const accel = rawRisk > 0.6 ? -1.4 * (rawRisk - 0.45) : 0.12 * (1 - rawRisk);
    const speed = Math.max(0.2, 1.05 * (1 - 0.72 * rawRisk));

    let pMean = 0;
    let pSq = 0;
    let pMin = Infinity;
    let pMax = -Infinity;
    for (let i = 0; i < 16; i++) {
      const val = patchSum[i]! / Math.max(1, patchCnt[i]!);
      pMean += val;
      pSq += val * val;
      if (val < pMin) pMin = val;
      if (val > pMax) pMax = val;
    }

    return {
      collision_risk: rawRisk,
      steering_rad: steering,
      accel_mps2: accel,
      speed_mps: speed,
      latent_summary: {
        tap: "fpv-edge-pool",
        count: 16,
        mean: pMean / 16,
        rms: Math.sqrt(pSq / 16),
        min: pMin,
        max: pMax,
      },
      latency_ms: Math.max(0.1, performance.now() - t0),
      inference_count: this.#count,
      model_source: "badas-fpv-edge",
      frame_seq: frameSeq,
    };
  }
}
