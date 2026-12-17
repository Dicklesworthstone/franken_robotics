/** Offline C2 steering inference. The on-disk model remains the checked
 * dense SafeTensors archive. Compact only after proving exact membership. */
import {breaker, forward, freeze, reload, width, type Action, type Arm, type Body,
  type Context, type Observation} from './steering_policy';

export type Method = 'dense' | 'fused' | 'compact';
export type Model = {id: string; bytes: Buffer};
export type Inference = (x: Observation) => Action;
const input = width, bias = 3*width, output = bias+3;
export const denseSize = output+3*width;
export const compactSize = 6*(width/2)+2;

// Per swapped pair: one shared intercept, one odd and one even input
// coefficient, then one odd and two even output coefficients. Only the
// even channels have output biases. B is the resulting 99 x 50 inclusion.
export function expand(p: Float64Array): Float64Array {
  if (p.length !== compactSize || !p.every(Number.isFinite)) throw new Error('invalid compact coefficients');
  const w = new Float64Array(denseSize);
  for (let j = 0; j < width; j += 2) {
    const k = 3*j, i = input+2*j, o = output+j;
    w[j] = w[j+1] = p[k]!;
    w[i] = p[k+1]!;
    w[i+2] = -p[k+1]!;
    w[i+1] = w[i+3] = p[k+2]!;
    w[o] = p[k+3]!;
    w[o+1] = -p[k+3]!;
    w[o+width] = w[o+width+1] = p[k+4]!;
    w[o+2*width] = w[o+2*width+1] = p[k+5]!;
  }
  w[bias+1] = p[compactSize-2]!;
  w[bias+2] = p[compactSize-1]!;
  return w;
}

export function pack(w: Float64Array): Float64Array {
  if (w.length !== denseSize || !w.every(Number.isFinite)) throw new Error('invalid dense coefficients');
  const p = new Float64Array(compactSize);
  for (let j = 0; j < width; j += 2) {
    const k = 3*j, i = input+2*j, o = output+j;
    p[k] = w[j]!;
    p[k+1] = w[i]!;
    p[k+2] = w[i+1]!;
    p[k+3] = w[o]!;
    p[k+4] = w[o+width]!;
    p[k+5] = w[o+2*width]!;
  }
  p[compactSize-2] = w[bias+1]!;
  p[compactSize-1] = w[bias+2]!;
  // A close fit is insufficient. Preserve even the signs of stored zeros.
  const back = expand(p);
  if (!back.every((v,i) => Object.is(v,w[i]))) throw new Error('outside the stored C2 fixed subspace');
  return p;
}

function validate(x: Observation) {
  if (x.length !== 2 || !Number.isFinite(x[0]) || !Number.isFinite(x[1])) throw new Error('invalid head input');
}
function action(s: number, t: number, b: number): Action {
  const a: Action = [s,t,b];
  if (!a.every(Number.isFinite)) throw new Error('nonfinite prediction');
  return a;
}

/** Fused control. Same two-at-a-time schedule and accumulator order as
 * compact, with no assumption that adjacent rows are tied. */
function fused(w: Float64Array): Inference {
  return x => {
    validate(x);
    const [y,v] = x;
    let s = 0, t = 0, b = 0;
    for (let j = 0; j < width; j += 2) {
      const i = input+2*j, o = output+j;
      const h = Math.tanh(w[i]!*y + w[i+1]!*v + w[j]!);
      const g = Math.tanh(w[i+2]!*y + w[i+3]!*v + w[j+1]!);
      s += w[o]!*h;
      s += w[o+1]!*g;
      t += w[o+width]!*h;
      t += w[o+width+1]!*g;
      b += w[o+2*width]!*h;
      b += w[o+2*width+1]!*g;
    }
    return action(s+w[bias]!,t+w[bias+1]!,b+w[bias+2]!);
  };
}

function compact(p: Float64Array): Inference {
  return x => {
    validate(x);
    const [y,v] = x;
    let s = 0, t = 0, b = 0;
    for (let k = 0; k < compactSize-2; k += 6) {
      const d = p[k+1]!*y, e = p[k+2]!*v, c = p[k]!;
      const h = Math.tanh(d + e + c);
      const g = Math.tanh(-d + e + c);
      // s*(h-g) is algebraically equivalent but changes closed-loop
      // rounding. Keep the two additions in the original neuron order.
      s += p[k+3]!*h;
      s += -p[k+3]!*g;
      t += p[k+4]!*h;
      t += p[k+4]!*g;
      b += p[k+5]!*h;
      b += p[k+5]!*g;
    }
    return action(s+0,t+p[compactSize-2]!,b+p[compactSize-1]!);
  };
}

function dense(w: Float64Array): Inference {
  const hidden = new Float64Array(width);
  return x => {
    if (x.length !== 2) throw new Error('invalid head input');
    return forward(w,x,hidden);
  };
}

function inference(w: Float64Array, method: Method) {
  switch (method) {
    case 'dense': return dense(w);
    case 'fused': return fused(w);
    case 'compact': return compact(pack(w));
    default: throw new Error('unknown steering evaluator');
  }
}

/** Synchronous track/walk calls read the current sensor directly. For
 * queued samples, at() checks the acquisition tick before either policy. */
function actor(predict: Inference, fallback: Inference, body: Body) {
  let calls = 0, lost = 0;
  const decide = (x: Observation, ctx: Context): Action => {
    const reason = breaker(ctx,body);
    if (!Number.isFinite(ctx.sensorY) || !Number.isFinite(ctx.goalY) || !Number.isFinite(ctx.payloadY)) {
      throw new Error('invalid steering context');
    }
    const a = reason ? fallback(x) : predict(x);
    calls++;
    if (reason) lost++;
    return a;
  };
  return {decide, counts: () => ({calls, fallback:lost}),
    at(tick: number, acquired: number, x: Observation, ctx: Context) {
      if (!Number.isSafeInteger(tick) || tick < 0 || acquired !== tick) throw new Error('stale observation');
      return decide(x,ctx);
    }};
}

/** The compact actor retains its 50 coefficients and the unchanged raw
 * backup. Neither the serialized input nor the expanded model is captured. */
export function loadActor(method: Method, body: Body, model: Model, raw: Model) {
  const predict = inference(reload(model.bytes,model.id),method);
  const backup = dense(reload(raw.bytes,raw.id));
  return actor(predict,backup,body);
}

/** Pure head timing and numerical checks. A rollout always uses the
 * context-checked actor above. */
export const loadInference = (method: Method, model: Model) =>
  inference(reload(model.bytes,model.id),method);

/** Connect only to a declared tied walk. Check both pins against the
 * rollout's own weight map, independent of the archive loader. */
export function walkerActor(method: Method, model: Model, raw: Model) {
  return (w: Float64Array, arm: Arm, body: Body, original: Float64Array) => {
    if (arm !== 'tied' || freeze(w).id !== model.id || freeze(original).id !== raw.id) {
      throw new Error('mismatched steering binding');
    }
    return loadActor(method,body,model,raw);
  };
}
