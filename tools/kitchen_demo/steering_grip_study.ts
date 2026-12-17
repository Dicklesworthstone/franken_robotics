/** bun steering_grip_study.ts run FRAMES_DIR PIN NEW_OUT 0..9
 * Run once per index, then use analyze in place of run and omit the index.
 * Each file contains actual native commands and complete 16 s walks. */
import {appendFileSync, createReadStream, mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {openPanel, writeAnalysis} from './steering_frames';
import {crossing, limits, replay, type Grip} from './steering_grip';
import {digest, reload} from './steering_policy';
import {clipLength, interval} from './steering_results';
import {bindings, type Trial} from './steering_walk';

const hash = (v:unknown) => digest(JSON.stringify(v));
const indices = [0,9,10,19,20,29,30,39,40,49];
type Panel = ReturnType<typeof openPanel>;
type Result = ReturnType<typeof replay>;
type Pair = {stock:Result; mapped:Result; always?:Result};

function schedule(dir:string, data:Panel, part:number) {
  if (!Number.isInteger(part) || part<0 || part>=indices.length) throw new Error('bad grip index');
  const seed = data.protocol.panelSeeds[indices[part]!]!;
  const heads = new Map<string,Float64Array>();
  const cases: {trial:Trial; modes:Grip[]}[] = [];
  for (const steps of [96,768]) {
    const load = (arm:'tied'|'raw') => {
      const p = data.points.find(p => p.seed===seed && p.steps===steps && p.arm===arm);
      if (!p) throw new Error('missing grip checkpoint');
      const bytes = readFileSync(join(dir,[seed,arm,steps/clipLength].join('-')+'.safetensors'));
      heads.set(p.model,reload(bytes,p.model));
      return p.model;
    };
    const model = load('tied'), raw = load('raw');
    for (const body of ['g1','optimus'] as const) for (const condition of ['wet','dry','load'] as const) {
      const count = condition==='wet' ? 8 : 1;
      for (let start = 0; start < count; start++) {
        const trial: Trial = {body,start,condition,arm:'tied',seed,steps,model,raw,frame:'support'};
        const modes: Grip[] = body==='g1' ? ['stock','mapped','always'] : ['stock','mapped'];
        const offset = (part+cases.length)%modes.length;
        cases.push({trial,modes:modes.slice(offset).concat(modes.slice(0,offset))});
      }
    }
  }
  return {seed,heads,cases};
}

export function match(rows: Result[]): Pair {
  const stock = rows.find(r => r.mode==='stock'), mapped = rows.find(r => r.mode==='mapped');
  const always = rows.find(r => r.mode==='always');
  if (!stock || !mapped || (stock.trial.body==='g1')!==!!always || rows.length!==(always?3:2) ||
      rows.some(r => r.outcome.calls!==480 || hash(r.trial)!==hash(stock.trial) || r.first!==stock.first)) {
    throw new Error('unmatched grip cases or initial command');
  }
  const control = mapped.trial.body!=='g1' || mapped.trial.condition!=='wet';
  if (stock.boxed || (always && always.boxed!==480) || (control && mapped.boxed) ||
      (!mapped.boxed && mapped.trace!==stock.trace)) throw new Error('changed inactive controller');
  return {stock,mapped,always};
}

function totals(rows: Result[]) {
  const sum = (f:(r:Result)=>number) => rows.reduce((a,b) => a+f(b),0);
  return {runs:rows.length, passes:sum(r => +r.outcome.pass), falls:sum(r => +r.outcome.fallen),
    touched:sum(r => +r.touched), boxed:sum(r => +(r.boxed>0)), released:sum(r => +(r.firstOff!==null)),
    contactPass:sum(r => +(r.touched && r.outcome.pass)), contactFall:sum(r => +(r.touched && r.outcome.fallen)),
    slipRuns:sum(r => +(r.outcome.slip.slips>0)), slips:sum(r => r.outcome.slip.slips),
    slideM:sum(r => r.outcome.slip.slideM), bump:sum(r => +(r.outcome.force>0)),
    qpRuns:sum(r => +(r.outcome.qpFailures>0)), qpFailures:sum(r => r.outcome.qpFailures),
    overloadRuns:sum(r => +(r.outcome.overloaded>0)), jointOverS:sum(r => r.outcome.jointOverS),
    meanProgressM:sum(r => r.outcome.progress)/rows.length};
}

export function compare(pairs: Pair[], seeds: number[]) {
  const primary = pairs.filter(({stock:{trial:t}}) => t.body==='g1' && t.condition==='wet');
  if (!seeds.length || new Set(seeds).size!==seeds.length || primary.length!==16*seeds.length ||
      pairs.length!==40*seeds.length) {
    throw new Error('incomplete wet panel');
  }
  const tags = new Set(pairs.map(({stock:{trial:t}}) => [t.seed,t.steps,t.body,t.condition,t.start].join('/')));
  for (const seed of seeds) for (const n of [96,768]) for (const body of ['g1','optimus']) {
    for (const condition of ['wet','dry','load']) for (let s=0; s<(condition==='wet'?8:1); s++) {
      if (!tags.has([seed,n,body,condition,s].join('/'))) throw new Error('unpaired wet panel');
    }
  }
  const grouped = seeds.map(seed => primary.filter(p => p.stock.trial.seed===seed));
  const rate = (arm:'stock'|'mapped',key:'fallen'|'pass') =>
    grouped.map(g => g.filter(p => p[arm].outcome[key]).length/g.length);
  const fallsAvoided = interval(rate('stock','fallen'),rate('mapped','fallen'));
  const passGain = interval(rate('mapped','pass'),rate('stock','pass'));
  const regressions = primary.filter(({stock:{outcome:a},mapped:{outcome:b}}) =>
    (b.fallen && !a.fallen) || (b.qpFailures>0 && !a.qpFailures) || (b.overloaded>0 && !a.overloaded))
    .map(p => p.stock.trial);
  const rows = pairs.flatMap(p => p.always ? [p.stock,p.mapped,p.always] : [p.stock,p.mapped]);
  const results = [];
  for (const body of ['g1','optimus']) for (const condition of ['dry','wet','load']) {
    for (const mode of ['stock','mapped','always']) {
      const set = rows.filter(r => r.mode===mode && r.trial.body===body && r.trial.condition===condition);
      if (set.length) results.push({body,condition,mode,...totals(set)});
    }
  }
  return {runs:rows.length, results, fallsAvoided, passGain, regressions,
    useful:fallsAvoided.low>0 && passGain.estimate>=0 && !regressions.length, promoted:false};
}

async function* records(file:string) {
  for await (const line of createInterface({input:createReadStream(file),crlfDelay:Infinity})) yield JSON.parse(line);
}

async function study(dir:string, pin:string, out:string, part?:number) {
  const data = openPanel(dir,pin);
  const native = part===undefined ? null : await bindings();
  const hashes = ['steering_grip.ts','steering_grip_study.ts'].map(f => [f,digest(readFileSync(join(import.meta.dir,f)))]);
  const protocol = {parent:data.protocol, limits, indices, hashes};
  const pairs: Pair[] = [], seeds = [], shards = [];
  for (const i of part===undefined ? indices.keys() : [part]) {
    const {seed,heads,cases} = schedule(dir,data,i);
    seeds.push(seed);
    const header = {protocol,part:i,seed,plan:hash(cases)};
    const file = join(out,'grip-'+i+'.jsonl');
    const input = native ? null : records(file);
    if (input) {
      if (hash((await input.next()).value)!==hash(header)) throw new Error('changed grip source or schedule');
    } else {
      mkdirSync(out,{recursive:true});
      writeFileSync(file,JSON.stringify(header)+'\n',{flag:'wx'});
    }
    const ids = [];
    for (const {trial,modes} of cases) {
      const group = [];
      for (const mode of modes) {
        const row = input ? (await input.next()).value : crossing(native!,trial,heads,mode);
        if (!row) throw new Error('missing grip crossing');
        const result = replay(row,trial,heads,mode,data.protocol.wet);
        group.push(result);
        ids.push(result.id);
        if (!input) appendFileSync(file,JSON.stringify(row)+'\n');
      }
      pairs.push(match(group));
    }
    if (input && !(await input.next()).done) throw new Error('unexpected extra grip crossing');
    const shard = {part:i,seed,runs:ids.length,digest:hash(ids)};
    if (native) return shard;
    shards.push(shard);
  }
  return {protocol,shards,digest:hash(shards),...compare(pairs,seeds),pairs};
}

if (import.meta.main) {
  const [op,dir,pin,out,index,...extra] = process.argv.slice(2);
  if (!dir || !pin || !out || extra.length ||
      (op==='run' ? !index || String(Number(index))!==index : op!=='analyze' || index!==undefined)) {
    throw new Error('expected run FRAMES_DIR PIN OUT INDEX or analyze FRAMES_DIR PIN OUT');
  }
  await writeAnalysis(await study(dir,pin,out,index===undefined ? undefined : Number(index)));
}
