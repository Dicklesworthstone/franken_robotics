import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {existsSync, mkdtempSync, readFileSync, writeFileSync} from 'node:fs';
import {readFile} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {fileURLToPath} from 'node:url';
import {falsifier, pairRow, physicsSection, planSha256, REPORT_SCHEMA, speedProvenance, summarize,
  validatePlan, validateReport} from './paired_study.mjs';
import {matchesBase, sweep, sweepFalsifier} from './paired_study_sweep.mjs';

const base = JSON.parse(await readFile(new URL('./paired_study_plan.json', import.meta.url), 'utf8'));
const plan = JSON.parse(await readFile(new URL('./paired_study_sweep_plan.json', import.meta.url), 'utf8'));
const seeds = [7, 8, 9];
const levelReport = (name, level, shift, subset = seeds) => report(plan, subset, plan.arms, shift,
  {name, level, params: plan.factors[name].levels[level]});
const treatments = shift => Object.entries(plan.factors).flatMap(([name, spec]) =>
  Object.keys(spec.levels).filter(k => Object.keys(spec.levels[k]).length).map(k => levelReport(name, k, shift)));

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
  assert.equal(level.complete, true);
  assert.equal(result.falsifier.missing_levels.length, 4);
  assert.match(result.falsifier.verdict, /missing registered levels/);
  assert.match(sweep(baseReport, [off], treatments(.05)).falsifier.verdict, /at least their interval width/);
  // A default that does not repeat the base study is reported, not hidden.
  const drifted = report(plan, [7, 8, 9], plan.arms, 1e-9, {name: 'speed', level: 'off', params: {}});
  assert.equal(matchesBase(baseReport, drifted).identical, false);
  assert.throws(() => sweep(baseReport, [drifted], [noisy]), /repeat the base study/);
  // A constant zero difference does not strictly fall below an interval width of zero.
  const same = report(plan, [7, 8, 9], plan.arms, 0, {name: 'appearance', level: 'dim-warm', params: plan.factors.appearance.levels['dim-warm']});
  const authored = report(plan, [7, 8, 9], plan.arms, 0, {name: 'appearance', level: 'authored', params: {}});
  assert.match(sweep(baseReport, [authored], [same]).falsifier.verdict, /missing registered levels/);
  assert.match(sweep(baseReport, [authored], treatments(0)).falsifier.verdict, /zero change at zero interval width/);
  // The speed factor's default run (no page parameter) is the appearance factor's default too.
  assert.equal(sweep(baseReport, [off], [same]).levels[0].effect.pairs, 3);
  const noisyDefault = {...off, runner: {...off.runner, factor: {...off.runner.factor, params: {speed_bias: '0.1'}}}};
  assert.throws(() => sweep(baseReport, [noisyDefault], [same]), /default level/);
});

test('only a complete grid with finite common support can satisfy the sweep interval rule', () => {
  const original = report(base, seeds, base.arms, 0), off = levelReport('speed', 'off', 0);
  const levels = treatments(.05);
  const update = r => {
    r.pairs = r.pairs.map(row => pairRow(row, plan));
    r.summary = summarize(r.pairs, plan);
    r.falsifier = falsifier(r.summary, plan);
  };
  for (const r of levels) {
    for (const [i, row] of r.pairs.entries()) {
      for (const policy of plan.arms) {
        const values = row.arms[policy].metrics;
        for (const key of Object.keys(values)) values[key] = off.pairs[i].arms[policy].metrics[key] + (i - 1) * .05;
      }
    }
    update(r);
  }
  const complete = sweep(original, [off], levels);
  assert.equal(complete.falsifier.scope, 'factor-sweep');
  assert.equal(complete.falsifier.verdict, 'these idealisations do not matter at this scale');
  assert.throws(() => sweep(original, [off], []), /treatment/);
  assert.throws(() => sweep(original, [off], [levels[0], levels[0]]), /Duplicate/);
  assert.throws(() => sweep(original, [off], [off]), /declared parameter/);
  const wrong = structuredClone(levels[0]);
  wrong.runner.factor.name = 'appearance';
  assert.throws(() => sweep(original, [off], [wrong]), /runner.factor/);
  for (const r of levels) {
    for (const row of r.pairs) {
      for (const arm of Object.values(row.arms)) {
        for (const m of Object.keys(arm.metrics)) arm.metrics[m] = null;
      }
    }
    update(r);
  }
  const empty = sweep(original, [off], levels);
  assert.equal(empty.levels[0].effect.effects.observe.min_clearance_m.n, 0);
  assert.equal(empty.levels[0].effect.effects.observe.min_clearance_m.ci, null);
  assert.match(empty.falsifier.verdict, /insufficient common support/);
  assert.deepEqual(empty.falsifier.moved, []);

  // NaN, inverted, or null-bound effect intervals must never fail open to "these idealisations do not matter".
  for (const badStat of [
    {n: 3, mean: Number.NaN, ci: [-0.1, 0.1]},
    {n: 3, mean: 0.5, ci: [Number.NaN, Number.NaN]},
    {n: 3, mean: 0.0, ci: [0.5, -0.5]},
    {n: 3, mean: 0.2, ci: [null, null]},
  ]) {
    const mutated = structuredClone(complete.levels);
    mutated[0].effect.effects.apply.min_clearance_m = badStat;
    const verdict = sweepFalsifier(mutated, plan, false);
    assert.equal(verdict.scope, 'descriptive');
    assert.deepEqual(verdict.moved, []);
    assert.match(verdict.verdict, /invalid effect interval/);
  }

  // A default report missing runner.factor must hit the structured factor assertion, not a raw TypeError.
  assert.throws(() => sweep(original, [original], [levelReport('speed', 'noise-0.05', 0.05)]), /registered factor levels/);
});

test('sweep CLI refuses mismatched defaults and keeps shared subsets local in both outputs', {timeout: 30000}, () => {
  const script = fileURLToPath(new URL('./paired_study_sweep.mjs', import.meta.url));
  const run = (a, b, shift = 0, error) => {
    const dir = mkdtempSync(join(process.env.BIG_SCRATCH || tmpdir(), 'sweep-'));
    const write = (file, r) => {
      const path = join(dir, file);
      writeFileSync(path, JSON.stringify(r), {flag: 'wx'});
      return path;
    };
    const out = join(dir, 'sweep.json');
    const args = [script, '--base', write('base.json', report(base, seeds, base.arms, 0)),
      '--default', write('default.json', levelReport('speed', 'off', shift, a)),
      '--level', write('level.json', levelReport('speed', 'noise-0.05', .05, b)), '--out', out];
    const result = spawnSync(process.execPath, args, {encoding: 'utf8', timeout: 5000});
    assert.ifError(result.error);
    if (error) {
      assert.equal(result.status, 1, result.stderr);
      assert.match(result.stderr, error);
      assert.equal(result.stdout, '');
      assert(!existsSync(out));
      return;
    }
    assert.equal(result.status, 0, result.stderr);
    const saved = JSON.parse(readFileSync(out, 'utf8')), printed = JSON.parse(result.stdout);
    assert.deepEqual(printed.falsifier, saved.falsifier);
    assert.equal(saved.falsifier.scope, 'descriptive');
    assert.equal(saved.default_matches_base[0].compared, 2 * a.length);
    assert.equal(printed.levels[0].effects.apply.min_clearance_m.n, b.length);
    assert.equal(saved.levels[0].effect.pairs, b.length);
    assert.equal(saved.levels[0].complete, b.length === 3);
    assert.match(saved.falsifier.verdict, b.length === 3 ? /missing registered levels/ : /insufficient common support/);
  };
  run([7], [8], 0, /seed addresses/);
  run([7, 8], [8, 9], 0, /seed addresses/);
  run(seeds, seeds, 1e-9, /repeat the base/);
  run([7], [7]);
  run(seeds, seeds);
});
