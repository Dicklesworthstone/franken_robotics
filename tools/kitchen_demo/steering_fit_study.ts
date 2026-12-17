/** bun steering_fit_study.ts fit NEW_DIR
 * bun steering_fit_study.ts wheels DIR FIT_BLAKE3
 * bun steering_fit_study.ts walk DIR FIT_BLAKE3 FROM TO  (seed indices, [from,to))
 * bun steering_fit_study.ts analyze DIR FIT_BLAKE3
 * Repeat fit and wheels in a fresh process and directory, compare the
 * untimed identities. The optimizer never receives a target-body sample. */
import {appendFileSync,createReadStream,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {compactSize,denseSize,loadActor,loadInference,walkerActor,type Model} from './steering_compact';
import {fitter,methods,weights,type Fit} from './steering_compact_fit';
import {writeAnalysis} from './steering_frames';
import {digest,epochs,freeze,reload,type Action,type Arm,type Body} from './steering_policy';
import {bodies,clipLength,clips,interval,seeds,tests,ticks} from './steering_results';
import {controller,demonstrations,heldOut,native,track} from './steering_study';
import {bindings,setup,verify,walk,type Trial} from './steering_walk';

type Plant = Awaited<ReturnType<typeof native>>;
type Costs = {cpu:number; wall:number};
const hash = (x: unknown) => digest(JSON.stringify(x));
const panel = [11,12,13,14,15].flatMap(block => seeds.map(seed => seed+10000*block));
const repeats = 16, threshold = .70, tolerance = 1e-11;
const axes = ['cpu','wall'] as const;
const guarded = (method: Fit) => method==='compact' || method==='tied';
const arm = (method: Fit): Arm => guarded(method) ? 'tied' : method==='raw' ? 'raw' : 'augment';
const file = (dir:string,seed:number,m:Fit,i:number) => join(dir,[seed,m,clips[i]].join('-')+'.safetensors');
const time = () => {
  const {user,system} = process.cpuUsage();
  return {cpu:user+system,wall:performance.now()*1000};
};
const spent = (start: Costs,n=1) => {
  const end = time();
  return {cpu:(end.cpu-start.cpu)/n,wall:(end.wall-start.wall)/n};
};
const perMethod = <T>(f:(method:Fit)=>T) => Object.fromEntries(methods.map(m => [m,f(m)])) as Record<Fit,T>;
export function rotate(index:number) {
  const n = index%methods.length;
  return methods.slice(n).concat(methods.slice(0,n));
}

function protocol() {
  const files = ['steering_fit_study.ts','steering_compact_fit.ts','steering_compact.ts','steering_policy.ts',
    'steering_results.ts','steering_study.ts','steering_support.ts','../../web/src/kitchen/frankensim_physics.ts',
    '../../web/src/kitchen/badas_edge.ts','../../web/static/kitchen/pkg/frob_kitchen_wasm.js',
    '../../web/static/kitchen/pkg/frob_kitchen_wasm_bg.wasm'];
  const sources = files.map(p => [p,digest(readFileSync(join(import.meta.dir,p)))]);
  return {sources,panel,clips,clipLength,epochs,methods,heldOut,ticks,repeats,threshold,tolerance,
    world:setup({expected:hash(sources)})};
}

function fitSeed(plant:Plant, dir:string, seed:number, index:number, train:Record<Fit,ReturnType<typeof fitter>>) {
  const begin = time(), demos = demonstrations(plant,seed), acquire = spent(begin);
  const data = demos.map(d => d.samples);
  const input = hash({seed,starts:demos.map(d => d.start),data});
  const timings = {} as Record<Fit,Costs>;
  const trained = {} as Record<Fit,Float64Array[]>;
  const order = rotate(index);
  for (const m of order) {
    const fit = train[m], start = time();
    for (let i = 0; i < repeats; i++) trained[m] = fit(seed,data);
    timings[m] = spent(start,repeats);
  }
  return {seed,input,acquire,order,results:perMethod(m => {
    const points = trained[m], start = time();
    const ids = points.map((p,i) => {
      const model = freeze(weights(m,p));
      writeFileSync(file(dir,seed,m,i),model.bytes,{flag:'wx'});
      return model.id;
    });
    return {ids,train:timings[m],save:spent(start)};
  })};
}

type Row = ReturnType<typeof fitSeed>;
type Panel = {protocol:ReturnType<typeof protocol>; rows:Row[]};
const mean = (xs:number[]) => interval(xs,xs.map(()=>0));
export function costReport(rows:Row[]) {
  if (rows.length!==panel.length || rows.some((r,i) => r.seed!==panel[i] || hash(r.order)!==hash(rotate(i)))) {
    throw new Error('unmatched training panel');
  }
  const costs = axes.map(axis => {
    const train = (m:Fit) => rows.map(r => r.results[m].train[axis]);
    const saved = (m:Fit) => rows.map(r => r.results[m].save[axis]);
    const acquired = rows.map(r => r.acquire[axis]);
    // Same robot data acquired once. Charge the backup once, when needed.
    const full = (m:Fit,backup=guarded(m)) => rows.map(r => {
      const price = (a:Fit) => r.results[a].train[axis]+r.results[a].save[axis];
      return r.acquire[axis]+price(m)+(backup && m!=='raw' ? price('raw') : 0);
    });
    if (methods.some(m => [...train(m),...saved(m),...acquired].some(x => !(x>0 && Number.isFinite(x))))) {
      throw new Error('invalid timing');
    }
    return {axis,acquisitionUs:mean(acquired),byMethod:perMethod(m => ({
      fitUs:mean(train(m)),exportUs:mean(saved(m)),fullUs:mean(full(m)),
      trainingRatio:interval(train('compact'),train(m),true),
      fullRatio:interval(full('compact'),full(m),true),
      compactPlusRawOverTraining:interval(train('compact').map((v,i) => v+rows[i]!.results.raw.train[axis]),train(m),true),
      equalBackupRatio:interval(full('compact'),full(m,true),true),
    }))};
  });
  const calls = clips.at(-1)!*clipLength*epochs;
  const work = perMethod(m => {
    const views = arm(m)==='augment' ? 2 : 1;
    return {forward:calls*views,backward:calls*views,updates:epochs*clips.at(-1)!,
      coordinates:m==='compact'?compactSize:denseSize,rawBackup:guarded(m)};
  });
  return {costs,work,trainingThreshold:costs.every(c => c.byMethod.matched.trainingRatio.high<=threshold),
    fullThreshold:costs.every(c => c.byMethod.matched.fullRatio.high<=threshold)};
}

async function fitPanel(dir:string) {
  mkdirSync(dir);
  const plant = await native();
  try {
    const spec = protocol(), train = perMethod(fitter);
    const warm = demonstrations(plant,11).map(d => d.samples);
    for (let i = 0; i < repeats; i++) for (const m of rotate(i)) train[m](11,warm);
    const rows = panel.map((seed,index) => fitSeed(plant,dir,seed,index,train));
    if (hash(spec)!==hash(protocol())) throw new Error('implementation changed during fit');
    const record = JSON.stringify({protocol:spec,rows});
    const models = hash(rows.map(r => [r.seed,r.input,methods.map(m => r.results[m].ids)]));
    writeFileSync(join(dir,'fits.json'),record,{flag:'wx'});
    return {pin:digest(record),models,seeds:rows.length,archives:rows.length*methods.length*clips.length,
      repeats,...costReport(rows),promoted:false};
  } finally { plant.free?.(); }
}

function open(dir:string,pin:string) {
  const data = readFileSync(join(dir,'fits.json'));
  if (digest(data)!==pin) throw new Error('changed training record');
  const p:Panel = JSON.parse(data.toString());
  if (hash(p.protocol)!==hash(protocol()) || p.rows.length!==panel.length ||
    p.rows.some((r,i) => r.seed!==panel[i] || !/^[0-9a-f]{64}$/.test(r.input) ||
      methods.some(m => r.results[m].ids.length!==clips.length))) throw new Error('changed protocol or panel');
  return p.rows;
}

export function readPoint(dir:string,row:Row,index:number) {
  const heads = new Map<string,Float64Array>();
  const models = perMethod(m => {
    const id = row.results[m].ids[index]!, bytes = readFileSync(file(dir,row.seed,m,index));
    heads.set(id,reload(bytes,id));
    return {id,bytes};
  });
  return {heads,models};
}

const distance = (a:Action,b:Action) => Math.max(Math.abs(a[0]-b[0]),Math.abs(a[1]-b[1]),Math.abs(a[2]-b[2]));
type Point = ReturnType<typeof readPoint>;
function drive(plant:Plant,body:Body,m:Fit,{heads,models}:Point,wet=false) {
  const actor = m==='compact' ? loadActor('compact',body,models[m],models.raw) :
    controller(heads.get(models[m].id)!,arm(m),body,heads.get(models.raw.id)!);
  const raw = wet && loadInference('dense',models.raw);
  const start = time();
  const runs = heldOut.map(s => track(plant,body,s,raw ? (x,ctx) => {
    const action = actor.decide(x,ctx);
    if (distance(action,raw(x))!==0) throw new Error('changed wet steering action');
    return action;
  } : actor.decide,wet));
  const cost = spent(start), {calls,fallback} = actor.counts();
  if (calls!==tests*ticks || fallback!==(wet && guarded(m) ? calls : 0)) throw new Error('wrong wheel fallback count');
  return {runs,calls,fallback,cost,passed:runs.filter(r => r.pass).length};
}

// Same observation in all three heads. Keep these extra calls outside
// timed evaluation. A second native rollout must reproduce the timed C run.
function audit(plant:Plant,body:Body,models:Record<Fit,Model>,expected:ReturnType<typeof drive>) {
  const c = loadActor('compact',body,models.compact,models.raw);
  const d = loadInference('dense',models.tied), m = loadInference('dense',models.matched);
  let tied = 0, matched = 0;
  const runs = heldOut.map(start => track(plant,body,start,(x,ctx) => {
    const a = c.decide(x,ctx);
    tied = Math.max(tied,distance(a,d(x)));
    matched = Math.max(matched,distance(a,m(x)));
    return a;
  }));
  if (hash(runs)!==hash(expected.runs) || c.counts().fallback) throw new Error('changed audited wheel route');
  return {tied,matched,visits:c.counts().calls};
}

function wheelCase(plant:Plant,body:Body,point:Point,index:number) {
  const dry = {} as Record<Fit,ReturnType<typeof drive>>;
  for (const m of rotate(index)) dry[m] = drive(plant,body,m,point);
  const errors = audit(plant,body,point.models,dry.compact);
  const wet = (['compact','tied','raw'] as const).map(m => drive(plant,body,m,point,true));
  if (!wet[2]!.runs.some(r => r.split>.01 && r.slip>0) || wet.some(r => hash(r.runs)!==hash(wet[2]!.runs))) {
    throw new Error('missing wet exposure or changed raw action');
  }
  return {body,dry,errors,wet};
}

async function wheels(dir:string,pin:string) {
  const rows = open(dir,pin), plant = await native();
  try {
    const ids:string[] = [], costs = perMethod(()=>[] as Costs[]);
    const cases = rows.flatMap((row,i) => {
      const sums = perMethod(()=>({cpu:0,wall:0}));
      const results = clips.flatMap((n,j) => {
        const point = readPoint(dir,row,j);
        return bodies.map((body,k) => {
          const r = wheelCase(plant,body,point,i+j+k);
          for (const m of methods) for (const axis of axes) sums[m][axis] += r.dry[m].cost[axis];
          return {seed:row.seed,steps:n*clipLength,...r};
        });
      });
      const bytes = JSON.stringify({pin,results});
      writeFileSync(join(dir,'wheels-'+row.seed+'.json'),bytes,{flag:'wx'});
      ids.push(hash(results.map(r => [r.seed,r.body,r.steps,r.errors,methods.map(m=>r.dry[m].runs),r.wet.map(w=>w.runs)])));
      for (const m of methods) costs[m].push(sums[m]);
      return results;
    });
    const curves = bodies.flatMap(body => clips.map(n => {
      const selected = cases.filter(r => r.body===body && r.steps===n*clipLength);
      const passes = perMethod(m => selected.reduce((a,r) => a+r.dry[m].passed,0));
      const changes = perMethod(m => selected.reduce((a,r) =>
        a+r.dry[m].runs.filter((v,i) => v.pass!==r.dry.compact.runs[i]!.pass).length,0));
      return {body,steps:n*clipLength,count:selected.length*tests,passes,changes};
    }));
    const maxTied = Math.max(...cases.map(r => r.errors.tied));
    const maxMatched = Math.max(...cases.map(r => r.errors.matched));
    const visits = cases.reduce((a,r) => a+r.errors.visits,0);
    const equivalent = Math.max(maxTied,maxMatched)<=tolerance && curves.every(r => !r.changes.tied && !r.changes.matched);
    const evaluation = axes.map(axis => ({axis,perSeedUs:perMethod(m => mean(costs[m].map(c=>c[axis]))),
      compactOverMatched:interval(costs.compact.map(c=>c[axis]),costs.matched.map(c=>c[axis]),true)}));
    return {pin,trajectories:hash(ids),curves,dry:cases.length*tests*methods.length,wet:cases.length*tests*3,
      visits,maxTied,maxMatched,evaluation,equivalent,...costReport(rows),promoted:false};
  } finally { plant.free?.(); }
}

type Summary = ReturnType<typeof verify>;
type Pair = {trial:Trial; results:Record<Fit,Summary>};
const walkers = ['g1','optimus'] as const, checkpoints = [96,768], conditions = ['dry','wet','load'] as const;
const faults = (o:Summary['outcome']) => [Number(o.fallen),o.qpFailures,o.slip.slips,o.jointOverS,Number(o.force>0)];

function scores(pairs:Pair[]) {
  return walkers.flatMap(body => checkpoints.flatMap(steps => conditions.map(condition => {
    const selected = pairs.filter(p => p.trial.body===body && p.trial.steps===steps && p.trial.condition===condition);
    const n = condition==='dry'?4:1;
    const passes = perMethod(m => panel.map(seed => {
      const runs = selected.filter(p => p.trial.seed===seed);
      if (runs.length!==n || runs.some((r,i)=>r.trial.start!==i)) throw new Error('unmatched walks');
      return runs.filter(r => r.results[m].outcome.pass).length/n;
    }));
    return {body,steps,condition,runs:selected.length,results:perMethod(m => {
      const sum = (f:(o:Summary['outcome'])=>number) => selected.reduce((a,p) => a+f(p.results[m].outcome),0);
      const changes = selected.flatMap(({trial,results}) => {
        const a = results[m].outcome, c = results.compact.outcome;
        const before = faults(a), after = faults(c);
        return a.pass===c.pass && before.every((v,i) => v===after[i]) ? [] :
          [{seed:trial.seed,start:trial.start,pass:[a.pass,c.pass],before,after}];
      });
      return {passes:sum(o=>+o.pass),compactGain:interval(passes.compact,passes[m]),falls:sum(o=>+o.fallen),
        overloaded:sum(o=>+(o.overloaded>0)),jointOverS:sum(o=>o.jointOverS),qpFailures:sum(o=>o.qpFailures),
        slips:sum(o=>o.slip.slips),slideM:sum(o=>o.slip.slideM),contact:sum(o=>+(o.force>0)),workJ:sum(o=>o.workJ),
        peakRatio:Math.max(...selected.map(p => p.results[m].outcome.peakRatio)),calls:sum(o=>o.calls),
        fallback:sum(o=>o.fallback),changedVsCompact:changes};
    })};
  })));
}

/** Execute or independently read back each ordered walk through verify().
 * Preserve the actual sensor, sole/payload, command and motor trace. */
async function walkersStudy(dir:string,pin:string,range?:[number,number]) {
  const rows = open(dir,pin);
  const [from,to] = range ?? [0,panel.length];
  if (!Number.isInteger(from) || !Number.isInteger(to) || from<0 || to>panel.length || from>=to) {
    throw new Error('invalid seed range');
  }
  const b = range ? await bindings() : null;
  const pairs:Pair[] = [], ids = [];
  for (let i = from; i < to; i++) {
    const row = rows[i]!, seed = row.seed;
    const path = join(dir,'walk-'+seed+'.jsonl');
    if (b) writeFileSync(path,'',{flag:'wx'});
    const input = b ? null : createInterface({input:createReadStream(path)})[Symbol.asyncIterator]();
    const runIds = [];
    let position = i;
    for (const steps of checkpoints) {
      const {models,heads} = readPoint(dir,row,clips.indexOf(steps/clipLength));
      for (const body of walkers) for (const condition of conditions) {
        for (let start = 0; start < (condition==='dry'?4:1); start++) {
          const results = {} as Record<Fit,Summary>;
          const traces = {} as Record<Fit,string>;
          for (const method of rotate(position++)) {
            const trial:Trial = {seed,body,start,steps,condition,arm:arm(method),
              model:models[method].id,raw:models.raw.id,frame:'support'};
            const record = input ? (await input.next()).value : null;
            if (input && !record) throw new Error('missing walking trial');
            const entry = input ? JSON.parse(record!) : {pin,method,run:walk(b!,trial,heads,480,
              method==='compact' ? walkerActor('compact',models.compact,models.raw) : controller)};
            if (entry.pin!==pin || entry.method!==method) throw new Error('mismatched walking checkpoint');
            results[method] = verify(entry.run,trial,heads);
            if (condition==='wet') traces[method] = hash(entry.run.trace);
            runIds.push(results[method].digest);
            if (b) appendFileSync(path,JSON.stringify(entry)+'\n');
          }
          if (condition==='wet' && (traces.compact!==traces.raw || traces.tied!==traces.raw)) {
            throw new Error('changed raw walk on wet approach');
          }
          pairs.push({trial:results.compact.trial,results});
        }
      }
    }
    if (input && !(await input.next()).done) throw new Error('extra walking trial');
    const shard = {seed,runs:runIds.length,digest:hash(runIds)};
    ids.push(shard);
    if (b) console.log(JSON.stringify(shard));
  }
  const summary = {pin,ids,walks:pairs.length*methods.length,promoted:false};
  return b ? summary : {...summary,curves:scores(pairs),faults:['fall','qpFailures','slips','jointOverS','contact']};
}

if (import.meta.main) {
  const [op,dir,pin,from,to,...extra] = process.argv.slice(2);
  if (!dir || extra.length || (op==='fit' ? pin!==undefined : !pin) ||
    (op==='walk' ? !from || !to : from!==undefined)) throw new Error('invalid steering fit command');
  if (op==='fit') await writeAnalysis(await fitPanel(dir));
  else if (op==='wheels') await writeAnalysis(await wheels(dir,pin!));
  else if (op==='walk') await writeAnalysis(await walkersStudy(dir,pin!,[Number(from),Number(to)]));
  else if (op==='analyze') await writeAnalysis(await walkersStudy(dir,pin!));
  else throw new Error('expected fit, wheels, walk or analyze');
}
