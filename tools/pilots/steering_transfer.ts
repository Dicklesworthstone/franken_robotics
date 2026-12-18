/** Transfer the first ten disjoint replication seeds from steering_frames.ts fit.
 * bun tools/pilots/steering_transfer.ts run PANEL_DIR PANEL_BLAKE3 INDEX
 * Run each index 0..9 once. Keep the ten emitted trace hashes in index order.
 * bun tools/pilots/steering_transfer.ts check PANEL_DIR PANEL_BLAKE3 HASH0 ... HASH9
 * The independent CPU replication uses run-cpu for indices 10..49, then
 * check-cpu with their 40 hashes. Both early and late stages are reported.
 *
 * The common CPU budget includes the original teaching, training and wheeled
 * evaluation. No walker outcome selects a checkpoint. Walker CPU is separate.
 */
import {appendFileSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {openPanel, plans, writeAnalysis} from '../kitchen_demo/steering_frames';
import {digest, reload, type Arm} from '../kitchen_demo/steering_policy';
import {arms, clipLength, interval, seeds} from '../kitchen_demo/steering_results';
import {bindings, verify, walk} from '../kitchen_demo/steering_walk';

type Panel = ReturnType<typeof openPanel>;
type Plan = ReturnType<typeof plans>[number];
type Score = Plan & {result: ReturnType<typeof verify>};

async function shard(dir: string, {points, protocol}: Panel, i: number, expected?: string) {
  const replication = i >= seeds.length;
  const grid = plans(points, i).filter(g => replication ? g.split === 'cpu' : g.split !== 'extra');
  // A checkpoint selected at both budgets needs just one physical rollout.
  const trials = new Map(grid.map(g => [JSON.stringify(g.trial), g.trial]));
  const heads = new Map<string, Float64Array>();
  for (const t of trials.values()) {
    const load = (arm: string, id: string | null) => {
      if (!id) throw new Error('unidentified policy');
      if (heads.has(id)) return;
      const file = [t.seed, arm, t.steps / clipLength].join('-') + '.safetensors';
      heads.set(id, reload(readFileSync(join(dir, file)), id));
    };
    load('raw', t.raw);
    load(t.arm === 'paired' ? 'raw' : t.arm, t.model);
  }
  const file = join(dir, 'transfer-' + i + '.jsonl');
  const header = JSON.stringify({protocol, grid});
  const sim = expected === undefined ? await bindings() : null;
  let lines: string[] = [];
  if (sim) {
    writeFileSync(file, header + '\n', {flag: 'wx'});
  } else {
    const bytes = readFileSync(file);
    if (digest(bytes) !== expected) throw new Error('trace hash mismatch at index ' + i);
    lines = bytes.toString().trimEnd().split('\n');
    if (lines.shift() !== header || lines.length !== trials.size) throw new Error('changed transfer schedule');
  }
  const results = new Map<string, ReturnType<typeof verify>>();
  for (const [key, t] of trials) {
    const row = sim ? walk(sim, t, heads) : JSON.parse(lines.shift()!);
    results.set(key, verify(row, t, heads));
    if (sim) appendFileSync(file, JSON.stringify(row) + '\n');
  }
  const scores = grid.map(g => ({...g, result: results.get(JSON.stringify(g.trial))!}));
  return {i, trials: trials.size, digest: expected ?? digest(readFileSync(file)), scores};
}

function comparison(rows: Score[], body: string, stage: number, split: string, size: number) {
  const group = rows.filter(g => g.trial.body === body && g.stage === stage && g.split === split);
  const cohort = [...new Set(group.map(g => g.trial.seed))];
  if (cohort.length !== size) throw new Error('unpaired seeds');
  const rate = (arm: Arm) => cohort.map(seed => {
    const block = group.filter(g => g.trial.arm === arm && g.trial.seed === seed);
    if (block.length !== 4 || new Set(block.map(g => g.trial.start)).size !== 4 ||
        block.some(g => split === 'cpu' ? g.used > g.cap : g.trial.steps !== stage)) {
      throw new Error('incomplete or over-budget block');
    }
    return block.filter(g => g.result.outcome.pass).length / block.length;
  });
  return {body, stage, split, arms: arms.map(arm => {
    const cells = group.filter(g => g.trial.arm === arm);
    const rates = rate(arm);
    return {arm, runs: cells.length, passes: cells.filter(g => g.result.outcome.pass).length,
      vsRaw: interval(rates, rate('raw')), vsAugment: interval(rates, rate('augment')),
      stepsBySeed: cohort.map(seed => cells.find(g => g.trial.seed === seed)!.trial.steps),
      walkerCpuUs: cells.reduce((s, g) => s + g.result.cpuUs, 0),
      incidents: cells.filter(({result: {outcome: o}}) =>
        o.fallen || o.qpFailures || o.overloaded || o.force > 0).length};
  })};
}

async function main() {
  const [op, dir, pin, ...args] = process.argv.slice(2);
  if (!dir || !pin) throw new Error('expected panel directory and BLAKE3');
  const panel = openPanel(dir, pin);
  const replication = op === 'run-cpu' || op === 'check-cpu';
  const start = replication ? seeds.length : 0;
  const end = replication ? panel.protocol.panelSeeds.length : seeds.length;
  if (op === 'run' || op === 'run-cpu') {
    const index = Number(args[0]);
    if (args.length !== 1 || !Number.isInteger(index) || index < start || index >= end) {
      throw new Error('index outside selected cohort');
    }
    const {i, trials, digest} = await shard(dir, panel, index);
    return writeAnalysis({i, trials, digest});
  }
  if ((op !== 'check' && op !== 'check-cpu') || args.length !== end - start || args.some(h => !/^[0-9a-f]{64}$/.test(h))) {
    throw new Error('expected one trace hash per index in cohort order');
  }
  const scores: Score[] = [];
  let trials = 0;
  for (const [i, hash] of args.entries()) {
    const part = await shard(dir, panel, start + i, hash);
    trials += part.trials;
    scores.push(...part.scores);
  }
  const splits = replication ? ['cpu'] : ['experience', 'cpu'];
  const results = [96, 768].flatMap(stage => splits.flatMap(split =>
    ['g1', 'optimus'].map(body => comparison(scores, body, stage, split, end - start))));
  // Secondary transfer analysis only. It cannot override the learning study's
  // attainment rule. The resampling unit is one seed with all four starts.
  const earlyAdvantage = replication && results.filter(r => r.stage === 96).every(r => {
    const tied = r.arms.find(a => a.arm === 'tied')!;
    return tied.vsRaw.low > 0 && tied.vsAugment.low > 0 &&
      r.arms.filter(a => a.arm === 'raw' || a.arm === 'augment').every(a => tied.incidents <= a.incidents);
  });
  return writeAnalysis({panel: pin, traces: args, trials, comparisons: scores.length, results,
    ...(replication && {earlyAdvantage})});
}

if (import.meta.main) await main();
