/** Cost sensitivity for the raw fallback used by a tied policy.
 * bun steering_backup.ts run FRAMES_DIR PANEL_BLAKE3 SEED_INDEX
 * bun steering_backup.ts analyze FRAMES_DIR PANEL_BLAKE3
 * Reuse the steering_frames controls and primary trials. Only extra
 * checkpoints require physics. This does not change the primary rule. */
import {appendFileSync, createReadStream, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {plans} from './steering_frames';
import {digest, reload} from './steering_policy';
import {clipLength, interval} from './steering_results';
import {bindings, extraStarts, setup, verify, walk, type Trial} from './steering_walk';

type Points = Parameters<typeof plans>[0];
type Observation = ReturnType<typeof verify>;
const levels = ['primary', 'train', 'validate'] as const;
type Charge = typeof levels[number];
const hash = (x: unknown) => digest(JSON.stringify(x));
const rotated = (t: Trial): Trial => ({...t,frame: 'support'});

/** The demonstrations are collected once. Pairs share the raw model.
 * Tying has a second model. Bracket its cost by charging for training,
 * then charging for both training and every source evaluation as well. */
export function pricedPlan(points: Points, index: number) {
  const grid = plans(points,index).filter(p => p.split !== 'extra');
  const cpu = grid.filter(p => p.split === 'cpu');
  const trained = points.filter(p => p.seed === cpu[0]!.trial.seed);
  const raw = (n: number) => trained.find(p => p.arm === 'raw' && p.steps === n)!;
  const tied = trained.filter(p => p.arm === 'tied');
  for (const p of trained) {
    if (p.cost.acquire_us !== raw(p.steps).cost.acquire_us ||
        [p.cost.acquire_us,p.cost.train_us,p.cost.test_us].some(x => !Number.isSafeInteger(x) || x < 0)) {
      throw new Error('inconsistent source costs');
    }
  }
  const cost = (p: Points[number], charge: Charge) => {
    const backup = raw(p.steps).cost;
    return p.cpu_us + (charge === 'primary' ? 0 : backup.train_us) + (charge === 'validate' ? backup.test_us : 0);
  };
  const existing = new Set(grid.map(p => hash(p.trial)));
  const extra = new Map<string,Trial>();
  const cells = cpu.filter(p => p.trial.arm === 'tied').flatMap(({trial,stage,cap}) => {
    const {body,seed,start} = trial;
    const mate = (arm: string) => cpu.find(p => p.stage === stage && p.trial.body === body &&
      p.trial.start === start && p.trial.arm === arm)!.trial;
    return levels.map(charge => {
      const p = tied.findLast(r => cost(r,charge) <= cap);
      const chosen = p ? {...trial, steps: p.steps, model: p.model, raw: raw(p.steps).model} : null;
      if (charge === 'primary' && hash(chosen) !== hash(trial)) throw new Error('unmatched primary');
      if (chosen && !existing.has(hash(chosen))) {
        const pair = [chosen,rotated(chosen)];
        for (const t of index % 2 ? pair.reverse() : pair) extra.set(hash(t),t);
      }
      return {body,seed,start,stage,cap,charge,used: p ? cost(p,charge) : null,chosen,
        augment: mate('augment'), raw: mate('raw')};
    });
  });
  return {cells, extra: [...extra.values()]};
}

async function* records(file: string) {
  const lines = createInterface({input: createReadStream(file), crlfDelay: Infinity});
  for await (const line of lines) yield JSON.parse(line);
}

async function main(dir: string, expected: string, part?: number) {
  const panel = readFileSync(join(dir,'panel.jsonl'));
  if (digest(panel) !== expected) throw new Error('changed training panel');
  const [info,...data] = panel.toString().trim().split('\n').map(line => JSON.parse(line));
  const points: Points = data.filter(p => p.kind === 'point');
  const base = setup({expected});
  for (const path of ['steering_frames.ts','steering_support.ts']) {
    base.hashes.push([path,digest(readFileSync(join(import.meta.dir,path)))]);
  }
  const ids: number[] = info.seeds;
  const protocol = {...base,extraStarts,panelSeeds: ids};
  const file = (i: string|number) => join(dir,'walk-'+i+'.jsonl');
  const [control] = readFileSync(file('controls'),'utf8').split('\n',1);
  if (info.kind !== 'panel' || ids.length !== 50 || new Set(ids).size !== ids.length ||
      info.bun !== Bun.version || hash(info.protocol) !== base.sourceProtocol ||
      info.protocol.hashes.some(([p,h]: string[]) => digest(readFileSync(join(import.meta.dir,p!))) !== h) ||
      hash(JSON.parse(control!).protocol) !== hash(protocol)) throw new Error('incompatible control protocol');
  const b = part === undefined ? null : await bindings();
  const script = digest(readFileSync(import.meta.path));
  const scores = [];
  const digests: string[] = [];
  let added = 0;
  for (const i of part === undefined ? ids.keys() : [part]) {
    const {cells,extra} = pricedPlan(points,i);
    if (ids[i] !== cells[0]!.seed) throw new Error('reordered panel');
    const path = join(dir,'backup-'+i+'.jsonl');
    const header = {source: hash(protocol),script,i,plan: hash({cells,extra})};
    const heads = new Map<string,Float64Array>();
    const load = (t: Trial) => {
      for (const [arm,id] of [['raw',t.raw],[t.arm,t.model]] as const) {
        if (!id) throw new Error('missing model');
        if (!heads.has(id)) heads.set(id,reload(readFileSync(join(dir,
          [t.seed,arm,t.steps/clipLength].join('-')+'.safetensors')),id));
      }
    };
    if (b) {
      writeFileSync(path,JSON.stringify(header)+'\n',{flag: 'wx'});
      for (const t of extra) {
        load(t);
        const row = walk(b,t,heads);
        verify(row,t,heads);
        appendFileSync(path,JSON.stringify(row)+'\n');
        digests.push(row.digest);
      }
      return {part:i, added:extra.length, digest:hash(digests)};
    }
    const wanted = new Map<string,Trial>(), values = new Map<string,Observation>();
    for (const c of cells) {
      const pair = c.chosen ? [c.chosen,rotated(c.chosen)] : [];
      for (const t of [...pair,rotated(c.augment),rotated(c.raw)]) wanted.set(hash(t),t);
    }
    const accept = (row: ReturnType<typeof walk>, t: Trial) => {
      const key = hash(t);
      if (values.has(key)) throw new Error('repeated trial');
      load(t);
      values.set(key,verify(row,t,heads));
    };
    let n = -1;
    for await (const row of records(path)) {
      if (n < 0) {
        if (hash(row) !== hash(header)) throw new Error('changed backup schedule');
      } else {
        if (!extra[n]) throw new Error('extra backup trial');
        accept(row,extra[n]!);
        digests.push(row.digest);
      }
      n++;
    }
    if (n !== extra.length) throw new Error('incomplete backup shard');
    added += n;
    n = -1;
    for await (const row of records(file(i))) {
      if (n < 0) {
        if (row.part !== String(i) || hash(row.protocol) !== hash(protocol)) throw new Error('changed primary');
      } else {
        const trial = wanted.get(hash(row.trial));
        if (trial) accept(row,trial);
      }
      n++;
    }
    if (values.size !== wanted.size) throw new Error('missing primary trial');
    const pass = (t: Trial) => +values.get(hash(t))!.outcome.pass;
    for (const c of cells) {
      scores.push({...c, before:c.chosen ? pass(c.chosen) : 0, after:c.chosen ? pass(rotated(c.chosen)) : 0,
        vsA:pass(rotated(c.augment)), vsN:pass(rotated(c.raw))});
    }
  }
  const results = [];
  for (const body of ['g1','optimus']) for (const stage of [96,768]) for (const charge of levels) {
    const rows = scores.filter(c => c.body === body && c.stage === stage && c.charge === charge);
    const rate = (key: 'before'|'after'|'vsA'|'vsN') => ids.map(s => {
      const group = rows.filter(c => c.seed === s);
      if (group.length !== 4 || new Set(group.map(c => c.start)).size !== 4) throw new Error('incomplete seed');
      return group.reduce((n,c) => n+c[key],0)/group.length;
    });
    const after = rate('after');
    results.push({body,stage,charge,total:rows.length,unaffordable:rows.filter(c => !c.chosen).length,
      passes:rows.reduce((n,c) => n+c.after,0),vsBefore:interval(after,rate('before')),
      vsAugment:interval(after,rate('vsA')),vsRaw:interval(after,rate('vsN'))});
  }
  return {source:expected,script,added,digest:hash(digests),results,scores};
}

if (import.meta.main) {
  const [op,dir,pin,index] = process.argv.slice(2);
  if (!dir || !pin || (op === 'run' ? !index || String(Number(index)) !== index : op !== 'analyze' || index !== undefined)) {
    throw new Error('expected run FRAMES_DIR PANEL_BLAKE3 INDEX or analyze FRAMES_DIR PANEL_BLAKE3');
  }
  console.log(JSON.stringify(await main(dir,pin,index === undefined ? undefined : Number(index))));
}
