/** Transfer the first ten disjoint replication seeds from steering_frames.ts fit.
 * bun tools/pilots/steering_transfer.ts run PANEL_DIR PANEL_BLAKE3 INDEX
 * Run each index 0..9 once. Keep the ten emitted trace hashes in index order.
 * bun tools/pilots/steering_transfer.ts check PANEL_DIR PANEL_BLAKE3 HASH0 ... HASH9
 * For indices 10..49 use run-cpu, then check-cpu with their 40 hashes.
 * Repeat with run-experience and check-experience for fixed prefix lengths.
 * Both early and late stages are reported. Each schedule has its own traces.
 * run-holdout and check-holdout repeat the early CPU comparison on the
 * four other courses, without selecting any new checkpoints.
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

type Schedule = 'cpu' | 'experience' | 'holdout' | 'both';
const starts = (split: string) => split === 'holdout' ? [4, 5, 6, 7] : [0, 1, 2, 3];

async function shard(dir: string, {points, protocol}: Panel, i: number, schedule: Schedule, expected?: string) {
  const all = plans(points, i);
  const grid = schedule === 'holdout'
    ? all.filter(g => g.split === 'cpu' && g.stage === 96)
        .map(g => ({...g, split: schedule, trial: {...g.trial, start: g.trial.start + 4}}))
    : all.filter(g => schedule === 'both' ? g.split !== 'extra' : g.split === schedule);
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
  const prefix = schedule === 'experience' || schedule === 'holdout' ? schedule + '-' : 'transfer-';
  const file = join(dir, prefix + i + '.jsonl');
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
    if (block.length !== 4 || !starts(split).every(i => block.some(g => g.trial.start === i)) ||
        block.some(g => split === 'experience' ? g.trial.steps !== stage : g.used > g.cap)) {
      throw new Error('incomplete or over-budget block');
    }
    return block.filter(g => g.result.outcome.pass).length / block.length;
  });
  return {body, stage, split, arms: arms.map(arm => {
    const cells = group.filter(g => g.trial.arm === arm);
    const rates = rate(arm);
    return {arm, runs: cells.length, passes: cells.filter(g => g.result.outcome.pass).length,
      vsRaw: interval(rates, rate('raw')), vsAugment: interval(rates, rate('augment')),
      passesByStart: starts(split).map(i => cells.filter(g => g.trial.start === i && g.result.outcome.pass).length),
      meanAbsErrorM: cells.reduce((s, g) => s + Math.abs(g.result.outcome.error), 0) / cells.length,
      meanWorkJ: cells.reduce((s, g) => s + g.result.outcome.workJ, 0) / cells.length,
      maxSlipM: Math.max(...cells.map(g => g.result.outcome.slip.maxSlipM)),
      stepsBySeed: cohort.map(seed => cells.find(g => g.trial.seed === seed)!.trial.steps),
      walkerCpuUs: cells.reduce((s, g) => s + g.result.cpuUs, 0),
      incidents: cells.filter(({result: {outcome: o}}) =>
        o.fallen || o.qpFailures || o.overloaded || o.force > 0).length};
  })};
}

// Descriptive reuse endpoint. Two marginal pass counts can hide disjoint
// wins. Require the same checkpoint to pass the same start on both bodies.
function reuse(rows: Score[], stage: number, split: string) {
  const group = rows.filter(g => g.stage === stage && g.split === split);
  const key = ({trial: t}: Score) => [t.seed, t.arm, t.start].join('/');
  const other = new Map(group.filter(g => g.trial.body === 'optimus').map(g => [key(g), g]));
  const seeds = [...new Set(group.map(g => g.trial.seed))];
  const passes = new Set<string>();
  for (const g of group.filter(g => g.trial.body === 'g1')) {
    const b = other.get(key(g));
    if (!b || b.trial.steps !== g.trial.steps || b.trial.model !== g.trial.model || b.trial.raw !== g.trial.raw ||
        b.trial.condition !== g.trial.condition || b.cap !== g.cap || b.used !== g.used) {
      throw new Error('unmatched cross-body checkpoint');
    }
    if (g.result.outcome.pass && b.result.outcome.pass) passes.add(key(g));
    other.delete(key(g));
  }
  if (other.size) throw new Error('unpaired walker');
  const rates = (arm: Arm) => seeds.map(seed =>
    starts(split).filter(i => passes.has([seed, arm, i].join('/'))).length / 4);
  return {stage, split, pairs: seeds.length * 4, arms: arms.map(arm => {
    const xs = rates(arm);
    return {arm, bothPass: xs.reduce((s, x) => s + x * 4, 0),
      vsRaw: interval(xs, rates('raw')), vsAugment: interval(xs, rates('augment'))};
  })};
}

async function main() {
  const [op, dir, pin, ...args] = process.argv.slice(2);
  if (!dir || !pin) throw new Error('expected panel directory and BLAKE3');
  const panel = openPanel(dir, pin);
  const [command, schedule = 'both', ...extra] = (op ?? '').split('-');
  if (extra.length || (command !== 'run' && command !== 'check') ||
      (schedule !== 'both' && schedule !== 'cpu' && schedule !== 'experience' && schedule !== 'holdout')) {
    throw new Error('expected run or check with optional -cpu, -experience or -holdout');
  }
  const replication = schedule !== 'both';
  const start = replication ? seeds.length : 0;
  const end = replication ? panel.protocol.panelSeeds.length : seeds.length;
  if (command === 'run') {
    const index = Number(args[0]);
    if (args.length !== 1 || !/^(0|[1-9][0-9]*)$/.test(args[0]!) || index < start || index >= end) {
      throw new Error('index outside selected cohort');
    }
    const {i, trials, digest} = await shard(dir, panel, index, schedule);
    return writeAnalysis({i, trials, digest});
  }
  if (args.length !== end - start || args.some(h => !/^[0-9a-f]{64}$/.test(h))) {
    throw new Error('expected one trace hash per index in cohort order');
  }
  const scores: Score[] = [];
  let trials = 0;
  for (const [i, hash] of args.entries()) {
    const part = await shard(dir, panel, start + i, schedule, hash);
    trials += part.trials;
    scores.push(...part.scores);
  }
  const splits = replication ? [schedule] : ['experience', 'cpu'];
  const stages = schedule === 'holdout' ? [96] : [96, 768];
  const results = stages.flatMap(stage => splits.flatMap(split =>
    ['g1', 'optimus'].map(body => comparison(scores, body, stage, split, end - start))));
  const bothBodies = stages.flatMap(stage => splits.map(split => reuse(scores, stage, split)));
  // Secondary transfer analysis only. It cannot override the learning study's
  // attainment rule. The resampling unit is one seed with all four starts.
  const earlyAdvantage = replication && results.filter(r => r.stage === 96).every(r => {
    const tied = r.arms.find(a => a.arm === 'tied')!;
    return tied.vsRaw.low > 0 && tied.vsAugment.low > 0 &&
      r.arms.filter(a => a.arm === 'raw' || a.arm === 'augment').every(a => tied.incidents <= a.incidents);
  });
  return writeAnalysis({panel: pin, traces: args, trials, comparisons: scores.length, results, bothBodies,
    ...(replication && {earlyAdvantage})});
}

if (import.meta.main) await main();
