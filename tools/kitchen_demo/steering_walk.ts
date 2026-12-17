/** Frozen steering_study heads on the kitchen's articulated walkers.
 * bun tools/kitchen_demo/steering_walk.ts SOURCE RUNS_BLAKE3 OUT controls
 * Repeat with each training seed in place of controls, then with analyze.
 * Use analyze-v1 for the original trunk-only files from 598c4c70.
 * OUT is a fresh directory. Each shard gets its own exclusive file.
 */
import {appendFileSync, mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import type {KitchenWorldBindings} from '../../web/src/kitchen/frankensim_world';
import {WorldFleet, WORLD_SETTLE_S, WORLD_SUBSTEP_S, type WorldRobotReading} from '../../web/src/kitchen/world_fleet';
import {worldRobotModels} from '../../web/src/kitchen/world_models';
import {breaker, centreline, digest, forward, project, reload, type Action, type Arm, type Observation} from './steering_policy';
import {arms, clipLength, seeds, summarize, interval, type Point} from './steering_results';
import {controller, drive, teacher} from './steering_study';
import {sample, transport, type Mode, type Soles, type Walker} from './steering_support';

const walkers = ['g1', 'optimus'] as const;
type Method = Arm | 'zero' | 'teacher';
type Condition = 'dry' | 'wet' | 'load';
const checkpoints = [96, 768];
const starts = [[.28, .20], [-.28, -.20], [.60, -.12], [-.60, .12]] as const;
export const extraStarts = [[.42, .10], [-.42, -.10], [.70, -.16], [-.70, .16]] as const;
const courses = [...starts, ...extraStarts];
const x0 = 10, y0 = 12, hz = 30, horizon = 16 * hz, loadTick = 2 * hz;
const wet = {id: 'left', bounds: [x0 + .1, y0, x0 + 2, y0 + 1.4], mu: .28, outer: .03, width: .06, smooth: true} as const;
const world = join(import.meta.dir, '../../web/static/kitchen/world/frob_kitchen_world');
const jsonHash = (x: unknown) => digest(JSON.stringify(x));
// Pin the source *protocol*, including code, physics, teacher, signs and
// held-out orbits. The caller separately pins the actual run and weights.
const sourceProtocol = 'ac325d780ed1c17ea59334c654305fa26017b6ce6a7b4e544b1fbf3177f083f7';

export async function bindings(): Promise<KitchenWorldBindings> {
  const b = await import(world + '.js');
  b.initSync({module: new WebAssembly.Module(readFileSync(world + '_bg.wasm'))});
  return b;
}

export function source(dir: string, expected: string) {
  const data = readFileSync(join(dir, 'runs.jsonl'));
  if (digest(data) !== expected) throw new Error('changed source run');
  const events = data.toString().trim().split('\n').map(line => JSON.parse(line));
  const first = events[0];
  if (first.kind !== 'setup' || first.identity !== sourceProtocol || jsonHash(first.protocol) !== sourceProtocol ||
      first.protocol.hashes.some(([path, id]: string[]) => digest(readFileSync(join(import.meta.dir, path!))) !== id)) {
    throw new Error('changed training protocol or implementation');
  }
  const points = events.filter(e => e.kind === 'point') as Point[];
  const summary = summarize(points), last = events.at(-1);
  if (last.kind !== 'comparison' || last.controlsOk !== true || jsonHash(last.comparisons) !== jsonHash(summary)) {
    throw new Error('unverified training run');
  }
  const heads = new Map<string, Float64Array>();
  for (const p of points) {
    if (!checkpoints.includes(p.steps) || p.arm === 'paired') continue;
    const name = [p.seed, p.arm, p.steps / clipLength].join('-') + '.safetensors';
    heads.set(p.model, reload(readFileSync(join(dir, name)), p.model));
  }
  const id = (seed: number, steps: number, arm: Arm) => {
    const point = points.find(p => p.seed === seed && p.steps === steps && p.arm === arm);
    if (!point || !heads.has(point.model)) throw new Error('missing source checkpoint');
    return point.model;
  };
  return {expected, id, heads};
}
type Archive = ReturnType<typeof source>;

export function sense(r: Pick<WorldRobotReading, 'station' | 'yaw' | 'vxBody'>): Observation {
  return [(y0 - r.station[1]) * Math.cos(r.yaw) - 1.15 * Math.sin(r.yaw), r.vxBody];
}

/** Ackermann is the *source planner's* steering convention. No symmetry
 * assumption about leg joints, support phases, or a robot's dynamics.
 * Scale the twist as a unit into control.rs::follow_request's turning
 * envelope. The underlying biped still applies its own slew and gait. */
export function twist(a: Action) {
  const {vx, omega} = drive('ackermann', a);
  const scale = 1 / Math.max(1, Math.abs(omega) / .50, vx / .30 + Math.abs(omega));
  return {vx: scale * vx, omega: scale * omega};
}

// Native control advances in 4 ms periods. Round deadlines, not each dt.
export const elapsed = (tick: number) => Math.round(tick / (hz * WORLD_SUBSTEP_S)) * WORLD_SUBSTEP_S;

export interface Trial {
  body: Walker;
  start: number;
  condition: Condition;
  arm: Method;
  seed: number;
  steps: number;
  model: string | null;
  raw: string | null;
  frame?: Mode;
}

export function schedule(id: Archive['id'], shard: string): Trial[] {
  const rows: Trial[] = [];
  const seed = shard === 'controls' ? seeds[0]! : Number(shard);
  if (!seeds.includes(seed)) throw new Error('unknown training seed');
  for (const body of walkers) {
    const learned = (arm: Arm, steps: number, start: number, condition: Condition) =>
      rows.push({body, start, condition, arm, seed, steps, model: id(seed, steps, arm), raw: id(seed, steps, 'raw')});
    if (shard === 'controls') {
      for (const start of starts.keys()) for (const arm of ['zero', 'teacher'] as const) {
        rows.push({body, start, condition: 'dry', arm, seed: 0, steps: 0, model: null, raw: null});
      }
      for (const c of ['wet', 'load'] as const) for (const a of ['raw', 'paired', 'tied'] as const) learned(a, 768, 0, c);
    } else {
      for (const steps of checkpoints) for (const start of starts.keys()) for (const arm of arms) learned(arm, steps, start, 'dry');
    }
  }
  return rows;
}

const support = (r: WorldRobotReading) => r.controller.feet.map(f => [Number(f.stance), f.fz, ...f.at]);
const pose = (r: WorldRobotReading) => [...r.station, r.yaw, r.vxBody];
const cpu = () => { const {user, system} = process.cpuUsage(); return user + system; };
const passed = (progress: number, error: number, heading: number, peak: number, force: number, fallen: boolean) =>
  progress >= 3 && Math.abs(error) <= .07 && Math.abs(heading) <= .08 && peak <= 1.3 && force === 0 && !fallen;

// A candidate may drive the real episode. verify() always replays the
// declared weights independently, even when the controller is replaced.
export function walk(b: KitchenWorldBindings, trial: Trial, heads: Archive['heads'], ticks = horizon,
  makeController: typeof controller = controller) {
  const {body, condition, start, arm, model, raw} = trial;
  const [offset, yaw] = courses[start]!;
  const ctx = centreline('ackermann');
  if (condition === 'wet') ctx.terrain = 'patch';
  const original = raw ? heads.get(raw) : undefined;
  const weights = model ? heads.get(model) : undefined;
  if (arm !== 'teacher' && arm !== 'zero' && (!weights || !original)) throw new Error('missing head');
  const actor = arm === 'teacher' || arm === 'zero' ? null : makeController(weights!, arm, 'ackermann', original!);
  const begin = cpu();
  let clock = WORLD_SETTLE_S, span = 0;
  const fleet = new WorldFleet(b, worldRobotModels(), null, {
    floorZones: condition === 'wet' ? [wet] : [], torqueReadback: true, slipReadback: true,
  }, (w, _id, _archetype, duration) => { clock = w.time(); span += duration; });
  try {
    fleet.sync([{id: body, archetype: body, x: x0, y: y0 + offset, yaw}], []);
    let r = fleet.read(body)!;
    const initial = pose(r), initialFailures = r.controller.qpFailures;
    let reference: Soles | undefined;
    let peak = Math.max(Math.abs(offset), Math.abs(r.station[1] - y0)), fallen = r.fallen;
    let firstFallback: number | null = null, supportChanges = 0;
    const trace = [];
    for (let k = 0; k < ticks; k++) {
      if (condition === 'load' && k === loadTick) {
        fleet.payload(body, 1.2, .12);
        ctx.payloadY = .12;
      }
      if (r.bumper.sinceSpawn.peakN > 0) ctx.contact = 'bumper';
      const before = pose(r), feet = support(r), input = sense(r);
      const reason = breaker(ctx, 'ackermann'), t0 = clock;
      const action: Action = arm === 'teacher' ? teacher(input) : arm === 'zero' ? [0, 0, 0] : actor!.decide(input, ctx);
      if (reason && (arm === 'paired' || arm === 'tied')) firstFallback ??= k;
      const request = twist(action);
      const soles = trial.frame && sample(fleet, body, r);
      const issued = trial.frame && soles && transport(trial.frame, request, reason,
        yaw, reference ??= soles, soles, t0, r.yaw, feet);
      fleet.command(body, issued?.vx ?? request.vx, issued?.vy ?? 0, request.omega);
      fleet.step(elapsed(k + 1) - elapsed(k));
      r = fleet.read(body)!;
      if (Math.abs(clock - WORLD_SETTLE_S - elapsed(k + 1)) > 1e-8 || Math.abs(span - elapsed(k + 1)) > 1e-8) {
        throw new Error('native clock drift');
      }
      const after = pose(r);
      if (![clock, span, ...before, ...input, ...feet.flat(), ...after].every(Number.isFinite)) throw new Error('nonfinite step');
      if (r.controller.feet.some((f, i) => Number(f.stance) !== feet[i]![0])) supportChanges++;
      fallen ||= r.fallen;
      peak = Math.max(peak, Math.abs(r.station[1] - y0));
      trace.push({k, t0, before, feet, input, reason, action, request, ...(issued && {soles, issued}), t1: clock, after,
        force: r.bumper.sinceSpawn.peakN, fallen: r.fallen});
    }
    const joints = Object.values(r.torque!);
    if (!joints.length || !r.slip) throw new Error('missing physical readback');
    const progress = r.station[0] - x0, error = r.station[1] - y0, heading = r.yaw, force = r.bumper.sinceSpawn.peakN;
    const pass = passed(progress, error, heading, peak, force, fallen);
    const outcome = {initial, pass, progress, error, heading, peak, force, fallen, supportChanges,
      stepsTaken: r.controller.stepsTaken, initialFailures, qpFailures: r.controller.qpFailures - initialFailures,
      slip: r.slip, workJ: joints.reduce((n, j) => n + j.energyJ, 0), peakRatio: Math.max(...joints.map(j => j.peakRatio)),
      jointOverS: joints.reduce((n, j) => n + j.overS, 0), overloaded: joints.filter(j => j.overS > 0).length,
      firstFallback, ...(actor?.counts() ?? {calls: 0, fallback: 0})};
    return {trial, outcome, cpuUs: cpu() - begin, trace, digest: jsonHash({trial, outcome, trace})};
  } finally {
    fleet.dispose();
  }
}

type Run = ReturnType<typeof walk>;
type Result = Omit<Run, 'trace'>;

// Replay policy calls from the pre-step samples only, outside the timed
// episode. A fallback must match raw on the very sample that invalidated it.
export function verify(row: Run, trial: Trial, heads: Archive['heads'], ticks = horizon): Result {
  const {outcome: o, trace, cpuUs} = row;
  if (jsonHash(trial) !== jsonHash(row.trial) || trace.length !== ticks || !(cpuUs > 0 && Number.isFinite(cpuUs)) ||
      row.digest !== jsonHash({trial, outcome: o, trace})) throw new Error('unpaired or changed walk');
  if (![o.progress, o.error, o.heading, o.peak, o.force, o.qpFailures, o.workJ, o.peakRatio, o.jointOverS,
    o.overloaded, o.slip.slips, o.slip.stances, o.slip.slideM].every(Number.isFinite)) throw new Error('invalid readback');
  const ctx = centreline('ackermann');
  if (trial.condition === 'wet') ctx.terrain = 'patch';
  let before = o.initial, first: number | null = null, fallback = 0;
  const [offset, yaw] = courses[trial.start]!;
  let peak = Math.max(Math.abs(offset), Math.abs(before[1]! - y0));
  const reference = trace[0]?.soles;
  const head = (x: Observation) => forward(heads.get(trial.model!)!, x);
  for (const [k, t] of trace.entries()) {
    if (t.k !== k || !Number.isFinite(t.t0) || !Number.isFinite(t.t1) ||
        Math.abs(t.t0 - WORLD_SETTLE_S - elapsed(k)) > 1e-8 || Math.abs(t.t1 - WORLD_SETTLE_S - elapsed(k + 1)) > 1e-8 ||
        t.before.length !== 4 || t.after.length !== 4 || !t.after.every(Number.isFinite) ||
        t.before.some((v, i) => v !== before[i]) || t.feet.length !== 2 ||
        t.feet.some(f => f.length !== 4 || !f.every(Number.isFinite))) throw new Error('unaligned native trace');
    if (trial.condition === 'load' && k === loadTick) ctx.payloadY = .12;
    const x = sense({station: [before[0]!, before[1]!], yaw: before[2]!, vxBody: before[3]!});
    const reason = breaker(ctx, 'ackermann');
    let action: Action;
    if (reason && (trial.arm === 'paired' || trial.arm === 'tied')) {
      fallback++;
      first ??= k;
      action = forward(heads.get(trial.raw!)!, x);
    } else if (trial.arm === 'zero') action = [0, 0, 0];
    else if (trial.arm === 'teacher') action = teacher(x);
    else action = trial.arm === 'paired' ? project(head, x) : head(x);
    if (t.reason !== reason || jsonHash([t.input, t.action, t.request]) !== jsonHash([x, action, twist(action)])) {
      throw new Error('mismatched sensor, context or actuation');
    }
    if (trial.frame) {
      if (!reference || reference.body !== trial.body || !t.soles || !t.issued ||
          Math.abs(reference.time - WORLD_SETTLE_S) > 1e-8 ||
          jsonHash(t.issued) !== jsonHash(transport(trial.frame, t.request, reason, yaw,
            reference, t.soles, t.t0, before[2]!, t.feet))) throw new Error('unverified support command');
    } else if (t.issued || t.soles) throw new Error('unexpected support command');
    if (t.force > 0) ctx.contact = 'bumper';
    peak = Math.max(peak, Math.abs(t.after[1]! - y0));
    before = t.after;
  }
  const expectedCalls = trial.model === null ? 0 : trial.arm === 'paired' ? 2 * ticks - fallback : ticks;
  if (o.firstFallback !== first || o.fallback !== fallback || o.calls !== expectedCalls ||
      (trial.condition === 'wet' && trace[0]!.reason !== 'terrain') ||
      (trial.condition === 'load' && ticks > loadTick && trace[loadTick]!.reason !== 'payload')) {
    throw new Error('inconsistent context or calls');
  }
  if (o.progress !== before[0]! - x0 || o.error !== before[1]! - y0 || o.heading !== before[2] ||
      o.peak !== peak || o.force !== trace.at(-1)!.force || (trace.some(t => t.fallen) && !o.fallen) ||
      o.pass !== passed(o.progress, o.error, o.heading, peak, o.force, o.fallen)) {
    throw new Error('unmatched final truth');
  }
  return {trial, outcome: o, digest: row.digest, cpuUs};
}

export function matched(trials: Trial[], rows: Run[], heads: Archive['heads'], ticks = horizon) {
  if (rows.length !== trials.length) throw new Error('incomplete shard');
  return trials.map((t, i) => verify(rows[i]!, t, heads, ticks));
}

export function setup(archive: Pick<Archive, 'expected'>) {
  const models = worldRobotModels();
  const robotIds = walkers.map(id => ({id, urdf: digest(models[id]!.urdf), physical: jsonHash(models[id])}));
  const hashes = ['steering_walk.ts', '../../web/src/kitchen/world_fleet.ts', '../../web/src/kitchen/floor_zones.ts',
    '../../web/src/kitchen/frankensim_world.ts'].map(file => [file, digest(readFileSync(join(import.meta.dir, file)))]);
  return {source: archive.expected, sourceProtocol, robotIds, hashes, wasm: digest(readFileSync(world + '_bg.wasm')),
    glue: digest(readFileSync(world + '.js')), bun: Bun.version, starts, hz, horizon, checkpoints, loadTick, wet};
}

function totals(set: Result[]) {
  const sum = (f: (o: Run['outcome']) => number) => set.reduce((n, r) => n + f(r.outcome), 0);
  return {runs: set.length, passes: sum(o => +o.pass), meanErrorM: sum(o => Math.abs(o.error)) / set.length,
    meanProgressM: sum(o => o.progress) / set.length, meanWorkJ: sum(o => o.workJ) / set.length,
    falls: sum(o => +o.fallen), impacts: sum(o => +(o.force > 0)), qpFailures: sum(o => o.qpFailures),
    overloads: sum(o => o.overloaded), jointOverS: sum(o => o.jointOverS),
    peakRatio: Math.max(...set.map(r => r.outcome.peakRatio)), supportChanges: sum(o => o.supportChanges),
    slips: sum(o => o.slip.slips), stances: sum(o => o.slip.stances), slideM: sum(o => o.slip.slideM),
    calls: sum(o => o.calls), fallback: sum(o => o.fallback), cpuUs: set.reduce((n, r) => n + r.cpuUs, 0)};
}

function compare(rows: Result[]) {
  return walkers.map(body => {
    const dry = rows.filter(r => r.trial.body === body && r.trial.condition === 'dry');
    const controls = (arm: Method) => totals(dry.filter(r => r.trial.arm === arm));
    const changes = rows.filter(r => r.trial.body === body && r.trial.condition !== 'dry')
      .map(({trial, outcome}) => ({trial, outcome}));
    const contrasts = checkpoints.flatMap(steps => {
      const set = (arm: Arm) => dry.filter(r => r.trial.arm === arm && r.trial.steps === steps);
      const perSeed = (arm: Arm) => seeds.map(seed => totals(set(arm).filter(r => r.trial.seed === seed)));
      const delta = (arm: Arm, other: Arm) => {
        const x = perSeed(arm), y = perSeed(other);
        return {passRate: interval(x.map(v => v.passes / v.runs), y.map(v => v.passes / v.runs)),
          absErrorM: interval(x.map(v => v.meanErrorM), y.map(v => v.meanErrorM))};
      };
      return arms.map(arm => ({steps, arm, ...totals(set(arm)), vsRaw: delta(arm, 'raw'), vsAugment: delta(arm, 'augment')}));
    });
    return {body, zero: controls('zero'), teacher: controls('teacher'), changes, contrasts};
  });
}

if (import.meta.main) {
  const [dir, expected, out, shard] = process.argv.slice(2);
  const shards = ['controls', ...seeds.map(String)];
  if (!dir || !expected || !out || !shard || ![...shards, 'analyze', 'analyze-v1'].includes(shard)) {
    throw new Error('Usage: bun steering_walk.ts SOURCE RUNS_BLAKE3 OUT controls|SEED|analyze|analyze-v1');
  }
  const archive = source(dir, expected), current = setup(archive);
  // Only the original evaluator's exact digest is accepted for v1. World,
  // source, body, seed order and replay validation stay identical.
  const protocol = shard === 'analyze-v1' ? {...current, hashes: [
    ['steering_walk.ts','a5b3d6b2a20f9ecac6614f7e86401d5fb44bfb5241647b48b587d95577b57557'],
    ...current.hashes.slice(1),
  ]} : current;
  const file = (name: string) => join(out, 'walk-' + name + '.jsonl');
  if (shard === 'analyze' || shard === 'analyze-v1') {
    const rows = shards.flatMap(name => {
      const [record, ...runs] = readFileSync(file(name), 'utf8').trim().split('\n').map(line => JSON.parse(line));
      if (jsonHash(record) !== jsonHash(protocol)) throw new Error('shard protocol mismatch');
      return matched(schedule(archive.id, name), runs, archive.heads);
    });
    console.log(JSON.stringify({protocol, runs: rows.length, digest: jsonHash(rows.map(r => r.digest)), results: compare(rows)}));
  } else {
    mkdirSync(out, {recursive: true});
    const b = await bindings();
    writeFileSync(file(shard), JSON.stringify(protocol) + '\n', {flag: 'wx'});
    for (const t of schedule(archive.id, shard)) {
      const row = walk(b, t, archive.heads);
      const result = verify(row, t, archive.heads);
      appendFileSync(file(shard), JSON.stringify(row) + '\n');
      console.log(JSON.stringify(result));
    }
  }
}
