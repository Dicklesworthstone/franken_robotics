/**
 * bun tools/kitchen_demo/world_shrinker.ts --scenario run.json --check-cmd 'bun check.ts'
 *   [--max-evals 256] [--max-wall-ms 60000] [--out-hindsight failure.json | --blame]
 * Use --replay failure.json in place of --scenario to verify and replay the witness.
 * Checkers read one scenario on stdin and write a PredicateVerdict on stdout.
 * A nonzero exit is a checker error. Use a stable signature such as the two
 * links that collided, leaving variable quantities like minimum gap in metrics.
 */
import {createHash} from 'node:crypto';
import {readFileSync, writeFileSync} from 'node:fs';
import {parseArgs} from 'node:util';

export interface RobotSpec {id: string; [key: string]: unknown}
export interface HazardSpec {id: string; [key: string]: unknown}
export interface TimedCommand {tick: number; robotId?: string; hazardId?: string; [key: string]: unknown}
export interface ShrinkableScenario {
  meta: Record<string, unknown>;
  seed: number;
  /** Inclusive ticks. Commands at the same tick retain input order. */
  timeWindow: [number, number];
  robots: RobotSpec[];
  hazards: HazardSpec[];
  commands: TimedCommand[];
}
export interface PredicateVerdict {
  reproduced: boolean;
  failureSignature: string;
  metrics: Record<string, number>;
}
export type PredicateFn = (scene: ShrinkableScenario, signal: AbortSignal) => PredicateVerdict | Promise<PredicateVerdict>;
/** Includes the two baseline calls. In-process checkers that do long
 * computations must yield and honor the signal. The CLI stops its child. */
export interface ShrinkBudget {maxEvaluations: number; maxWallMs: number}
const defaults: ShrinkBudget = {maxEvaluations: 256, maxWallMs: 60_000};

export class NonDeterministicPredicateError extends Error {}
export class ReplayBudgetError extends Error {}

function decode(text: string, source: string) {
  try { return JSON.parse(text); }
  catch (cause) { throw new Error('Invalid JSON from ' + source, {cause}); }
}

export function canonicalJson(value: unknown): string {
  if (Array.isArray(value)) return '[' + Array.from(value, canonicalJson).join(',') + ']';
  if (value && typeof value === 'object' && Object.getPrototypeOf(value) === Object.prototype) {
    const fields = Object.entries(value).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0);
    return '{' + fields.map(([k, v]) => JSON.stringify(k) + ':' + canonicalJson(v)).join(',') + '}';
  }
  if (value === null || typeof value === 'string' || typeof value === 'boolean' || Number.isFinite(value)) {
    return JSON.stringify(value);
  }
  throw new TypeError('Expected plain JSON with finite numbers');
}

function validate(s: ShrinkableScenario) {
  if (!s?.meta || typeof s.meta !== 'object' || Array.isArray(s.meta) || !Number.isSafeInteger(s.seed)
    || !Array.isArray(s.timeWindow) || s.timeWindow.length !== 2 || !s.timeWindow.every(Number.isSafeInteger)
    || s.timeWindow[0] < 0 || s.timeWindow[0] > s.timeWindow[1] || !Array.isArray(s.robots) || !s.robots.length
    || !Array.isArray(s.hazards) || !Array.isArray(s.commands)) throw new TypeError('Invalid scenario or time window');
  const ids = (rows: {id: string}[]) => {
    const seen = new Set<string>();
    for (const row of rows) {
      if (typeof row?.id !== 'string' || !row.id || seen.has(row.id)) throw new TypeError('Expected unique, nonempty IDs');
      seen.add(row.id);
    }
    return seen;
  };
  const robots = ids(s.robots), hazards = ids(s.hazards);
  let last = s.timeWindow[0];
  for (const cmd of s.commands) {
    if (!Number.isSafeInteger(cmd?.tick) || cmd.tick < last || cmd.tick > s.timeWindow[1]
      || (cmd.robotId !== undefined && !robots.has(cmd.robotId))
      || (cmd.hazardId !== undefined && !hazards.has(cmd.hazardId))) {
      throw new TypeError('Commands must be ordered, in range and refer to existing objects');
    }
    last = cmd.tick;
  }
  canonicalJson(s);
}

class Replays {
  evaluations = 0;
  readonly deadline: number;
  private target?: string;
  constructor(readonly check: PredicateFn, readonly budget: ShrinkBudget) {
    if (!Number.isSafeInteger(budget.maxEvaluations) || budget.maxEvaluations < 2 ||
      !Number.isFinite(budget.maxWallMs) || budget.maxWallMs <= 0 || budget.maxWallMs > 3_600_000) {
      throw new RangeError('Need at least two evaluations and a positive wall budget of at most one hour');
    }
    this.deadline = performance.now() + budget.maxWallMs;
  }

  private async run(s: ShrinkableScenario): Promise<string | null> {
    const remaining = this.deadline - performance.now();
    if (this.evaluations >= this.budget.maxEvaluations || remaining <= 0) throw new ReplayBudgetError('Replay budget exhausted');
    this.evaluations++;
    const controller = new AbortController();
    const timeout = new ReplayBudgetError('Replay deadline expired');
    let timer: ReturnType<typeof setTimeout>;
    const expiry = new Promise<never>((_, reject) => {
      timer = setTimeout(() => { reject(timeout); controller.abort(); }, remaining);
    });
    try {
      // A simulator is free to mutate its inputs. Never share them between probes.
      const v = await Promise.race([this.check(structuredClone(s), controller.signal), expiry]);
      if (performance.now() >= this.deadline) throw timeout;
      if (typeof v?.reproduced !== 'boolean' || typeof v.failureSignature !== 'string' ||
        (v.reproduced && !v.failureSignature.trim()) || !v.metrics || typeof v.metrics !== 'object' ||
        Array.isArray(v.metrics) || !Object.values(v.metrics).every(Number.isFinite)) {
        throw new TypeError('Malformed predicate verdict');
      }
      return v.reproduced ? v.failureSignature : null;
    } finally {
      clearTimeout(timer!);
    }
  }

  async baseline(s: ShrinkableScenario, expected?: string) {
    validate(s);
    const a = await this.run(s), b = await this.run(s);
    if (a !== b) throw new NonDeterministicPredicateError('Replays disagree on the failure');
    if (!a) throw new Error('The original scenario did not reproduce a failure');
    if (expected !== undefined && a !== expected) throw new Error('Replay reproduced a different failure signature');
    this.target = a;
    return a;
  }

  async reproduces(s: ShrinkableScenario) {
    return await this.run(s) === this.target;
  }
}

type Level = 'robots' | 'hazards' | 'commands';
const levels: Level[] = ['robots', 'hazards', 'commands'];

// Removing a body removes commands addressed to it, preventing dangling references.
function omit(s: ShrinkableScenario, level: Level, start: number, count: number): ShrinkableScenario {
  const outside = (_: unknown, i: number) => i < start || i >= start + count;
  if (level === 'commands') return {...s, commands: s.commands.filter(outside)};
  const removed = new Set(s[level].slice(start, start + count).map(r => r.id));
  const key = level === 'robots' ? 'robotId' : 'hazardId';
  return {...s, [level]: s[level].filter(outside), commands: s.commands.filter(c => !removed.has(c[key] ?? ''))};
}

function windowed(s: ShrinkableScenario, lo: number, hi: number): ShrinkableScenario {
  return {...s, timeWindow: [lo, hi], commands: s.commands.filter(c => c.tick >= lo && c.tick <= hi)};
}

// A fixed cost per tick and per record, independent of serialization and metadata.
const size = (s: ShrinkableScenario) =>
  s.timeWindow[1] - s.timeWindow[0] + 1 + s.robots.length + s.hazards.length + s.commands.length;

export interface ShrinkResult {
  scenario: ShrinkableScenario;
  failureSignature: string;
  stats: {initialSize: number; minimalSize: number; reductionRatio: number; evaluations: number};
  budgetExhausted: boolean;
}

/** Keep only verified reductions. Exhaustion during the two mandatory replays
 * throws ReplayBudgetError because there is no verified witness to return yet. */
export async function shrinkScenario(input: ShrinkableScenario, check: PredicateFn,
  budget: ShrinkBudget = defaults): Promise<ShrinkResult> {
  const runs = new Replays(check, budget);
  let best = structuredClone(input);
  const failureSignature = await runs.baseline(best);
  const initialSize = size(best);
  const accept = async (candidate: ShrinkableScenario) => {
    if (!await runs.reproduces(candidate)) return false;
    best = candidate;
    return true;
  };
  const simplify = async () => {
    for (const level of levels) {
      for (const [i, row] of best[level].entries()) {
        for (const key of Object.keys(row).sort()) {
          const value = row[key];
          if (typeof value !== 'number' || !/^(x|y|z|vx|vy|vz|yaw|speed|steering|accel)(?:_m|_mps|_rad|_mps2)?$/.test(key)) continue;
          for (const simpler of new Set([0, Math.round(value)])) {
            if (simpler === value) continue;
            const trial = structuredClone(best);
            trial[level][i]![key] = simpler;
            if (await accept(trial)) break;
          }
        }
      }
    }
  };
  let budgetExhausted = false;
  try {
    // A later removal or a simplified command may free another body.
    let previous: ShrinkableScenario;
    do {
      previous = best;
      let [lo, hi] = best.timeWindow;
      while (lo < hi) {
        const mid = lo + Math.floor((hi - lo) / 2);
        if (await accept(windowed(best, best.timeWindow[0], mid))) hi = mid;
        else lo = mid + 1;
      }
      [lo, hi] = best.timeWindow;
      while (lo < hi) {
        const mid = lo + Math.ceil((hi - lo) / 2);
        if (await accept(windowed(best, mid, best.timeWindow[1]))) lo = mid;
        else hi = mid - 1;
      }
      for (const level of levels) {
        const floor = level === 'robots' ? 1 : 0;
        let parts = floor ? 2 : 1;
        while (best[level].length > floor) {
          const n = best[level].length, width = Math.ceil(n / parts);
          let reduced = false;
          for (let i = 0; i < n; i += width) {
            if (n - Math.min(width, n - i) < floor) continue;
            if (await accept(omit(best, level, i, width))) {
              reduced = true;
              break;
            }
          }
          if (reduced) parts = Math.max(2, parts - 1);
          else if (width === 1) break;
          else parts = Math.min(n, parts * 2);
        }
      }
      await simplify();
    } while (best !== previous);
  } catch (error) {
    if (!(error instanceof ReplayBudgetError)) throw error;
    budgetExhausted = true;
  }
  const minimalSize = size(best);
  return {scenario: best, failureSignature, budgetExhausted, stats: {
    initialSize, minimalSize, reductionRatio: 1 - minimalSize / initialSize, evaluations: runs.evaluations,
  }};
}

/** The seed and ordered command trace live once, in scenario. The digest
 * detects changed bytes after canonicalization, without asserting provenance. */
export interface HindsightLog extends ShrinkResult {
  schema: 'frob.hindsight/1';
  sha256: string;
}
const digest = (v: unknown) => createHash('sha256').update(canonicalJson(v)).digest('hex');

export function createHindsightLog(r: ShrinkResult): HindsightLog {
  const body = {schema: 'frob.hindsight/1' as const, ...structuredClone(r)};
  return {...body, sha256: digest(body)};
}

export function parseHindsightLog(text: string): HindsightLog {
  const log: HindsightLog = decode(text, 'hindsight log');
  const {sha256, ...body} = log;
  if (body.schema !== 'frob.hindsight/1' || sha256 !== digest(body)) throw new Error('Invalid hindsight schema or digest');
  validate(body.scenario);
  const {initialSize, minimalSize, reductionRatio, evaluations} = body.stats;
  if (!Number.isSafeInteger(evaluations) || evaluations < 2 || !Number.isSafeInteger(initialSize) ||
    minimalSize !== size(body.scenario) || initialSize < minimalSize || reductionRatio !== 1 - minimalSize / initialSize ||
    typeof body.budgetExhausted !== 'boolean' || typeof body.failureSignature !== 'string' || !body.failureSignature.trim()) {
    throw new Error('Inconsistent hindsight contents');
  }
  return log;
}

export async function replayHindsight(text: string, check: PredicateFn, budget: ShrinkBudget = defaults) {
  const log = parseHindsightLog(text);
  await new Replays(check, budget).baseline(log.scenario, log.failureSignature);
  return log;
}

export interface CausalBlame {
  necessaryCauses: string[];
  jointCauses: [string, string][];
  nonCausalNoise: string[];
  unresolved: string[];
  ranked: {factor: string; responsibility: number}[];
  fixture: string;
  evaluations: number;
  budgetExhausted: boolean;
}

interface Factor {name: string; remove: (s: ShrinkableScenario) => ShrinkableScenario}

/** Command indices refer to the original trace. Apply removals in reverse
 * order so command indices, then body indices, stay valid. Time interventions
 * collapse a wait between events while preserving the order of tied commands. */
function factors(s: ShrinkableScenario): Factor[] {
  const out: Factor[] = [];
  for (const level of levels) {
    for (const [i, row] of s[level].entries()) {
      const name = level === 'commands' ? 'command:' + i : level.slice(0, -1) + ':' + row.id;
      out.push({name, remove: scene => omit(scene, level, i, 1)});
    }
  }
  const boundaries = new Set([s.timeWindow[0], ...s.commands.map(c => c.tick), s.timeWindow[1]]);
  let start = s.timeWindow[0];
  for (const end of boundaries) {
    if (end === start) continue;
    const duration = end - start;
    out.push({name: 'time:' + start + '-' + end, remove: scene => ({
      ...scene, timeWindow: [scene.timeWindow[0], scene.timeWindow[1] - duration],
      commands: scene.commands.map(c => c.tick >= end ? {...c, tick: c.tick - duration} : c),
    })});
    start = end;
  }
  return out;
}

/** Local counterfactuals for the named failure. A checker must support an
 * empty robot set for the intervention that removes the last robot. Noise
 * means no effect in these single and pair tests, with higher orders untested. */
export async function attributeCausalBlame(input: ShrinkableScenario, check: PredicateFn,
  budget: ShrinkBudget = defaults, expected?: string): Promise<CausalBlame> {
  const runs = new Replays(check, budget);
  const scene = structuredClone(input);
  const signature = await runs.baseline(scene, expected);
  const all = factors(scene), survivors: Factor[] = [];
  const necessaryCauses: string[] = [], jointCauses: [string, string][] = [];
  let budgetExhausted = false;
  try {
    for (const f of all) {
      if (!await runs.reproduces(f.remove(scene))) necessaryCauses.push(f.name);
      else survivors.push(f);
    }
    for (const [i, a] of survivors.entries()) {
      for (let j = i + 1; j < survivors.length; j++) {
        const b = survivors[j]!;
        if (!await runs.reproduces(a.remove(b.remove(scene)))) jointCauses.push([a.name, b.name]);
      }
    }
  } catch (error) {
    if (!(error instanceof ReplayBudgetError)) throw error;
    budgetExhausted = true;
  }
  const ranked = necessaryCauses.map(factor => ({factor, responsibility: 1}));
  for (const factor of new Set(jointCauses.flat())) ranked.push({factor, responsibility: 0.5});
  const explained = new Set(ranked.map(r => r.factor));
  const rest = all.map(f => f.name).filter(f => !explained.has(f));
  const fixture = [
    "test('reproduce kitchen failure', async () => {",
    '  const scene: ShrinkableScenario = JSON.parse(' + JSON.stringify(canonicalJson(scene)) + ');',
    '  const verdict = await check(scene, new AbortController().signal);',
    '  expect(verdict.reproduced).toBe(true);',
    '  expect(verdict.failureSignature).toBe(' + JSON.stringify(signature) + ');',
    '});',
  ].join('\n');
  return {necessaryCauses, jointCauses, ranked, fixture, evaluations: runs.evaluations, budgetExhausted,
    nonCausalNoise: budgetExhausted ? [] : rest, unresolved: budgetExhausted ? rest : []};
}

class CheckerError extends Error {
  constructor(readonly exitCode: number) { super('Checker exited with status ' + exitCode); }
}

// No shell expansion or interpolation of scenario bytes. A JSON argv array
// permits paths and arguments containing whitespace.
function externalCheck(command: string): PredicateFn {
  const argv: string[] = command.startsWith('[') ? decode(command, '--check-cmd') : command.trim().split(/\s+/);
  if (!Array.isArray(argv) || !argv[0] || !argv.every(a => typeof a === 'string')) throw new Error('Invalid checker argv');
  return async (s, signal) => {
    const child = Bun.spawn(argv, {stdin: new Blob([canonicalJson(s)]), stdout: 'pipe', stderr: 'inherit'});
    const cancel = () => child.kill('SIGKILL');
    signal.addEventListener('abort', cancel, {once: true});
    try {
      const [code, data] = await Promise.all([child.exited, new Response(child.stdout).text()]);
      if (code !== 0) throw new CheckerError(code);
      return decode(data, 'checker stdout');
    } finally {
      signal.removeEventListener('abort', cancel);
    }
  };
}

async function selftest() {
  const check: PredicateFn = s => {
    const distance = s.commands.reduce((d, c) => d + Number(c.travelM), 0);
    const hit = s.hazards.find(h => Number(h.clearanceM) < distance);
    return {reproduced: !!hit, failureSignature: 'cart/' + hit?.id, metrics: {distance}};
  };
  const result = await shrinkScenario({
    meta: {}, seed: 41, timeWindow: [0, 80], robots: [{id: 'g1'}, {id: 'cart'}],
    hazards: [{id: 'rack', clearanceM: 1}, {id: 'door', clearanceM: 3}],
    commands: [{tick: 8, robotId: 'cart', travelM: 0.1}, {tick: 57, robotId: 'cart', travelM: 1.1}],
  }, check);
  const log = await replayHindsight(canonicalJson(createHindsightLog(result)), check);
  const blame = await attributeCausalBlame(log.scenario, check);
  if (result.stats.minimalSize !== 4 || blame.necessaryCauses.length !== 3 || result.budgetExhausted) {
    throw new Error('Selftest did not isolate the cart, rack and command');
  }
  console.log(canonicalJson({selftest: 'pass', stats: result.stats, necessaryCauses: blame.necessaryCauses}));
}

async function main() {
  const {values: args} = parseArgs({args: Bun.argv.slice(2), options: {
    selftest: {type: 'boolean'}, scenario: {type: 'string'}, replay: {type: 'string'}, blame: {type: 'boolean'},
    'check-cmd': {type: 'string'}, 'max-evals': {type: 'string'}, 'max-wall-ms': {type: 'string'},
    'out-hindsight': {type: 'string'}, help: {type: 'boolean'},
  }});
  if (args.help) {
    console.log('world_shrinker.ts --selftest | (--scenario INPUT.json | --replay LOG.json) --check-cmd CMD\n' +
      '  [--max-evals N] [--max-wall-ms MS] [--out-hindsight NEW.json | --blame]\n' +
      'CMD reads one JSON scenario from stdin and writes {reproduced,failureSignature,metrics} to stdout.\n' +
      'Pass a JSON argv array for arguments with spaces. --blame tests interventions on the supplied input instead of shrinking.');
    return;
  }
  if (args.selftest && Object.keys(args).length === 1) return selftest();
  if (args.selftest || !!args.scenario === !!args.replay || !args['check-cmd'] ||
    (args['out-hindsight'] && (args.blame || args.replay))) throw new Error('Invalid arguments. See --help');
  const budget = {maxEvaluations: Number(args['max-evals'] ?? defaults.maxEvaluations),
    maxWallMs: Number(args['max-wall-ms'] ?? defaults.maxWallMs)};
  const check = externalCheck(args['check-cmd']);
  const text = readFileSync(args.scenario ?? args.replay!, 'utf8');
  if (args.blame) {
    const logged = args.replay ? parseHindsightLog(text) : undefined;
    const blame = await attributeCausalBlame(logged?.scenario ?? decode(text, 'scenario'), check, budget, logged?.failureSignature);
    console.log(canonicalJson(blame));
  } else if (args.replay) {
    const log = await replayHindsight(text, check, budget);
    console.log(canonicalJson({reproduced: true, failureSignature: log.failureSignature, sha256: log.sha256}));
  } else {
    const log = canonicalJson(createHindsightLog(await shrinkScenario(decode(text, 'scenario'), check, budget)));
    if (args['out-hindsight']) writeFileSync(args['out-hindsight'], log + '\n', {flag: 'wx'});
    console.log(log);
  }
}

if (import.meta.main) {
  try { await main(); }
  catch (error) {
    console.error(error);
    process.exitCode = error instanceof CheckerError ? error.exitCode : 1;
  }
}
