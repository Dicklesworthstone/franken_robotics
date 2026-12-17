/** bun tools/kitchen_demo/steering_orbit_study.ts fit NEW_DIR
 *   wheels DIR PIN FROM TO       seed indices, half open, 0..60
 *   walk DIR PIN FROM TO STEPS   12, 96 or 768, independent shards
 *   cold DIR PIN                 repeat first/tail in a fresh process
 *   bun tools/kitchen_demo/steering_orbit_results.ts DIR PIN
 * Use separate invocations for training, evaluation and cold replay. */
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {actor, fits, learner, methods, penalty, source, type Fit, type Method} from './steering_orbit';
import {centreline, digest, forward, freeze, reload, type Body, type Observation, type Sample} from './steering_policy';
import {bodies, clips, clipLength, seeds, ticks} from './steering_results';
import {controller, demonstrations, drive, heldOut, native, teacher, track} from './steering_study';
import {bindings, setup, verify, walk, type Trial} from './steering_walk';

export const panel = [0,21,22,23,24,25].flatMap(k => seeds.map(s => s+10000*k));
export const stages = [12,96,768];
export const walkers = ['g1','optimus'] as const;
export const repeats = 16, tolerance = 1e-10;
const saved: Fit[] = [...fits,'L','F'];
const hash = (x: unknown) => digest(JSON.stringify(x));
const save = (file: string, value: unknown) => writeFileSync(file,JSON.stringify(value),{flag:'wx'});
const path = (dir: string, seed: number, m: Fit, steps: number) => join(dir,[seed,m,steps].join('-')+'.safetensors');
const world = setup({expected:''});
function protocol() {
  const files = ['steering_orbit_study.ts','steering_orbit.ts','steering_policy.ts','steering_results.ts',
    'steering_study.ts','steering_support.ts','../../web/src/kitchen/frankensim_physics.ts',
    '../../web/src/kitchen/badas_edge.ts','../../web/static/kitchen/pkg/frob_kitchen_wasm.js',
    '../../web/static/kitchen/pkg/frob_kitchen_wasm_bg.wasm'];
  return {panel,stages,clips,clipLength,ticks,heldOut,methods,fits,penalty,repeats,tolerance,world,
    files:files.map(f => [f,digest(readFileSync(join(import.meta.dir,f)))])};
}

function time() {
  const {user,system} = process.cpuUsage();
  return {cpuUs:user+system,wallUs:performance.now()*1000};
}
function spent(t: ReturnType<typeof time>, n=1) {
  const end = time();
  return {cpuUs:(end.cpuUs-t.cpuUs)/n,wallUs:(end.wallUs-t.wallUs)/n};
}
type Plant = Awaited<ReturnType<typeof native>>;

function train(seed: number, m: Fit, data: Sample[][]) {
  const f = learner(seed,m);
  if (m === 'F') {
    const model = f.snapshot();
    return clips.map(() => ({model,calls:0}));
  }
  const points = [];
  for (const [i,clip] of data.entries()) {
    f.update(clip);
    if (clips.includes(i+1)) points.push({model:f.snapshot(),calls:f.calls()});
  }
  return points;
}

function fitSeed(plant: Plant, dir: string, seed: number, cold=false) {
  const begin = time(), demos = demonstrations(plant,seed), acquire = spent(begin);
  const data = demos.map(d => d.samples);
  const offset = panel.indexOf(seed)%fits.length;
  const order: Fit[] = [...fits.slice(offset),...fits.slice(0,offset),'L','F'];
  const arms = order.map(m => {
    const warm = train(seed,m,data);
    const start = time();
    let points = warm;
    for (let i=0; i<repeats; i++) points = train(seed,m,data);
    const fit = spent(start,repeats);
    const output = points.map(({model,calls},i) => {
      const steps = clips[i]!*clipLength;
      if (!warm[i]!.model.every((x,k) => model[k] === x)) throw new Error('nonrepeatable fit');
      const write = time(), {id,bytes} = freeze(model);
      const file = path(dir,seed,m,steps);
      if (!cold) writeFileSync(file,bytes,{flag:'wx'});
      const exportTime = spent(write);
      reload(readFileSync(file),id);
      return {id,calls,steps,exportTime};
    });
    return {m,fit,output};
  });
  return {seed,acquire,training:hash(demos.map(({start,samples}) => ({start,samples}))),arms};
}
type Training = ReturnType<typeof fitSeed>;
type Manifest = {protocol:ReturnType<typeof protocol>; rows:Training[]};

async function fit(dir: string) {
  const plant = await native();
  try {
    mkdirSync(dir);
    const fixed = protocol();
    const rows = panel.map(seed => fitSeed(plant,dir,seed));
    const data = {protocol:fixed,rows};
    save(join(dir,'panel.json'),data);
    console.log(JSON.stringify({pin:hash(data),seeds:rows.length,models:rows.length*clips.length*saved.length}));
  } finally {
    plant.free?.();
  }
}

export function manifest(dir: string, pin: string) {
  const bytes = readFileSync(join(dir,'panel.json'));
  if (digest(bytes) !== pin) throw new Error('wrong panel pin');
  const data: Manifest = JSON.parse(bytes.toString());
  if (hash(data.protocol) !== hash(protocol()) || hash(data.rows.map(r => r.seed)) !== hash(panel)) {
    throw new Error('changed source, split, or simulator');
  }
  return data.rows;
}

function open(dir: string, row: Training, steps: number) {
  const heads = new Map<string,Float64Array>();
  const ids = new Map<Fit,string>();
  for (const m of saved) {
    const point = row.arms.find(a => a.m === m)?.output.find(p => p.steps === steps);
    if (!point) throw new Error('missing checkpoint');
    ids.set(m,point.id);
    heads.set(point.id,reload(readFileSync(path(dir,row.seed,m,steps)),point.id));
  }
  const id = (m: Method) => ids.get(source(m))!;
  const w = (m: Method) => heads.get(id(m))!;
  function discrepancy(x: Observation) {
    const a = forward(w('B'),x), b = forward(w('E'),x);
    return Math.max(...a.map((v,i) => Math.abs(v-b[i]!)));
  }
  return {id,w,heads,discrepancy};
}

// Collect from the teacher only, before drive() clamps. A single immutable
// set of observations per chassis is shared by every prefix and seed.
function holdout(plant: Plant, body: Body) {
  const samples: Sample[] = [];
  const begin = time();
  for (const start of heldOut) track(plant,body,start,(input,ctx) => {
    if (ctx.contact !== 'free' || ctx.terrain !== 'dry') throw new Error('contaminated teacher orbit');
    const label = teacher(input);
    samples.push({input,label});
    return label;
  });
  if (samples.length !== heldOut.length*ticks) throw new Error('incomplete teacher traces');
  return {body,samples,id:hash(samples),acquire:spent(begin)};
}

function wheels(plant: Plant, dir: string, row: Training, targets: ReturnType<typeof holdout>[]) {
  return clips.flatMap(n => {
    const steps = n*clipLength, {w,id,discrepancy} = open(dir,row,steps);
    return targets.flatMap(({body,samples,id:teacherId}) => {
      let maximum = 0;
      for (const s of samples) maximum = Math.max(maximum,discrepancy(s.input));
      return methods.map(m => {
        const policy = controller(w(m),actor(m),body,w('R'));
        const commands = new Float64Array(ticks*heldOut.length*2);
        const observed: Observation[] = [];
        let cursor = 0;
        const begin = time();
        const runs = heldOut.map(start => track(plant,body,start,(x,ctx) => {
          observed.push(x);
          const a = policy.decide(x,ctx), {vx,omega} = drive(body,a);
          commands[cursor++] = vx;
          commands[cursor++] = omega;
          return a;
        }));
        const evaluation = spent(begin), counts = policy.counts();
        let onPolicy = maximum;
        for (const x of observed) onPolicy = Math.max(onPolicy,discrepancy(x));
        const fidelity = time(), estimate = controller(w(m),actor(m),body,w('R'));
        const mse = [0,0,0];
        const ctx = centreline(body);
        for (const {input,label} of samples) {
          const a = estimate.decide(input,ctx);
          for (let i=0; i<3; i++) mse[i]! += (a[i]!-label[i]!)**2/samples.length;
        }
        return {seed:row.seed,steps,body,m,model:id(m),raw:id('R'),runs,counts,evaluation,
          commands:digest(new Uint8Array(commands.buffer)),maximum:onPolicy,teacherId,mse,
          mean:mse.reduce((a,b) => a+b)/3,fidelity:spent(fidelity),teacherCalls:estimate.counts()};
      });
    });
  });
}
export type Wheel = ReturnType<typeof wheels>[number];

export function schedule(steps: number) {
  if (!stages.includes(steps)) throw new Error('invalid walker prefix');
  return walkers.flatMap(body => {
    const dry = world.starts.flatMap((_,start) => methods.map(m => ({body,start,m,condition:'dry' as const})));
    const faults = (['wet','load'] as const).flatMap(condition => (['B','R'] as const)
      .map(m => ({body,start:0,m,condition})));
    return [...dry,...(steps === 96 ? [] : faults)];
  });
}
function articulated(b: Awaited<ReturnType<typeof bindings>>, dir: string, row: Training, steps: number) {
  const {heads,id,discrepancy} = open(dir,row,steps);
  return schedule(steps).map(({m,body,condition,start}) => {
    const trial: Trial = {seed:row.seed,steps,body,condition,start,arm:actor(m),model:id(m),raw:id('R'),frame:'support'};
    const begin = time(), run = walk(b,trial,heads), evaluation = spent(begin);
    const result = verify(run,trial,heads);
    const maximum = Math.max(...run.trace.map(t => discrepancy(t.input)));
    const bypass = run.trace.filter(t => t.issued?.why !== null).length;
    return {m,...result,evaluation,maximum,bypass,commands:run.trace.length};
  });
}
export type Leg = ReturnType<typeof articulated>[number];

function identity(x: unknown) {
  return digest(JSON.stringify(x,(key,v) =>
    ['acquire','fit','exportTime','evaluation','fidelity','cpuUs'].includes(key) ? undefined : v));
}
export function shard(dir: string, pin: string, seed: number, lane: string) {
  const bytes = readFileSync(join(dir,seed+'-'+lane+'.json'));
  const data = JSON.parse(bytes.toString());
  if (data.pin !== pin || data.seed !== seed || data.lane !== lane || data.digest !== hash(data.rows)) {
    throw new Error('changed or substituted evaluation');
  }
  return data.rows;
}
function record(dir: string, pin: string, seed: number, lane: string, rows: Wheel[]|Leg[], cold: boolean) {
  const file = join(dir,seed+'-'+lane+'.json');
  if (cold) {
    if (identity(rows) !== identity(shard(dir,pin,seed,lane))) throw new Error('cold replay differs '+file);
  } else save(file,{pin,seed,lane,rows,digest:hash(rows)});
  console.log(JSON.stringify({seed,lane,cold,rows:rows.length,identity:identity(rows)}));
}

async function evaluate(dir: string, pin: string, mode: string, from: number, to: number, steps: number) {
  const all = manifest(dir,pin), cold = mode === 'cold';
  if (!cold && (!Number.isInteger(from) || !Number.isInteger(to) || from<0 || to<=from || to>all.length)) {
    throw new Error('bad seed range');
  }
  const rows = cold ? [all[0]!,all.at(-1)!] : all.slice(from,to);
  if (mode === 'wheels' || cold) {
    const plant = await native();
    try {
      const targets = bodies.map(body => holdout(plant,body));
      console.log(JSON.stringify(targets.map(({body,id,acquire}) => ({body,id,acquire,episodes:heldOut.length}))));
      for (const row of rows) {
        if (cold && identity(fitSeed(plant,dir,row.seed,true)) !== identity(row)) throw new Error('cold training differs');
        record(dir,pin,row.seed,'wheels',wheels(plant,dir,row,targets),cold);
      }
    } finally {
      plant.free?.();
    }
  }
  if (mode === 'walk' || cold) {
    const b = await bindings();
    for (const stage of cold ? stages : [steps]) for (const row of rows) {
      record(dir,pin,row.seed,String(stage),articulated(b,dir,row,stage),cold);
    }
  }
  if (cold) console.log('First and last seed reproduced including support, commands, and physical outcomes');
}

if (import.meta.main) {
  const [mode,dir,pin,from,to,steps] = process.argv.slice(2);
  if (mode === 'fit' && dir) await fit(dir);
  else if (dir && pin && mode && ['wheels','walk','cold'].includes(mode)) {
    await evaluate(dir,pin,mode,Number(from),Number(to),Number(steps));
  } else throw new Error('expected fit, wheels, walk or cold and archive location');
}
