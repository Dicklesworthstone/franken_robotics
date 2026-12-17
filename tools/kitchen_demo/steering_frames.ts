/** Replication of steering_walk with and without support-frame transport.
 * bun steering_frames.ts fit NEW_DIR STEERING_STUDY_DIR RUNS_BLAKE3
 * bun steering_frames.ts run DIR PANEL_BLAKE3 controls|0..49
 * bun steering_frames.ts analyze DIR PANEL_BLAKE3
 * Use analyze-v1 for shards produced by b8cd581b.
 * Each shard writes exclusive files. No robot data enters the fit. */
import {appendFileSync, createReadStream, mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {digest, reload, type Arm} from './steering_policy';
import {arms, atBudget, clipLength, clips, interval, seeds, summarize, type Point} from './steering_results';
import {native, train} from './steering_study';
import {bindings, extraStarts, schedule, setup, source, verify, walk, type Trial} from './steering_walk';

const hash = (v: unknown) => digest(JSON.stringify(v));
const offsets = [60000, 70000, 80000, 90000, 100000];
const panelSeeds = offsets.flatMap(offset => seeds.map(seed => seed + offset));
const panel = (dir: string) => join(dir, 'panel.jsonl');
type Costed = Point & {kind: 'point'; cost: {acquire_us: number; train_us: number; test_us: number;
  mirrored_examples: number; forward: number; backward: number; test_forward: number}};

async function fit(dir: string, base: string, expected: string) {
  source(base, expected);
  const setupLine = readFileSync(join(base, 'runs.jsonl'), 'utf8').split('\n', 1)[0]!;
  const plant = await native();
  mkdirSync(dir);
  const emit = (x: object) => appendFileSync(panel(dir), JSON.stringify(x) + '\n');
  const save = (name: string, bytes: Buffer) => writeFileSync(join(dir, name), bytes, {flag: 'wx'});
  emit({kind: 'panel', base: expected, protocol: JSON.parse(setupLine).protocol, seeds: panelSeeds, bun: Bun.version});
  // The original trainer rotates the timed evaluation by index in its
  // exported cohort. Install one disjoint cohort at a time in this CLI.
  const original = seeds.slice();
  try {
    for (const offset of offsets) {
      seeds.splice(0, seeds.length, ...original.map(seed => seed + offset));
      const results = seeds.map(s => train(plant, s, save, emit));
      summarize(results.flatMap(r => r.rows));
      if (!results.every(r => r.valid)) throw new Error('failed source control at offset ' + offset);
      console.log('fit', offset, results.length);
    }
  } finally {
    seeds.splice(0, seeds.length, ...original);
  }
  console.log('panel', digest(readFileSync(panel(dir))));
}

export function plans(points: Costed[], index: number) {
  if (!Number.isInteger(index) || index < 0 || index >= panelSeeds.length) throw new Error('bad seed index');
  const seed = panelSeeds[index]!;
  const data = points.filter(p => p.seed === seed);
  const slot = seeds[index % seeds.length]!;
  const curve = (arm: Arm) => data.filter(p => p.arm === arm);
  const pick = (arm: Arm, n: number) => {
    const p = data.find(p => p.arm === arm && p.steps === n);
    if (!p) throw new Error('missing model ' + [arm, n, seed]);
    return p;
  };
  if (data.length !== arms.length*clips.length) throw new Error('incomplete panel');
  for (const arm of arms) {
    const rows = curve(arm);
    for (const [i, n] of clips.entries()) {
      const p = rows[i];
      if (!p || p.steps !== n*clipLength || p.cpu_us <= (rows[i-1]?.cpu_us ?? 0) ||
          p.cpu_us !== p.cost.acquire_us + p.cost.train_us + p.cost.test_us ||
          p.cost.mirrored_examples !== (arm === 'augment' ? p.steps : 0) ||
          (arm === 'paired' && p.model !== pick('raw', p.steps).model)) throw new Error('invalid source curve');
    }
  }
  const id = (_s: number, n: number, arm: Arm) => pick(arm, n).model;
  const original = schedule(id, String(slot));
  const all = [
    ...original.map(t => ({t, split: 'experience'})),
    ...original.map(t => ({t, split: 'cpu'})),
    ...(index < seeds.length ? original.map(t => ({t: {...t, start: t.start + 4}, split: 'extra'})) : []),
  ];
  return all.map(({t,split}) => {
    const cap = Math.min(...arms.map(a => pick(a, t.steps).cpu_us));
    const arm = t.arm as Arm;
    const p = split === 'cpu' ? atBudget(curve(arm), cap) : pick(arm, t.steps);
    if (!p) throw new Error('no checkpoint under common CPU cap');
    const trial = {...t, seed, steps: p.steps, model: p.model, raw: pick('raw', p.steps).model};
    return {split, stage: t.steps, cap, used: p.cpu_us, trial};
  });
}

export function openPanel(dir: string, expected: string, original = false) {
  const bytes = readFileSync(panel(dir));
  if (digest(bytes) !== expected) throw new Error('changed training panel');
  const [info, ...rows] = bytes.toString().trim().split('\n').map(line => JSON.parse(line));
  const protocol = setup({expected});
  if (info.kind !== 'panel' || info.bun !== Bun.version || hash(info.protocol) !== protocol.sourceProtocol ||
      hash(info.seeds) !== hash(panelSeeds) || info.protocol.hashes.some(([p,h]: [string,string]) =>
        digest(readFileSync(join(import.meta.dir,p))) !== h)) throw new Error('changed training protocol');
  const points: Costed[] = rows.filter(x => x.kind === 'point');
  if (rows.length !== panelSeeds.length*(clips.length*arms.length+1) ||
      panelSeeds.some(s => rows.filter(x => x.kind === 'control' && x.seed === s && x.valid === true).length !== 1)) {
    throw new Error('missing source control');
  }
  for (const offset of offsets) {
    const cohort = points.filter(p => seeds.includes(p.seed-offset));
    summarize(cohort.map(p => ({...p, seed: p.seed-offset})));
  }
  // The first run used console.log for its summary. Only that exact
  // producer may be replayed with analyze-v1. All other pins still apply.
  protocol.hashes.push(['steering_frames.ts', original
    ? 'f13786e1ad5a9029d68ce3dfbad33707f0ac9aa3a9addcb85644f23ddcd7be63'
    : digest(readFileSync(import.meta.path))],
    ['steering_support.ts',digest(readFileSync(join(import.meta.dir,'steering_support.ts')))]);
  return {points, protocol: {...protocol, extraStarts, panelSeeds}};
}

type Plan = ReturnType<typeof plans>[number];
type Run = ReturnType<typeof walk>;
type Result = ReturnType<typeof verify> & {rotated: number; rejected: number};
const corrected = (trial: Trial): Trial => ({...trial, frame: 'support'});

function assignments(points: Costed[], part: string) {
  const controls = part === 'controls';
  const index = controls ? 0 : Number(part);
  if (!controls && String(index) !== part) throw new Error('bad shard');
  const grid = plans(points, index);
  const unique = new Map<string, Trial>();
  const add = (t: Trial) => unique.set(hash(t), t);
  if (controls) {
    const seed = panelSeeds[0]!;
    const id = (_: number, n: number, a: Arm) =>
      points.find(p => p.seed === seed && p.steps === n && p.arm === a)!.model;
    for (const t of schedule(id, 'controls')) {
      const trial = t.model ? {...t, seed} : t;
      add(trial);
      add(corrected(trial));
      if (t.arm === 'teacher') add({...trial, frame: 'wrong-sign'});
    }
  } else {
    // The CPU cap can select a checkpoint already run for equal experience.
    // Execute it once. Counterbalance original/corrected order across seeds.
    for (const {trial} of grid) {
      const pair = [trial, corrected(trial)];
      for (const t of index % 2 ? pair.reverse() : pair) add(t);
    }
  }
  return {grid: controls ? [] : grid, trials: [...unique.values()]};
}

function loadHeads(dir: string, trials: Trial[]) {
  const heads = new Map<string,Float64Array>();
  for (const t of trials) {
    const load = (arm: string, id: string | null) => {
      if (!id || heads.has(id)) return;
      const path = join(dir, [t.seed, arm, t.steps/clipLength].join('-')+'.safetensors');
      heads.set(id, reload(readFileSync(path), id));
    };
    load('raw', t.raw);
    load(t.arm === 'paired' ? 'raw' : t.arm, t.model);
  }
  return heads;
}

function score(row: Run, trial: Trial, heads: Map<string,Float64Array>): Result {
  const result = verify(row, trial, heads);
  const rotated = row.trace.filter(t => t.issued?.mask).length;
  const rejected = row.trace.filter(t => t.issued?.why && !t.reason).length;
  if (row.trace.some(t => t.reason && t.issued && (t.issued.mask || t.issued.why !== t.reason))) {
    throw new Error('support adapter used after breaker');
  }
  return {...result, rotated, rejected};
}

async function shard(dir: string, data: ReturnType<typeof openPanel>, part: string, run: boolean) {
  const {grid,trials} = assignments(data.points, part);
  const heads = loadHeads(dir, trials);
  const header = {protocol: data.protocol, part, schedule: hash(trials), entries: trials.length};
  const file = join(dir, 'walk-' + part + '.jsonl');
  const results = new Map<string,Result>();
  if (run) {
    const b = await bindings();
    writeFileSync(file, JSON.stringify(header)+'\n', {flag: 'wx'});
    for (const t of trials) {
      const row = walk(b, t, heads);
      results.set(hash(t), score(row, t, heads));
      appendFileSync(file, JSON.stringify(row)+'\n');
    }
  } else {
    const lines = createInterface({input: createReadStream(file), crlfDelay: Infinity});
    let n = -1;
    for await (const line of lines) {
      const row = JSON.parse(line);
      if (n === -1) {
        if (hash(row) !== hash(header)) throw new Error('stale frame trial or protocol ' + part);
      } else {
        const t = trials[n];
        if (!t) throw new Error('extra trial ' + part);
        results.set(hash(t), score(row, t, heads));
      }
      n++;
    }
    if (n !== trials.length) throw new Error('incomplete shard ' + part);
  }
  const rows = [...results.values()];
  const pairs = grid.map(p => ({...p, before: results.get(hash(p.trial))!, after: results.get(hash(corrected(p.trial)))!}));
  return {part, rows, pairs, digest: hash(rows.map(r => r.digest))};
}

type Pair = Plan & {before: Result; after: Result};
const mean = (vs: number[]) => vs.reduce((a,b) => a+b, 0)/vs.length;
const pass = (r: Result) => Number(r.outcome.pass);
const error = (r: Result) => Math.abs(r.outcome.error);
const hazards = (r: Result) => {
  const o = r.outcome;
  return [Number(o.fallen), Number(o.force > 0), o.qpFailures, o.overloaded, o.jointOverS];
};
function worse(before: Result, after: Result) {
  const previous = hazards(before);
  return hazards(after).some((n,i) => n > previous[i]!);
}

function metrics(rows: Result[]) {
  const total = (f: (r: Result) => number) => rows.reduce((s,r) => s+f(r),0);
  return {runs: rows.length, passes: total(pass), maeM: mean(rows.map(error)),
    falls: total(r => +r.outcome.fallen), bumps: total(r => +(r.outcome.force>0)),
    qp: total(r => r.outcome.qpFailures), overloads: total(r => r.outcome.overloaded),
    jointOverS: total(r => r.outcome.jointOverS), peakRatio: Math.max(...rows.map(r => r.outcome.peakRatio)),
    slideM: total(r => r.outcome.slip.slideM), stances: total(r => r.outcome.slip.stances),
    slips: total(r => r.outcome.slip.slips), meanWorkJ: mean(rows.map(r => r.outcome.workJ)),
    meanCpuUs: mean(rows.map(r => r.cpuUs)), turns: total(r => r.outcome.supportChanges),
    calls: total(r => r.outcome.calls), fallback: total(r => r.outcome.fallback),
    rotated: total(r => r.rotated), rejected: total(r => r.rejected)};
}

export function comparison(all: Pair[], split: string, body: string, stage: number) {
  const data = all.filter(p => p.split === split && p.trial.body === body && p.stage === stage);
  const ids = split === 'extra' ? panelSeeds.slice(0,seeds.length) : panelSeeds;
  const group = (arm: Arm) => data.filter(p => p.trial.arm === arm);
  const series = (arm: Arm, side: 'before'|'after', measure: (r: Result) => number) => {
    const rows = group(arm);
    return ids.map(id => {
      const set = rows.filter(r => r.trial.seed === id);
      if (set.length !== 4 || new Set(set.map(p => p.trial.start)).size !== 4) throw new Error('incomplete pair');
      return mean(set.map(p => measure(p[side])));
    });
  };
  const entries = arms.map(arm => {
    const set = group(arm);
    const diff = (other: Arm, side: 'before'|'after') => ({
      pass: interval(series(arm,'after',pass),series(other,side,pass)),
      mae: interval(series(arm,'after',error),series(other,side,error))});
    const regressions = set.filter(p => worse(p.before,p.after)).map(p => [p.trial.seed,p.trial.start]);
    return {arm, before: metrics(set.map(p => p.before)), after: metrics(set.map(p => p.after)),
      steps: mean(set.map(p => p.trial.steps)), sourceCpuUs: mean(set.map(p => p.used)),
      changes: diff(arm,'before'), vsRaw: diff('raw','after'), vsAugment: diff('augment','after'), regressions};
  });
  return {split,body,stage,entries};
}

async function analyze(dir: string, data: ReturnType<typeof openPanel>) {
  const controls = await shard(dir, data, 'controls', false);
  const pairs: Pair[] = [];
  const digests = [controls.digest];
  let trials = controls.rows.length;
  for (const i of panelSeeds.keys()) {
    const s = await shard(dir, data, String(i), false);
    digests.push(s.digest);
    trials += s.rows.length;
    pairs.push(...s.pairs);
  }
  const results = ['experience','cpu','extra'].flatMap(split => ['g1','optimus'].flatMap(body =>
    [96,768].map(stage => comparison(pairs, split, body, stage))));
  const primary = results.filter(t => t.split === 'experience' && t.stage === 768)
    .map(t => t.entries.find(x => x.arm === 'tied')!);
  // Include the dry teacher and zero controls in the safety comparison.
  // The deliberately reversed frame is a separate negative control.
  const controlRegressions = controls.rows.filter(r => !r.trial.frame && r.trial.condition === 'dry')
    .filter(r => {
      const mate = controls.rows.find(s => hash(s.trial) === hash(corrected(r.trial)));
      if (!mate) throw new Error('missing control pair');
      return worse(r,mate);
    }).map(r => r.trial);
  const safe = !controlRegressions.length && results.every(t => t.entries.every(e => e.regressions.length === 0));
  const material = primary.length === 2 && primary.every(e =>
    (e.after.passes - e.before.passes)*5 >= e.before.runs && e.changes.pass.low > 0);
  return {protocol: data.protocol, digest: hash(digests), trials, pairs: pairs.length,
    controls: controls.rows, controlRegressions, results, safe, material,
    clearsRule: safe && material, promoted: false};
}

// These single records exceed the capacity of a pipe. Await the write so a
// slow consumer cannot receive a successful exit and only the first 64 KiB.
export async function writeAnalysis(result: object) {
  const bytes = Buffer.from(JSON.stringify(result)+'\n');
  // Bun 1.4 can also repeat a 64 KiB prefix in a single large Bun.write.
  // Wait for each smaller stream write and split by bytes, not code points.
  for (let offset = 0; offset < bytes.length; offset += 16384) {
    const chunk = bytes.subarray(offset,offset+16384);
    await new Promise<void>((resolve,reject) => {
      process.stdout.write(chunk, err => err ? reject(err) : resolve());
    });
  }
}

async function main() {
  const [op, dir, expected, part] = process.argv.slice(2);
  if (!dir || !expected) throw new Error('expected operation, directory and source');
  if (op === 'fit' && part) return fit(dir, expected, part);
  if ((op === 'analyze' || op === 'analyze-v1') && part === undefined) {
    return writeAnalysis(await analyze(dir, openPanel(dir, expected, op === 'analyze-v1')));
  }
  if (op === 'run' && part) {
    const s = await shard(dir, openPanel(dir, expected), part, true);
    console.log(JSON.stringify({part, digest: s.digest, trials: s.rows.length, pairs: s.pairs.length}));
    return;
  }
  throw new Error('invalid steering_frames operation');
}

if (import.meta.main) await main();
