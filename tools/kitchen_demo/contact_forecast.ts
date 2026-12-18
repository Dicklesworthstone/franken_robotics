/** Causal two-foot contact forecast. All time intervals are multiples of 4 ms.
 * No gait phase, base pose, command, joint index or robot identity is required. */
import {gravity,switchN,type Observation} from './contact_sensors';

const lags = [0,5,10,20,40];
const horizon = 10;
const scale = Math.SQRT1_2;
type Reading = Pick<Observation,'endS'|'fzN'|'gyroRadS'|'specificMps2'|'switches'>;
type Pair = [number,number];
type Basis = {even:number[];odd:number[]};
export type Frame = {full:Basis;binary:Basis;current:Pair;phase:Pair};
export type Example = {input:Frame;future:Pair};
export const arms = ['raw','augmented','tied','switchOnly','persist','phase','swapOnly'] as const;
export type Arm = typeof arms[number];

function vector(v:number[],size:number) {
  if(v.length!==size || !Array.from(v).every(Number.isFinite)) throw new Error('invalid sensor vector');
}

function pair(s:Reading):Pair {
  return [s.switches[0]?1:-1,s.switches[1]?1:-1];
}

// A timing control. Predict a transition when the most recent complete
// bout of this state would have ended within the coming 40 ms. Discard
// the first partial bout. Each foot uses only its own switch history.
function timer() {
  const duration = new Map<number,number>();
  let start=0,previous=0;
  return (i:number,value:number)=>{
    if(value!==previous) {
      if(start>0) duration.set(previous,i-start);
      start=i;
      previous=value;
    }
    const remaining=(duration.get(value)??Infinity)-(i-start);
    return remaining>0 && remaining<=horizon ? -value : value;
  };
}

/** Start a fresh stream for each trial. Returns no prediction input until
 * 160 ms of history are available. The force scale is fixed on the first tick. */
export function contactHistory() {
  const left=timer(),right=timer(),history:Reading[]=[];
  let i=0,weight=0;
  return (s:Reading):Frame|null=>{
    const last=history.at(-1);
    if(!Number.isFinite(s.endS) || s.endS<0 || (last && Math.abs(s.endS-last.endS-.004)>1e-9)) {
      throw new Error('expected consecutive 4 ms readings');
    }
    vector(s.fzN,2);
    vector(s.gyroRadS,3);
    vector(s.specificMps2,3);
    if(s.switches.length!==2 || s.fzN.some((f,j)=>(f>switchN)!==s.switches[j])) {
      throw new Error('inconsistent foot switches');
    }
    if(!last) {
      weight=s.fzN[0]!+s.fzN[1]!;
      if(!Number.isFinite(weight) || weight<=switchN) throw new Error('need initial support');
    }
    const current=pair(s);
    const phase:Pair=[left(i,current[0]),right(i,current[1])];
    i++;
    history.push({endS:s.endS,switches:[...s.switches],fzN:[...s.fzN],
      gyroRadS:[...s.gyroRadS],specificMps2:[...s.specificMps2]});
    if(history.length<41) return null;
    if(history.length>41) history.shift();
    const even=[1],odd:number[]=[],sum=[1],diff:number[]=[];
    for(const lag of lags) {
      const r=history[40-lag]!,[l,h]=pair(r),f=r.fzN,a=r.specificMps2,g=r.gyroRadS;
      const e=scale*(l+h),o=scale*(l-h);
      sum.push(e);
      diff.push(o);
      // A sagittal reflection swaps the legs. Acceleration is polar
      // (x,-y,z) while angular velocity is axial (-x,y,-z).
      even.push(e,scale*(f[0]!+f[1]!)/weight,a[0]!/gravity,a[2]!/gravity,g[1]!);
      odd.push(o,scale*(f[0]!-f[1]!)/weight,a[1]!/gravity,g[0]!,g[2]!);
    }
    vector(even,26);
    vector(odd,25);
    return {full:{even,odd},binary:{even:sum,odd:diff},current,phase};
  };
}

/** Include the future label inside the training prefix. The head receives
 * only a Frame, which can also be produced one reading at a time. */
export function examples(samples:Reading[],ticks=samples.length) {
  if(!Number.isInteger(ticks) || ticks<=40+horizon || ticks>samples.length) throw new Error('invalid training prefix');
  const read=contactHistory(),pending:Frame[]=[],rows:Example[]=[];
  for(let i=0;i<ticks;i++) {
    const frame=read(samples[i]!);
    if(!frame) continue;
    pending.push(frame);
    if(pending.length>horizon) rows.push({input:pending.shift()!,future:[...frame.current]});
  }
  return rows;
}

function dot(a:number[],b:number[]) {
  let total=0;
  for(let j=0;j<a.length;j++) total+=a[j]!*b[j]!;
  return total;
}

// Cholesky on at most 51 columns. Solve mean squared loss plus 1e-3
// times squared coefficient norm, including the constant column. Scaling
// the diagonal by n keeps regularization unchanged on doubling the data.
function ridge(x:number[][],targets:number[][]) {
  const p=x[0]?.length;
  if(!p || p>51 || x.some(row=>row.length!==p)) throw new Error('invalid feature matrix');
  const gram=Array.from({length:p},()=>new Float64Array(p));
  for(const row of x) for(let i=0;i<p;i++) {
    const g=gram[i]!;
    for(let j=0;j<=i;j++) g[j]=g[j]!+row[i]!*row[j]!;
  }
  for(let i=0;i<p;i++) {
    const g=gram[i]!;
    g[i]=g[i]!+x.length*.001;
    for(let j=0;j<=i;j++) {
      let a=g[j]!;
      const h=gram[j]!;
      for(let k=0;k<j;k++) a-=g[k]!*h[k]!;
      if(i===j && !(a>0)) throw new Error('invalid regularized normal matrix');
      g[j]=i===j?Math.sqrt(a):a/h[j]!;
    }
  }
  return targets.map(y=>{
    const w:number[]=Array(p).fill(0);
    for(let i=0;i<p;i++) {
      let value=0;
      for(let r=0;r<x.length;r++) value+=x[r]![i]!*y[r]!;
      for(let j=0;j<i;j++) value-=gram[i]![j]!*w[j]!;
      w[i]=value/gram[i]![i]!;
    }
    for(let i=p-1;i>=0;i--) {
      let value=w[i]!;
      for(let j=i+1;j<p;j++) value-=gram[j]![i]!*w[j]!;
      w[i]=value/gram[i]![i]!;
    }
    vector(w,p);
    return w;
  });
}

/** Return signed scores for the left and right foot. Positive means loaded. */
export function fit(rows:Example[],arm:Arm):(frame:Frame)=>Pair {
  if(arm==='persist') return f=>f.current;
  if(arm==='phase') return f=>f.phase;
  if(!rows.length) throw new Error('empty training set');
  if(arm==='raw' || arm==='augmented' || arm==='swapOnly') {
    const x=rows.map(({input:{full}})=>full.even.concat(full.odd));
    const l=rows.map(r=>r.future[0]),r=rows.map(row=>row.future[1]);
    if(arm!=='raw') for(const {input:{full},future} of rows) {
      // Negative control. Exchange the legs but omit the sign changes
      // on the last three (IMU) entries of each five-column odd block.
      x.push(full.even.concat(full.odd.map((v,i)=>arm==='swapOnly' && i%5>=2 ? v : -v)));
      l.push(future[1]);
      r.push(future[0]);
    }
    const w=ridge(x,[l,r]);
    return ({full})=>{
      const z=full.even.concat(full.odd);
      return [dot(w[0]!,z),dot(w[1]!,z)];
    };
  }
  if(arm!=='tied' && arm!=='switchOnly') throw new Error('unknown forecast arm');
  // Averaging over the two group elements cancels cross-parity terms.
  // Solve only the two surviving blocks without making a mirrored row.
  const k=arm==='tied'?'full':'binary';
  const a=ridge(rows.map(r=>r.input[k].even),[rows.map(({future:[l,r]})=>scale*(l+r))])[0]!;
  const b=ridge(rows.map(r=>r.input[k].odd),[rows.map(({future:[l,r]})=>scale*(l-r))])[0]!;
  return f=>{
    const v=dot(a,f[k].even),u=dot(b,f[k].odd);
    return [scale*(v+u),scale*(v-u)];
  };
}
