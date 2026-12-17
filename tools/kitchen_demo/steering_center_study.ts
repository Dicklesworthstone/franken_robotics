/** bun steering_center_study.ts wheels DIR PANEL_BLAKE3
 * bun steering_center_study.ts analyze DIR PANEL_BLAKE3 WHEELS_BLAKE3
 * Both modes use the shipped native wheel plant. Run them in separate processes:
 * analyze reproduces the two edge seeds, checks all walker traces and emits the comparison. */
import {createReadStream, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {dispatch, hash, headsFor, methods, open, panel, shard, stages, trials, type Method} from './steering_center';
import {writeAnalysis} from './steering_frames';
import {breaker, digest, forward, project, type Action, type Body, type Observation} from './steering_policy';
import {bodies, interval, seeds, ticks} from './steering_results';
import {controller, drive, heldOut, native, track} from './steering_study';
import {extraStarts, setup, verify, type walk} from './steering_walk';

type Point = ReturnType<typeof open>[number];
type Plant = Awaited<ReturnType<typeof native>>;
type Platform = Body | 'g1' | 'optimus';
type Split = 'standard' | 'extra' | 'wheel-held-out';
const standard = setup({expected: ''}).starts;
const edge = [panel[0]!, panel.at(-1)!];
const hashFile = (path: string) => digest(readFileSync(path));
const count = (split: Split) => split === 'wheel-held-out' ? heldOut.length : 4;
const ids = (split: Split) => split === 'extra' ? panel.slice(0, seeds.length) : panel;

type Row = {
  seed: number; steps: number; method: Method; model: string; raw: string; body: Platform; start: number; split: Split;
  pass: boolean; error: number; progress: number; heading: number; peak: number; force: number;
  calls: number; fallback: number; digest: string;
  wheelSlip?: number;
  motor?: {fallen: boolean; qpFailures: number; overloaded: number; peakRatio: number; jointOverS: number;
    workJ: number; slips: number; slideM: number; supportChanges: number; transported: number};
};

/** Each call returns the actions actually passed to track. Recompute all three
 * components at the native observation, independent of controller dispatch. */
function wheels(plant: Plant, p: Point, heads: ReturnType<typeof headsFor>, body: Body, method: Method) {
  const {seed, steps} = p, {arm, model, raw} = dispatch(p, method);
  const weights = heads.get(model)!, backup = heads.get(raw)!;
  const direct = (x: Observation) => forward(weights, x);
  const rows: Row[] = [];
  const run = (split: Split, start: number, initial: Parameters<typeof track>[2]) => {
    const actor = controller(weights, arm, body, backup);
    const trace: {x: Observation; action: Action; command: ReturnType<typeof drive>}[] = [];
    let lost = 0;
    const result = track(plant, body, initial, (x, ctx) => {
      const action = actor.decide(x, ctx);
      const stop = method !== 'augment' && breaker(ctx, body) !== null;
      const check = stop ? forward(backup, x) : method === 'reflect' ? project(direct, x) : direct(x);
      if (action.some((v, i) => v !== check[i])) throw new Error('wheel action mismatch');
      if (stop) lost++;
      trace.push({x, action, command: drive(body, action)});
      return action;
    });
    const {calls, fallback} = actor.counts();
    if (trace.length !== ticks || fallback !== lost || calls !== (method === 'reflect' ? 2 * ticks - lost : ticks)) {
      throw new Error('wheel calls or fallback mismatch');
    }
    const {pass, progress, error, heading, peak, force, slip} = result;
    rows.push({seed, steps, method, model, raw, body, split, start, pass, progress, error, heading, peak, force,
      wheelSlip: slip, calls, fallback, digest: hash({initial, trace, result})});
  };
  heldOut.forEach((initial, i) => run('wheel-held-out', i, initial));
  if ((method === 'augment' || method === 'tied') && rows.filter(r => r.pass).length !== p.passes[method][body]) {
    throw new Error('original wheel checkpoint failed to replay');
  }
  // Also start from rest on the exact four paired walking poses. Keep these
  // separate from the trainer's twenty wheel orbits and the extra block.
  standard.forEach(([y, yaw], i) => run('standard', i, [y, yaw, 0]));
  if (ids('extra').includes(seed)) extraStarts.forEach(([y, yaw], i) => run('extra', i, [y, yaw, 0]));
  return rows;
}

async function wheelStudy(dir: string, pin: string, points: Point[], repeat?: string) {
  const plant = await native(), rows: Row[] = [];
  try {
    for (const p of points) {
      if (repeat && !edge.includes(p.seed)) continue;
      const heads = headsFor(dir, p);
      for (const body of bodies) for (const method of methods) rows.push(...wheels(plant, p, heads, body, method));
    }
  } finally { plant.free?.(); }
  const path = join(dir, 'wheels.json');
  const script = hashFile(import.meta.path);
  if (!repeat) {
    writeFileSync(path, JSON.stringify({pin, script, rows}), {flag: 'wx'});
    return {rows, digest: hashFile(path)};
  }
  const bytes = readFileSync(path);
  if (digest(bytes) !== repeat) throw new Error('changed wheel archive');
  const saved = JSON.parse(bytes.toString());
  if (saved.pin !== pin || saved.script !== script || hash(saved.rows.filter((r: Row) => edge.includes(r.seed))) !== hash(rows)) {
    throw new Error('changed wheel protocol or cold repeat');
  }
  return {rows: saved.rows as Row[], digest: digest(bytes), repeated: rows.length};
}

async function readWalks(dir: string, pin: string, points: Point[], seed: number, cold: boolean) {
  const lines = createInterface({input: createReadStream(shard(dir, seed, cold))})[Symbol.asyncIterator]();
  const rows: Row[] = [];
  for (const p of points.filter(p => p.seed === seed)) {
    const heads = headsFor(dir, p);
    for (const {method, trial} of trials(p)) {
      const line = await lines.next();
      if (line.done) throw new Error('missing walk for ' + seed);
      const entry = JSON.parse(line.value);
      if (entry.pin !== pin || entry.method !== method) throw new Error('wrong panel or method');
      const run: ReturnType<typeof walk> = entry.row;
      const {outcome: o, digest} = verify(run, trial, heads);
      const {pass, progress, error, heading, peak, force, calls, fallback} = o;
      const {fallen, qpFailures, overloaded, peakRatio, jointOverS, workJ, supportChanges} = o;
      const transported = run.trace.filter(t => t.issued?.why === null).length;
      if (o.initialFailures || !transported) throw new Error('failed initial solve or missing support transport');
      rows.push({seed, steps: p.steps, method, model: trial.model!, raw: trial.raw!, body: trial.body,
        start: trial.start % 4, split: trial.start < 4 ? 'standard' : 'extra',
        pass, progress, error, heading, peak, force, calls, fallback, digest,
        motor: {fallen, qpFailures, overloaded, peakRatio, jointOverS, workJ, supportChanges, transported,
          slips: o.slip.slips, slideM: o.slip.slideM}});
    }
  }
  if (!(await lines.next()).done) throw new Error('extra walk for ' + seed);
  return rows;
}

type Measure = (r: Row) => number;
const pass: Measure = r => +r.pass;
const absError: Measure = r => Math.abs(r.error);
const work: Measure = r => r.motor!.workJ;

function totals(rows: Row[]) {
  const sum = (f: Measure) => rows.reduce((n, r) => n + f(r), 0);
  const max = (f: Measure) => Math.max(...rows.map(f));
  const mean = (f: Measure) => sum(f) / rows.length;
  return {runs: rows.length, passes: sum(pass), maeM: mean(absError), progressM: mean(r => r.progress),
    absHeadingRad: mean(r => Math.abs(r.heading)), peakErrorM: max(r => r.peak), bumps: sum(r => +(r.force > 0)),
    calls: sum(r => r.calls), fallback: sum(r => r.fallback), ...(rows[0]!.motor ? {
      falls: sum(r => +r.motor!.fallen), qpFailures: sum(r => r.motor!.qpFailures), slips: sum(r => r.motor!.slips),
      overloads: sum(r => r.motor!.overloaded), jointOverS: sum(r => r.motor!.jointOverS),
      peakRatio: max(r => r.motor!.peakRatio), meanWorkJ: mean(work), slideM: sum(r => r.motor!.slideM),
      supportChanges: sum(r => r.motor!.supportChanges), transported: sum(r => r.motor!.transported),
    } : {peakSlipRatio: max(r => r.wheelSlip!)})};
}

/** Count matched regressions, never cancel a new fault with a recovery elsewhere. */
export function worse(a: Row, base: Row) {
  if (a.force > 0 && !base.force) return true;
  const x = a.motor, y = base.motor;
  if (!x && !y) return a.wheelSlip! > base.wheelSlip!;
  if (!x || !y) throw new Error('different body readbacks');
  return (x.fallen && !y.fallen) || x.qpFailures > y.qpFailures || x.slips > y.slips ||
    x.overloaded > y.overloaded || x.jointOverS > y.jointOverS;
}

/** Starts within a training seed form one unit in every paired 4096-draw interval. */
export function compare(rows: Row[], body: Platform, steps: number, split: Split) {
  const group = rows.filter(r => r.body === body && r.steps === steps && r.split === split);
  const cohort = ids(split), n = count(split);
  const ordered = (method: Method) => {
    const data = group.filter(r => r.method === method).sort((a, b) => a.seed - b.seed || a.start - b.start);
    if (data.length !== n * cohort.length || data.some((r, i) => r.seed !== cohort[Math.floor(i / n)] ||
        r.start !== i % n || ![r.error, r.heading, r.progress, r.peak, r.force, r.motor?.workJ ?? r.wheelSlip].every(Number.isFinite))) {
      throw new Error('incomplete or invalid paired starts');
    }
    return data;
  };
  const series = (data: Row[], f: Measure) => cohort.map((_, i) =>
    data.slice(i * n, i * n + n).reduce((total, r) => total + f(r), 0) / n);
  const base = ordered('augment'), low = ordered('center30'), source = ordered('center82');
  const results = methods.map(method => {
    const data = ordered(method);
    const delta = (f: Measure, other = base) => interval(series(data, f), series(other, f));
    const regressions = data.filter((r, i) => worse(r, base[i]!)).map(r => [r.seed, r.start]);
    return {method, ...totals(data), regressions, vsAugment: {pass: delta(pass), maeM: delta(absError),
      progressM: delta(r => r.progress), ...(data[0]!.motor && {workJ: delta(work)})},
      vsCenter30: delta(pass, low), vsCenter82: delta(pass, source)};
  });
  return {body, steps, split, seeds: cohort.length, results};
}

export function earlyBenefit(bounds: number[], faults: number) {
  return (bounds.length === 2 || bounds.length === 4) && bounds.every(x => Number.isFinite(x) && x > .20) && faults === 0;
}

/** Held-out check of the motivating direction-of-miss observation. Sample each
 * model once for mean bias, then count each missed start for sign agreement. */
function direction(points: Point[], rows: Row[], steps: number, split: Split) {
  const data = rows.filter(r => r.method === 'augment' && r.steps === steps && r.split === split);
  const misses = data.filter(r => !r.pass);
  const residuals = new Map(points.filter(p => p.steps === steps && ids(split).includes(p.seed))
    .map(p => [p.seed, p.edits.center30.bias]));
  return {steps, split, runs: data.length, misses: misses.length,
    sameSign: misses.filter(r => r.error * residuals.get(r.seed)! > 0).length,
    meanAbsBiasRad: [...residuals.values()].reduce((s, v) => s + Math.abs(v), 0) / residuals.size};
}

async function analyze(dir: string, pin: string, points: Point[], wheelPin: string) {
  const wheel = await wheelStudy(dir, pin, points, wheelPin);
  const rows: Row[] = [], repeats = [];
  for (const seed of panel) {
    const data = await readWalks(dir, pin, points, seed, false);
    if (edge.includes(seed)) {
      const cold = await readWalks(dir, pin, points, seed, true);
      if (hash(data) !== hash(cold)) throw new Error('changed cold walk ' + seed);
      repeats.push({seed, runs: data.length, digest: hash(data)});
    }
    rows.push(...data);
  }
  const groups = stages.flatMap(steps => (['standard', 'extra'] as const).flatMap(split =>
    (['g1', 'optimus', ...bodies] as const).map(body =>
      compare(body === 'g1' || body === 'optimus' ? rows : wheel.rows, body, steps, split)))
    .concat(bodies.map(body => compare(wheel.rows, body, steps, 'wheel-held-out'))));
  const early = methods.slice(1).map(method => {
    const cells = groups.map(g => ({...g, r: g.results.find(r => r.method === method)!}));
    const main = cells.filter(c => c.steps === 96 && c.split === 'standard');
    const lower = (c: typeof cells[number]) => c.r.vsAugment.pass.low;
    const walker = (c: typeof cells[number]) => c.body === 'g1' || c.body === 'optimus';
    const faults = cells.reduce((n, c) => n + c.r.regressions.length, 0);
    const walkerFaults = cells.filter(walker).reduce((n, c) => n + c.r.regressions.length, 0);
    return {method, faults, walkerFaults, bothWalkers: earlyBenefit(main.filter(walker).map(lower), walkerFaults),
      allFourBodies: earlyBenefit(main.map(lower), faults)};
  });
  const bias = stages.flatMap(steps => (['standard', 'extra'] as const).map(split => direction(points, rows, steps, split)));
  return {pin, script: hashFile(import.meta.path), promoted: false, reality: 'no-claim', wheelDigest: wheel.digest,
    wheels: wheel.rows.length, wheelRepeats: wheel.repeated, walks: rows.length, walkDigest: hash(rows), repeats, bias, early, groups};
}

if (import.meta.main) {
  const [op, dir, pin, wheelPin, ...extra] = process.argv.slice(2);
  if (!dir || !pin || extra.length || (op === 'wheels' ? wheelPin !== undefined : op !== 'analyze' || !wheelPin)) {
    throw new Error('expected wheels DIR PIN or analyze DIR PIN WHEELS_BLAKE3');
  }
  const points = open(dir, pin);
  if (op === 'wheels') {
    const result = await wheelStudy(dir, pin, points);
    console.log(JSON.stringify({pin, wheels: result.rows.length, digest: result.digest}));
  } else await writeAnalysis(await analyze(dir, pin, points, wheelPin!));
}
