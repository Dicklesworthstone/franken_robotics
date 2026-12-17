/** bun steering_compact_study.ts source|walk|time FRAMES_DIR PANEL_BLAKE3
 * Cold-start each mode. The input is a completed steering_frames fit.
 * None of the evaluators fit a model or change the weights archive. */
import {readFileSync} from 'node:fs';
import {cpus, release} from 'node:os';
import {join} from 'node:path';
import {compactSize, denseSize, expand, loadActor, loadInference, pack, walkerActor,
  type Inference, type Method} from './steering_compact';
import {openPanel, writeAnalysis} from './steering_frames';
import {centreline, digest, freeze, reload, rng, type Action, type Body, type Observation} from './steering_policy';
import {bodies, clipLength, ticks} from './steering_results';
import {controller, heldOut, native, track} from './steering_study';
import {bindings, verify, walk, type Trial} from './steering_walk';

const methods: Method[] = ['dense','fused','compact'];
const hash = (o: unknown) => digest(JSON.stringify(o));
type Panel = ReturnType<typeof openPanel>;
type Plant = Awaited<ReturnType<typeof native>>;

function models(dir: string, data: Panel, seed: number, steps: number) {
  const load = (arm: 'raw'|'tied') => {
    const point = data.points.find(p => p.seed===seed && p.arm===arm && p.steps===steps);
    if (!point) throw new Error('missing checkpoint');
    const bytes = readFileSync(join(dir,[seed,arm,steps/clipLength].join('-')+'.safetensors'));
    const weights = reload(bytes,point.model);
    return {model:{id:point.model,bytes}, weights, passes:point.passes};
  };
  const raw = load('raw'), tied = load('tied');
  const restored = freeze(expand(pack(tied.weights)));
  if (!restored.bytes.equals(tied.model.bytes)) throw new Error('irreversible compact representation');
  return {raw:raw.model, model:tied.model, backup:raw.weights, weights:tied.weights, passes:tied.passes};
}
type Heads = ReturnType<typeof models>;

function identical(a: readonly number[], b: readonly number[]) {
  return a.length === b.length && a.every((v,i) => Object.is(v,b[i]));
}

// Re-evaluate the original on its own trajectory. Feed each replacement
// its own native observations, never the recorded command sequence.
function wheel(plant: Plant, body: Body, heads: Heads) {
  const {model,raw,weights,backup} = heads;
  const inputs: Observation[] = [], outputs: Action[] = [];
  const reference = controller(weights,'tied',body,backup);
  const truth = heldOut.map(start => track(plant,body,start,(x,ctx) => {
    const a = reference.decide(x,ctx);
    inputs.push(x);
    outputs.push(a);
    return a;
  }));
  if (truth.filter(t => t.pass).length !== heads.passes[body] || reference.counts().fallback ||
      reference.counts().calls !== heldOut.length*ticks) throw new Error('source replay drift');
  for (const method of ['fused','compact'] as const) {
    const candidate = loadActor(method,body,model,raw);
    let k = 0;
    const runs = heldOut.map(start => track(plant,body,start,(x,ctx) => {
      const a = candidate.decide(x,ctx);
      if (!identical(x,inputs[k]!) || !identical(a,outputs[k]!)) throw new Error('changed '+method+' step '+k);
      k++;
      return a;
    }));
    if (k !== inputs.length || hash(truth) !== hash(runs) || hash(candidate.counts()) !== hash(reference.counts())) {
      throw new Error('changed '+method+' trajectory');
    }
  }
  return {body,calls:inputs.length,starts:heldOut.length,passes:heads.passes[body],
    trace:hash({inputs,outputs,truth})};
}

async function source(dir: string, data: Panel) {
  const plant = await native(), rows = [];
  try {
    for (const {seed,steps,arm} of data.points) {
      if (arm !== 'tied') continue;
      const heads = models(dir,data,seed,steps);
      for (const body of bodies) rows.push({seed,steps,id:heads.model.id,raw:heads.raw.id,...wheel(plant,body,heads)});
    }
  } finally { plant.free?.(); }
  return {models:rows.length/bodies.length, callsPerMethod:rows.reduce((n,r) => n+r.calls,0),
    runsPerMethod:rows.reduce((n,r) => n+r.starts,0), digest:hash(rows), rows};
}

async function walkers(dir: string, data: Panel) {
  const b = await bindings(), rows = [];
  const ids = data.protocol.panelSeeds;
  for (const seed of [ids[0]!,ids.at(-1)!]) for (const steps of [96,768]) {
    const {raw,model,weights,backup} = models(dir,data,seed,steps);
    const heads = new Map([[model.id,weights],[raw.id,backup]]);
    for (const body of ['g1','optimus'] as const) {
      const cases: Trial[] = [];
      for (let start = 0; start < 4; start++) {
        const t: Trial = {body,start,condition:'dry',arm:'tied',seed,steps,model:model.id,raw:raw.id};
        cases.push(t,{...t,frame:'support'});
      }
      if (steps===768) for (const condition of ['wet','load'] as const) {
        cases.push({body,start:0,condition,arm:'tied',seed,steps,model:model.id,raw:raw.id,frame:'support'});
      }
      for (const t of cases) {
        const direct = walk(b,t,heads);
        verify(direct,t,heads);
        for (const method of ['fused','compact'] as const) {
          const run = walk(b,t,heads,480,walkerActor(method,model,raw));
          if (verify(run,t,heads).digest !== direct.digest ||
              run.trace.some((s,i) => !identical(s.action,direct.trace[i]!.action))) {
            throw new Error('changed native '+body+' '+method+' trajectory '+hash(t));
          }
        }
        const {pass,fallen,fallback,calls,firstFallback,qpFailures,overloaded} = direct.outcome;
        rows.push({t,pass,fallen,fallback,calls,firstFallback,qpFailures,overloaded,digest:direct.digest});
      }
    }
  }
  return {runsPerMethod:rows.length,callsPerMethod:rows.reduce((n,r) => n+r.calls,0),digest:hash(rows),rows};
}

const median = (xs: number[]) => {
  const sorted = xs.slice().sort((a,b) => a-b);
  return (sorted[(xs.length-1)>>1]! + sorted[xs.length>>1]!)/2;
};

export function pairedSavings(candidate: number[], baseline: number[]) {
  if (!candidate.length || candidate.length !== baseline.length ||
      ![...candidate,...baseline].every(v => v>0 && Number.isFinite(v))) throw new Error('unpaired timings');
  const differences = candidate.map((v,i) => 1-v/baseline[i]!);
  const random = rng(49157);
  const samples = Array.from({length:4096},() =>
    median(differences.map(() => differences[Math.floor(random()*differences.length)]!))).sort((a,b) => a-b);
  return {estimate:median(differences),low:samples[102]!,high:samples[3993]!};
}

export function order(block: number) {
  const k = block % 3;
  const a = methods.slice(k).concat(methods.slice(0,k));
  return block % 6 < 3 ? a : a.reverse();
}

type Series = {inputs:Observation[]; run:Inference};
function measure(series: Series[]) {
  let checksum = 0;
  const begin = process.cpuUsage(), t0 = Bun.nanoseconds();
  for (const {inputs,run} of series) for (const x of inputs) {
    const a = run(x);
    checksum += a[0]+a[1]+a[2];
  }
  const wallUs = (Bun.nanoseconds()-t0)/1000;
  const cost = process.cpuUsage(begin);
  return {wallUs,cpuUs:cost.user+cost.system,checksum};
}

function timing(methodsFor: Map<Method,Series[]>) {
  const blocks: (ReturnType<typeof measure> & {method: Method})[][] = [];
  for (let k = 0; k < 66; k++) {
    const samples = order(k).map(method => ({method,...measure(methodsFor.get(method)!)}));
    if (!samples.every(s => s.checksum === samples[0]!.checksum && Number.isFinite(s.checksum))) {
      throw new Error('divergent inference under timing');
    }
    if (k>=6) blocks.push(samples);
  }
  const costs = (method:Method,key:'wallUs'|'cpuUs') => blocks.map(b => b.find(s => s.method===method)![key]);
  const summary = methods.map(method => ({
    method,wallUs:median(costs(method,'wallUs')),cpuUs:median(costs(method,'cpuUs')),
    wallSaving:pairedSavings(costs('compact','wallUs'),costs(method,'wallUs')),
    cpuSaving:pairedSavings(costs('compact','cpuUs'),costs(method,'cpuUs'))}));
  return {summary,blocks};
}

async function benchmark(dir: string, data: Panel) {
  const plant = await native();
  const guarded = new Map<Method,Series[]>(), direct = new Map<Method,Series[]>();
  for (const method of methods) { guarded.set(method,[]); direct.set(method,[]); }
  let calls = 0;
  try {
    for (const seed of data.protocol.panelSeeds) for (const steps of [96,768]) {
      const {model,raw,weights,backup} = models(dir,data,seed,steps);
      for (const body of bodies) {
        const inputs: Observation[] = [];
        const ctx = centreline(body), h = controller(weights,'tied',body,backup);
        for (const start of heldOut) track(plant,body,start,(x,c) => {
          inputs.push(x);
          return h.decide(x,c);
        });
        if (h.counts().fallback || inputs.length !== ticks*heldOut.length) throw new Error('changed timed workload');
        calls += inputs.length;
        for (const method of methods) {
          const actor = loadActor(method,body,model,raw);
          guarded.get(method)!.push({inputs,run:x => actor.decide(x,ctx)});
          direct.get(method)!.push({inputs,run:loadInference(method,model)});
        }
      }
    }
  } finally { plant.free?.(); }
  const decisions = timing(guarded), heads = timing(direct);
  const result = decisions.summary.find(r => r.method==='fused')!.wallSaving;
  return {callsPerBlock:calls,warmup:6,measured:60,decisions,heads,
    clearsTiming:result.estimate>=.10 && result.low>0,promoted:false};
}

if (import.meta.main) {
  const [op,dir,pin] = process.argv.slice(2);
  if (!dir || !pin || (op!=='source' && op!=='walk' && op!=='time')) {
    throw new Error('expected source|walk|time FRAMES_DIR PANEL_BLAKE3');
  }
  const data = openPanel(dir,pin);
  const implementation = ['steering_compact.ts','steering_compact_study.ts']
    .map(f => [f,digest(readFileSync(join(import.meta.dir,f)))]);
  const result = op==='source' ? await source(dir,data) : op==='walk' ? await walkers(dir,data) : await benchmark(dir,data);
  await writeAnalysis({op,protocol:data.protocol,implementation,methods,host:[cpus()[0]?.model,process.arch,release()],
    denseSize,compactSize,withBackup:compactSize+denseSize,...result});
}
