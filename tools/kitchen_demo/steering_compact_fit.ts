/** Offline SGD for the fixed two-input steering task. Each optimizer owns
 * its work buffers. Never use a compact gradient for an unconstrained head. */
import {compactSize, denseSize, expand, pack} from './steering_compact';
import {epochs, initial, learn, tie, width, type Sample} from './steering_policy';
import {clips, clipLength} from './steering_results';

export const methods = ['compact', 'tied', 'matched', 'augment', 'raw'] as const;
export type Fit = typeof methods[number];
const even = compactSize-2, bias = 3*width, output = bias+3;

/** w = Bp, with columns of squared length two except for the two even
 * biases. B(B'B)^-1 B' is exactly tie(). At a fixed point, the second
 * view swaps each hidden pair and reverses steering. Its gradient is the
 * reflected first gradient, and both consistency residuals vanish. */
function compactBatch() {
  const h = new Float64Array(width);
  return (p: Float64Array, clip: Sample[], grad: Float64Array) => {
    for (const {input: [y,v], label} of clip) {
      let s = 0, t = 0, b = 0;
      for (let k = 0, j = 0; k < even; k += 6, j += 2) {
        const d = p[k+1]!*y, e = p[k+2]!*v, c = p[k]!;
        const a = h[j] = Math.tanh(d+e+c);
        const g = h[j+1] = Math.tanh(-d+e+c);
        s += p[k+3]!*a;
        s -= p[k+3]!*g;
        t += p[k+4]!*a;
        t += p[k+4]!*g;
        b += p[k+5]!*a;
        b += p[k+5]!*g;
      }
      const ds = s-label[0], dt = t+p[even]!-label[1], db = b+p[even+1]!-label[2];
      grad[even]! += dt;
      grad[even+1]! += db;
      for (let k = 0, j = 0; k < even; k += 6, j += 2) {
        const a = h[j]!, g = h[j+1]!;
        const odd = ds*p[k+3]!, throttle = dt*p[k+4]!, brake = db*p[k+5]!;
        const da = (odd+throttle+brake)*(1-a*a);
        const dg = (-odd+throttle+brake)*(1-g*g);
        const shared = (da+dg)*.5, sum = (a+g)*.5;
        grad[k]! += shared;
        grad[k+1]! += (da-dg)*.5*y;
        grad[k+2]! += shared*v;
        grad[k+3]! += ds*(a-g)*.5;
        grad[k+4]! += dt*sum;
        grad[k+5]! += db*sum;
      }
    }
  };
}

/** Allocation-matched dense baseline. M and A differ ONLY in initialization.
 * Evaluate both views together and differentiate the full consistency loss
 * even when the current weights are close to the fixed subspace. */
function denseBatch(mirror: boolean) {
  const h = new Float64Array(width), reflected = new Float64Array(width);
  return (w: Float64Array, clip: Sample[], grad: Float64Array) => {
    for (const {input: [y,v], label} of clip) {
      let s = 0, t = 0, b = 0, rs = 0, rt = 0, rb = 0;
      for (let j = 0; j < width; j++) {
        const i = width+2*j, o = output+j;
        const d = w[i]!*y, e = w[i+1]!*v, c = w[j]!;
        const a = h[j] = Math.tanh(d+e+c);
        s += w[o]!*a;
        t += w[o+width]!*a;
        b += w[o+2*width]!*a;
        if (mirror) {
          const g = reflected[j] = Math.tanh(-d+e+c);
          rs += w[o]!*g;
          rt += w[o+width]!*g;
          rb += w[o+2*width]!*g;
        }
      }
      s += w[bias]!;
      t += w[bias+1]!;
      b += w[bias+2]!;
      let ds = s-label[0], dt = t-label[1], db = b-label[2];
      let drs = 0, drt = 0, drb = 0;
      if (mirror) {
        rs += w[bias]!;
        rt += w[bias+1]!;
        rb += w[bias+2]!;
        const cs = .2*(s+rs), ct = .2*(t-rt), cb = .2*(b-rb);
        ds = ds*.5+cs;
        dt = dt*.5+ct;
        db = db*.5+cb;
        drs = (rs+label[0])*.5+cs;
        drt = (rt-label[1])*.5-ct;
        drb = (rb-label[2])*.5-cb;
        grad[bias]! += drs;
        grad[bias+1]! += drt;
        grad[bias+2]! += drb;
      }
      grad[bias]! += ds;
      grad[bias+1]! += dt;
      grad[bias+2]! += db;
      // Preserve the reference summation order (reflected first).
      for (let j = 0; j < width; j++) {
        const i = width+2*j, o = output+j;
        if (mirror) {
          const g = reflected[j]!;
          const dg = (drs*w[o]!+drt*w[o+width]!+drb*w[o+2*width]!)*(1-g*g);
          grad[o]! += drs*g;
          grad[o+width]! += drt*g;
          grad[o+2*width]! += drb*g;
          grad[j]! += dg;
          grad[i]! -= dg*y;
          grad[i+1]! += dg*v;
        }
        const a = h[j]!;
        const da = (ds*w[o]!+dt*w[o+width]!+db*w[o+2*width]!)*(1-a*a);
        grad[o]! += ds*a;
        grad[o+width]! += dt*a;
        grad[o+2*width]! += db*a;
        grad[j]! += da;
        grad[i]! += da*y;
        grad[i+1]! += da*v;
      }
    }
  };
}

function validate(clip: Sample[]) {
  if (!clip.length || !clip.every(({input, label}) => input.length === 2 && label.length === 3 &&
    input.every(Number.isFinite) && label.every(Number.isFinite))) throw new Error('invalid steering clip');
}

/** Sum, before minibatch normalization. In compact coordinates this is
 * the induced gradient, not the unscaled derivative of the pair sum. */
export function fitGradient(w: Float64Array, clip: Sample[], mode: 'compact' | 'augment' | 'raw') {
  validate(clip);
  if (w.length !== (mode === 'compact' ? compactSize : denseSize) || !w.every(Number.isFinite)) {
    throw new Error('invalid fit coordinates');
  }
  const grad = new Float64Array(w.length);
  const batch = mode === 'compact' ? compactBatch() : denseBatch(mode === 'augment');
  batch(w,clip,grad);
  if (!grad.every(Number.isFinite)) throw new Error('nonfinite fit gradient');
  return grad;
}

export function fitter(method: Fit) {
  if (!methods.includes(method)) throw new Error('unknown steering optimizer');
  const compact = method === 'compact', size = compact ? compactSize : denseSize;
  const batch = compact ? compactBatch() : denseBatch(method !== 'raw');
  const grad = new Float64Array(size);
  const snapshots = clips.map(() => new Float64Array(size));
  // Fit starts from the same random draw on each invocation. Snapshots
  // belong to this fitter and remain valid until its next invocation.
  return (seed: number, data: Sample[][]) => {
    if (!Number.isSafeInteger(seed) || seed < 0 || seed >= 2**32 || data.length !== clips.at(-1)!) {
      throw new Error('invalid fit seed or horizon');
    }
    const random = initial(seed);
    if (compact || method === 'tied' || method === 'matched') tie(random);
    const w = compact ? pack(random) : random;
    let checkpoint = 0;
    for (let i = 0; i < data.length; i++) {
      const clip = data[i]!;
      if (clip.length !== clipLength) throw new Error('incomplete steering clip');
      validate(clip);
      if (method === 'tied') learn(w,clip,'tied');
      else for (let epoch = 0; epoch < epochs; epoch++) {
        grad.fill(0);
        batch(w,clip,grad);
        for (let k = 0; k < size; k++) w[k]! -= .09*grad[k]!/clip.length;
      }
      if (i+1 === clips[checkpoint]) {
        if (!w.every(Number.isFinite)) throw new Error('nonfinite steering fit');
        snapshots[checkpoint++]!.set(w);
      }
    }
    return snapshots;
  };
}

/** Expand only on export. A trained compact head uses 50 parameters and
 * a 50-element SGD buffer for the whole optimizer trajectory. */
export function weights(method: Fit, point: Float64Array) {
  if (method === 'compact') return expand(point);
  if (point.length !== denseSize || !point.every(Number.isFinite)) throw new Error('invalid dense snapshot');
  return point;
}
