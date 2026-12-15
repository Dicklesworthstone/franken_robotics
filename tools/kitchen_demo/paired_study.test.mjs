import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';
import {bootstrapMeanCI, canonical, physicsSection, speedProvenance, episodeDigest, episodeMetrics, falsifier, mergeReports, pairRow, planSha256, REPORT_SCHEMA,
  rng, signTest, summarize, validateBatch, validatePlan, validateReport, verifyEpisode} from './paired_study.mjs';

const plan = JSON.parse(await readFile(new URL('./paired_study_plan.json', import.meta.url), 'utf8'));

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

test('offline scoring checks episode identity, tick history and the reported arm against the policy window', () => {
  const ep = {hazard: 'none', seed: 1, policy: 'apply', physics: 'planar', firstClipSha256: 'f'.repeat(64),
    exposures: Array.from({length: 17}, (_, i) => exposure(i)),
    ticks: [{tick: 60, peakN: 50, impulseNs: 1}, {tick: 61, peakN: 20, impulseNs: .5}],
    predictions: [{frame: 16, risk: .1, clipSha256: 'f'.repeat(64), latencyMs: 9}]};
  ep.metrics = episodeMetrics({...ep, fromFrame: 16, contactSource: 'planar-pgs-pre-acceptance'});
  ep.digest = episodeDigest(ep);
  const row = {hazard: 'none', seed: 1, arms: {apply: {digest: ep.digest, firstClipSha256: ep.firstClipSha256,
    metrics: {...ep.metrics}}}};
  ep.predictions[0].latencyMs += 80;
  verifyEpisode(ep, row, 'apply', plan);
  assert.equal(row.arms.apply.metrics.contact_impulse_ns, .5);
  assert.throws(() => verifyEpisode({...ep, seed: 2}, row, 'apply', plan), /wrong episode/);
  assert.throws(() => verifyEpisode({...ep, firstClipSha256: 'a'.repeat(64)}, row, 'apply', plan), /first clip/);
  assert.throws(() => verifyEpisode({...ep, ticks: []}, row, 'apply', plan), /digest/);
  row.arms.apply.metrics.contact_impulse_ns = 0;
  assert.throws(() => verifyEpisode(ep, row, 'apply', plan), /episode metrics/);
  // Even a consistent hash of an incorrect metric must fail the independent calculation.
  ep.metrics.contact_impulse_ns = 0;
  row.arms.apply.digest = ep.digest = episodeDigest(ep);
  assert.throws(() => verifyEpisode(ep, row, 'apply', plan), /episode metrics/);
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

test('the report schema accepts a complete study and rejects each missing part', () => {
  const report = syntheticReport(10, 0.02);
  validateReport(report);
  assert.equal(report.summary.none.included, 10);
  assert.equal(report.summary.none.excluded, 1);
  const cell = report.summary.none.contrasts.apply_minus_observe.min_clearance_m;
  assert.equal(cell.sign.positive, 10);
  assert.equal(cell.sign.p, 2 / 1024);
  assert.equal(cell.ci_contains_zero, false);
  assert.match(report.falsifier.verdict, /effect detected/);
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
    r => r.summary = {},
    r => r.falsifier.verdict = 'no detectable effect at this scale',
  ]) {
    const report = structuredClone(good);
    mutate(report);
    assert.throws(() => validateReport(report), /Invalid study report/, String(mutate));
    assert.throws(() => mergeReports([report]), /Invalid study report/, String(mutate));
  }
});

test('the falsifier reports no detectable effect only when every sized interval contains zero', () => {
  const none = syntheticReport(10, 0);
  // Applying BADAS changes nothing while the negative control moves every metric: that is no effect of BADAS.
  const f = falsifier(none.summary, plan);
  assert.equal(f.contrast, 'apply_minus_observe');
  assert.equal(f.verdict, 'no detectable effect at this scale');
  assert.deepEqual(f.detected, []);
  assert.equal(f.calibration.length, 1 + plan.secondary.length);
  assert(f.calibration.every(c => c.contrast === 'control_minus_observe'));
  // With an effect, only the apply contrast's cells are counted.
  const effect = falsifier(syntheticReport(10, 0.02).summary, plan);
  assert.equal(effect.verdict, 'effect detected in 5 of 5 cells');
  assert(effect.detected.every(c => c.contrast === 'apply_minus_observe'));
  assert.match(falsifier(syntheticReport(4, 0.02).summary, plan).verdict, /not evaluated/);
  assert.match(falsifier({}, plan).verdict, /not evaluated/);
  none.pairs[0].differences.apply_minus_observe.min_clearance_m = null;
  const partial = summarize(none.pairs, plan);
  assert.equal(partial.none.included, 10);
  assert.equal(partial.none.contrasts.apply_minus_observe.min_clearance_m.n, 9);
  assert.match(falsifier(partial, plan).verdict, /not evaluated/);
});

test('batches of one study merge into the report a single run would give', () => {
  const whole = syntheticReport(10, 0.02), runner = {url: 'u', page_sha256: 'p', robot: 'optimus', params: {}, factor: null,
    started: '2026-01-02T00:00:00Z', finished: '2026-01-02T01:00:00Z', hazards: ['none'], first_seed: 1, pairs: 11};
  const batch = (pairs, exclusions, over = {}) => {
    const summary = summarize(pairs, plan);
    return {...structuredClone(whole), runner: {...runner, ...over}, pairs, exclusions, summary, falsifier: falsifier(summary, plan)};
  };
  const a = batch(whole.pairs.slice(0, 4), []), b = batch(whole.pairs.slice(4), whole.exclusions, {started: '2026-01-01T00:00:00Z'});
  const merged = mergeReports([b, a]);
  assert.deepEqual(merged.pairs.map(p => p.seed), whole.pairs.map(p => p.seed));
  assert.deepEqual(merged.summary, whole.summary);
  assert.deepEqual(merged.falsifier, whole.falsifier);
  assert.deepEqual(merged.exclusions, whole.exclusions);
  assert.equal(merged.runner.started, '2026-01-01T00:00:00Z');
  assert.equal(merged.runner.batches.length, 2);
  assert.throws(() => mergeReports([a, a]), /appears in two batches/);
  for (const over of [{page_sha256: 'q'}, {params: {speed_bias: '0.1'}}, {robot: 'unitree-g1'}]) {
    assert.throws(() => mergeReports([a, batch(whole.pairs.slice(4), whole.exclusions, over)]), /share the page build/);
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
