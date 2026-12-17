import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';
import {falsifier, pairRow, physicsSection, planSha256, REPORT_SCHEMA, speedProvenance, summarize,
  validatePlan, validateReport} from './paired_study.mjs';
import {matchesBase, sweep} from './paired_study_sweep.mjs';

const base = JSON.parse(await readFile(new URL('./paired_study_plan.json', import.meta.url), 'utf8'));
const plan = JSON.parse(await readFile(new URL('./paired_study_sweep_plan.json', import.meta.url), 'utf8'));

const metrics = (seed, shift) => ({min_clearance_m: .3 + .01 * seed + shift, contact_impulse_ns: 0, collision_ticks: 0,
  goal_progress_m: 2 + shift, shield_share: .1, mean_risk: .2 + shift * (1 + seed % 2), trajectory_ade_m: .5 + shift});
const digest = (seed, arm, shift) => (seed.toString(16) + arm.length.toString(16) + (shift ? 'f' : '0')).padEnd(64, '0');

function report(thePlan, seeds, arms, shift, factor) {
  const rows = seeds.map((seed, index) => pairRow({hazard: 'none', seed, index, arms: Object.fromEntries(arms.map(arm =>
    [arm, {seed, firstClipSha256: 'a'.repeat(64), digest: digest(seed, arm, shift), metrics: metrics(seed, shift)}]))}, thePlan));
  const summary = summarize(rows, thePlan);
  return validateReport({schema: REPORT_SCHEMA, reality: 'no-claim', speed: speedProvenance(factor?.params ?? {}),
    physics: physicsSection('planar', 'optimus'), plan: {path: 'p', sha256: planSha256(thePlan), plan: thePlan},
    runner: {params: factor?.params ?? {}, factor: factor ?? null, page_sha256: 'a'.repeat(64), robot: thePlan.robot,
      first_seed: seeds[0], pairs: seeds.length, hazards: ['none']},
    pairs: rows, exclusions: [], summary, falsifier: falsifier(summary, thePlan)});
}

test('the sweep plan pre-registers the bead\'s factor grid, its levels and the base horizon', () => {
  validatePlan(plan);
  assert.deepEqual(plan.horizon, {...base.horizon, note: plan.horizon.note});
  assert.deepEqual(plan.factors.speed.declared_grid, {speed_noise_std_mps: [0, .02, .05, .1], speed_bias: [-.1, 0, .1]});
  assert.deepEqual(plan.factors.speed.levels.off, {});
  assert.deepEqual(plan.factors.appearance.levels.authored, {});
  for (const params of Object.values(plan.factors.speed.levels)) {
    assert([0, .02, .05, .1].includes(Number(params.speed_noise_std_mps ?? 0)));
    assert([-.1, 0, .1].includes(Number(params.speed_bias ?? 0)));
  }
  for (const params of Object.values(plan.factors.appearance.levels)) {
    for (const [key, value] of Object.entries(params)) {
      const [lo, hi] = plan.factors.appearance.declared_ranges[key];
      assert(Number(value) >= lo && Number(value) <= hi, key);
    }
  }
  // The sweep's seeds lie inside the base study's, on a hazard it runs.
  assert(plan.seeds.first >= base.seeds.first && plan.seeds.first + plan.seeds.pairs <= base.seeds.first + base.seeds.pairs);
  assert(plan.hazards.every(h => base.hazards.includes(h)));
});

test('a factor level is scored seed by seed against its default, and the default against the base study', () => {
  const baseReport = report(base, [7, 8, 9], base.arms, 0);
  const off = report(plan, [7, 8, 9], plan.arms, 0, {name: 'speed', level: 'off', params: {}});
  const noisy = report(plan, [7, 8, 9], plan.arms, .05,
    {name: 'speed', level: 'noise-0.1-bias+10pct', params: plan.factors.speed.levels['noise-0.1-bias+10pct']});
  const result = sweep(baseReport, [off], [noisy]);
  assert.equal(result.verification.status, 'summary-only');
  for (const mutate of [
    r => r.runner.factor.level = 'off',
    r => r.runner.params = {},
    r => r.speed = 'ground truth',
    r => r.runner.page_sha256 = 'b'.repeat(64),
    r => r.physics.backend = 'other',
    r => r.pairs[0].arms.apply.predictions = [],
    r => r.pairs[0].arms.observe.metrics.min_clearance_m = 123,
  ]) {
    const altered = structuredClone(noisy);
    mutate(altered);
    assert.throws(() => sweep(baseReport, [off], [altered]), /Invalid study report|page_sha256/, String(mutate));
  }
  const partial = report(plan, [7, 8], plan.arms, .05, noisy.runner.factor);
  assert.throws(() => sweep(baseReport, [off], [partial]), /seed addresses/);
  assert.equal(result.default_matches_base[0].compared, 6);
  assert.equal(result.default_matches_base[0].identical, true);
  const [level] = result.levels;
  assert.equal(level.effect.pairs, 3);
  assert.deepEqual(level.effect.identical_arms, []);
  const clearance = level.effect.effects.apply.min_clearance_m;
  assert(Math.abs(clearance.mean - .05) < 1e-12);
  assert.deepEqual(clearance.ci.map(x => +x.toFixed(12)), [.05, .05]);
  assert.equal(clearance.sign.positive, 3);
  // Risk moves by 0.05 or 0.1 by seed parity: an interval of nonzero width around the mean.
  const risk = level.effect.effects.observe.mean_risk;
  assert(risk.ci[0] < risk.mean && risk.mean < risk.ci[1]);
  assert.match(result.falsifier.verdict, /at least their interval width/);
  // A default that does not repeat the base study is reported, not hidden.
  const drifted = report(plan, [7, 8, 9], plan.arms, 1e-9, {name: 'speed', level: 'off', params: {}});
  assert.equal(matchesBase(baseReport, drifted).identical, false);
  assert.throws(() => sweep(baseReport, [drifted], [noisy]), /repeat the base study/);
  // A level with no effect at all satisfies the falsifier.
  const same = report(plan, [7, 8, 9], plan.arms, 0, {name: 'appearance', level: 'dim-warm', params: plan.factors.appearance.levels['dim-warm']});
  const authored = report(plan, [7, 8, 9], plan.arms, 0, {name: 'appearance', level: 'authored', params: {}});
  assert.equal(sweep(baseReport, [authored], [same]).falsifier.verdict, 'these idealisations do not matter at this scale');
  // The speed factor's default run (no page parameter) is the appearance factor's default too.
  assert.equal(sweep(baseReport, [off], [same]).levels[0].effect.pairs, 3);
  const noisyDefault = {...off, runner: {...off.runner, factor: {...off.runner.factor, params: {speed_bias: '0.1'}}}};
  assert.throws(() => sweep(baseReport, [noisyDefault], [same]), /default level/);
});
