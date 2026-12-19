/** bun tools/kitchen_demo/steering_study.ts run NEW_DIRECTORY
 * bun tools/kitchen_demo/steering_study.ts replay DIRECTORY RUNS_BLAKE3
 * Supervised lane tracking on the shipped Rust/WASM kitchen chassis. */
import {execFileSync} from 'node:child_process';
import {appendFileSync, mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {initKitchenWasm, type KitchenWasmBindings} from '../../web/src/kitchen/badas_edge';
import {ARCHETYPE_CATALOG} from '../../web/src/kitchen/frankensim_physics';
import {breaker, centreline, defect, digest, epochs, forward, freeze, initial, learn, project, reload, rng, tie, width, withSteeringBias,
  type Action, type Arm, type Body, type Context, type Observation, type Sample} from './steering_policy';
import {arms, bodies, clipLength, clips, seeds, summarize, target, tests, ticks, type Point} from './steering_results';

type Plant = InstanceType<KitchenWasmBindings['WasmKitchenPhysics']>;
type Start = [offsetM: number, yawRad: number, speedMps: number];
type Policy = (x: Observation, ctx: Context) => Action;
const reference = ARCHETYPE_CATALOG.ackermann!.wheelbase_m;
const hz = 30, lookahead = 1.15, maxSteer = .52;
const unsigned: Start[] = [
  [.13, .22, .3], [.26, -.28, .93], [.37, .08, .67], [.41, -.16, .51], [.45, .32, 0],
  [.54, -.31, .22], [.62, .11, .85], [.71, -.2, .39], [.79, .25, .62], [.88, -.12, .1],
];
export const heldOut = unsigned.flatMap(([y, a, v]): Start[] => [[y, a, v], [-y, -a, v]]);

export function validateSplit(train: Start[], test: Start[]) {
  // Hold out the entire reflection orbit, including the unobserved twin.
  const orbit = ([y, yaw, v]: Start) => [Math.abs(y), y < 0 ? -yaw : y === 0 ? Math.abs(yaw) : yaw, v].join('/');
  const held = new Set(test.map(orbit));
  if (train.some(row => held.has(orbit(row))) || new Set(train.map(orbit)).size !== train.length ||
      new Set(test.map(row => row.join('/'))).size !== test.length ||
      ![...train, ...test].every(row => row.length === 3 && row.every(Number.isFinite))) {
    throw new Error('invalid or overlapping start orbits');
  }
}

export async function native() {
  const bindings = await initKitchenWasm();
  if (!bindings?.WasmKitchenPhysics) throw new Error('Kitchen Rust/WASM required');
  return new bindings.WasmKitchenPhysics();
}

const clamp = (v: number, low: number, high: number) => Math.max(low, Math.min(high, v));

/** Pure pursuit at a fixed lookahead. The learner sees only the two
 * observations, never the teacher's pose, course or desired output. */
export function teacher([y, v]: Observation): Action {
  return [clamp(Math.atan2(2 * reference * y, lookahead ** 2), -maxSteer, maxSteer),
    .82 - .15 * Math.min(Math.abs(y), 1), Math.max(0, .4 * (v - .82))];
}

export function drive(body: Body, [steering, throttle, brake]: Action) {
  if (![steering, throttle, brake].every(Number.isFinite)) throw new Error('invalid action');
  const s = ARCHETYPE_CATALOG[body]!;
  const v = clamp(clamp(throttle, 0, 1) - clamp(brake, 0, 1), 0, s.max_speed_mps);
  // Convert curvature to a twist. Saturate both wheels by the same factor
  // on the differential drive so a saturated wheel cannot change curvature.
  const yaw = clamp(v * Math.tan(clamp(steering, -maxSteer, maxSteer)) / reference, -s.max_omega_rps, s.max_omega_rps);
  const wheelPeak = v + Math.abs(yaw) * s.track_width_m / 2;
  const scale = body === 'diff-drive' && wheelPeak > s.max_speed_mps ? s.max_speed_mps / wheelPeak : 1;
  return {vx: scale * v, omega: scale * yaw};
}

export function controller(w: Float64Array, arm: Arm, body: Body, raw: Float64Array) {
  let calls = 0, fallback = 0;
  const h = new Float64Array(width);
  const head = (x: Observation) => { calls++; return forward(w, x, h); };
  const decide: Policy = (x, ctx) => {
    const lost = breaker(ctx, body);
    if (lost && (arm === 'paired' || arm === 'tied')) {
      fallback++;
      calls++;
      return forward(raw, x, h);
    }
    return arm === 'paired' ? project(head, x) : head(x);
  };
  return {decide, counts: () => ({calls, fallback})};
}

/** Use the same body layout and two native substeps as lie_fleet. No
 * high-level navigation servo can complete the task on the learner's behalf. */
export function track(plant: Plant, body: Body, start: Start, policy: Policy, patch = false, horizon = ticks,
  observe?: (tick: WheelTick) => void) {
  const s = ARCHETYPE_CATALOG[body]!, ctx = centreline(body);
  const x0 = 6.4, y0 = patch ? 7.2 : 14; // native spill edge runs along y=7.20
  if (patch) ctx.terrain = 'patch';
  plant.clear_state();
  const state = Float64Array.of(1, x0, y0 + start[0], start[1], start[2], 0, 0,
    Math.max(s.hull_half_len_m, s.wheelbase_m * .48), Math.max(s.hull_half_wid_m, s.track_width_m * .52),
    s.mass_kg, s.inertia_zz_kgm2, s.wheelbase_m, s.track_width_m, s.com_height_m,
    x0 + 4, y0, 0, 0, 0, 0, s.stall_torque_nm / (s.wheel_radius_m * s.mass_kg));
  let peak = Math.abs(start[0]), force = 0, slip = 0, split = 0, minMu = Infinity;
  for (let t = 0; t < horizon; t++) {
    const yaw = state[3]!;
    const lateral = (y0 - state[2]!) * Math.cos(yaw) - lookahead * Math.sin(yaw);
    const input: Observation = [lateral, state[4]!];
    const action = policy(input, ctx);
    const cmd = drive(body, action);
    state[17] = cmd.vx;
    state[19] = cmd.omega;
    for (let sub = 0; sub < 2; sub++) {
      const out = plant.step_fleet(30, 30, .5 / hz, patch, state);
      if (out.length !== 30 || !out.every(Number.isFinite)) throw new Error('invalid native transition');
      state.set(out.subarray(0, 6), 1);
      peak = Math.max(peak, Math.abs(state[2]! - y0));
      force = Math.max(force, out[21]!);
      slip = Math.max(slip, out[9]!);
      minMu = Math.min(minMu, out[10]!);
      split = Math.max(split, Math.abs(out[15]! - out[16]!), Math.abs(out[17]! - out[18]!));
      if (force > 0) ctx.contact = 'bumper';
    }
    observe?.({t, input, action, ctx: {...ctx}, cmd, force, split, slip});
  }
  const progress = state[1]! - x0, error = state[2]! - y0, heading = state[3]!;
  const pass = progress >= 3 && Math.abs(error) <= .07 && Math.abs(heading) <= .08 && peak <= 1.3 && force === 0;
  return {pass, progress, error, heading, peak, force, slip, minMu, split};
}

const cpu = () => { const {user, system} = process.cpuUsage(); return user + system; };
const count = (rows: {pass: boolean}[]) => rows.filter(r => r.pass).length;

/** The exact input and twist just consumed by both physics substeps.
 * Force, grip split and slip are inclusive peaks through this command. */
export interface WheelTick {
  t: number; input: Observation; action: Action; ctx: Context;
  cmd: ReturnType<typeof drive>; force: number; split: number; slip: number;
}

export function demonstrations(plant: Plant, seed: number, body: Body = 'ackermann',
  observe?: (clip: number, tick: WheelTick) => void) {
  const random = rng(seed ^ 0x93cf0);
  const starts = Array.from({length: clips.at(-1)!}, (): Start =>
    [1.8 * (random() - .5), .7 * (random() - .5), random() * 1.1]);
  validateSplit(starts, heldOut);
  const startTime = cpu();
  return starts.map((start, clip) => {
    const samples: Sample[] = [];
    const trajectory = track(plant, body, start, input => {
      const label = teacher(input);
      samples.push({input, label});
      return label;
    }, false, clipLength, observe && (row => observe(clip, row)));
    if (trajectory.split !== 0 || trajectory.force > 0) throw new Error('asymmetric training trajectory');
    return {samples, start, cpu_us: cpu() - startTime};
  });
}

function evaluate(plant: Plant, w: Float64Array, arm: Arm, raw: Float64Array, patch = false) {
  return bodies.map(body => {
    const actor = controller(w, arm, body, raw);
    const runs = heldOut.map(start => track(plant, body, start, actor.decide, patch));
    const {calls, fallback} = actor.counts();
    if (calls !== tests * ticks * (arm === 'paired' && !patch ? 2 : 1) ||
      fallback !== (patch && (arm === 'paired' || arm === 'tied') ? ticks * tests : 0)) {
      throw new Error('unexpected inference or symmetry fallback count');
    }
    return {body, calls, fallback, passed: count(runs), runs};
  });
}

type Emit = (event: object) => void;
const log: Emit = event => console.log(JSON.stringify(event));
const modelName = (seed: number, arm: Arm, n: number) => [seed, arm === 'paired' ? 'raw' : arm, n].join('-') + '.safetensors';

export function audit(w: Float64Array, arm: 'paired' | 'raw', emit?: Emit) {
  const random = rng(934601);
  const raw = controller(w, 'raw', 'ackermann', w), candidate = controller(w, arm, 'ackermann', w);
  const ctx = centreline('ackermann');
  let rawMax = 0, projectedMax = 0;
  for (let pair = 0; pair < 1000; pair++) {
    const y = random() * 1.5, v = random() * 1.15;
    const a = raw.decide([y, v], ctx), b = raw.decide([-y, v], ctx);
    const u = candidate.decide([y, v], ctx), z = candidate.decide([-y, v], ctx);
    rawMax = Math.max(rawMax, defect(a, b));
    projectedMax = Math.max(projectedMax, defect(u, z));
    emit?.({kind: 'pair', pair, y, v, raw: [a, b], projected: [u, z], raw_defect: defect(a, b), defect: defect(u, z)});
  }
  if (projectedMax >= 1e-14 || candidate.counts().calls !== 4000) throw new Error('paired inference bypassed');
  return {rawMax, projectedMax, pairs: 1000, raw_calls: raw.counts().calls, projected_calls: candidate.counts().calls};
}

function controls(plant: Plant, seed: number, data: Sample[][], raw: Float64Array, tied: Float64Array) {
  const random = rng(seed ^ 0x9184), shuffled = initial(seed);
  const labels = data.flat().map(s => s.label);
  for (let i = labels.length - 1; i > 0; i--) {
    const j = Math.floor(random() * (i + 1));
    [labels[i], labels[j]] = [labels[j]!, labels[i]!];
  }
  for (const clip of data) learn(shuffled, clip.map(s => ({...s, label: labels.pop()!})), 'raw');
  const zero = new Float64Array(raw.length), start = initial(seed);
  const untrainedTied = start.slice();
  tie(untrainedTied);
  const biased = withSteeringBias(raw, .3);
  const negative = {
    zero: evaluate(plant, zero, 'raw', zero),
    random: evaluate(plant, start, 'raw', start),
    random_tied: evaluate(plant, untrainedTied, 'tied', start),
    random_paired: evaluate(plant, start, 'paired', start),
    shuffled: evaluate(plant, shuffled, 'raw', shuffled),
  };
  const patch = {
    raw: evaluate(plant, raw, 'raw', raw, true),
    paired: evaluate(plant, raw, 'paired', raw, true),
    tied: evaluate(plant, tied, 'tied', raw, true),
  };
  const patchOk = patch.raw.every((r, i) => r.runs.some(t => t.split > .01 && t.slip > 0) &&
    [patch.tied[i]!, patch.paired[i]!].every(a => JSON.stringify(a.runs) === JSON.stringify(r.runs)));
  const planted = {before: evaluate(plant, biased, 'raw', biased), after: evaluate(plant, biased, 'paired', biased),
    measurement: audit(biased, 'paired')};
  const valid = Object.values(negative).every(rows => rows.every(r => r.passed < tests * target)) && patchOk &&
    planted.measurement.rawMax > .01 && planted.before.some((r, i) =>
      r.runs.some((t, j) => Math.abs(t.error - planted.after[i]!.runs[j]!.error) > .01));
  return {kind: 'control', seed, valid, negative, patch, patchOk, planted};
}

/** Collect once per seed. Each arm is charged the same prefix of native
 * demonstrations. P pays for N training, but never gets a fresh fit. */
export function train(plant: Plant, seed: number, save: (name: string, bytes: Buffer) => void, emit: Emit) {
  const demos = demonstrations(plant, seed);
  const initialW = initial(seed);
  const heads = {raw: initialW, augment: initialW.slice(), tied: initialW.slice(), paired: initialW};
  tie(heads.tied);
  const trainUs = {raw: 0, augment: 0, tied: 0, paired: 0};
  const testUs = {...trainUs}, testCalls = {...trainUs};
  const rows: Point[] = [];
  for (let n = 1; n <= demos.length; n++) {
    const clip = demos[n - 1]!;
    for (const arm of arms) {
      if (arm === 'paired') { trainUs.paired = trainUs.raw; continue; }
      const before = cpu();
      learn(heads[arm], clip.samples, arm);
      trainUs[arm] += cpu() - before;
    }
    const index = clips.indexOf(n);
    if (index < 0) continue;
    // Rotate evaluation order across seeds/checkpoints to share JIT warmup.
    for (let i = 0; i < arms.length; i++) {
      const arm = arms[(seeds.indexOf(seed) + index + i) % arms.length]!;
      const model = freeze(heads[arm]);
      if (arm !== 'paired') save(modelName(seed, arm, n), model.bytes);
      const before = cpu();
      const results = evaluate(plant, reload(model.bytes, model.id), arm, heads.raw);
      testUs[arm] += cpu() - before;
      testCalls[arm] += results.reduce((s, r) => s + r.calls, 0);
      const steps = n * clipLength, mirrors = arm === 'augment' ? steps : 0;
      const passes = {ackermann: results[0]!.passed, 'diff-drive': results[1]!.passed};
      const cpu_us = clip.cpu_us + trainUs[arm] + testUs[arm];
      const point = {seed, arm, model: model.id, steps, cpu_us, passes};
      rows.push(point);
      emit({kind: 'point', ...point, results, cost: {acquire_us: clip.cpu_us, train_us: trainUs[arm], test_us: testUs[arm],
        mirrored_examples: mirrors, forward: (steps + mirrors) * epochs, backward: (steps + mirrors) * epochs,
        test_forward: testCalls[arm], test_steps: tests * ticks * bodies.length * (index + 1), substeps_per_step: 2}});
    }
  }
  const diagnostics = controls(plant, seed, demos.map(c => c.samples), heads.raw, heads.tied);
  emit(diagnostics);
  return {rows, valid: diagnostics.valid};
}

function setup() {
  const git = (...args: string[]) => execFileSync('git', args, {cwd: import.meta.dir, encoding: 'utf8'}).trim();
  const files = ['steering_study.ts', 'steering_policy.ts', 'steering_results.ts',
    '../../web/src/kitchen/frankensim_physics.ts', '../../web/src/kitchen/badas_edge.ts',
    '../../web/static/kitchen/pkg/frob_kitchen_wasm.js', '../../web/static/kitchen/pkg/frob_kitchen_wasm_bg.wasm'];
  const hashes = files.map(path => [path, digest(readFileSync(join(import.meta.dir, path)))]);
  const protocol = {seeds, clips, clipLength, arms, bodies, heldOut, ticks, target, hz, epochs, lookahead, maxSteer,
    reference, physics: bodies.map(b => ARCHETYPE_CATALOG[b]), contexts: bodies.map(centreline), hashes};
  return {kind: 'setup', revision: git('rev-parse', 'HEAD'), changes: git('status', '--porcelain', '--', ...files),
    bun: Bun.version, identity: digest(JSON.stringify(protocol)), protocol};
}

// Fit specialists only after every transfer policy and prediction is frozen.
// Use identical starts and updates. Never feed these samples to the tug.
function specialists(plant: Plant, seed: number) {
  const body = 'diff-drive';
  const demos = demonstrations(plant, seed, body);
  const results = arms.filter(a => a !== 'paired').map(arm => {
    const w = initial(seed);
    if (arm === 'tied') tie(w);
    for (const d of demos) learn(w, d.samples, arm);
    const actor = controller(w, arm, body, w);
    const runs = heldOut.map(start => track(plant, body, start, actor.decide));
    return {arm, model: freeze(w).id, passes: count(runs), runs};
  });
  return {kind: 'specialist', body, seed, steps: demos.length * clipLength, results};
}

function run(plant: Plant, dir: string) {
  mkdirSync(dir);
  const records = join(dir, 'runs.jsonl');
  const emit: Emit = row => appendFileSync(records, JSON.stringify(row) + '\n');
  const save = (name: string, bytes: Buffer) => writeFileSync(join(dir, name), bytes, {flag: 'wx'});
  const setupRecord = setup();
  emit(setupRecord);
  log(setupRecord);
  if (heldOut.length !== tests) throw new Error('wrong trial count');
  const ceiling = bodies.map(body => count(heldOut.map(start => track(plant, body, start, teacher))));
  emit({kind: 'teacher', ceiling});
  const results = seeds.map(seed => train(plant, seed, save, emit));
  const comparisons = summarize(results.flatMap(r => r.rows));
  for (const seed of seeds) emit(specialists(plant, seed));
  const controlsOk = results.every(r => r.valid) && ceiling.every(n => n === tests);
  const verdict = {kind: 'comparison', comparisons, controlsOk,
    meetsStudyRule: controlsOk && comparisons.every(c => c.clears_learning_thresholds),
    scope: 'kitchen chassis imitation only', promoted: false};
  emit(verdict);
  log(verdict);
  log({kind: 'record', runs_blake3: digest(readFileSync(records))});
}

/** Fresh process: re-run the actual trajectories without access to the
 * optimizer. Use the caller's digest, never an ID guessed from the archive. */
function replay(plant: Plant, dir: string, expected: string) {
  const records = readFileSync(join(dir, 'runs.jsonl'));
  if (digest(records) !== expected) throw new Error('changed run data');
  const events = records.toString().trim().split('\n').map(line => JSON.parse(line));
  if (events[0].identity !== setup().identity) throw new Error('changed implementation or course');
  const rows = events.filter(e => e.kind === 'point') as (Point & {results: ReturnType<typeof evaluate>})[];
  const comparison = summarize(rows);
  if (JSON.stringify(comparison) !== JSON.stringify(events.at(-1).comparisons)) throw new Error('changed comparison');
  let trajectories = 0, calls = 0;
  for (const p of rows) {
    const w = reload(readFileSync(join(dir, modelName(p.seed, p.arm, p.steps / clipLength))), p.model);
    const results = evaluate(plant, w, p.arm, w);
    if (JSON.stringify(p.results) !== JSON.stringify(results) || results.some(r => p.passes[r.body] !== r.passed)) {
      throw new Error('reloaded policy diverged for ' + p.model);
    }
    trajectories += results.length * tests;
    calls += results.reduce((n, r) => n + r.calls, 0);
    if (p.arm === 'paired' && p.seed === seeds[0] && p.steps === clips.at(-1)! * clipLength) {
      log({kind: 'model', id: p.model, model: modelName(p.seed, p.arm, p.steps / clipLength), precision: 'f64',
        context: centreline('ackermann'), epsilon: 1e-14});
      log({kind: 'defects', ...audit(w, 'paired', log)});
    }
  }
  log({kind: 'replay', runs_blake3: expected, trajectories, calls, points: rows.length});
}

if (import.meta.main) {
  const [command, dir, expected] = process.argv.slice(2);
  if (!dir || (command !== 'run' && command !== 'replay') || (command === 'replay' && !expected)) {
    throw new Error('Usage: bun steering_study.ts run NEW_DIR | replay DIR RUNS_BLAKE3');
  }
  const plant = await native();
  try {
    if (command === 'run') run(plant, dir);
    else replay(plant, dir, expected!);
  } finally {
    plant.free?.();
  }
}
