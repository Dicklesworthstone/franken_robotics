/** Effects of pre-registered factor levels in the paired closed-loop study (paired_study_sweep_plan.json).
 *   node tools/kitchen_demo/paired_study_sweep.mjs --base base-none.json \
 *     --default speed-off.json --level speed-noise.json [--default appearance-authored.json --level appearance-dim.json] \
 *     --out sweep.json
 * Each --level is compared with the --default of its factor (the reports name their factor and level). Every default
 * level must repeat the base study's episodes for the same hazard, seed and arm bit for bit.
 */
import assert from 'node:assert/strict';
import {readFileSync, writeFileSync} from 'node:fs';
import {parseArgs} from 'node:util';
import {factorEffect, planMetrics, validateReport} from './paired_study.mjs';

export const SWEEP_SCHEMA = 'frob.kitchen.paired-study-sweep/1';

/** Arms of `report` whose episodes equal the base study's for every shared (hazard, seed). */
export function matchesBase(base, report) {
  const index = new Map(base.pairs.filter(p => p.status === 'included').map(p => [p.hazard + '/' + p.seed, p]));
  const rows = [];
  for (const pair of report.pairs.filter(p => p.status === 'included')) {
    const b = index.get(pair.hazard + '/' + pair.seed);
    for (const arm of report.plan.plan.arms) {
      if (!b?.arms[arm]) return {compared: rows.length, identical: false, rows};
      rows.push({hazard: pair.hazard, seed: pair.seed, arm, base: b.arms[arm].digest, level: pair.arms[arm].digest,
        identical: b.arms[arm].digest === pair.arms[arm].digest});
    }
  }
  return {compared: rows.length, identical: rows.length > 0 && rows.every(r => r.identical), rows};
}

/** The bead's falsifier: no non-default level moves any metric by as much as its interval's width. */
export function sweepFalsifier(levels, plan, stopped) {
  const moved = [], missing = [], minimum = plan.exclusion.minimum_included_per_hazard;
  for (const [factor, spec] of Object.entries(plan.factors)) {
    for (const [name, params] of Object.entries(spec.levels)) {
      if (Object.keys(params).length && !levels.some(l => l.factor === factor && l.level === name)) {
        missing.push({factor, level: name});
      }
    }
  }
  let degenerate = false, invalid = false;
  for (const level of levels) {
    if (!level.complete) continue;
    for (const [arm, metrics] of Object.entries(level.effect.effects)) {
      for (const [metric, st] of Object.entries(metrics)) {
        if (typeof st?.mean !== 'number' || !Number.isFinite(st.mean) ||
            !Array.isArray(st.ci) || st.ci.length !== 2 ||
            typeof st.ci[0] !== 'number' || typeof st.ci[1] !== 'number' ||
            !Number.isFinite(st.ci[0]) || !Number.isFinite(st.ci[1]) ||
            st.ci[1] < st.ci[0]) {
          invalid = true;
          continue;
        }
        const width = st.ci[1] - st.ci[0];
        if (width === 0 && st.mean === 0) degenerate = true;
        if (Math.abs(st.mean) >= width && Math.abs(st.mean) > 0) moved.push({factor: level.factor, level: level.level, arm, metric,
          mean: st.mean, ci: st.ci});
      }
    }
  }
  const reason = stopped ? 'stopped replication' : levels.some(l => !l.complete) ? 'insufficient common support' :
    missing.length ? 'missing registered levels' : invalid ? 'invalid effect interval' :
    !moved.length && degenerate ? 'zero change at zero interval width' : null;
  return {scope: reason ? 'descriptive' : 'factor-sweep', minimum_n: minimum, missing_levels: missing,
    moved: reason ? [] : moved, verdict: reason ? 'not evaluated: ' + reason :
      moved.length ? 'some levels move metrics by at least their interval width' : 'these idealisations do not matter at this scale'};
}

export function sweep(base, defaults, levels) {
  validateReport(base);
  assert(defaults.length && levels.length, 'A sweep needs a default level and a treatment');
  const plan = defaults[0].plan;
  const protocol = plan.plan;
  const addresses = r => r.pairs.map(p => p.hazard + '/' + p.seed).sort();
  const seeds = addresses(defaults[0]);
  const baseRows = new Map(base.pairs.map(p => [p.hazard + '/' + p.seed, p.status]));
  for (const d of defaults) {
    assert(d?.runner?.factor, 'A sweep requires a base and registered factor levels');
    assert.equal(Object.keys(d.runner.factor.params ?? {}).length, 0, 'A default level sets no page parameter');
  }
  for (const r of [...defaults, ...levels]) {
    validateReport(r);
    assert(r.runner.factor && !base.runner.factor, 'A sweep requires a base and registered factor levels');
    assert(protocol.arms.every(arm => base.plan.plan.arms.includes(arm)), 'Base is missing a planned sweep arm');
    assert.equal(r.plan.sha256, plan.sha256, 'Every level must run the same sweep plan');
    assert.deepEqual(addresses(r), seeds, 'Every level must run the same hazard and seed addresses');
    for (const field of ['page_sha256', 'robot', 'replication']) {
      assert.equal(r.runner[field], base.runner[field], 'Sweep differs from base in ' + field);
    }
    assert.deepEqual(r.physics, base.physics);
    assert.deepEqual(r.plan.plan.policy_window, base.plan.plan.policy_window);
    for (const field of ['windows', 'frames_per_window', 'exposure_hz']) {
      assert.equal(r.plan.plan.horizon[field], base.plan.plan.horizon[field]);
    }
    for (const p of r.pairs) {
      const key = p.hazard + '/' + p.seed;
      assert.equal(baseRows.get(key), p.status, key + ' missing or differently excluded in base');
    }
  }
  const byFactor = new Map(defaults.map(d => [d.runner.factor.name, d]));
  assert.equal(byFactor.size, defaults.length, 'Duplicate default level');
  assert.equal(new Set(levels.map(r => JSON.stringify([r.runner.factor.name, r.runner.factor.level]))).size,
    levels.length, 'Duplicate treatment level');
  const identity = defaults.map(d => ({factor: d.runner.factor.name, level: d.runner.factor.level, ...matchesBase(base, d)}));
  assert(identity.every(d => d.identical), 'Every default level must repeat the base study bit for bit');
  const out = levels.map(l => {
    const factor = l.runner.factor;
    // Every default level sets no page parameter, so one default run is the default of every factor.
    const d = byFactor.get(factor.name) ?? defaults.find(x => Object.keys(x.runner.factor.params).length === 0);
    assert(d, 'Each level needs its factor\'s default level');
    assert(Object.keys(factor.params).length, 'A treatment must change a declared parameter');
    const effect = factorEffect(d, l, planMetrics(protocol));
    const minimum = protocol.exclusion.minimum_included_per_hazard;
    const complete = seeds.length === protocol.hazards.length * protocol.seeds.pairs &&
      protocol.hazards.every(h => effect.rows.filter(r => r.hazard === h).length >= minimum) &&
      protocol.arms.every(arm => planMetrics(protocol).every(m => effect.effects[arm][m].n >= minimum));
    return {factor: factor.name, level: factor.level, params: factor.params, effect, complete};
  });
  return {schema: SWEEP_SCHEMA, reality: 'no-claim', plan_sha256: plan.sha256, base_plan_sha256: base.plan.sha256,
    verification: {status: 'summary-only', replication: base.runner.replication ?? null},
    default_matches_base: identity, levels: out,
    falsifier: sweepFalsifier(out, protocol, [base, ...defaults, ...levels].some(r => r.runner.stopped))};
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const {values} = parseArgs({options: {base: {type: 'string'}, default: {type: 'string', multiple: true},
    level: {type: 'string', multiple: true}, out: {type: 'string'}}});
  const read = path => JSON.parse(readFileSync(path, 'utf8'));
  const result = sweep(read(values.base), values.default.map(read), values.level.map(read));
  writeFileSync(values.out, JSON.stringify(result, null, 1) + '\n');
  console.log(JSON.stringify({out: values.out, verification: result.verification,
    default_matches_base: result.default_matches_base.map(({rows: _rows, ...r}) => r),
    falsifier: result.falsifier, levels: result.levels.map(l => ({factor: l.factor, level: l.level, complete: l.complete,
      pairs: l.effect.pairs,
      effects: Object.fromEntries(Object.entries(l.effect.effects).map(([arm, m]) => [arm, Object.fromEntries(
        Object.entries(m).map(([k, v]) => [k, {n: v.n, mean: v.mean, ci: v.ci, p: v.sign.p}]))]))}))}));
}
