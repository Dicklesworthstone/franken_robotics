/** frob-orbit-reuse-cost-lffnm. Frozen confirmation rules, shared by
 * source selection and reporting. Only this module chooses checkpoints.
 * No held-out body, route outcome or target timing enters choose(). */
import {featureMap,group,kinds,prefixes,type Kind} from './steering_native';
import {digest,forward,type Action} from './steering_policy';
import {interval} from './steering_results';
import {heldOut, validateSplit} from './steering_study';
import {panel as historical} from './steering_orbit_study';
import {placeCompound, type Compound} from './steering_compound';
import type {Lane} from './steering_lane';

export type Start = typeof heldOut[number];
export const cohort = [713089,719137,730117,730321,741157,746513,751119,761921,773177,782297] as const;
export const methods = [...kinds, 'Projected','SGD','Augmented','Tied','Default','Fixed','Gain'] as const;
export type Arm = typeof methods[number];
export function nativeKind(arm:Arm):Kind|undefined {
  if (arm==='Projected') return 'Ordinary';
  if (arm==='Gain') return 'Schur';
  return kinds.find(k=>k===arm);
}
export const bodies = ['ackermann','diff-drive','g1','optimus'] as const;
export type Body = typeof bodies[number];
export const budgets = [0,10000,25000,50000,100000,200000,400000,800000,1600000,3200000] as const;

const orbit = (half:Start[]) => half.flatMap(([d,y,v]):Start[]=>[[d,y,v],[-d,-y,v]]);
export const validation = orbit([
  [.142,-.205,.28],[.237,.247,.81],[.318,-.109,.726],[.395,.137,.514],[.482,-.226,.16],
  [.531,.302,.228],[.606,-.114,.871],[.697,.185,.362],[.767,-.281,.647],[.857,.161,.131],
]);
export const final = orbit([
  [.118,.193,.314],[.249,-.271,.909],[.362,.115,.651],[.404,-.187,.478],[.463,.306,.016],
  [.557,-.268,.194],[.631,.123,.821],[.728,-.214,.410],[.806,.238,.676],[.873,-.138,.081],
]);
// Walker spawns have zero initial speed. Keep four entire pose orbits.
export const legStarts = [1,3,5,7].flatMap(i=>final.slice(2*i,2*i+2).map(
  ([d,y]):readonly [number,number]=>[d,y]));
// Calibrate only by the known source geometry. Never fit a shift to targets.
export const course:Compound = {kind:'compound',firstRunM:1.75,firstRiseM:.176,
  secondRunM:1.80,secondRiseM:-.082};
export const demonstration:Lane={x:14,y:15,yaw:-.825,revision:27,units:'m,rad',curve:course};
export const destination:Lane={x:11.75,y:13.25,yaw:.417,revision:39,units:'m,rad'};
export function routes(side:1|-1,fit:Compound=course) {
  return {truth:placeCompound(course,destination,side),fitted:placeCompound(fit,destination,side),
    wrong:placeCompound(fit,destination,side===1?-1:1)};
}

export const protocol = {
  schema:'frob.steering.reuse/1', cohort,methods,bodies,featureMap,group,
  generator:'steering_study.demonstrations:ackermann:64x12',
  primary:'Schur, gain one, dry step limiter and support transport',
  references:'same map ridge 0.001, ordinary + projection, 12 epochs SGD (raw, augmented, tied), projected augmented SGD with source gain, fixed tanh, Schur with source gain',
  calibration:'gain from two source probes only, body geometry and measured support soles charged in evaluation',
  split:{validation,final,legStarts,demonstration,destination,transformed:[routes(1),routes(-1)]},
  validation:'ackermann dry limited, second consecutive >=18 of 20, misses charged at 768',
  prefixes, budgets, budgetUnit:'process microseconds, cold cumulative refits plus source validation',
  cached:'one streaming fit truncated at each reported prefix, same validation and reload costs',
  accounting:'integer CPU microseconds, elapsed separately; collection once per prefix, cold refits summed through the stop; solver stages are subsets. Fixed uses zero examples. Arms rotate by seed and prefix.',
  fixed:'show dry and full measured fixed feedback execution excluding the common validation and file envelope alongside its matched-budget costs',
  joint:'require >=18/20 on each wheel and >=8/8 on each walker at the same source checkpoint, no averaging across failures',
  veto:'require full and primary CPU upper bounds <1 vs Analytic, no lost pass, new physical failures, worsened nonzero peaks, missing exposure, or parity with Fixed. Compare intended and unlimited tracks across steps, budgets and stopped checkpoints. Wrong-turn and support mutants remain separate controls.',
  final:'20 fresh starts per wheel with and without limiter, 8 per walker with support, all prefixes',
  controls:'chosen prefix including censored horizon. Omitted and reversed support at all 8 starts. First leg pair wet and 1.2 kg at lateral 0.12 m at tick 60. First wheel pair on native spill. Fit one independent 150-step tug demo from 16 positions for all bodies. Both bend signs, fitted and wrong reflection on first mirrored pair. Any load or spill causes immediate raw fallback or fixed stop.',
  costed:'deployment = one reload per body and primary dry limited tests at chosen prefix; full = cold or cached source plus deployment plus controls and tug route. All prefix sweeps and fresh-process retries reported separately.',
  merit:{progress:3,error:.07,yaw:.08,peak:1.3,bumper:0,falls:0,wheelTicks:150,walkTicks:480},
  uncertainty:'4096 paired whole-seed resamples, seed 49157, descriptive 95% intervals',
  promotion:'uncensored, upper steps vs Ordinary <=0.70, upper full CPU vs Analytic <1, no lost pass, new failure or physical regression, immediate fallback and all bodies. Fixed parity is not a learned advantage.',
} as const;
export const hash = (v:unknown)=>digest(JSON.stringify(v));
export const protocolId=hash(protocol);

function mirror([y,a,v]:Start):Start {return [-y,-a,v];}
export function checkSplit(train:Start[], valid:Start[]=validation, test:Start[]=final) {
  if (valid.length!==20 || test.length!==20 || train.length!==64) throw new Error('incorrect split size');
  for (const panel of [valid,test]) {
    validateSplit(train,panel);
    for(let i=0;i<panel.length;i+=2) {
      if (mirror(panel[i]!).some((v,j)=>v!==panel[i+1]![j])) throw new Error('missing twin');
    }
  }
  const first=(s:Start[])=>s.filter((_,i)=>i%2===0);
  validateSplit(first(valid),[...test,...heldOut]);
  validateSplit(first(test),heldOut);
  // Exclude even the same pose at another speed from target selection.
  const poses = new Set([...valid,...test,...heldOut].map(([y,a])=>[y,a].join('/')));
  if (poses.size!==valid.length+test.length+heldOut.length ||
      train.some(([y,a])=>poses.has([y,a].join('/'))||poses.has([-y,-a].join('/')))) {
    throw new Error('shared pose');
  }
}

export interface Cost {cpu_us:number;wall_us:number}
export function add(...xs:Cost[]):Cost {
  let cpu_us=0,wall_us=0;
  for(const x of xs) {
    if (![x.cpu_us,x.wall_us].every(t=>Number.isFinite(t)&&t>=0)) throw new Error('invalid cost');
    cpu_us+=x.cpu_us; wall_us+=x.wall_us;
  }
  if(!Number.isSafeInteger(cpu_us) || !Number.isFinite(wall_us)) throw new Error('cost overflow');
  return {cpu_us,wall_us};
}
export interface Look {
  seed:number; arm:Arm; steps:number; source:string; model:string; raw:string;
  stage:'source'; body:'ackermann'; split:string; passes:number;
  cold:Cost; cached:Cost; refused:boolean;
}

export function milestone(scores:number[], total=20) {
  if (scores.length!==prefixes.length || total!==20 ||
      !scores.every(n=>Number.isInteger(n)&&n>=0&&n<=total)) throw new Error('incomplete success counts');
  const i=scores.findIndex((v,i)=>i>0&&v>=18&&scores[i-1]!>=18);
  return {steps:prefixes[i<0?prefixes.length-1:i]!,censored:i<0};
}
export function affordable(curve:Look[], budget:number) {
  if (!Number.isSafeInteger(budget) || budget<0 || curve.length!==prefixes.length ||
      curve.some((row,i)=>row.steps!==prefixes[i]||!Number.isSafeInteger(row.cold.cpu_us)||
        row.cold.cpu_us<=0||i>0&&row.cold.cpu_us<=curve[i-1]!.cold.cpu_us)) throw new Error('invalid budget curve');
  return curve.findLast(x=>x.cold.cpu_us<=budget && !x.refused)?.steps??null;
}

export function choose(looks:Look[]) {
  const choices=[];
  const bySeed=new Map<string,Look[]>();
  const origins=new Map<string,string>();
  const backups=new Map<string,string>();
  if(new Set(cohort).size!==cohort.length || cohort.some(seed=>historical.includes(seed)) ||
    looks.length!==cohort.length*methods.length*prefixes.length) throw new Error('invalid cohort');
  const hashPattern=/^[a-f0-9]{64}$/,id=/^w:[a-f0-9]{64}$/;
  const validId=hash(validation);
  for(const row of looks) {
    const {seed,arm,source,model,raw,steps,refused,stage,body,split,passes}=row;
    if (!cohort.some(s=>s===seed) || !methods.includes(arm) || row.body!=='ackermann' ||
        row.stage!=='source' || row.split!==validId || !prefixes.includes(steps) ||
        typeof source!=='string'||typeof model!=='string'||typeof raw!=='string'||
        !hashPattern.test(source)||!id.test(model)||!id.test(raw)||typeof refused!=='boolean'||
        (model===raw)!==(arm==='Fixed'||arm==='SGD') ||
        refused && row.passes!==0 || !add(row.cold).cpu_us || !add(row.cached).cpu_us ||
        row.cached.wall_us<=0) {
      throw new Error('out-of-split data or unbound model');
    }
    const key=seed+'/'+arm, origin=seed+'/'+steps;
    // Rust and JS implementations of tanh need not have the same last
    // bit. Within each implementation even the backup bytes must agree.
    const family=origin+'/'+(nativeKind(arm)?'native':arm==='Fixed'?'fixed':'sgd');
    if(origins.has(origin) && origins.get(origin)!==source ||
       backups.has(family) && backups.get(family)!==raw) throw new Error('unpaired source or backup');
    origins.set(origin,source);
    backups.set(family,raw);
    const rows=bySeed.get(key)??[];
    // Seal only the source fields, with fresh cost objects. Neither
    // annotation by an evaluator nor later mutation can change the choice.
    rows.push({seed,arm,steps,source,model,raw,stage,body,split,passes,
      cold:add(row.cold),cached:add(row.cached),refused});
    bySeed.set(key,rows);
  }
  for(const seed of cohort)for(const arm of methods){
    const curve=bySeed.get(seed+'/'+arm)?.sort((a,b)=>a.steps-b.steps);
    if (!curve || curve.length!==prefixes.length || curve.some((r,i)=>r.steps!==prefixes[i] ||
         r.cold.wall_us<=0 || i>0&&r.cold.wall_us<=curve[i-1]!.cold.wall_us)) throw new Error('incomplete prefix');
    const stop=milestone(curve.map(l=>l.passes));
    const selection=curve.find(l=>l.steps===stop.steps)!;
    choices.push({seed,arm,...stop,model:selection.model,raw:selection.raw,
      byBudget:budgets.map(b=>affordable(curve,b)),curve});
  }
  for (const seed of cohort) {
    for(const [variant,base] of [['Projected','Ordinary'],['Gain','Schur'],['Default','Augmented']]) {
      const a=bySeed.get(seed+'/'+variant)!, b=bySeed.get(seed+'/'+base)!;
      if(a.some((row,i)=>row.model!==b[i]!.model)) throw new Error('swapped ablation');
    }
    const fixed=bySeed.get(seed+'/Fixed')!;
    if(fixed.some(row=>row.model!==bySeed.get(cohort[0]+'/Fixed')![0]!.model)) {
      throw new Error('fixed policy changed');
    }
  }
  return choices;
}
export type Choice=ReturnType<typeof choose>[number];

export function paired(xs:{seed:number;value:number}[],ys:{seed:number;value:number}[],ratio=false) {
  if ([xs,ys].some(set=>set.length!==cohort.length||set.some((v,i)=>v.seed!==cohort[i]))) {
    throw new Error('unpaired training seeds');
  }
  return interval(xs.map(v=>v.value),ys.map(v=>v.value),ratio);
}

/** Only a finite but uninformative response is a model refusal.
 * Corruption, shape errors and nonfinite arithmetic invalidate the run. */
export class FlatSteering extends Error {}

export function auditSteering(w:Float64Array,native=false) {
  const probe=(y:number):Action=>forward(w,[y,.82]);
  const outputs=[probe(-.31),probe(0),probe(.31)];
  // Apply the native loader's additional rejection criterion before
  // selecting a checkpoint, even for the two native ablations.
  const loader=native?[forward(w,[-.4,.6]),forward(w,[.4,.6])]:[];
  if (![...outputs,...loader].flat().every(Number.isFinite)) throw new Error('invalid steering');
  if (Math.abs(outputs[0]![0]-outputs[2]![0])<1e-12 ||
      native && Math.abs(loader[0]![0]-loader[1]![0])<1e-12) {
    throw new FlatSteering('uninformative steering model');
  }
  return outputs;
}
