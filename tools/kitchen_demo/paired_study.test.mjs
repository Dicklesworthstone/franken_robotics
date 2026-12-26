import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {copyFileSync, existsSync, mkdtempSync, readFileSync, writeFileSync} from 'node:fs';
import {readFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {fileURLToPath} from 'node:url';
import {pageFailure, runBatch} from './study_recovery.mjs';
import {armSummary, bootstrapMeanCI, canonical, captureIdentity, compareFirstClip, firstRgbDifference, sha256, physicsSection, PLANAR_ENGINE, speedProvenance,
  episodeDigest, episodeMetrics, falsifier, mergeReports, pairRow, planSha256, REPORT_SCHEMA, rng, signTest,
  studyInputs, summarize, validateBatch, validatePlan, validateReport, verifyEpisode} from './paired_study.mjs';

const plan = JSON.parse(await readFile(new URL('./paired_study_plan.json', import.meta.url), 'utf8'));

test('first differing exposure and RGB coordinate precede hash or quantized prediction comparisons', () => {
  const left = Array.from({length: 16}, () => new Uint8Array(256 * 256 * 3));
  left[11].set([26, 32, 31], 54912);
  const right = structuredClone(left);
  assert.equal(firstRgbDifference(left, right), null);
  right[11].set([25, 35, 38], 54912);
  assert.deepEqual(firstRgbDifference(left, right),
    {frame: 12, byte: 54912, x: 128, y: 71, left: [26, 32, 31], right: [25, 35, 38]});
  right[1][(128 * 256 + 13) * 3 + 2] = 1;
  assert.deepEqual(firstRgbDifference(left, right),
    {frame: 2, byte: 98345, x: 13, y: 128, left: [0, 0, 0], right: [0, 0, 1]});
  assert.throws(() => firstRgbDifference(left, right.slice(1)), /all 16/);
  right[15] = right[15].subarray(1);
  assert.throws(() => firstRgbDifference(left, right), /frame 16/);
});

function cameraTrace(count = 16) {
  const frames = Array.from({length: count}, (_, i) => new Uint8Array(256 * 256 * 3).fill(i));
  const predictions = Array.from({length: Math.floor(count / 16)}, (_, i) => ({
    model: 'badas3-webgpu', frame: (i + 1) * 16, speed: .5, risk: .1, mode: 1,
    clipSha256: sha256(Buffer.concat(frames.slice(i * 16, (i + 1) * 16)))}));
  const clip = predictions[0].clipSha256;
  const episode = {policy: 'observe', seed: 8, initial: {tick: 0}, applied: [], metrics: {}, samples: count === 16 ? 129 : count,
    rendererRoute: 'webgl', renderer: 'WebGPU-backed', firstClipSha256: clip,
    ticks: Array.from({length: (count - 1) * 4}, (_, i) => ({tick: i + 1})), predictions,
    exposures: frames.map((_, i) => ({frame: i + 1, tick: i * 4, timeS: i / 8, xM: i}))};
  return {episode, frames, inputs: {checkpointSha256: 'a'.repeat(64)},
    source: {page: 'b'.repeat(64), requested: 'webgl', browser: 'test'},
    trace: {device: ['vendor', 'arch', 'model', 'description'], poses: episode.ticks.map(t => sha256(String(t.tick))),
      stages: frames.map((f, i) => ({tick: i * 4, count: 4, camera: 'eye', scene: 'kitchen', draws: 'draw',
        state: {overview: Array(16).fill(0)}, raw: sha256(f)}))}};
}

test('first clip distinguishes pose, draw, readback and wire changes from wall latency and later actions', () => {
  const a = cameraTrace(), clip = a.episode.firstClipSha256;
  const b = structuredClone(a);
  b.episode.predictions[0].latencyMs = 703;
  b.episode.exposures[4].wallMs = 1003;
  assert.deepEqual(compareFirstClip(a, b), {difference: null, clip, repeated: true, bytes: 3145728});
  b.episode.applied = [16];
  assert.throws(() => compareFirstClip(a, b), /same-arm/);
  b.episode.policy = 'apply';
  b.episode.predictions[0].trajectoryAdeM = 2;
  assert.equal(compareFirstClip(a, b).difference, null);
  for (const [edit, expected] of [
    [c => c.source.page = 'f'.repeat(64), /inputs/],
    [c => c.episode.rendererRoute = 'webgl2', /inputs/],
    [c => c.trace.device[1] = 'other', /device/],
    [c => c.episode.ticks[2].tick++, /unordered pre-action tick/],
    [c => c.trace.stages[0].state.overview[12] += 1e-6, /frame 1.state.overview/],
    [c => c.trace.poses[3] = 'changed', /accepted pose/],
    [c => c.episode.exposures[4].xM++, /exposure/],
    [c => c.trace.stages[1].camera = 'other', /camera/],
    [c => c.trace.stages[1].scene = 'other', /scene/],
    [c => c.trace.stages[2].draws = 'other', /draws/],
    [c => c.trace.stages[3].tick = 4, /unordered/],
    [c => c.trace.stages[7].raw = 'other', /readback/],
    [c => c.episode.predictions[0].speed++, /prediction/],
  ]) {
    const changed = structuredClone(b);
    edit(changed);
    assert.throws(() => compareFirstClip(a, changed), expected);
  }
  b.frames[15][1]++;
  const corrupt = compareFirstClip(a, b);
  assert.equal(corrupt.difference.byte, 1);
  assert.equal(corrupt.stage, 'worker RGB differs from readback');
  b.trace.stages[15].raw = sha256(b.frames[15]);
  const changed = compareFirstClip(a, b);
  assert.equal(changed.difference.frame, 16);
  assert.equal(changed.stage, 'GPU readback');

  // A later change matters only in a same-arm rerun. Keep the actual first clip untouched.
  const run = cameraTrace(33);
  const other = structuredClone(run);
  other.episode.exposures[22].wallMs = 7003;
  other.episode.predictions[1].latencyMs = 9001;
  assert.equal(compareFirstClip(run, other).bytes, 33 * 256 * 256 * 3);
  // Identical truncation of the trace and its readbacks must not silently turn an
  // extended same-arm comparison back into a first-window comparison.
  const short = structuredClone(run);
  short.frames.length = short.trace.stages.length = 16;
  short.trace.poses.length = 60;
  assert.throws(() => compareFirstClip(run, short), /same-arm trace length/);
  short.source.traceFrames = 33;
  assert.throws(() => compareFirstClip(short, structuredClone(short)), /declared trace length/);

  const stale = structuredClone(run);
  stale.frames[23][7]++;
  stale.trace.stages[23].raw = sha256(stale.frames[23]);
  assert.throws(() => compareFirstClip(stale, structuredClone(stale)), /clip 2 SHA-256/);
  const missing = structuredClone(run);
  missing.episode.predictions.pop();
  assert.throws(() => compareFirstClip(missing, structuredClone(missing)), /prediction at frame 32/);
  const reordered = structuredClone(run);
  reordered.episode.predictions[1].frame = 16;
  assert.throws(() => compareFirstClip(reordered, structuredClone(reordered)), /prediction at frame 32/);
  const fallback = structuredClone(run);
  fallback.episode.predictions[1].model = 'preview';
  assert.throws(() => compareFirstClip(fallback, structuredClone(fallback)), /prediction at frame 32/);
  const changedSpeed = structuredClone(run);
  changedSpeed.episode.exposures[19].speedMps = .75;
  changedSpeed.frames[19][7]++;
  assert.throws(() => compareFirstClip(run, changedSpeed), /exposure at frame 20.speedMps/);

  // An earlier model divergence can cause the next pose to differ. Report the cause first.
  const drift = structuredClone(run);
  drift.episode.predictions[1].risk += .01;
  drift.trace.poses[127] = sha256('different reaction');
  assert.throws(() => compareFirstClip(run, drift), /prediction at frame 32.risk/);
  other.frames[23][7]++;
  other.trace.stages[23].raw = sha256(other.frames[23]);
  assert.equal(compareFirstClip(run, other).difference.frame, 24);
  other.episode.policy = 'control';
  other.trace.poses[63] = sha256('changed by the policy');
  assert.equal(compareFirstClip(run, other).bytes, 16 * 256 * 256 * 3);
  other.episode.policy = 'observe';
  assert.throws(() => compareFirstClip(run, other), /accepted pose at frame 17/);
});

test('late drift counts every changed pixel through the last exposure and never accepts a numerical tie', () => {
  const a = cameraTrace(33);
  a.source.doubleRead = true;
  for (const stage of a.trace.stages) stage.secondRaw = stage.raw;
  a.episode.metrics.mean_risk = .1;
  a.episode.digest = episodeDigest(a.episode);
  const b = structuredClone(a);
  assert.equal(compareFirstClip(a, b).difference, null);
  b.episode.digest = 'f'.repeat(64);
  assert.throws(() => compareFirstClip(a, b), /recorded episode digest/);
  b.episode.digest = a.episode.digest;
  b.frames[23][1]++;
  b.trace.stages[23].secondRaw = b.trace.stages[23].raw = sha256(b.frames[23]);
  const single = compareFirstClip(a, b);
  assert.equal(single.difference.frame, 24);
  assert.equal(single.bounds.changedBytes, 1);
  assert.equal(single.impact, null, 'stale clip hash');
  b.frames[23][2] += 2;
  b.frames[23][3] -= 7;
  b.frames[32][196607]++;
  for (const i of [23, 32]) b.trace.stages[i].secondRaw = b.trace.stages[i].raw = sha256(b.frames[i]);
  const p = b.episode.predictions[1];
  p.clipSha256 = sha256(Buffer.concat(b.frames.slice(16, 32)));
  const delta = 2 ** -40;
  assert(delta < plan.statistics.tie_tolerance);
  p.risk += delta;
  b.episode.metrics.mean_risk += delta / 2;
  assert.equal(compareFirstClip(a, b).impact, null, 'stale episode digest');
  b.episode.digest = episodeDigest(b.episode);
  const mismatch = compareFirstClip(a, b);
  assert.equal(mismatch.difference.byte, 1);
  assert.equal(mismatch.bothReadTwice, true);
  assert.deepEqual(mismatch.bounds, {frames: 33, pixels: 33 * 65536, bytes: 33 * 196608,
    changedFrames: [24, 33], changedPixels: 3, changedBytes: 4, maxChannelDelta: 7});
  assert.deepEqual(mismatch.impact, {windows: [{window: 2, clipChanged: true, riskDelta: delta,
    speedDelta: 0, modeChanged: false}], metricDeltas: {mean_risk: delta / 2}, sameEpisode: false, sameMotion: true});
  b.episode.policy = 'control';
  assert.equal(compareFirstClip(a, b).difference, null);
  b.episode.policy = 'observe';
  b.trace.stages[32].secondRaw = a.trace.stages[32].raw;
  assert.throws(() => compareFirstClip(a, b), /second GPU readback at frame 33/);
  delete b.trace.stages[32].secondRaw;
  assert.throws(() => compareFirstClip(a, b), /second GPU readback at frame 33/);
});

test('comparison CLI rejects one changed final byte even with identical model replies and episode digests', () => {
  const cli = fileURLToPath(new URL('./evaluate_camera_policy.mjs', import.meta.url));
  const run = (...args) => spawnSync(process.execPath, [cli, ...args], {encoding: 'utf8', timeout: 5000});
  const invalid = run('--double-read', '--plan', 'unused');
  assert.equal(invalid.status, 1);
  assert.match(invalid.stderr, /Use --double-read with --first-clip DIR --trace-all/);

  const record = cameraTrace(33);
  record.episode.digest = episodeDigest(record.episode);
  const save = () => {
    const dir = mkdtempSync(join(process.env.BIG_SCRATCH || tmpdir(), 'camera-trace-'));
    const {source, inputs, trace, episode: diagnostic, frames} = record;
    for (const [key, value] of Object.entries({source, inputs, trace, diagnostic})) {
      writeFileSync(join(dir, key + '.json'), JSON.stringify(value), {flag: 'wx'});
    }
    frames.forEach((frame, i) => writeFileSync(join(dir, 'frame-' + (i + 1) + '.rgb'), frame, {flag: 'wx'}));
    return dir;
  };
  const before = save();
  record.frames[32][196607]++;
  record.trace.stages[32].raw = sha256(record.frames[32]);
  const result = run('--compare-clips', before, '--compare-clips', save());
  assert.ifError(result.error);
  assert.equal(result.status, 1, result.stderr);
  const comparison = JSON.parse(result.stdout);
  assert.equal(comparison.allowedChangedBytes, 0);
  assert.equal(comparison.bounds.changedBytes, 1);
  assert.equal(comparison.difference.frame, 33);
  assert.equal(comparison.impact.sameEpisode, true);
  assert.deepEqual(comparison.impact.windows, []);
});

test('the exact sign test matches hand-computed binomial tails', () => {
  // 8 positive, 2 negative: 2 * (1 + 10 + 45) / 1024.
  assert.equal(signTest([1, 1, 1, 1, 1, 1, 1, 1, -1, -1]).p, 2 * 56 / 1024);
  // 6 of 6 one way: 2 / 64.
  assert.equal(signTest([.1, .2, .3, .4, .5, .6]).p, 2 / 64);
  // Balanced: p is capped at 1. Ties within the tolerance are dropped, not counted either way.
  assert.deepEqual(signTest([1, -1, 0, 1e-12, -1e-12], 1e-9), {positive: 1, negative: 1, ties: 3, n: 2, p: 1});
  assert.deepEqual(signTest([]), {positive: 0, negative: 0, ties: 0, n: 0, p: 1});
  // A large n stays finite and agrees with the normal approximation's order of magnitude.
  const big = signTest([...Array(900).fill(1), ...Array(100).fill(-1)]);
  assert(big.p > 0 && big.p < 1e-100);
  // Non-finite inputs or invalid tie tolerances must not silently tally as negative differences.
  assert.throws(() => signTest([1, Number.NaN, -1]), RangeError);
  assert.throws(() => signTest([1, Number.POSITIVE_INFINITY]), RangeError);
  assert.throws(() => signTest([1, -1], Number.NaN), RangeError);
  assert.throws(() => signTest([1, -1], -1e-9), RangeError);
});

test('the paired bootstrap is reproducible by seed and brackets the sample mean', () => {
  const diffs = [0.12, -0.03, 0.08, 0.2, 0.05, -0.01, 0.15, 0.09, 0.02, 0.11];
  const options = {resamples: 10000, level: 0.95, seed: 7};
  const a = bootstrapMeanCI(diffs, options), b = bootstrapMeanCI(diffs, options);
  assert.deepEqual(a, b);
  assert.notDeepEqual(a, bootstrapMeanCI(diffs, {...options, seed: 8}));
  const m = diffs.reduce((x, y) => x + y) / diffs.length;
  assert(a[0] < m && m < a[1]);
  // Fixed inputs, fixed generator: the interval is a known pair of numbers, close to mean +- 1.96 standard errors
  // (0.078 +- 0.043).
  assert.deepEqual(a.map(x => +x.toFixed(9)), [0.036, 0.12]);
  // A constant difference has a degenerate interval at that constant.
  assert.deepEqual(bootstrapMeanCI([0.5, 0.5, 0.5], options), [0.5, 0.5]);
  assert.equal(bootstrapMeanCI([], options), null);
  // The generator is a fixed stream: a change to it would silently move every committed interval.
  const r = rng(1);
  assert.deepEqual([r(), r()].map(x => +x.toFixed(9)), [0.588393773, 0.073188994]);
});

test('a batch is a subset of the registered patrol seeds, hazards and robot', () => {
  const batch = {first: 7, pairs: 10, hazards: ['none'], robot: plan.robot};
  validateBatch(plan, batch);
  for (const change of [{first: 0}, {first: 8}, {pairs: 0}, {pairs: 1.5}, {hazards: ['door']},
    {hazards: ['none', 'none']}, {robot: 'unitree-g1'}]) {
    assert.throws(() => validateBatch(plan, {...batch, ...change}), /Invalid study plan/);
  }
  assert.throws(() => validatePlan({...plan, seeds: {first: 0xffffffff, pairs: 2}}), /seeds/);
});

test('the committed plan is complete and its hash ignores key order', () => {
  validatePlan(plan);
  const reordered = JSON.parse(canonical(plan));
  assert.equal(planSha256(reordered), planSha256(plan));
  assert.notEqual(planSha256({...plan, horizon: {...plan.horizon, windows: plan.horizon.windows + 1}}), planSha256(plan));
  for (const broken of [{...plan, reality: 'claim'}, {...plan, arms: ['apply']}, {...plan, exclusion: {}},
    {...plan, contrasts: [['apply', 'nobody']]}, {...plan, statistics: {...plan.statistics, bootstrap: {resamples: 10}}}]) {
    assert.throws(() => validatePlan(broken), /Invalid study plan/);
  }
});

function exposure(i, over = {}) {
  return {frame: i + 1, tick: 4 * i, timeS: i / 8, xM: i * 0.1, yM: 0, yawRad: 0, speedMps: 0.8, goal: 'g', goalXY: [10, 0],
    remainingM: 10 - i * 0.1, clearanceM: 0.5 - 0.01 * i, shield: i % 4 === 0, bumperN: i === 3 ? 30 : 0, wallMs: 1000 + i, ...over};
}

test('episode metrics follow the pre-registered definitions on a constructed episode', () => {
  const exposures = Array.from({length: 9}, (_, i) => exposure(i));
  const ticks = [{tick: 1, peakN: 0, impulseNs: 0, with: null}, {tick: 2, peakN: 30, impulseNs: 30 / 32, with: 'counter'},
    {tick: 3, peakN: 25, impulseNs: 25 / 32, with: 'self'}, {tick: 4, peakN: 19.9, impulseNs: 19.9 / 32, with: 'wall'}];
  const predictions = [{risk: 0.2, trajectoryAdeM: 0.3}, {risk: 0.4, trajectoryAdeM: null}];
  const m = episodeMetrics({exposures, ticks, predictions, contactSource: 'planar-pgs-pre-acceptance'});
  assert.equal(m.min_clearance_m, 0.42);
  assert(Math.abs(m.goal_progress_m - 0.8) < 1e-12);
  assert.equal(m.shield_share, 3 / 9);
  assert(Math.abs(m.contact_impulse_ns - (30 + 25 + 19.9) / 32) < 1e-12);
  assert.equal(m.collision_ticks, 1); // A self contact and a 19.9 N reading are not collisions.
  assert.equal(m.peak_contact_n, 30);
  assert.equal(m.contact_ticks, 3);
  assert(Math.abs(m.mean_risk - 0.3) < 1e-12);
  assert.equal(m.trajectory_ade_m, 0.3);
  assert.equal(m.bumper_samples, 1);
});

test('an episode digest ignores the wall clock and latency but nothing physical', () => {
  const episode = {initial: {seed: 1}, applied: [16], exposures: [exposure(0), exposure(1)],
    predictions: [{frame: 16, risk: 0.1, latencyMs: 40}], ticks: [{tick: 1, peakN: 0, impulseNs: 0, with: null}], metrics: {a: 1}};
  const slow = {...episode, exposures: episode.exposures.map(e => ({...e, wallMs: e.wallMs + 5000})),
    predictions: [{frame: 16, risk: 0.1, latencyMs: 900}]};
  assert.equal(episodeDigest(slow), episodeDigest(episode));
  assert.notEqual(episodeDigest({...episode, exposures: [exposure(0), exposure(1, {xM: 0.1000001})]}), episodeDigest(episode));
  assert.notEqual(episodeDigest({...episode, predictions: [{frame: 16, risk: 0.1000001, latencyMs: 40}]}), episodeDigest(episode));
});

function captureBatch(seed = 1, physics = 'planar', replication = 'study-A', page = 'c', schedule = plan) {
  const protocol = {...schedule, physics, horizon: {...schedule.horizon, windows: 2, sim_s: 4},
    statistics: {...plan.statistics, bootstrap: {...plan.statistics.bootstrap, resamples: 1000}}};
  const runner = {url: 'http://localhost/kitchen/', page_sha256: page.repeat(64), robot: plan.robot, params: {}, factor: null,
    inputs: studyInputs(physics, {}), replication, started: '2026-01-02T00:00:00Z', finished: '2026-01-02T01:00:00Z',
    hazards: ['none'], first_seed: seed, pairs: 1};
  const robot = 'optimus-01', world = physics === 'world', episodes = {}, arms = {};
  for (const policy of protocol.arms) {
    const exposures = Array.from({length: 33}, (_, i) => {
      const modelFrame = i - i % 16;
      return exposure(i, {modelFrame, appliedFrame: policy === 'observe' ? 0 : modelFrame});
    });
    const predictions = [16, 32].map(frame => ({frame, robot, generation: 1, model: 'badas3-webgpu', speedSource: 'sensor',
      speed: .8, captureS: (frame - 1) / 8, mode: 2, controlSteps: 64, dtS: .1, risk: .1, riskLogit: Math.log(1 / 9),
      exposureTick: (frame - 1) * 4, trajectoryAdeM: .25, clipSha256: (frame === 16 ? 'f' : 'a').repeat(64), latencyMs: 9}));
    const ticks = Array.from({length: 128}, (_, i) => {
      const peakN = i === 59 ? 32 : i === 60 ? 16 : 0;
      return {tick: i + 1, id: robot, peakN, impulseNs: peakN / 32, with: null, link: null,
        ...(world ? {build: 1, generation: 1, substepS: .004, clearanceM: .5} : {dtS: 1 / 32})};
    });
    const ep = {hazard: 'none', seed, policy, physics, capture: captureIdentity(protocol, runner), params: {},
      robot, archetype: 'optimus', generation: 1, physicsBackend: PLANAR_ENGINE, worldStanding: world,
      renderer: 'WebGPU-backed', rendererRoute: 'webgl', firstClipSha256: predictions[0].clipSha256,
      initial: {tick: 0, timeS: 0, x: 0, y: 0, yaw: 0, goal: 'g', goalXY: [10, 0], engine: PLANAR_ENGINE, hazards: {},
        roster: [robot], patrol_world: {seed, active_hazards: [], family_sha256: 'b'.repeat(64)}},
      applied: policy === 'observe' ? [] : [16, 32], fall: null, samples: 33, simS: 4, wallS: 10, loadS: 1,
      exposures, ticks, predictions};
    ep.metrics = episodeMetrics({...ep, fromFrame: 16, contactSource: world ? 'world-bumper-per-tick' : 'planar-pgs-pre-acceptance'});
    ep.digest = episodeDigest(ep);
    episodes[policy] = structuredClone(ep);
    arms[policy] = structuredClone(armSummary(ep));
  }
  const pairs = [pairRow({hazard: 'none', seed, index: 0, arms}, protocol)], summary = summarize(pairs, protocol);
  const report = {schema: REPORT_SCHEMA, reality: 'no-claim', speed: 'ground truth', physics: physicsSection(physics, plan.robot),
    plan: {path: 'plan.json', sha256: planSha256(protocol), plan: protocol}, runner, pairs, exclusions: [], summary,
    falsifier: falsifier(summary, protocol)};
  return {report, episodes};
}

// Constructed camera readings for transition tests. verify_study_recovery.mjs uses the actual page.
function recoveryCase() {
  const root = mkdtempSync(join(process.env.BIG_SCRATCH || tmpdir(), 'capture-recovery-'));
  const {report} = captureBatch();
  const protocol = report.plan.plan;
  const directory = join(root, 'raw'), out = join(root, 'report.json');
  const events = [], calls = [];
  const sample = ({policy, seed, capture}) => ({...captureBatch(seed).episodes[policy], capture});
  const run = ({take = sample, log, ...options} = {}) => runBatch({
    directory, out, plan: protocol, runner: report.runner, concurrency: 1,
    capture(address) {
      calls.push([address.seed, address.policy, address.attempt]);
      return take(address);
    },
    log(event) { events.push(event); log?.(event); },
    report(pairs, runner) {
      const summary = summarize(pairs, protocol);
      const exclusions = pairs.filter(p => p.status === 'excluded').map(({hazard, seed, reason}) => ({hazard, seed, reason}));
      return {...report, runner, pairs, exclusions, summary, falsifier: falsifier(summary, protocol, runner)};
    },
    ...options,
  });
  const state = (where = directory) => JSON.parse(readFileSync(join(where, '.study.json'))).state;
  const arm = (policy, where = directory) => join(where, 'none-s1-' + policy + '.json');
  return {root, directory, out, calls, events, sample, run, state, arm, runner: report.runner, protocol};
}

test('one retry belongs to the failing arm, and an exact previous success cannot be sampled again', async () => {
  const t = recoveryCase();
  const report = await t.run({take(a) {
    if (a.policy === 'apply' && a.attempt === 1) throw new Error('timeout');
    return t.sample(a);
  }});
  assert.deepEqual(t.calls, [[1, 'observe', 1], [1, 'apply', 1], [1, 'apply', 2], [1, 'control', 1]]);
  const original = sha256(readFileSync(t.arm('observe')));
  await assert.rejects(t.run(), /already exists/);
  await assert.rejects(t.run({out: join(t.root, 'duplicate')}), /Already committed/);
  assert.equal(t.calls.length, 4);
  assert.equal(sha256(readFileSync(t.arm('observe'))), original);
  const split = await t.run({out: join(t.root, 'next'), runner: {...t.runner, first_seed: 2}});
  assert.equal(mergeReports([report, split]).pairs.length, 2);
  assert.throws(() => validateReport({...report, runner: {...report.runner, pairs: 2}}), /incomplete capture schedule/);
  assert.throws(() => mergeReports([{...report, runner: {...report.runner, stopped: true}}, split]), /stopped capture set/);
  const independent = recoveryCase();
  const other = await independent.run({runner: {...t.runner, first_seed: 2}});
  assert.throws(() => mergeReports([report, other]), /capture_set/);
});

// Freeze the actual files at a transition. Stop the original writer and mount the snapshot
// as the only input to a fresh runner. No construction of checkpoint bytes or checksums.
async function snapshotAt(event, policy, {missing, failFirst} = {}) {
  const t = recoveryCase(), directory = mkdtempSync(join(t.root, 'snapshot-'));
  await assert.rejects(t.run({
    take(a) {
      if (failFirst && a.policy === policy && a.attempt === 1) throw new Error('connection lost');
      return t.sample(a);
    },
    log(e) {
      if (e.event !== event || e.policy !== policy) return;
      copyFileSync(join(t.directory, '.study.json'), join(directory, '.study.json'));
      for (const p of plan.arms) {
        if (p !== missing && existsSync(t.arm(p))) copyFileSync(t.arm(p), t.arm(p, directory));
      }
      throw new Error('snapshot complete');
    },
  }), /snapshot complete/);
  t.calls.length = 0;
  return {...t, directory, resume: options => t.run({directory, ...options})};
}

test('restart charges admission even before capture, and between arms checks committed bytes', async () => {
  const first = await snapshotAt('admitted', 'observe');
  await first.resume();
  assert.deepEqual(first.calls[0], [1, 'observe', 2]);
  const t = await snapshotAt('saved', 'observe');
  const before = readFileSync(t.arm('observe', t.directory));
  await t.resume();
  assert.deepEqual(t.calls, [[1, 'apply', 1], [1, 'control', 1]]);
  assert.deepEqual(readFileSync(t.arm('observe', t.directory)), before);
  const done = await snapshotAt('saved', 'control');
  assert.equal((await done.resume()).pairs.length, 1);
  assert.deepEqual(done.calls, []);
});

test('a failure committed before restart leaves one attempt, then stops every split', async () => {
  const t = await snapshotAt('technical-failure', 'apply', {failFirst: true});
  await assert.rejects(t.resume({take() { throw new Error('second page failed'); }}), /second page failed/);
  await assert.rejects(t.resume(), /Stopped replication.*second page failed/);
  await assert.rejects(t.resume({runner: {...t.runner, first_seed: 2}, out: join(t.root, 'other')}), /Stopped replication/);
  assert.deepEqual(t.calls, [[1, 'apply', 2]]);
  assert.equal(t.state(t.directory).stop.kind, 'technical');
  assert(!existsSync(t.out));
});

test('missing, corrupt, orphaned and interrupted writes cannot establish a success or reset attempts', async () => {
  const missing = await snapshotAt('saved', 'observe', {missing: 'observe'});
  await assert.rejects(missing.resume(), /ENOENT/);
  const bad = await snapshotAt('saved', 'observe');
  writeFileSync(bad.arm('observe', bad.directory), '\n', {flag: 'a'});
  await assert.rejects(bad.resume(), /Changed study output/);
  const orphan = await snapshotAt('admitted', 'observe');
  writeFileSync(orphan.arm('observe', orphan.directory), '{}', {flag: 'wx'});
  await assert.rejects(orphan.resume(), /Uncommitted episode/);
  const partial = await snapshotAt('admitted', 'apply');
  writeFileSync(join(partial.directory, '.study.json.partial'), '{', {flag: 'wx'});
  await assert.rejects(partial.resume(), /Uncommitted study/);
  const broken = await snapshotAt('admitted', 'apply');
  writeFileSync(join(broken.directory, '.study.json'), '!', {flag: 'a'});
  await assert.rejects(broken.resume(), SyntaxError);
  const empty = recoveryCase();
  writeFileSync(join(empty.root, 'old.json'), '{}', {flag: 'wx'});
  await assert.rejects(empty.run({directory: empty.root}), /Missing study checkpoint/);
  for (const t of [missing, bad, orphan, partial, broken, empty]) assert.deepEqual(t.calls, []);
});

test('a reserved report refuses a new directory, damaged partial state and a competing publisher', async () => {
  const t = await snapshotAt('admitted', 'observe');
  const partial = t.out + '.partial';
  const record = JSON.parse(readFileSync(partial));
  assert.equal(record.runner.stopped, true);
  assert.deepEqual(record.addresses, [{hazard: 'none', index: 0, seed: 1}]);
  await assert.rejects(t.resume({directory: join(t.root, 'empty')}), /EEXIST/);
  writeFileSync(partial, '!', {flag: 'a'});
  await assert.rejects(t.resume(), /Changed study output/);
  assert.deepEqual(t.calls, []);
  const winner = recoveryCase();
  await assert.rejects(winner.run({log(e) {
    if (e.event === 'pair') writeFileSync(winner.out, 'other report', {flag: 'wx'});
  }}), /EEXIST/);
  assert.equal(readFileSync(winner.out, 'utf8'), 'other report');
  assert.equal(winner.state().stop.kind, 'storage');
  assert.equal(JSON.parse(readFileSync(winner.out + '.partial')).status, 'partial');
});

test('lost raw bytes during another arm prevent publication and storage errors never buy a retry', async () => {
  const t = recoveryCase();
  await assert.rejects(t.run({take(a) {
    if (a.policy === 'apply') writeFileSync(t.arm('observe'), '!', {flag: 'a'});
    return t.sample(a);
  }}), /Changed study output/);
  assert.equal(t.state().stop.kind, 'storage');
  assert(!existsSync(t.out));
  const failure = recoveryCase();
  await assert.rejects(failure.run({take() {
    readFileSync(join(failure.root, 'missing-file'));
  }}), /ENOENT/);
  assert.equal(failure.state().stop.kind, 'storage');
  assert.equal(failure.calls.length, 1);
});

test('a second writer, altered identity or changed interrupted schedule gets no admission', async () => {
  const t = await snapshotAt('admitted', 'apply');
  for (const change of [{page_sha256: 'a'.repeat(64)}, {replication: 'new'}, {robot: 'other'}, {factor: {name: 'other'}}]) {
    await assert.rejects(t.resume({runner: {...t.runner, ...change}}), /identity changed/);
  }
  await assert.rejects(t.resume({plan: {...t.protocol, physics: 'world'}}), /identity changed/);
  await assert.rejects(t.resume({plan: {...t.protocol, study: 'different'}}), /identity changed/);
  await assert.rejects(t.resume({runner: {...t.runner, first_seed: 2}}), /interrupted schedule/);
  const original = t.resume({async take(a) {
    await assert.rejects(t.resume(), /busy/);
    return t.sample(a);
  }});
  await original;
  assert.deepEqual(t.calls, [[1, 'apply', 2], [1, 'control', 1]]);
});

test('only a matching pre-exposure family refusal excludes a seed', async () => {
  const reason = 'Excluded patrol seed 1: mobile-manip-01 obstructed at tick zero';
  const t = recoveryCase();
  const result = await t.run({take() { throw pageFailure(reason, 1, 0, 0); }});
  assert.deepEqual(result.exclusions, [{hazard: 'none', seed: 1, reason}]);
  assert.equal(t.calls.length, 1);
  for (const [seed, sent, observed, policy] of [[2, 0, 0, 'observe'], [1, 1, 0, 'observe'], [1, 0, 1, 'observe'], [1, 0, 0, 'apply']]) {
    const bad = recoveryCase();
    await assert.rejects(bad.run({take(a) {
      if (a.policy === policy) throw pageFailure(reason, seed, sent, observed);
      return bad.sample(a);
    }}), /Excluded patrol seed/);
    assert.equal(bad.state().stop.kind, 'mismatch');
    assert.equal(bad.calls.at(-1)[2], 1);
  }
});

test('pairing failures stop admission and drain a late worker without publishing its arm', async () => {
  const t = recoveryCase();
  let release, drained = false;
  const pending = new Promise(resolve => { release = resolve; });
  await assert.rejects(t.run({runner: {...t.runner, pairs: 3}, concurrency: 2,
    log(e) { if (e.event === 'stopped') release(); },
    async take(a) {
      if (a.seed === 2) { await pending; drained = true; }
      const ep = t.sample(a);
      if (a.policy === 'apply') {
        ep.firstClipSha256 = ep.predictions[0].clipSha256 = '2'.repeat(64);
        ep.digest = episodeDigest(ep);
      }
      return ep;
    },
  }), /same first clip/);
  assert(drained);
  assert.deepEqual(t.calls, [[1, 'observe', 1], [2, 'observe', 1], [1, 'apply', 1]]);
  assert(!existsSync(join(t.directory, 'none-s2-observe.json')) && !existsSync(t.out));
  assert.equal(t.state().batches[0].jobs.length, 3);
  assert.equal(t.state().stop.kind, 'mismatch');
  await assert.rejects(t.run(), /Stopped replication.*same first clip/);
});

test('a refused raw write preserves the existing bytes and spends no browser retry', async () => {
  const t = recoveryCase();
  await assert.rejects(t.run({take(a) {
    writeFileSync(t.arm(a.policy), 'preserve', {flag: 'wx'});
    return t.sample(a);
  }}), /EEXIST/);
  assert.equal(t.calls.length, 1);
  assert.equal(t.state().stop.kind, 'storage');
  assert.equal(readFileSync(t.arm('observe'), 'utf8'), 'preserve');
  await assert.rejects(t.run(), /Stopped replication.*EEXIST/);
});

test('offline scoring checks episode identity, tick history and the reported arm against the policy window', () => {
  const {report, episodes: {apply: ep}} = captureBatch(), row = report.pairs[0];
  const verify = e => verifyEpisode(e, row, 'apply', report.plan.plan, report.runner);
  ep.predictions[0].latencyMs += 80;
  ep.exposures[1].wallMs += 9;
  row.arms.apply.wallS += 10;
  row.arms.apply.loadS += 5;
  verify(ep);
  assert.equal(row.arms.apply.metrics.contact_impulse_ns, .5);
  assert.throws(() => verify({...ep, seed: 2}), /wrong episode/);
  assert.throws(() => verify({...ep, firstClipSha256: 'a'.repeat(64)}), /first clip/);
  assert.throws(() => verify({...ep, ticks: []}), /digest/);
  row.arms.apply.metrics.contact_impulse_ns = 0;
  assert.throws(() => verify(ep), /episode metrics/);
  // Even a consistent hash of an incorrect metric must fail the independent calculation.
  ep.metrics.contact_impulse_ns = 0;
  row.arms.apply.digest = ep.digest = episodeDigest(ep);
  assert.throws(() => verify(ep), /episode metrics/);
});

const changedArm = [
  ['risk', a => a.predictions[0].risk = .999],
  ['predictions.length', a => a.predictions.pop()],
  ['predictions.length', a => a.predictions.push(a.predictions[0])],
  ['mode', a => a.predictions[1].mode = 1],
  ['speed', a => a.predictions[1].speed += .1],
  ['clipSha256', a => a.predictions[1].clipSha256 = 'b'.repeat(64)],
  ['exposureTick', a => a.predictions[1].exposureTick++],
  ['applied', a => a.applied = []],
  ['applied', a => a.applied.reverse()],
  ['policy', a => a.policy = 'observe'],
  ['samples', a => a.samples--],
  ['simS', a => a.simS++],
  ['initial', a => a.initial.x = 2],
  ['fall', a => a.fall = {tick: 2, id: 'optimus-01', in_horizon: true}],
  ['risk', a => a.predictions[1].risk = NaN],
  ['riskLogit', a => a.predictions[1].riskLogit = undefined],
];

for (const physics of ['planar', 'world']) {
  test(physics + ' verification rejects a single changed arm field with the original digest', () => {
    const {report, episodes} = captureBatch(1, physics);
    const read = (_, policy) => episodes[policy];
    assert.equal(mergeReports([report], read).verification.verified, 3);
    for (const [field, change] of changedArm) {
      const bad = structuredClone(report);
      change(bad.pairs[0].arms.apply);
      assert.throws(() => mergeReports([bad], read),
        error => error.message.includes('none/1/apply') && error.message.includes(field), String(change));
    }
    const bad = structuredClone(report);
    bad.pairs[0].arms.apply = bad.pairs[0].arms.observe;
    assert.throws(() => mergeReports([bad], read), /none\/1\/apply policy/);
    for (const change of [
      e => e.robot = 'wrong-robot', e => e.archetype = 'other', e => e.physicsBackend = 'other',
      e => e.rendererRoute = 'other', e => e.renderer = 'other', e => e.worldStanding = !e.worldStanding,
      e => e.params.speed_bias = '0.1', e => e.capture.inputs.worldAcceptance = 'other',
      e => e.capture.inputs.speedBias = .1, e => e.capture.inputs.checkpointSha256 = '0'.repeat(64),
      e => e.capture.page_sha256 = 'a'.repeat(64), e => e.capture.plan_sha256 = 'b'.repeat(64),
      e => e.capture.factor = {}, e => e.capture.replication = 'restart', e => e.capture = undefined,
      e => e.ticks[2].peakN = NaN, e => e.ticks[10].tick--, e => e.ticks.pop(),
      e => e.exposures[1].frame++, e => e.exposures[1].xM = null, e => e.exposures.splice(5, 1),
      e => e.exposures[16].appliedFrame = 0, e => e.predictions[0].speed += .1,
    ]) {
      const ep = structuredClone(episodes.apply);
      change(ep);
      // A fresh digest and a matching summary cannot legitimize a broken protocol.
      ep.digest = episodeDigest(ep);
      const row = {hazard: 'none', seed: 1, arms: {apply: armSummary(ep)}};
      assert.throws(() => verifyEpisode(ep, row, 'apply', report.plan.plan, report.runner), /none\/1\/apply/, String(change));
    }
  });
}

test('disjoint splits bind one predeclared attempt independent of order and recheck nested runners', () => {
  const a = captureBatch(1), b = captureBatch(2);
  const read = (row, policy) => (row.seed === 1 ? a : b).episodes[policy];
  const joined = mergeReports([a.report, b.report], read);
  assert.deepEqual(joined, mergeReports([b.report, a.report], read));
  assert.equal(joined.runner.batches.length, 2);
  assert.deepEqual(joined.verification, {status: 'episodes-verified', checked: 6, verified: 6});
  assert.deepEqual(mergeReports([joined]).verification, {status: 'summary-only', checked: 0, verified: 0});
  assert.throws(() => mergeReports([a.report, captureBatch(2, 'planar', 'study-B').report]), /replication/);
  assert.throws(() => mergeReports([a.report, captureBatch(2, 'planar', 'study-A', 'd').report]), /page_sha256/);
  for (const change of [
    r => r.physics.backend = 'other', r => r.physics.focal_acceptance = 'off', r => r.runner.robot = 'other',
    r => r.runner.replication = 'patched', r => r.runner.inputs = undefined, r => r.runner.page_sha256 = undefined,
    r => r.runner.inputs.checkpointSha256 = '0'.repeat(64), r => r.runner.params.speed_bias = '0.1',
    r => r.runner.factor = {}, r => r.speed = 'odometry estimate',
    r => r.pairs[0].arms.apply.predictions[0].risk = .999,
  ]) {
    const bad = structuredClone(b.report);
    change(bad);
    assert.throws(() => mergeReports([a.report, bad]), /none\/2\//, String(change));
  }
  joined.runner.batches[1].replication = 'restart';
  assert.throws(() => mergeReports([joined], read), /batches\[1\].replication/);
});

test('merge CLI checks each raw file before publishing and diagnoses the first changed field', {timeout: 45000}, () => {
  const root = mkdtempSync(join(process.env.BIG_SCRATCH || tmpdir(), 'paired-study-'));
  const cli = fileURLToPath(new URL('./evaluate_camera_policy.mjs', import.meta.url));
  const batches = [captureBatch(1), captureBatch(2)];
  const run = (name, change, expected) => {
    const dir = mkdtempSync(join(root, name + '-')), out = join(dir, 'result.json');
    const data = structuredClone(batches), args = [cli, '--episodes', dir, '--out', out];
    change(data[0]);
    for (const {report, episodes} of data) {
      const seed = report.pairs[0].seed, path = join(dir, 'batch-' + seed + '.json');
      writeFileSync(path, JSON.stringify(report), {flag: 'wx'});
      args.push('--merge', path);
      for (const [policy, ep] of Object.entries(episodes)) {
        writeFileSync(join(dir, 'none-s' + seed + '-' + policy + '.json'), JSON.stringify(ep), {flag: 'wx'});
      }
    }
    const result = spawnSync(process.execPath, args, {encoding: 'utf8', timeout: 5000});
    assert.ifError(result.error);
    if (expected) {
      assert.equal(result.status, 1, result.stderr);
      assert.match(result.stderr, expected);
      assert.doesNotMatch(result.stderr, /episodes-verified/);
      assert.equal(result.stdout, '');
      assert(!existsSync(out) && !existsSync(out + '.partial'));
    } else {
      assert.equal(result.status, 0, result.stderr);
      const merged = JSON.parse(readFileSync(out, 'utf8'));
      assert.deepEqual(merged.verification, {status: 'episodes-verified', checked: 6, verified: 6});
      assert.deepEqual(merged.pairs, batches.map(b => b.report.pairs[0]));
      assert.equal(JSON.parse(result.stdout).plan_sha256, merged.plan.sha256);
      assert.equal(JSON.parse(result.stderr).page_sha256, merged.runner.page_sha256);
    }
  };
  run('original', () => {});
  run('timing', b => b.episodes.apply.predictions[0].latencyMs++);
  run('risk', b => b.report.pairs[0].arms.apply.predictions[0].risk = .999, /none\/1\/apply.*predictions\[0\].risk/);
  run('applied', b => b.report.pairs[0].arms.apply.applied = [], /none\/1\/apply.*applied/);
  run('robot', b => b.report.runner.robot = 'wrong-robot', /none\/1\/observe.*runner.robot/);
  run('backend', b => b.report.physics.backend = 'wrong-engine', /none\/1\/observe.*physics.backend/);
  run('raw', b => b.episodes.apply.exposures[2].xM += .001, /none\/1\/apply.*digest/);
  run('clip', b => b.report.pairs[0].arms.apply.firstClipSha256 = '0'.repeat(64), /none\/1\/apply.*firstClipSha256/);
  run('contrast', b => b.report.pairs[0].differences.apply_minus_observe.min_clearance_m = 1, /none\/1\/apply.*min_clearance_m/);
  run('replication', b => b.episodes.apply.capture.replication = 'restart', /none\/1\/apply.*capture.replication/);
});

test('merge CLI gives one-shot and shuffled splits the same scope and propagates a stopped batch', {timeout: 20000}, () => {
  const dir = mkdtempSync(join(process.env.BIG_SCRATCH || tmpdir(), 'scope-'));
  const cli = fileURLToPath(new URL('./evaluate_camera_policy.mjs', import.meta.url));
  const schedule = {...plan, hazards: ['none'], seeds: {...plan.seeds, pairs: 10}};
  const parts = Array.from({length: 10}, (_, i) => captureBatch(i + 1, 'planar', 'test', 'a', schedule).report);
  const one = structuredClone(parts[0]);
  one.runner.pairs = 10;
  one.pairs = parts.map((r, index) => ({...r.pairs[0], index}));
  one.summary = summarize(one.pairs, one.plan.plan);
  one.falsifier = falsifier(one.summary, one.plan.plan, one.runner);
  const run = (name, reports) => {
    const out = join(dir, name + '.json');
    const args = reports.flatMap((r, i) => {
      const path = join(dir, name + '-' + i + '.json');
      writeFileSync(path, JSON.stringify(r), {flag: 'wx'});
      return ['--merge', path];
    });
    const result = spawnSync(process.execPath, [cli, ...args, '--out', out], {encoding: 'utf8', timeout: 5000});
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    const saved = JSON.parse(readFileSync(out, 'utf8'));
    assert.deepEqual(saved.falsifier, JSON.parse(result.stdout).falsifier);
    assert.equal(JSON.parse(result.stderr).plan_sha256, saved.plan.sha256);
    return saved;
  };
  const full = run('one', [one]), shuffled = [3, 9, 6, 0, 7, 1, 4, 8, 5, 2].map(i => parts[i]);
  assert.equal(full.falsifier.scope, 'study');
  assert.equal(full.falsifier.verdict, 'no detectable effect at this scale');
  assert.equal(full.falsifier.groups.none.usable.min_clearance_m, 10);
  const split = run('split', shuffled);
  assert.deepEqual(split.summary, full.summary);
  assert.deepEqual(split.falsifier, full.falsifier);
  shuffled[1].runner.stopped = true;
  const stopped = run('stop', shuffled);
  assert.equal(stopped.runner.stopped, true);
  assert.equal(stopped.falsifier.scope, 'descriptive');
  assert.match(stopped.falsifier.verdict, /stopped replication/);
  stopped.runner.stopped = false;
  assert.throws(() => validateReport(stopped), /inconsistent stopped replication/);
});

function armResult(seed, metrics) {
  return {seed, firstClipSha256: 'a'.repeat(64), digest: 'b'.repeat(64), metrics};
}
function syntheticReport(n, effect) {
  const rows = [];
  for (let i = 0; i < n; i++) {
    const base = {min_clearance_m: 0.3 + 0.01 * i, contact_impulse_ns: 1, collision_ticks: 0, goal_progress_m: 2,
      shield_share: 0.2, mean_risk: 0.1, trajectory_ade_m: 0.5};
    const shifted = Object.fromEntries(Object.entries(base).map(([k, v]) => [k, v + effect * (1 + (i % 3))]));
    const control = Object.fromEntries(Object.entries(base).map(([k, v]) => [k, v - 0.05 * (1 + (i % 2))]));
    rows.push(pairRow({hazard: 'none', seed: plan.seeds.first + i, index: i,
      arms: {observe: armResult(plan.seeds.first + i, base), apply: armResult(plan.seeds.first + i, shifted),
        control: armResult(plan.seeds.first + i, control)}}, plan));
  }
  const seed = plan.seeds.first + n, reason = 'Excluded patrol seed ' + seed + ': x obstructed at tick zero';
  rows.push({hazard: 'none', seed, index: n, status: 'excluded', reason});
  const summary = summarize(rows, plan);
  return {schema: REPORT_SCHEMA, reality: 'no-claim', speed: 'ground truth', physics: physicsSection('planar', 'optimus'),
    plan: {path: 'paired_study_plan.json', sha256: planSha256(plan), plan}, pairs: rows,
    exclusions: [{hazard: 'none', seed, reason}],
    summary, falsifier: falsifier(summary, plan)};
}

test('the report schema keeps a positive local estimate descriptive and rejects missing parts', () => {
  const report = syntheticReport(10, 0.02);
  validateReport(report);
  assert.equal(report.summary.none.included, 10);
  assert.equal(report.summary.none.excluded, 1);
  const cell = report.summary.none.contrasts.apply_minus_observe.min_clearance_m;
  assert.equal(cell.sign.positive, 10);
  assert.equal(cell.sign.p, 2 / 1024);
  assert.equal(cell.ci_contains_zero, false);
  assert.equal(report.falsifier.scope, 'descriptive');
  assert.equal(report.falsifier.descriptive.length, 5);
  assert.deepEqual(report.falsifier.detected, []);
  assert.equal(report.summary.wet_floor.contrasts.apply_minus_observe.min_clearance_m.mean, null);
  assert.equal(report.summary.wet_floor.contrasts.apply_minus_observe.min_clearance_m.ci, null);
  assert.equal(report.falsifier.groups.wet_floor.status, 'absent');
  const bad = [
    r => ({...r, reality: 'measured'}), r => ({...r, speed: ''}),
    r => ({...r, plan: {...r.plan, sha256: '0'.repeat(64)}}), r => ({...r, exclusions: []}),
    r => ({...r, pairs: r.pairs.map((p, i) => i ? p : {...p, arms: {...p.arms, apply: {...p.arms.apply, firstClipSha256: 'c'.repeat(64)}}})}),
    r => ({...r, pairs: r.pairs.map((p, i) => i ? p : {...p, arms: {...p.arms, control: undefined}})}),
    r => ({...r, summary: {none: {...r.summary.none, contrasts: {}}}}),
    r => ({...r, falsifier: undefined}),
  ];
  for (const mutate of bad) assert.throws(() => validateReport(mutate(structuredClone(report))), /Invalid study report/);
});

test('reports and merges reject stale contrasts, invented exclusions and changed statistical results', () => {
  const good = syntheticReport(10, .02);
  for (const mutate of [
    r => r.pairs.push(r.pairs[0]),
    r => r.pairs[0].hazard = 'door',
    r => r.pairs.at(-1).seed = 999,
    r => r.exclusions.push(r.exclusions[0]),
    r => r.exclusions[0].reason = 'technical failure',
    r => r.exclusions[0].reason = r.pairs.at(-1).reason = 'Excluded patrol seed 1: x obstructed at tick zero',
    r => r.pairs[0].arms.apply.policy = 'observe',
    r => r.pairs[0].arms.control.initial = {patrol_world: {seed: 1, active_hazards: []}},
    r => Object.values(r.pairs[0].arms).forEach(a => { a.initial = {patrol_world: {seed: 1, active_hazards: ['wet_floor']}}; }),
    r => r.pairs[0].arms.control.predictions = [{clipSha256: 'f'.repeat(64)}],
    r => r.pairs[0].arms.apply.metrics.min_clearance_m += .1,
    r => r.pairs[0].differences.apply_minus_observe.min_clearance_m = 123,
    r => r.summary.none.contrasts.apply_minus_observe.min_clearance_m.ci = [77, 88],
    r => r.summary.none.contrasts.apply_minus_observe.goal_progress_m.sign.p = .75,
    r => r.summary.none.included++,
    r => r.summary.wet_floor = undefined,
    r => r.falsifier.scope = 'study',
    r => r.falsifier.groups.speedrack_aisle = undefined,
    r => r.summary = {},
    r => r.falsifier.verdict = 'no detectable effect at this scale',
  ]) {
    const report = structuredClone(good);
    mutate(report);
    assert.throws(() => validateReport(report), /Invalid study report/, String(mutate));
    assert.throws(() => mergeReports([report]), /Invalid study report/, String(mutate));
  }
});

test('the falsifier reports no detectable effect only when every registered interval contains zero', () => {
  const single = {...plan, hazards: ['none'], seeds: {...plan.seeds, pairs: 11}};
  const none = syntheticReport(10, 0);
  // Applying BADAS changes nothing while the negative control moves every metric: that is no effect of BADAS.
  const assess = rows => falsifier(summarize(rows, single), single);
  const f = assess(none.pairs);
  assert.equal(f.scope, 'study');
  assert.equal(none.falsifier.scope, 'descriptive');
  assert.equal(f.contrast, 'apply_minus_observe');
  assert.equal(f.verdict, 'no detectable effect at this scale');
  assert.deepEqual(f.detected, []);
  assert.equal(f.calibration.length, 1 + plan.secondary.length);
  assert(f.calibration.every(c => c.contrast === 'control_minus_observe'));
  // With an effect, only the apply contrast's cells are counted.
  const effect = assess(syntheticReport(10, 0.02).pairs);
  assert.equal(effect.verdict, 'primary interval excludes zero');
  assert.equal(effect.descriptive.length, 5);
  assert.deepEqual(effect.detected.map(d => d.metric), ['min_clearance_m']);
  assert(effect.detected.every(c => c.contrast === 'apply_minus_observe'));
  const secondary = structuredClone(none.pairs);
  for (const r of secondary.slice(0, 10)) r.differences.apply_minus_observe.goal_progress_m = .2;
  assert.match(assess(secondary).verdict, /only descriptive secondary/);
  assert.deepEqual(assess(secondary).detected, []);
  const endpoint = structuredClone(none.pairs);
  endpoint[0].differences.apply_minus_observe.min_clearance_m = 1;
  const touching = summarize(endpoint, single);
  assert.equal(touching.none.contrasts.apply_minus_observe.min_clearance_m.ci[0], 0);
  assert.equal(falsifier(touching, single).verdict, 'no detectable effect at this scale');
  assert.match(falsifier(syntheticReport(4, 0.02).summary, plan).verdict, /not evaluated/);
  assert.match(falsifier({}, plan).verdict, /not evaluated/);
  none.pairs[0].differences.apply_minus_observe.min_clearance_m = null;
  const partial = summarize(none.pairs, single);
  assert.equal(partial.none.included, 10);
  assert.equal(partial.none.contrasts.apply_minus_observe.min_clearance_m.n, 9);
  assert.match(falsifier(partial, single).verdict, /not evaluated/);
  assert.deepEqual(falsifier(partial, single).first_ineligible,
    {hazard: 'none', seed: 1, metric: 'min_clearance_m', status: 'undersized'});
});

test('every proper hazard subset, a dropped seed, a stopped replication and short cells withhold the decision', () => {
  const assess = (rows, p = plan, runner) => falsifier(summarize(rows, p), p, runner);
  const group = (hazard, n, delta = 0) => {
    const rows = syntheticReport(n, delta).pairs.slice(0, n).map(r => ({...r, hazard}));
    for (let seed = n + 1; seed <= 16; seed++) rows.push({hazard, seed, status: 'excluded'});
    return rows;
  };
  const rows = plan.hazards.flatMap(h => group(h, 10));
  for (let mask = 0; mask < 7; mask++) {
    const subset = rows.filter(r => mask & (1 << plan.hazards.indexOf(r.hazard)));
    const d = assess(subset);
    assert.equal(d.scope, 'descriptive');
    assert.equal(d.first_ineligible.status, 'absent');
    assert.equal(d.every_group_sized, false);
  }
  assert.equal(assess(rows).verdict, 'no detectable effect at this scale');
  assert.equal(assess(plan.hazards.flatMap(h => group(h, 10, .02))).detected.length, 3);
  assert.match(assess(rows, plan, {stopped: true, replication: 'A'}).verdict, /stopped/);
  assert.match(assess(rows, plan, {}).verdict, /legacy/);
  assert.equal(assess(rows.slice(0, -1)).first_ineligible.seed, 16);
  const short = assess([...group('none', 9), ...rows.slice(16)]);
  assert.equal(short.groups.none.usable.min_clearance_m, 9);
  assert.equal(short.first_ineligible.status, 'undersized');
  assert.equal(assess([...group('none', 0), ...rows.slice(16)]).groups.none.status, 'all-excluded');
  const strict = assess(rows, {...plan, exclusion: {...plan.exclusion, minimum_included_per_hazard: 16}});
  assert.equal(strict.minimum_n, 16);
  assert.equal(strict.every_group_sized, false);
  for (const n of [undefined, 0, 3, 9, 10.5, 17, '10']) {
    assert.throws(() => validatePlan({...plan, exclusion: {...plan.exclusion, minimum_included_per_hazard: n}}), /minimum/);
  }
  assert.throws(() => falsifier({}, plan, 3), /minimum/);
  assert.throws(() => validatePlan({...plan, primary: {...plan.primary, contrast: 'control_minus_observe'}}), /contrast/);
});

test('a complete three-pair world check remains descriptive', async () => {
  const world = JSON.parse(await readFile(new URL('./paired_study_world_plan.json', import.meta.url), 'utf8'));
  const rows = world.hazards.flatMap(hazard => syntheticReport(3, .02).pairs.slice(0, 3).map(p => ({...p, hazard})));
  const result = falsifier(summarize(rows, world), world);
  assert.equal(result.minimum_n, 3);
  assert.equal(result.every_group_sized, true);
  assert.equal(result.scope, 'descriptive');
  assert.match(result.verdict, /world check/);
  assert.deepEqual(result.detected, []);
});

test('batches of one study merge into the report a single run would give', () => {
  const whole = syntheticReport(10, 0.02), runner = {url: 'u', page_sha256: 'c'.repeat(64), robot: 'optimus', params: {}, factor: null,
    started: '2026-01-02T00:00:00Z', finished: '2026-01-02T01:00:00Z', hazards: ['none'], first_seed: 1, pairs: 11};
  const batch = (pairs, exclusions, over = {}) => {
    const summary = summarize(pairs, plan);
    return {...structuredClone(whole), runner: {...runner, ...over}, pairs, exclusions, summary, falsifier: falsifier(summary, plan)};
  };
  const a = batch(whole.pairs.slice(0, 4), []), b = batch(whole.pairs.slice(4), whole.exclusions, {started: '2026-01-01T00:00:00Z'});
  const merged = mergeReports([b, a]);
  assert.equal(merged.verification.status, 'summary-only');
  assert.match(merged.verification.limitation, /missing replication/);
  assert.deepEqual(merged.pairs.map(p => p.seed), whole.pairs.map(p => p.seed));
  assert.deepEqual(merged.summary, whole.summary);
  assert.deepEqual(merged.falsifier, whole.falsifier);
  assert.deepEqual(merged.exclusions, whole.exclusions);
  assert.equal(merged.runner.started, '2026-01-01T00:00:00Z');
  assert.equal(merged.runner.batches.length, 2);
  assert.throws(() => mergeReports([a, a]), /appears in two batches/);
  for (const over of [{page_sha256: 'd'.repeat(64)}, {params: {speed_bias: '0.1'}}, {robot: 'unitree-g1'}]) {
    assert.throws(() => mergeReports([a, batch(whole.pairs.slice(4), whole.exclusions, over)]), /page build|runner.params|runner.robot/);
  }
});

test('reports state each arm\'s physics backend and the speed BADAS received', () => {
  const planar = physicsSection('planar', 'optimus'), world = physicsSection('world', 'optimus');
  assert.equal(planar.backend, 'rust-wasm-delassus-frob-lie');
  assert.match(world.backend, /^frankensim-world \(focal robot\) \+ rust-wasm-delassus-frob-lie \(peers\)$/);
  assert.match(world.focal_acceptance, /off for the focal world robot/);
  assert.match(world.peers, /not physical/);
  // A world-physics report must say so: the schema refuses a planar section under a world plan.
  const report = {...structuredClone(syntheticReport(10, 0.02))};
  report.plan = {...report.plan, plan: {...report.plan.plan, physics: 'world'}};
  report.plan.sha256 = planSha256(report.plan.plan);
  assert.throws(() => validateReport(report), /physics backend/);
  validateReport({...report, physics: world});
  assert.equal(speedProvenance({}), 'ground truth');
  assert.equal(speedProvenance({speed_noise_std_mps: '0.05', speed_bias: '-0.1'}),
    'ground truth with seeded readout noise sigma=0.05 m/s and bias -10%');
  assert.equal(speedProvenance({speed_source: 'odometry', speed_bias: '0.1'}),
    'odometry estimate with seeded readout noise sigma=0 m/s and bias +10%');
});

test('metrics are scored over the policy window, where the arms can first differ', () => {
  // The least clearance falls before frame 16, while every arm is still the same episode.
  const exposures = Array.from({length: 33}, (_, i) => exposure(i, {clearanceM: i < 15 ? 0.1 : 0.5 + 0.01 * i, shield: i >= 15}));
  const ticks = Array.from({length: 128}, (_, i) => ({tick: i + 1, peakN: i < 60 ? 30 : 0, impulseNs: i < 60 ? 1 : 0, with: 'wall'}));
  const whole = episodeMetrics({exposures, ticks, predictions: [], contactSource: 'planar-pgs-pre-acceptance'});
  const window = episodeMetrics({exposures, ticks, predictions: [], contactSource: 'planar-pgs-pre-acceptance', fromFrame: 16});
  assert.equal(whole.min_clearance_m, 0.1);
  assert(Math.abs(window.min_clearance_m - 0.65) < 1e-12);
  assert.equal(window.exposures, 18);
  assert.equal(window.shield_share, 1);
  // Frame 16 is exposed at tick 60: its window holds ticks 61-128, none of them in contact.
  assert.deepEqual([window.ticks, window.contact_impulse_ns, window.collision_ticks], [68, 0, 0]);
  assert.deepEqual([whole.ticks, whole.collision_ticks], [128, 60]);
  assert.throws(() => episodeMetrics({exposures, ticks, predictions: [], contactSource: 'x', fromFrame: 40}), /policy window/);
  assert.equal(plan.policy_window.from_frame, 16);
});
