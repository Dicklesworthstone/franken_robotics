/** Pre-registered paired closed-loop study: plan, per-episode metrics, paired statistics and report schema.
 * Pure functions only; evaluate_camera_policy.mjs drives the browser and calls these. */
import {createHash} from 'node:crypto';

export const PLAN_SCHEMA = 'frob.kitchen.paired-study-plan/1';
export const REPORT_SCHEMA = 'frob.kitchen.paired-study-report/1';
export const ARMS = ['observe', 'apply', 'control'];
export const HAZARDS = ['none', 'wet_floor', 'speedrack_aisle', 'door'];
/** Every metric the plan may name, with the direction that is safer or better. */
export const METRICS = {
  min_clearance_m: 'higher',
  contact_impulse_ns: 'lower',
  collision_ticks: 'lower',
  goal_progress_m: 'higher',
  shield_share: 'lower',
  mean_risk: 'lower',
  trajectory_ade_m: 'lower',
};
/** The study's collision threshold is the label spec's per-pair detection threshold (safety_labels.ts COLLISION_N). */
export const COLLISION_N = 20;

/** Canonical JSON: object keys sorted at every depth, so a hash does not depend on key order. */
export function canonical(value) {
  if (Array.isArray(value)) return '[' + value.map(canonical).join(',') + ']';
  if (value && typeof value === 'object') {
    return '{' + Object.keys(value).sort().filter(k => value[k] !== undefined)
      .map(k => JSON.stringify(k) + ':' + canonical(value[k])).join(',') + '}';
  }
  if (typeof value === 'number' && !Number.isFinite(value)) return JSON.stringify(String(value));
  return JSON.stringify(value);
}
export const sha256 = text => createHash('sha256').update(text).digest('hex');
export const planSha256 = plan => sha256(canonical(plan));

const finite = x => typeof x === 'number' && Number.isFinite(x);
function need(condition, message) { if (!condition) throw new Error('Invalid study plan: ' + message); }

/** Refuse a plan that does not fix everything the analysis depends on before the first episode. */
export function validatePlan(plan) {
  need(plan && plan.schema === PLAN_SCHEMA, 'schema must be ' + PLAN_SCHEMA);
  const {horizon, seeds, hazards, arms, contrasts, primary, secondary, exclusion, statistics, physics} = plan;
  need(Number.isInteger(horizon?.windows) && horizon.windows >= 2 && horizon.windows <= 60, 'horizon.windows 2..60');
  need(horizon.frames_per_window === 16 && horizon.exposure_hz === 8, 'horizon is 16 frames per window at 8 Hz');
  need(Number.isInteger(seeds?.first) && seeds.first >= 0 && Number.isInteger(seeds.pairs) && seeds.pairs >= 1 &&
    seeds.first + seeds.pairs <= 2 ** 32,
    'seeds.first and seeds.pairs');
  need(Array.isArray(hazards) && hazards.length && hazards.every(h => HAZARDS.includes(h)) &&
    new Set(hazards).size === hazards.length, 'hazards');
  need(Array.isArray(arms) && arms.includes('observe') && arms.every(a => ARMS.includes(a)) && new Set(arms).size === arms.length,
    'arms include observe');
  need(Array.isArray(contrasts) && contrasts.length && contrasts.every(([a, b]) => arms.includes(a) && arms.includes(b) && a !== b),
    'contrasts name two planned arms');
  need(primary && primary.metric in METRICS && typeof primary.definition === 'string', 'primary metric');
  need(Array.isArray(secondary) && secondary.every(s => s.metric in METRICS && typeof s.definition === 'string'),
    'secondary metrics');
  need(typeof exclusion?.rule === 'string' && exclusion.rule.length > 20, 'exclusion rule');
  need(Number.isInteger(statistics?.bootstrap?.resamples) && statistics.bootstrap.resamples >= 1000 &&
    finite(statistics.bootstrap.level) && statistics.bootstrap.level > 0 && statistics.bootstrap.level < 1 &&
    Number.isInteger(statistics.bootstrap.seed) && finite(statistics.tie_tolerance) && statistics.tie_tolerance >= 0,
    'statistics.bootstrap {resamples>=1000, level, seed} and tie_tolerance');
  need(physics === 'planar' || physics === 'world', 'physics planar or world');
  need(Number.isInteger(plan.policy_window?.from_frame) && plan.policy_window.from_frame >= 1 &&
    plan.policy_window.from_frame <= horizon.windows * horizon.frames_per_window, 'policy_window.from_frame');
  need(plan.reality === 'no-claim', 'reality must be no-claim');
  return plan;
}

/** A batch may split the registered run, never extend it or repeat a world. */
export function validateBatch(plan, {first, pairs, hazards, robot}) {
  need(Number.isInteger(first) && Number.isInteger(pairs) && pairs >= 1 &&
    first >= plan.seeds.first && first + pairs <= plan.seeds.first + plan.seeds.pairs,
    'batch outside the planned seed range');
  need(hazards.length > 0 && hazards.every(h => plan.hazards.includes(h)) &&
    new Set(hazards).size === hazards.length, 'batch requires distinct planned hazards');
  need(robot === plan.robot, 'batch must use the planned robot');
}

/** Metrics named by the plan, primary first. */
export const planMetrics = plan => [plan.primary.metric, ...plan.secondary.map(s => s.metric)];

/** splitmix32: a small counter-free generator; equal seeds give equal streams on every platform. */
export function rng(seed) {
  let s = seed >>> 0;
  return () => {
    s = (s + 0x9e3779b9) >>> 0;
    let z = s;
    z = Math.imul(z ^ (z >>> 16), 0x85ebca6b);
    z = Math.imul(z ^ (z >>> 13), 0xc2b2ae35);
    return ((z ^ (z >>> 16)) >>> 0) / 4294967296;
  };
}

/** Exact two-sided binomial sign test; differences within `tie` of zero are dropped. */
export function signTest(diffs, tie = 0) {
  let positive = 0, negative = 0, ties = 0;
  for (const d of diffs) {
    if (Math.abs(d) <= tie) ties++;
    else if (d > 0) positive++;
    else negative++;
  }
  const n = positive + negative, k = Math.min(positive, negative);
  if (n === 0) return {positive, negative, ties, n, p: 1};
  let tail = 0;
  if (n <= 1000) {
    // Exact: 2 * sum_{i<=k} C(n, i) / 2^n in integers, one rounding at the end.
    let c = 1n, sum = 0n;
    for (let i = 0; i <= k; i++) {
      if (i > 0) c = c * BigInt(n - i + 1) / BigInt(i);
      sum += c;
    }
    tail = Number(sum * 2n) / 2 ** n;
    return {positive, negative, ties, n, p: Math.min(1, tail)};
  }
  // Log-space terms keep larger n finite.
  let logC = 0;
  for (let i = 0; i <= k; i++) {
    if (i > 0) logC += Math.log(n - i + 1) - Math.log(i);
    tail += Math.exp(logC - n * Math.LN2);
  }
  return {positive, negative, ties, n, p: Math.min(1, 2 * tail)};
}

/** Percentile interval of the mean paired difference over `resamples` seeded resamples of the pairs. */
export function bootstrapMeanCI(diffs, {resamples, level, seed}) {
  const n = diffs.length;
  if (n === 0) return null;
  const next = rng(seed), means = new Float64Array(resamples);
  for (let b = 0; b < resamples; b++) {
    let sum = 0;
    for (let i = 0; i < n; i++) sum += diffs[Math.floor(next() * n)];
    means[b] = sum / n;
  }
  means.sort();
  const alpha = (1 - level) / 2;
  const at = q => means[Math.min(resamples - 1, Math.max(0, Math.floor(q * resamples)))];
  return [at(alpha), at(1 - alpha - 1e-12)];
}

const mean = xs => xs.reduce((a, b) => a + b, 0) / xs.length;
function median(xs) {
  const s = [...xs].sort((a, b) => a - b), m = s.length >> 1;
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}
/** A stable 32-bit key so each (hazard, contrast, metric) cell has its own bootstrap stream, independent of order. */
export function cellSeed(base, ...keys) {
  return parseInt(sha256(base + '/' + keys.join('/')).slice(0, 8), 16);
}

/** Paired statistics for one contrast and metric. */
export function pairedStats(diffs, statistics, ...keys) {
  const ci = bootstrapMeanCI(diffs, {...statistics.bootstrap, seed: cellSeed(statistics.bootstrap.seed, ...keys)});
  return {n: diffs.length, mean: diffs.length ? mean(diffs) : null, median: diffs.length ? median(diffs) : null,
    ci, ci_level: statistics.bootstrap.level, ci_contains_zero: ci ? ci[0] <= 0 && ci[1] >= 0 : null,
    sign: signTest(diffs, statistics.tie_tolerance)};
}

/** Pre-registered metrics of one episode from its camera exposures, its per-tick contact record and its predictions.
 * Exposures and ticks are scored over the policy window only: from the exposure of frame `fromFrame` (the first
 * trained reply, before which every arm is the same episode) to the end of the horizon. */
export function episodeMetrics({exposures: all, ticks: allTicks, predictions, contactSource, fromFrame = 1}) {
  const start = all.find(e => e.frame === fromFrame);
  if (!start) throw new Error('An episode needs the exposure that opens its policy window');
  const exposures = all.filter(e => e.frame >= fromFrame), ticks = allTicks.filter(t => t.tick > start.tick);
  const gap = (e, goal) => Math.hypot(e.xM - goal[0], e.yM - goal[1]);
  let progress = 0, path = 0;
  for (let i = 1; i < exposures.length; i++) {
    const a = exposures[i - 1], b = exposures[i];
    progress += gap(a, a.goalXY) - gap(b, a.goalXY);
    path += Math.hypot(b.xM - a.xM, b.yM - a.yM);
  }
  const risks = predictions.map(p => p.risk).filter(finite);
  const ade = predictions.map(p => p.trajectoryAdeM).filter(finite);
  let impulse = 0, collisions = 0, peak = 0;
  for (const t of ticks) {
    impulse += t.impulseNs;
    peak = Math.max(peak, t.peakN);
    if (t.peakN >= COLLISION_N && t.with !== 'self') collisions++;
  }
  return {
    min_clearance_m: Math.min(...exposures.map(e => e.clearanceM)),
    contact_impulse_ns: impulse,
    collision_ticks: collisions,
    goal_progress_m: progress,
    shield_share: exposures.filter(e => e.shield).length / exposures.length,
    mean_risk: risks.length ? mean(risks) : null,
    trajectory_ade_m: ade.length ? mean(ade) : null,
    // Descriptive only: not tested.
    peak_contact_n: peak,
    contact_ticks: ticks.filter(t => t.peakN > 0).length,
    ticks: ticks.length,
    exposures: exposures.length,
    bumper_samples: exposures.filter(e => e.bumperN > 0).length,
    sampled_path_m: path,
    contact_source: contactSource,
  };
}

/** Everything about an episode that must repeat exactly: no wall clock, latency or rate. */
export function episodeDigest(episode) {
  const {exposures, predictions, ticks, metrics, initial, applied, fall} = episode;
  return sha256(canonical({initial, applied, fall: fall ?? null, metrics,
    exposures: exposures.map(({wallMs, ...e}) => e),
    predictions: predictions.map(({latencyMs, ...p}) => p), ticks}));
}

/** Match an archived episode to its included arm, re-scoring the original
 * exposures and contact ticks over the plan's window. Timing is incidental. */
export function verifyEpisode(episode, row, policy, plan) {
  const arm = row.arms[policy], key = row.hazard + '/' + row.seed + '/' + policy;
  check(episode.hazard === row.hazard && episode.seed === row.seed && episode.policy === policy &&
    episode.physics === plan.physics, 'wrong episode for ' + key);
  check(episode.firstClipSha256 === arm.firstClipSha256 && episode.predictions[0]?.clipSha256 === arm.firstClipSha256,
    'first clip differs for ' + key);
  check(episode.digest === arm.digest && episodeDigest(episode) === arm.digest, 'episode digest for ' + key);
  const metrics = episodeMetrics({...episode, fromFrame: plan.policy_window.from_frame,
    contactSource: plan.physics === 'world' ? 'world-bumper-per-tick' : 'planar-pgs-pre-acceptance'});
  check(canonical(metrics) === canonical(episode.metrics) && canonical(metrics) === canonical(arm.metrics),
    'episode metrics for ' + key);
}

/** One row per pair: each arm's metrics and the planned contrasts' differences. */
export function pairRow({hazard, seed, index, arms, factor}, plan) {
  const metrics = planMetrics(plan), differences = {};
  for (const [a, b] of plan.contrasts) {
    const d = {};
    for (const m of metrics) {
      const x = arms[a]?.metrics[m], y = arms[b]?.metrics[m];
      d[m] = finite(x) && finite(y) ? x - y : null;
    }
    differences[a + '_minus_' + b] = d;
  }
  return {hazard, seed, index, ...(factor && {factor}), status: 'included', arms, differences};
}

/** Per-hazard (and per factor level) paired statistics of every planned contrast and metric. */
export function summarize(rows, plan, key = r => r.hazard) {
  const groups = new Map();
  for (const row of rows) {
    const k = key(row);
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(row);
  }
  const out = {};
  for (const [k, group] of groups) {
    const included = group.filter(r => r.status === 'included');
    const contrasts = {};
    for (const [a, b] of plan.contrasts) {
      const name = a + '_minus_' + b, cell = {};
      for (const m of planMetrics(plan)) {
        const diffs = included.map(r => r.differences[name][m]).filter(finite);
        cell[m] = pairedStats(diffs, plan.statistics, k, name, m);
      }
      contrasts[name] = cell;
    }
    out[k] = {pairs: group.length, included: included.length, excluded: group.length - included.length, contrasts};
  }
  return out;
}

/** The plan's falsifier: at the declared size, no hazard and metric of the primary contrast (apply minus observe) has
 * an interval excluding zero. The other contrast is the negative control: it calibrates the metrics' range, so its
 * cells are listed under `calibration` and never count as an effect of applying BADAS. */
export function falsifier(summary, plan, minimumN = 10) {
  const primary = plan.primary.contrast ?? plan.contrasts[0].join('_minus_');
  const cells = [];
  for (const [group, s] of Object.entries(summary)) {
    for (const [contrast, metrics] of Object.entries(s.contrasts)) {
      for (const [metric, st] of Object.entries(metrics)) cells.push({group, contrast, metric, ...st});
    }
  }
  const excludesZero = cells.filter(c => c.n >= minimumN && c.ci_contains_zero === false)
    .map(({group, contrast, metric, mean, ci}) => ({group, contrast, metric, mean, ci}));
  const sized = cells.filter(c => c.n >= minimumN && c.contrast === primary);
  const detected = excludesZero.filter(c => c.contrast === primary);
  // An included row may still lack a measurement. Count usable pairs per metric.
  const groups = Object.values(summary);
  const allSized = groups.length > 0 && groups.every(s => s.included >= minimumN &&
    planMetrics(plan).every(m => s.contrasts[primary]?.[m]?.n >= minimumN));
  return {minimum_n: minimumN, contrast: primary, every_group_sized: allSized, detected,
    calibration: excludesZero.filter(c => c.contrast !== primary),
    verdict: !allSized ? 'not evaluated: fewer than ' + minimumN + ' included pairs in a group'
      : detected.length ? 'effect detected in ' + detected.length + ' of ' + sized.length + ' cells'
        : 'no detectable effect at this scale'};
}

export const PLANAR_ENGINE = 'rust-wasm-delassus-frob-lie';

/** The report's statement of the physics every arm ran in. */
export function physicsSection(physics, robot) {
  return physics === 'world'
    ? {name: 'world', backend: 'frankensim-world (focal robot) + ' + PLANAR_ENGINE + ' (peers)', focal: robot,
      focal_acceptance: 'planar motion acceptance off for the focal world robot (worldAcceptance=off); it moves only by its feet',
      peers: 'planar; a planar peer couples to the world robot only through the acceptance fraction, which is off, so world robot-peer contacts are not physical'}
    : {name: 'planar', backend: PLANAR_ENGINE, focal: robot,
      focal_acceptance: 'the scene cuts each proposed motion to its collision-free fraction',
      peers: 'planar (' + PLANAR_ENGINE + ')'};
}

/** The speed BADAS received, as the page parameters set it. */
export function speedProvenance(params) {
  const sigma = Number(params.speed_noise_std_mps ?? 0), bias = Number(params.speed_bias ?? 0);
  const base = (params.speed_source ?? 'ground-truth') === 'odometry' ? 'odometry estimate' : 'ground truth';
  return sigma || bias
    ? `${base} with seeded readout noise sigma=${sigma} m/s and bias ${bias >= 0 ? '+' : ''}${+(bias * 100).toFixed(6)}%` : base;
}

/** One report from batches of one study, such as one run per hazard or a run continued after an interruption. The
 * batches must share the plan, the page build, the page parameters and the robot, and no pair may appear twice. The
 * statistics and the falsifier are computed again over every pair. */
export function mergeReports(reports) {
  check(Array.isArray(reports) && reports.length > 0, 'batches to merge');
  const [first] = reports, plan = first.plan.plan, seen = new Set(), pairs = [], exclusions = [];
  for (const r of reports) {
    validateReport(r);
    check(r.plan.sha256 === first.plan.sha256, 'batches share one plan');
    check(canonical(r.runner.params) === canonical(first.runner.params) && r.runner.robot === first.runner.robot &&
      r.runner.page_sha256 === first.runner.page_sha256, 'batches share the page build, its parameters and the robot');
    for (const p of r.pairs) {
      const key = p.hazard + '/' + p.seed;
      check(!seen.has(key), 'pair ' + key + ' appears in two batches');
      seen.add(key);
      pairs.push(p);
    }
    exclusions.push(...r.exclusions);
  }
  const order = p => plan.hazards.indexOf(p.hazard) * 1e6 + p.seed;
  pairs.sort((a, b) => order(a) - order(b));
  exclusions.sort((a, b) => order(a) - order(b));
  const summary = summarize(pairs, plan), starts = reports.map(r => r.runner.started), ends = reports.map(r => r.runner.finished);
  return validateReport({...first, runner: {...first.runner, started: starts.sort()[0], finished: ends.sort().at(-1),
    hazards: plan.hazards.filter(h => pairs.some(p => p.hazard === h)), first_seed: Math.min(...pairs.map(p => p.seed)),
    pairs: new Set(pairs.map(p => p.seed)).size, batches: reports.map(r => r.runner)},
  pairs, exclusions, summary, falsifier: falsifier(summary, plan)});
}

/** A factor level against the default level of the same plan, seed by seed and arm by arm: the level's metric minus
 * the default's, with the plan's paired statistics. Reports must share the plan, hazard and seeds; a seed excluded in
 * either is left out. `identical` lists the arms whose episodes repeated bit for bit (expected only at the default). */
export function factorEffect(defaultReport, levelReport, metrics = Object.keys(METRICS)) {
  if (defaultReport.plan.sha256 !== levelReport.plan.sha256) throw new Error('A factor level must run the same plan');
  const plan = defaultReport.plan.plan, cells = {};
  const included = r => new Map(r.pairs.filter(p => p.status === 'included').map(p => [p.hazard + '/' + p.seed, p]));
  const base = included(defaultReport), level = included(levelReport);
  const keys = [...base.keys()].filter(k => level.has(k)).sort();
  const rows = keys.map(k => {
    const a = base.get(k), b = level.get(k);
    return {hazard: a.hazard, seed: a.seed, arms: Object.fromEntries(plan.arms.map(arm => [arm, {
      default_digest: a.arms[arm].digest, level_digest: b.arms[arm].digest,
      identical: a.arms[arm].digest === b.arms[arm].digest,
      differences: Object.fromEntries(metrics.map(m => {
        const x = b.arms[arm].metrics[m], y = a.arms[arm].metrics[m];
        return [m, finite(x) && finite(y) ? x - y : null];
      }))}]))};
  });
  for (const arm of plan.arms) {
    cells[arm] = {};
    for (const m of metrics) {
      const diffs = rows.map(r => r.arms[arm].differences[m]).filter(finite);
      cells[arm][m] = pairedStats(diffs, plan.statistics, 'factor', JSON.stringify(levelReport.runner?.params ?? {}), arm, m);
    }
  }
  return {params: levelReport.runner?.params ?? {}, pairs: rows.length, rows, effects: cells,
    identical_arms: plan.arms.filter(arm => rows.length > 0 && rows.every(r => r.arms[arm].identical))};
}

function check(condition, message) { if (!condition) throw new Error('Invalid study report: ' + message); }
/** The report schema. The study refuses to write a report this rejects. */
export function validateReport(report) {
  check(report?.schema === REPORT_SCHEMA, 'schema');
  check(report.reality === 'no-claim', 'reality must be no-claim');
  check(typeof report.speed === 'string' && report.speed.length > 0, 'speed provenance');
  check(/^[a-f0-9]{64}$/.test(report.plan?.sha256) && report.plan.sha256 === planSha256(report.plan.plan), 'plan hash');
  validatePlan(report.plan.plan);
  check(typeof report.physics?.backend === 'string' && typeof report.physics.peers === 'string' &&
    report.physics.name === report.plan.plan.physics, 'physics backend, as the plan names it');
  check(Array.isArray(report.pairs) && Array.isArray(report.exclusions), 'pairs and exclusions');
  const plan = report.plan.plan, metrics = planMetrics(plan);
  const seen = new Set(), exclusions = new Map();
  check(report.pairs.length > 0, 'empty report');
  for (const row of report.pairs) {
    const key = row.hazard + '/' + row.seed;
    check(Number.isInteger(row.seed) && row.seed >= plan.seeds.first && row.seed < plan.seeds.first + plan.seeds.pairs &&
      plan.hazards.includes(row.hazard), 'unregistered pair ' + key);
    check(!seen.has(key), 'duplicate pair ' + key);
    seen.add(key);
    if (row.status === 'excluded') {
      check(typeof row.reason === 'string' && row.reason.startsWith('Excluded patrol seed ' + row.seed + ': ') &&
        /^Excluded patrol seed \d+: \S+ obstructed at tick zero$/.test(row.reason) && !row.arms && !row.differences,
        'exclusion reason for ' + key);
      exclusions.set(key, row);
      continue;
    }
    check(row.status === 'included', 'pair status');
    const shas = new Set();
    for (const arm of plan.arms) {
      const a = row.arms?.[arm];
      check(a && typeof a.firstClipSha256 === 'string' && /^[a-f0-9]{64}$/.test(a.firstClipSha256) &&
        typeof a.digest === 'string' && /^[a-f0-9]{64}$/.test(a.digest), arm + ' clip and digest');
      check(a.seed === row.seed, arm + ' seed');
      check(canonical(a.initial) === canonical(row.arms.observe?.initial), arm + ' initial state');
      if (a.initial) {
        const world = a.initial.patrol_world;
        const hazard = row.hazard === 'door' ? world?.door : row.hazard;
        check(world?.seed === row.seed && hazard &&
          canonical(world.active_hazards) === canonical(hazard === 'none' ? [] : [hazard]), arm + ' patrol world');
      }
      check(a.policy === undefined || a.policy === arm, arm + ' policy');
      check(a.predictions === undefined || a.predictions?.[0]?.clipSha256 === a.firstClipSha256, arm + ' first prediction');
      for (const m of metrics) check(a.metrics?.[m] === null || finite(a.metrics?.[m]), arm + ' metric ' + m);
      shas.add(a.firstClipSha256);
    }
    check(shas.size === 1, 'every arm sees the same first clip');
    check(canonical(row.differences) === canonical(pairRow(row, plan).differences), 'inconsistent contrasts for ' + key);
  }
  for (const e of report.exclusions) {
    const key = e.hazard + '/' + e.seed, row = exclusions.get(key);
    check(row && row.seed === e.seed && row.reason === e.reason, 'unmatched exclusion ' + key);
    exclusions.delete(key);
  }
  check(exclusions.size === 0, 'excluded pair not listed');
  // Merges consume the stored differences. Reproduce those and all deterministic
  // statistics before trusting any of the supplied results.
  const summary = summarize(report.pairs, plan);
  check(canonical(report.summary) === canonical(summary), 'summary differs from paired observations');
  check(canonical(report.falsifier) === canonical(falsifier(summary, plan)), 'inconsistent falsifier verdict');
  return report;
}
