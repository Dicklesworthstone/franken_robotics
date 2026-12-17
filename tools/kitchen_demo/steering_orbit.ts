/** Opt-in frozen-feature fits. B works directly in the two real C2 characters.
 * E, U and A are unrestricted dense controls. All export the original head. */
import {epochs, forward, initial, learn, tie, width, type Arm, type Sample} from './steering_policy';

export const fits = ['B','E','U','A','R','D','G'] as const;
export const methods = [...fits,'P','Q','F','L'] as const;
export type Method = typeof methods[number];
export type Fit = Exclude<Method,'P'|'Q'>;
export const source = (m: Method): Fit => m === 'P' ? 'U' : m === 'Q' ? 'A' : m;
export function actor(m: Method): Arm {
  if (m === 'P' || m === 'Q') return 'paired';
  if (m === 'R') return 'raw';
  return m === 'G' || m === 'A' || m === 'U' ? 'augment' : 'tied';
}

const bias = width*3, out = bias+3, pairs = width/2;
export const penalty = .001;

function check(clip: Sample[]) {
  if (!clip.length || clip.some(({input,label}) => input.length !== 2 || label.length !== 3 ||
    !input.every(Number.isFinite) || !label.every(Number.isFinite))) throw new Error('invalid training clip');
}

// Accumulate the lower triangle and one RHS per output. Solve on a copy:
// snapshotting any prefix must leave the online statistics unchanged.
function block(n: number, outputs: number, intercept: boolean) {
  const rows = Array.from({length:n}, () => new Float64Array(n+outputs));
  let count = 0;
  function add(x: Float64Array, y: number[]) {
    count++;
    for (const [i,row] of rows.entries()) {
      for (let j=0; j<=i; j++) row[j]! += x[i]!*x[j]!;
      for (let j=0; j<outputs; j++) row[n+j]! += x[i]!*y[j]!;
    }
  }
  function solve() {
    if (!count) throw new Error('empty block');
    const a = rows.map(r => r.slice());
    // Cholesky on the regularized Gram matrix, then Lz=b, Lᵀw=z.
    for (const [i,row] of a.entries()) {
      if (!intercept || i<n-1) row[i]! += count*penalty;
      for (let j=0; j<=i; j++) {
        let v = row[j]!;
        for (let k=0; k<j; k++) v -= row[k]!*a[j]![k]!;
        if (i === j && !(v>0)) throw new Error('invalid ridge pivot');
        row[j] = i === j ? Math.sqrt(v) : v/a[j]![j]!;
      }
      for (let j=n; j<row.length; j++) {
        for (let k=0; k<i; k++) row[j]! -= row[k]!*a[k]![j]!;
        row[j]! /= row[i]!;
      }
    }
    for (let i=n-1; i>=0; i--) {
      const row = a[i]!;
      for (let j=n; j<row.length; j++) {
        for (let k=i+1; k<n; k++) row[j]! -= a[k]![i]!*a[k]![j]!;
        row[j]! /= row[i]!;
        if (!Number.isFinite(row[j])) throw new Error('nonfinite ridge solution');
      }
    }
    return a;
  }
  return {add,solve};
}

export function orbitReadout(seed: number) {
  const w = initial(seed);
  tie(w);
  const h = new Float64Array(width), minus = new Float64Array(pairs), plus = new Float64Array(pairs+1);
  const odd = block(pairs,1,false), even = block(pairs+1,2,true);
  plus[pairs] = 1;
  let calls = 0;
  function update(clip: Sample[]) {
    check(clip);
    for (const {input,label} of clip) {
      forward(w,input,h);
      calls++;
      for (let i=0; i<pairs; i++) {
        minus[i] = (h[2*i]!-h[2*i+1]!)*Math.SQRT1_2;
        plus[i] = (h[2*i]!+h[2*i+1]!)*Math.SQRT1_2;
      }
      odd.add(minus,[label[0]]);
      even.add(plus,[label[1],label[2]]);
    }
  }
  function snapshot() {
    const a = odd.solve(), b = even.solve(), model = w.slice();
    model[bias] = 0;
    model[bias+1] = b[pairs]![pairs+1]!;
    model[bias+2] = b[pairs]![pairs+2]!;
    for (let k=0; k<3; k++) for (let i=0; i<pairs; i++) {
      const v = (k === 0 ? a[i]![pairs]! : b[i]![pairs+k]!)*Math.SQRT1_2;
      const j = out+k*width+2*i;
      model[j] = v;
      model[j+1] = k === 0 ? -v : v;
    }
    return model;
  }
  return {update,snapshot,calls:() => calls};
}

// Independent 17x17 oracle. Accumulate actual feature vectors from both
// views and solve all channels by partial pivoting, with no parity constraint.
function dense(seed: number, method: 'E'|'A'|'U') {
  const w = initial(seed), n = width+1;
  if (method !== 'A') tie(w);
  const sums = Array.from({length:n}, () => new Float64Array(n+3));
  const x = new Float64Array(n);
  x[width] = 1;
  let calls = 0;
  function view({input,label}: Sample) {
    forward(w,input,x);
    calls++;
    for (const [i,row] of sums.entries()) {
      for (let j=0; j<n; j++) row[j]! += x[i]!*x[j]!;
      for (let j=0; j<3; j++) row[n+j]! += x[i]!*label[j]!;
    }
  }
  function update(clip: Sample[]) {
    check(clip);
    for (const sample of clip) {
      view(sample);
      const {input:[y,v],label:[s,t,b]} = sample;
      if (method !== 'U') view({input:[-y,v], label:[-s,t,b]});
    }
  }
  function snapshot() {
    if (!calls) throw new Error('empty dense fit');
    const a = sums.map(r => r.slice());
    for (let i=0; i<width; i++) a[i]![i]! += calls*penalty;
    for (let i=0; i<n; i++) {
      let p = i;
      for (let j=i+1; j<n; j++) if (Math.abs(a[j]![i]!) > Math.abs(a[p]![i]!)) p = j;
      const pivot = a[p]!, d = pivot[i]!;
      a[p] = a[i]!;
      a[i] = pivot;
      if (!Number.isFinite(d) || d === 0) throw new Error('invalid dense pivot');
      for (let j=i; j<n+3; j++) pivot[j]! /= d;
      for (const row of a) if (row !== pivot) {
        const factor = row[i]!;
        for (let j=i; j<n+3; j++) row[j]! -= factor*pivot[j]!;
      }
    }
    const model = w.slice();
    for (let k=0; k<3; k++) {
      for (let j=0; j<width; j++) model[out+k*width+j] = a[j]![n+k]!;
      model[bias+k] = a[width]![n+k]!;
    }
    if (!model.every(Number.isFinite)) throw new Error('nonfinite dense solution');
    return model;
  }
  return {update,snapshot,calls:() => calls};
}

function reference(fixed: boolean) {
  let n = 0, xx = 0, xy = 0, t = 0, b = 0;
  function update(clip: Sample[]) {
    if (fixed) throw new Error('fixed rule takes no labels');
    check(clip);
    for (const {input,label} of clip) {
      const x = Math.tanh(input[0]);
      xx += x*x;
      xy += x*label[0];
      t += label[1];
      b += label[2];
      n++;
    }
  }
  function snapshot() {
    if (!fixed && !n) throw new Error('empty reference fit');
    const w = initial(0).fill(0);
    w[width] = 1;
    w[width+2] = -1;
    // Coefficients ±alpha/2 represent alpha*tanh(y). Their norm² is alpha²/2.
    w[out] = fixed ? .5 : xy/(2*xx+n*penalty);
    w[out+1] = -w[out]!;
    w[bias+1] = fixed ? 1 : t/n;
    w[bias+2] = fixed ? 0 : b/n;
    return w;
  }
  return {update,snapshot,calls:() => n};
}

export function learner(seed: number, m: Fit) {
  if (m === 'B') return orbitReadout(seed);
  if (m === 'E' || m === 'U' || m === 'A') return dense(seed,m);
  if (m === 'L' || m === 'F') return reference(m === 'F');
  const w = initial(seed), arm = m === 'D' ? 'tied' : m === 'G' ? 'augment' : 'raw';
  if (arm === 'tied') tie(w);
  let calls = 0;
  function update(clip: Sample[]) {
    check(clip);
    learn(w,clip,arm);
    calls += clip.length*epochs*(arm === 'augment' ? 2 : 1);
  }
  return {update,snapshot:() => w.slice(),calls:() => calls};
}
