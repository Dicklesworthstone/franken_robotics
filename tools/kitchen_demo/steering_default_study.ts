/** Bun commands (each mode in a separate process):
 *   fit NEW_DIR
 *   wheels DIR PANEL_PIN
 *   walk DIR PANEL_PIN FROM TO   (half-open seed indices)
 *   cold-wheels DIR PANEL_PIN    (first and last seeds)
 *   cold DIR PANEL_PIN           (wheels and walkers, first and last seeds)
 *   compare DIR PANEL_PIN WHEELS_PIN
 * Prefix each command with --first to reproduce the cohort that exposed
 * the fixed-gain losses. The default confirmation cohort is disjoint.
 */
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {loadCheckpoint, steeringPolicy, type Checkpoint} from './steering_default';
import {breaker, digest, forward, freeze, initial, learn, project, reload, withSteeringBias,
  type Action, type Body, type Observation} from './steering_policy';
import {bodies, clipLength, interval, seeds, ticks} from './steering_results';
import {demonstrations, drive, heldOut, native, teacher, track} from './steering_study';
import {bindings, extraStarts, setup, verify, walk, type Trial} from './steering_walk';

const first = import.meta.main && process.argv[2] === '--first';
const offsets = first ? [310000,320000,330000,340000,350000] : [410000,420000,430000,440000,450000];
const cohort = offsets.flatMap(offset => seeds.map(s => s+offset));
const stages = [96,768];
const edges = [cohort[0]!,cohort.at(-1)!];
const hash = (v: unknown) => digest(JSON.stringify(v));
const read = (file: string) => readFileSync(file);
const save = (file: string, data: unknown) => writeFileSync(file,JSON.stringify(data),{flag:'wx'});
const world = setup({expected:''});
const protocol = () => ({
  cohort, stages, heldOut, extraStarts, world,
  files: ['steering_default.ts','steering_policy.ts','steering_study.ts','steering_support.ts','steering_results.ts',
    '../../web/src/kitchen/frankensim_physics.ts','../../web/src/kitchen/badas_edge.ts',
    '../../web/static/kitchen/pkg/frob_kitchen_wasm.js','../../web/static/kitchen/pkg/frob_kitchen_wasm_bg.wasm']
    .map(f => [f,digest(read(join(import.meta.dir,f)))]),
});

/** Same native demonstrations and SGD prefixes as steering_study. Neither
 * evaluation starts nor walker readbacks are inputs to the two fits. */
async function fit(dir: string) {
  const fixed = protocol(), plant = await native(), points = [];
  try {
    mkdirSync(dir);
    for (const seed of cohort) {
      const clips = demonstrations(plant,seed);
      const raw = initial(seed), augment = raw.slice();
      for (const [i,clip] of clips.entries()) {
        learn(raw,clip.samples,'raw');
        learn(augment,clip.samples,'augment');
        const steps = (i+1)*clipLength;
        if (!stages.includes(steps)) continue;
        const store = (arm: string, w: Float64Array) => {
          const {bytes,id} = freeze(w);
          const path = join(dir,[seed,arm,i+1].join('-')+'.safetensors');
          writeFileSync(path,bytes,{flag:'wx'});
          reload(read(path),id);
          return id;
        };
        points.push({seed,steps,augment:store('augment',augment),raw:store('raw',raw)});
      }
    }
    if (points.length !== cohort.length*stages.length) throw new Error('incomplete training');
    const data = {protocol:fixed,points};
    save(join(dir,'panel.json'),data);
    console.log(JSON.stringify({pin:hash(data),points:points.length,policy:fixed.files[0]}));
  } finally {
    plant.free?.();
  }
}

type Walking = ReturnType<typeof verify>;
export function walkers(b: Awaited<ReturnType<typeof bindings>>, cp: Checkpoint) {
  const {seed,steps,augment,raw} = cp, {primary,backup} = cp.weights();
  const heads = new Map([[augment,primary],[raw,backup]]);
  const results: Omit<Walking,'cpuUs'>[] = [];
  for (const body of ['g1','optimus'] as const) {
    const run = (start: number, condition: Trial['condition'], arm: 'augment'|'paired') => {
      const trial: Trial = {seed,steps,body,arm,model:augment,raw,frame:'support',start,condition};
      const row = arm === 'augment' ? walk(b,trial,heads) :
        walk(b,trial,heads,world.horizon,() => steeringPolicy(body,cp));
      // Independent replay checks both actions and the support-frame twist on every tick.
      const {outcome,digest} = verify(row,trial,heads);
      results.push({trial,outcome,digest});
    };
    for (let start = 0; start < world.starts.length; start++) {
      run(start,'dry','augment');
      run(start,'dry','paired');
    }
    if (edges.includes(seed)) {
      run(0,'wet','paired');
      run(0,'load','paired');
    }
  }
  return results;
}

async function runWalkers(dir: string, pin: string, ids: number[], cold: boolean) {
  const b = await bindings();
  for (const seed of ids) {
    const rows = stages.flatMap(n => walkers(b,loadCheckpoint(dir,pin,seed,n)));
    const path = join(dir,'walk-'+seed+'.json'), data = {pin,rows};
    if (cold) {
      if (digest(read(path)) !== hash(data)) throw new Error('cold walker mismatch');
    } else save(path,data);
    console.log(JSON.stringify({seed,cold,runs:rows.length,digest:hash(data)}));
  }
}

const methods = ['augment','center30','measured','reflect','fixed','corrected'] as const;
type Method = typeof methods[number];
const launches = [...world.starts,...extraStarts].map(([y,yaw]): [number,number,number] => [y,yaw,0]);
const splits = {'held-out':heldOut, launch:launches};
type Split = keyof typeof splits;
type Plant = Awaited<ReturnType<typeof native>>;

/** Independent command check on the sample that actually goes to the plant.
 * Reconstruct the limited speed, not the internal throttle/brake encoding. */
function reference(head: (x: Observation) => Action, x: Observation, gain: number): Action {
  const a = head(x), b = head([-x[0],x[1]]);
  const pedal = (i: 1|2) => Math.max(0,Math.min(1,(a[i]+b[i])/2));
  const target = pedal(1)-pedal(2);
  const v = target <= 0 ? 0 : Math.max(0,Math.min(1,Math.max(x[1]-.1,Math.min(x[1]+.1,target))));
  return [gain*(a[0]-b[0])/2,v,0];
}

function evaluate(plant: Plant, cp: Checkpoint, body: Body, split: Split, method: Method) {
  const {primary,backup} = cp.weights();
  const w = method === 'center30' ? withSteeringBias(primary,-forward(primary,[0,.30])[0]) : primary;
  const direct = (x: Observation) => forward(primary,x);
  const gain = Math.min(3,teacher([.01,.82])[0]*2/(direct([.01,.82])[0]-direct([-.01,.82])[0]));
  return splits[split].map((initial,start) => {
    const actor = method === 'corrected' ? steeringPolicy(body,cp) : null;
    const trace: number[][] = [];
    let calls = 0, fallback = 0;
    const head = (x: Observation) => { calls++; return forward(w,x); };
    const result = track(plant,body,initial,(x,ctx) => {
      let action: Action;
      if (actor) {
        action = actor.decide(x,ctx);
        if (breaker(ctx,body)) {
          fallback++;
          const raw = forward(backup,x);
          if (action.some((v,i) => v !== raw[i])) throw new Error('wrong wheel backup');
        } else {
          const expected = drive(body,reference(direct,x,gain)), actual = drive(body,action);
          if (Math.max(Math.abs(actual.vx-expected.vx),Math.abs(actual.omega-expected.omega)) > 1e-14) {
            throw new Error('wrong wheel command');
          }
        }
      } else if (method === 'reflect') action = project(head,x);
      else if (method === 'fixed') action = reference(head,x,1.5);
      else {
        action = head(x);
        if (method === 'measured') action[0] -= head([0,x[1]])[0];
      }
      const command = drive(body,action);
      trace.push([...x,...action,command.vx,command.omega]);
      return action;
    });
    if (actor) {
      const count = actor.counts();
      if (count.fallback !== fallback) throw new Error('wrong backup count');
      calls = count.calls;
    }
    const single = method === 'augment' || method === 'center30';
    if (calls !== (single ? ticks : 2*ticks-fallback) || trace.length !== ticks) throw new Error('wrong head calls');
    return {seed:cp.seed,steps:cp.steps,body,course:split,method,start,...result,calls,fallback,
      calibration:actor?.calibrationCalls ?? 0,digest:hash(trace)};
  });
}
type Row = ReturnType<typeof evaluate>[number];

async function wheels(dir: string, pin: string, cold: boolean) {
  const plant = await native();
  try {
    const ids = cold ? edges : cohort;
    const rows = ids.flatMap(seed => stages.flatMap(n => {
      const cp = loadCheckpoint(dir,pin,seed,n);
      return bodies.flatMap(body => (['held-out','launch'] as const).flatMap(split =>
        methods.flatMap(method => evaluate(plant,cp,body,split,method))));
    }));
    const file = join(dir,'wheel-courses.json');
    if (cold) {
      const data = JSON.parse(read(file).toString());
      if (data.pin !== pin || hash(data.rows.filter((r: Row) => edges.includes(r.seed))) !== hash(rows)) {
        throw new Error('cold wheel mismatch');
      }
    } else save(file,{pin,rows});
    console.log(JSON.stringify({cold,wheels:rows.length,digest:hash({pin,rows})}));
  } finally {
    plant.free?.();
  }
}

export function comparison(rows: Row[], body: Body, steps: number, split: Split) {
  const n = splits[split].length;
  const group = rows.filter(r => r.body === body && r.steps === steps && r.course === split);
  const select = (method: Method) => {
    const selected = group.filter(r => r.method === method);
    if (selected.length !== cohort.length*n || selected.some((r,i) => r.seed !== cohort[Math.floor(i/n)] ||
        r.start !== i%n || typeof r.pass !== 'boolean' || r.slip < 0 || r.force < 0 ||
        !Number.isSafeInteger(r.fallback) || r.fallback < 0 || r.fallback > ticks ||
        r.calibration !== (method === 'corrected' ? 2 : 0) ||
        r.calls !== ((method === 'augment' || method === 'center30' ? ticks : 2*ticks)-r.fallback) ||
        ![r.error,r.progress,r.heading,r.peak,r.slip,r.force].every(Number.isFinite))) {
      throw new Error('incomplete or mispaired wheel data');
    }
    return selected;
  };
  const baseline = select('augment');
  const series = (data: Row[], f: (r: Row) => number) => cohort.map((_,i) =>
    data.slice(i*n,i*n+n).reduce((s,r) => s+f(r),0)/n);
  const arms = methods.map(method => {
    const data = select(method);
    const sum = (f: (r: Row) => number) => data.reduce((s,r) => s+f(r),0);
    const changes = (f: (r: Row, base: Row) => boolean) =>
      data.flatMap((r,i) => f(r,baseline[i]!) ? [[r.seed,r.start]] : []);
    const delta = (f: (r: Row) => number) => interval(series(data,f),series(baseline,f));
    return {method,runs:data.length,passes:sum(r => +r.pass),calls:sum(r => r.calls),calibration:sum(r => r.calibration),
      fallback:sum(r => r.fallback),
      maeM:sum(r => Math.abs(r.error))/data.length, progressM:sum(r => r.progress)/data.length,
      peakSlip:Math.max(...data.map(r => r.slip)), slipping:sum(r => +(r.slip>0)),
      contacts:changes(r => r.force>0), higherSlip:changes((r,b) => r.slip>b.slip),
      lost:changes((r,b) => b.pass && !r.pass), recovered:changes((r,b) => !b.pass && r.pass),
      gain:delta(r => +r.pass), deltaMaeM:delta(r => Math.abs(r.error)), deltaProgressM:delta(r => r.progress)};
  });
  const a = arms.find(t => t.method === 'corrected')!;
  return {body,steps,split,arms,clean:!a.lost.length && !a.higherSlip.length && !a.contacts.length && !a.fallback &&
    (steps !== 96 || a.gain.low > 0)};
}

function compare(dir: string, pin: string, expected: string) {
  const bytes = read(join(dir,'wheel-courses.json'));
  if (digest(bytes) !== expected) throw new Error('changed wheel results');
  const data = JSON.parse(bytes.toString());
  if (data.pin !== pin || data.rows.length !== cohort.length*stages.length*bodies.length*methods.length*
      (heldOut.length+launches.length)) throw new Error('wrong panel or wheel count');
  const groups = stages.flatMap(n => bodies.flatMap(body => (['held-out','launch'] as const)
    .map(split => comparison(data.rows,body,n,split))));
  // All paired changes, including controls and recovered passes, stay in the output.
  return {pin,wheels:expected,groups,clearsWheelGuard:groups.every(g => g.clean)};
}

if (import.meta.main) {
  const [op,dir,pin,from,to,...rest] = process.argv.slice(first ? 3 : 2);
  if (!dir || rest.length) throw new Error('invalid steering study arguments');
  if (op === 'fit' && !pin) await fit(dir);
  else {
    const bytes = read(join(dir,'panel.json'));
    if (!pin || digest(bytes) !== pin || hash(JSON.parse(bytes.toString()).protocol) !== hash(protocol())) {
      throw new Error('wrong panel or implementation');
    }
    if (op === 'walk' && from && to && Number.isInteger(+from) && Number.isInteger(+to) &&
        +from >= 0 && +to <= cohort.length && +from < +to) await runWalkers(dir,pin,cohort.slice(+from,+to),false);
    else if (op === 'wheels' && !from) await wheels(dir,pin,false);
    else if (op === 'compare' && from && !to) {
      const {writeAnalysis} = await import('./steering_frames');
      await writeAnalysis(compare(dir,pin,from));
    }
    else if (op === 'cold-wheels' && !from) await wheels(dir,pin,true);
    else if (op === 'cold' && !from) {
      await wheels(dir,pin,true);
      await runWalkers(dir,pin,edges,true);
    }
    else throw new Error('invalid operation or shard');
  }
}
