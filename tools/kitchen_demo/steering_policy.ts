/** Small offline kitchen policy. The input is measured at the centre of the
 * chassis. The steering angle represents curvature at the tug's wheelbase. */
import {createRequire} from 'node:module';
import {pathToFileURL} from 'node:url';

const web = createRequire(new URL('../../web/package.json', import.meta.url));
const {blake3} = await import(pathToFileURL(web.resolve('@noble/hashes/blake3.js')).href);
export const digest = (data: Uint8Array | string): string =>
  Buffer.from(blake3(typeof data === 'string' ? Buffer.from(data) : data)).toString('hex');

export type Observation = [lateralM: number, forwardMps: number];
export type Action = [steerRad: number, throttle: number, brake: number];
export type Arm = 'raw' | 'augment' | 'tied' | 'paired';
export interface Sample {input: Observation; label: Action}
export const width = 16;
const inputs = 2, outputs = 3;
// One dense parameter vector in SafeTensors name order. Output is linear.
const hiddenBias = 0, hiddenWeight = width, outBias = width * (1 + inputs);
const outWeight = outBias + outputs, size = outWeight + outputs * width;
const parity = [-1, 1, 1] as const;
export const channels = ['lateral_m', 'forward_mps', 'steer_rad', 'throttle', 'brake'] as const;
const reflection = [-1, 1, ...parity];
export type Body = 'ackermann' | 'diff-drive';
export interface Context {
  body: Body;
  calibration: string;
  sensorY: number;
  payloadY: number;
  goalY: number;
  terrain: 'dry' | 'patch';
  contact: 'free' | 'bumper';
  channels: readonly string[];
  signs: readonly number[];
}

export function centreline(body: Body): Context {
  return {body, calibration: 'centre-v1', sensorY: 0, payloadY: 0, goalY: 0,
    terrain: 'dry', contact: 'free', channels: [...channels], signs: [...reflection]};
}

// Only the two measured chassis and their complete signed representations.
// An incompatible channel layout cannot be consumed even by the raw policy.
export function breaker(ctx: Context, body: Body): string | null {
  if (ctx.channels.length !== channels.length || ctx.signs.length !== channels.length ||
    channels.some((_, i) => !ctx.channels[i] || !Number.isFinite(ctx.signs[i]))) {
    throw new Error('undeclared-channel');
  }
  if (ctx.channels.some(c => /camera|rgb|latent|chiral/.test(c))) throw new Error('chiral-channel');
  if (channels.some((c, i) => ctx.channels[i] !== c || ctx.signs[i] !== reflection[i])) {
    throw new Error('invalid signed channel action');
  }
  if (ctx.body !== body || !['ackermann', 'diff-drive'].includes(body) || ctx.calibration !== 'centre-v1') return 'stale';
  if (ctx.sensorY !== 0) return 'sensor';
  if (ctx.payloadY !== 0) return 'payload';
  if (ctx.goalY !== 0) return 'goal';
  if (ctx.terrain !== 'dry') return 'terrain';
  if (ctx.contact !== 'free') return 'contact';
  return null;
}

export function rng(seed: number) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x9e3779b9) >>> 0;
    let bits = Math.imul(state ^ (state >>> 16), 0x21f0aaad);
    bits = Math.imul(bits ^ (bits >>> 15), 0x735a2d97);
    return ((bits ^ (bits >>> 15)) >>> 0) / 2 ** 32;
  };
}

export function initial(seed: number) {
  const next = rng(seed);
  const w = new Float64Array(size);
  for (let i = 0; i < size; i++) {
    if (i < hiddenWeight || (i >= outBias && i < outWeight)) continue;
    w[i] = (2 * next() - 1) * Math.sqrt(6 / (width + (i < outBias ? inputs : outputs)));
  }
  return w;
}

export function withSteeringBias(w: Float64Array, extra: number) {
  const altered = w.slice();
  altered[outBias]! += extra;
  return altered;
}

/** Orthogonal projection onto the C2 intertwiners. Hidden units come in
 * swapped pairs. Pointwise tanh therefore commutes with the permutation. */
export function tie(w: Float64Array) {
  function pair(index: number, stride: number, sign: number) {
    const mean = (w[index]! + sign * w[index + stride]!) / 2;
    w[index] = mean;
    w[index + stride] = sign * mean;
  }
  for (let j = 0; j < width; j += 2) {
    pair(hiddenBias + j, 1, 1);
    pair(hiddenWeight + inputs * j, inputs, -1);
    pair(hiddenWeight + inputs * j + 1, inputs, 1);
    for (let k = 0; k < outputs; k++) pair(outWeight + width * k + j, 1, parity[k]!);
  }
  w[outBias] = 0;
}

export function forward(w: Float64Array, [y, v]: Observation, h = new Float64Array(width)): Action {
  if (w.length !== size || !Number.isFinite(y) || !Number.isFinite(v)) throw new Error('invalid head input');
  for (let j = 0; j < width; j++) {
    const i = hiddenWeight + j * inputs;
    h[j] = Math.tanh(w[i]! * y + w[i + 1]! * v + w[hiddenBias + j]!);
  }
  const a: Action = [0, 0, 0];
  for (let k = 0; k < outputs; k++) {
    let value = 0;
    for (let j = 0; j < width; j++) value += w[outWeight + width * k + j]! * h[j]!;
    a[k] = value + w[outBias + k]!;
  }
  if (!a.every(Number.isFinite)) throw new Error('nonfinite prediction');
  return a;
}

export function project(head: (x: Observation) => Action, [y, v]: Observation): Action {
  const a = head([y, v]), b = head([-y, v]);
  const p: Action = [a[0] / 2 - b[0] / 2, a[1] / 2 + b[1] / 2, a[2] / 2 + b[2] / 2];
  if (!p.every(Number.isFinite)) throw new Error('nonfinite projection');
  return p;
}

export function defect(a: Action, b: Action) {
  return Math.max(Math.abs(a[0] + b[0]), Math.abs(a[1] - b[1]), Math.abs(a[2] - b[2]));
}

function backward(w: Float64Array, x: Observation, h: Float64Array, delta: Action, grad: Float64Array) {
  for (let k = 0; k < outputs; k++) grad[outBias + k]! += delta[k]!;
  for (let j = 0; j < width; j++) {
    let dh = 0;
    for (let k = 0; k < outputs; k++) {
      const i = outWeight + width * k + j;
      grad[i]! += delta[k]! * h[j]!;
      dh += delta[k]! * w[i]!;
    }
    const dz = dh * (1 - h[j]! * h[j]!);
    grad[hiddenBias + j]! += dz;
    grad[hiddenWeight + inputs * j]! += dz * x[0];
    grad[hiddenWeight + inputs * j + 1]! += dz * x[1];
  }
}

// Loss per example is half squared error. For A average the two losses
// and add 0.1 * ||f(x) - S f(gx)||², differentiating through BOTH calls.
export function gradient(w: Float64Array, {input: x, label: t}: Sample, augment: boolean, grad: Float64Array) {
  const h = new Float64Array(width), a = forward(w, x, h);
  const da: Action = [a[0] - t[0], a[1] - t[1], a[2] - t[2]];
  if (augment) {
    const gx: Observation = [-x[0], x[1]], hg = new Float64Array(width);
    const b = forward(w, gx, hg), db: Action = [0, 0, 0];
    for (let k = 0; k < outputs; k++) {
      const s = parity[k]!, d = a[k]! - s * b[k]!;
      da[k] = da[k]! / 2 + .2 * d;
      db[k] = (b[k]! - s * t[k]!) / 2 - .2 * s * d;
    }
    backward(w, gx, hg, db, grad);
  }
  backward(w, x, h, da, grad);
}

export const epochs = 12;
/** Continue on one new 12-transition clip. Same mini-batch, update schedule
 * and optimizer for all three learners. P reuses the frozen raw trajectory. */
export function learn(w: Float64Array, clip: Sample[], arm: Exclude<Arm, 'paired'>) {
  if (!clip.length) throw new Error('empty clip');
  const grad = new Float64Array(size);
  for (let epoch = 0; epoch < epochs; epoch++) {
    grad.fill(0);
    for (const sample of clip) gradient(w, sample, arm === 'augment', grad);
    for (let i = 0; i < size; i++) w[i]! -= .09 * grad[i]! / clip.length;
    if (arm === 'tied') tie(w);
  }
}

// This is the one fixed model layout shipped by the experiment. Match
// frob-weights SafeTensorsArchive's two domain tags and LE tensor identity.
const tensors: [string, number[], number][] = [
  ['hidden.bias', [width], hiddenBias], ['hidden.weight', [width, inputs], hiddenWeight],
  ['output.bias', [outputs], outBias], ['output.weight', [outputs, width], outWeight],
];
function le(value: number) {
  const buf = Buffer.alloc(8);
  buf.writeBigUInt64LE(BigInt(value));
  return buf;
}
export function freeze(w: Float64Array) {
  if (w.length !== size || !w.every(Number.isFinite)) throw new Error('invalid weights');
  const payload = Buffer.alloc(size * 8);
  w.forEach((v, i) => payload.writeDoubleLE(v, i * 8));
  const preimage = [Buffer.from('frob.weight/1\0frob.weight/1\0')];
  const layout: Record<string, unknown> = {};
  for (const [name, shape, start] of tensors) {
    const byteCount = 8 * shape.reduce((p, v) => p * v);
    const offsets = [start * 8, start * 8 + byteCount];
    layout[name] = {data_offsets: offsets, dtype: 'F64', shape};
    preimage.push(le(name.length), Buffer.from(name + 'F64\0'), le(shape.length),
      ...shape.map(le), le(byteCount), payload.subarray(offsets[0], offsets[1]));
  }
  const id = 'w:' + digest(Buffer.concat(preimage));
  const header = Buffer.from(JSON.stringify({__metadata__: {
    'frob.authorization/1': JSON.stringify({execution_authorized: false, hardware_safety_signoff: false, sim_to_real_certified: false}),
    'frob.digests/1': JSON.stringify({weights_digest: id}),
  }, ...layout}));
  return {id, bytes: Buffer.concat([le(header.length), header, payload])};
}

/** Decode only our fixed head. Full-byte comparison also rejects a missing
 * bias, changed key, activation layout, metadata or ambiguous JSON header. */
export function reload(bytes: Buffer, expected: string) {
  const offset = bytes.length - size * 8;
  if (offset < 8 || offset > 4096 || bytes.readBigUInt64LE() !== BigInt(offset - 8)) throw new Error('invalid head layout');
  const w = Float64Array.from({length: size}, (_, i) => bytes.readDoubleLE(offset + 8 * i));
  const model = freeze(w);
  if (model.id !== expected || !model.bytes.equals(bytes)) throw new Error('head identity or layout mismatch');
  return w;
}
