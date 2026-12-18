/** An alternative C2 representation for the unchanged steering archive.
 * S acts by signs in the hidden layer. T swaps adjacent hidden units.
 * P consumes A's exact bytes twice. L and F are the simple controls. */
import {fitGradient} from './steering_compact_fit';
import {learner} from './steering_orbit';
import {epochs, initial, tie, width, type Arm, type Body, type Sample} from './steering_policy';
import {attainment, bodies, clipLength, interval, tests, ticks} from './steering_results';

export const methods = ['S','A','T','R','P','L','F'] as const;
export type Method = typeof methods[number];
export const panel = Array.from({length:48}, (_,i) => 8123333+1031*i);
export const prefixes = [1,2,4,8,16,32];
export const byMethod = <T>(f:(m:Method)=>T) =>
  Object.fromEntries(methods.map(m => [m,f(m)])) as Record<Method,T>;
export const arm = (m:Method):Arm => m==='P' ? 'paired' : m==='A' ? 'augment' : m==='R' ? 'raw' : 'tied';
export const usesBackup = (m:Method) => arm(m)==='paired' || arm(m)==='tied';

/** tanh is odd. An odd unit can see lateral error and drive steering.
 * An even unit can see speed and drive the two pedals. Only even
 * coordinates admit biases. Zeroing cross terms projects the gradient
 * orthogonally, also when the two signs never co-occur in the clip. */
export function projectSigns(w:Float64Array) {
  if (w.length !== 6*width+3 || !w.every(Number.isFinite)) throw new Error('invalid sign head');
  const bias = 3*width, out = bias+3;
  w[bias] = 0;
  for (let j=0; j<width; j++) {
    const odd = j < width/2;
    if (odd) w[j] = 0;
    w[width+2*j+(odd ? 1 : 0)] = 0;
    for (let k=0; k<3; k++) if (odd !== (k===0)) w[out+k*width+j] = 0;
  }
}

export function optimizer(seed:number, method:Exclude<Method,'P'>) {
  if (method==='L' || method==='F') return learner(seed,method);
  const w = initial(seed);
  function constrain() {
    if (method==='S') projectSigns(w);
    if (method==='T') tie(w);
  }
  constrain();
  return {
    snapshot: () => w.slice(),
    update(clip:Sample[]) {
      if (clip.length!==clipLength) throw new Error('incomplete training clip');
      for (let i=0; i<epochs; i++) {
        const g = fitGradient(w,clip,method==='A' ? 'augment' : 'raw');
        for (let j=0; j<w.length; j++) w[j]! -= .09*g[j]!/clip.length;
        constrain();
      }
    },
  };
}

export interface Point {
  seed:number; clips:number; id:string; passed:number[]; defect:number;
  acquireUs:number; fitUs:number; reloadUs:number; evalUs:number; calls:number;
}
export type Row = Record<Method, Point[]>;
export const cost = (p:Point) => p.acquireUs+p.fitUs+p.reloadUs+p.evalUs;
// Both budgets are hard limits. A cheap later snapshot still contains
// labels from demonstrations that were unavailable at this checkpoint.
export function atBudget(curve:Point[], cap:number, throughClips:number) {
  if (!Number.isFinite(cap) || cap<0) throw new Error('invalid CPU cap');
  if (!prefixes.includes(throughClips)) throw new Error('invalid clip cap');
  return curve.findLast(p => p.clips<=throughClips && cost(p)<=cap);
}

function check(rows:Row[]) {
  if (rows.length!==panel.length) throw new Error('incomplete panel');
  for (const [i,row] of rows.entries()) for (const m of methods) {
    if (row[m].length!==prefixes.length) throw new Error('incomplete curve');
    let last = 0;
    for (const [j,p] of row[m].entries()) {
      const reference = row.A[j];
      if (!reference || p.seed!==panel[i] || p.clips!==prefixes[j] || !/^w:[0-9a-f]{64}$/.test(p.id) ||
          p.passed.length!==bodies.length || !p.passed.every(n=>Number.isInteger(n)&&n>=0&&n<=tests) ||
          ![p.acquireUs,p.fitUs,p.reloadUs,p.evalUs,p.defect].every(x=>Number.isFinite(x)&&x>=0) ||
          !(cost(p)>last && Number.isFinite(cost(p))) || p.acquireUs!==reference.acquireUs ||
          p.calls!==(j+1)*bodies.length*ticks*tests*(m==='P'?2:1)) throw new Error('unpaired or invalid observation');
      const raw = row.R[j];
      if (usesBackup(m) && (!raw || p.fitUs<raw.fitUs || p.reloadUs<raw.reloadUs)) {
        throw new Error('missing backup cost');
      }
      if (m==='P' && (!raw || p.id!==reference.id || p.fitUs!==reference.fitUs+raw.fitUs ||
          p.reloadUs!==reference.reloadUs+raw.reloadUs)) {
        throw new Error('changed paired head or training cost');
      }
      if (m!=='A' && m!=='R' && p.defect>=1e-14) throw new Error('broken reflection');
      last = cost(p);
    }
  }
}

/** Cumulative A cost is the preregistered cap. An unaffordable first
 * checkpoint contributes zero successes. Keep those seeds in the interval.
 * The smaller of both caps exposes dependence on the choice of reference. */
export function compare(rows:Row[]) {
  check(rows);
  return bodies.map((body,b) => {
    function score(m:Method, budget:'experience'|'cpu'|'smallerCap') {
      let missing = 0, missingA = 0;
      const curve = prefixes.map(()=>0);
      const paired = rows.map(row => {
        let hits = 0, baseline = 0;
        for (const [j,a] of row.A.entries()) {
          const p = row[m][j]!;
          const cap = budget==='smallerCap' ? Math.min(cost(a),cost(p)) : cost(a);
          const point = budget==='experience' ? p : atBudget(row[m],cap,a.clips);
          const ref = budget==='experience' ? a : atBudget(row.A,cap,a.clips);
          if (!point) missing++;
          if (!ref) missingA++;
          const n = point?.passed[b] ?? 0;
          curve[j]! += n;
          hits += n;
          baseline += ref?.passed[b] ?? 0;
        }
        const total = prefixes.length*tests;
        return [hits/total,baseline/total] as const;
      });
      return {curve,missing,missingA,delta:interval(paired.map(p=>p[0]),paired.map(p=>p[1]))};
    }
    const experience = byMethod(m=>score(m,'experience')), cpu = byMethod(m=>score(m,'cpu'));
    const win = experience.S.delta.low>0 && cpu.S.delta.low>0 &&
      experience.S.curve.at(-1)!>=experience.A.curve.at(-1)!;
    // Use the existing two-checkpoint steering target. A mean over only
    // successful seeds would reward a method for its slowest runs failing.
    const timeToTarget = byMethod(m=>{
      const first = rows.map(row=>attainment(row[m].map(p=>({
        seed:p.seed,arm:arm(m),model:p.id,steps:p.clips*clipLength,cpu_us:cost(p),
        passes:Object.fromEntries(bodies.map((name,i)=>[name,p.passed[i]!])) as Record<Body,number>,
      })),body));
      const reached = first.filter(p=>p!==null);
      const censored = first.length-reached.length;
      return {firstHits:prefixes.map(n=>reached.filter(p=>p.steps===n*clipLength).length),censored,
        meanTransitions:censored?null:reached.reduce((s,p)=>s+p.steps,0)/first.length,
        meanCpuUs:censored?null:reached.reduce((s,p)=>s+p.cpu_us,0)/first.length};
    });
    return {body,win,experience,cpu,smallerCap:byMethod(m=>score(m,'smallerCap')),timeToTarget};
  });
}
