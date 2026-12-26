/** Pre-registered paired closed-loop study: plan, per-episode metrics, paired statistics and report schema.
 * Pure functions only; evaluate_camera_policy.mjs drives the browser and calls these. */
import {createHash} from 'node:crypto';
import {isDeepStrictEqual} from 'node:util';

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
const hash = x => typeof x === 'string' && /^[a-f0-9]{64}$/.test(x);
const nonnegative = x => finite(x) && x >= 0;
export const validReplication = id => typeof id === 'string' && /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/.test(id);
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
  const minimum = exclusion.minimum_included_per_hazard;
  need(Number.isSafeInteger(minimum) && minimum >= (physics === 'world' || plan.factors ? 3 : 10) &&
    minimum <= seeds.pairs, 'exclusion.minimum_included_per_hazard');
  need(contrasts.some(([a, b]) => a === 'apply' && b === 'observe') &&
    (primary.contrast ?? 'apply_minus_observe') === 'apply_minus_observe', 'primary contrast must be apply_minus_observe');
  need(new Set(planMetrics(plan)).size === 1 + secondary.length, 'distinct primary and secondary metrics');
  need(Number.isInteger(statistics?.bootstrap?.resamples) && statistics.bootstrap.resamples >= 1000 &&
    finite(statistics.bootstrap.level) && statistics.bootstrap.level > 0 && statistics.bootstrap.level < 1 &&
    Number.isInteger(statistics.bootstrap.seed) && finite(statistics.tie_tolerance) && statistics.tie_tolerance >= 0,
    'statistics.bootstrap {resamples>=1000, level, seed} and tie_tolerance');
  need(physics === 'planar' || physics === 'world', 'physics planar or world');
  need(typeof plan.robot === 'string' && plan.robot.length > 0, 'robot');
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
  if (!nonnegative(tie)) throw new RangeError('signTest requires a finite nonnegative tie tolerance');
  let positive = 0, negative = 0, ties = 0;
  for (const d of diffs) {
    if (!finite(d)) throw new RangeError('signTest requires finite differences');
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

const withoutLatency = ({latencyMs: _latency, ...p}) => p;

/** Scan top-down RGB in exposure order before consulting clip hashes or model outputs. */
export function firstRgbDifference(left, right, count = 16) {
  return compareRgb(left, right, count).difference;
}

// Describe the *whole* observed mismatch. Even a single changed byte is still a
// failure. The plan's statistical tie tolerance never applies to replay.
function compareRgb(left, right, count) {
  for (const sequence of [left, right]) {
    if (sequence.length !== count || count < 16) throw new Error('Expected all 16 pre-action frames and any requested continuation');
    for (let i = 0; i < count; i++) {
      if (!(sequence[i] instanceof Uint8Array) || sequence[i].length !== 256 * 256 * 3) {
        throw new Error('Missing or incomplete RGB frame ' + (i + 1));
      }
    }
  }
  let difference = null;
  const bounds = {frames: count, pixels: count * 256 * 256, bytes: count * 256 * 256 * 3,
    changedFrames: [], changedPixels: 0, changedBytes: 0, maxChannelDelta: 0};
  for (let i = 0; i < count; i++) {
    const a = left[i], b = right[i];
    if (Buffer.compare(a, b) === 0) continue;
    bounds.changedFrames.push(i + 1);
    let previous = -1;
    for (let byte = 0; byte < a.length; byte++) {
      if (a[byte] === b[byte]) continue;
      const pixel = Math.floor(byte / 3), start = 3 * pixel;
      if (pixel !== previous) bounds.changedPixels++;
      previous = pixel;
      bounds.changedBytes++;
      bounds.maxChannelDelta = Math.max(bounds.maxChannelDelta, Math.abs(a[byte] - b[byte]));
      difference ??= {frame: i + 1, byte, x: pixel % 256, y: Math.floor(pixel / 256),
        left: [...a.subarray(start, start + 3)], right: [...b.subarray(start, start + 3)]};
    }
  }
  return {difference, bounds};
}

const exposureInput = ({wallMs: _wall, ...x}) => x;
const clipHash = (frames, end) => sha256(Buffer.concat(frames.slice(end - 16, end)));

// Do not attribute a prediction to an edited frame or a stale diagnostic.
// Keep reporting the first difference even when the rest cannot be verified.
function replayImpact(a, b) {
  for (const {episode: e, trace, frames} of [a, b]) {
    if (frames.length !== e.samples || e.predictions.length !== Math.floor(e.samples / 16) ||
        e.firstClipSha256 !== e.predictions[0].clipSha256 || e.digest !== episodeDigest(e) ||
        frames.some((frame, i) => sha256(frame) !== trace.stages[i].raw)) return null;
    for (const [i, p] of e.predictions.entries()) {
      if (p.frame !== (i + 1) * 16 || p.model !== 'badas3-webgpu' || !finite(p.risk) ||
          !nonnegative(p.speed) || p.clipSha256 !== clipHash(frames, p.frame)) return null;
    }
  }
  const left = a.episode, right = b.episode;
  const windows = [];
  for (const [i, p] of left.predictions.entries()) {
    const q = right.predictions[i];
    if (isDeepStrictEqual(withoutLatency(p), withoutLatency(q))) continue;
    windows.push({window: i + 1, clipChanged: p.clipSha256 !== q.clipSha256,
      riskDelta: Math.abs(p.risk - q.risk), speedDelta: Math.abs(p.speed - q.speed), modeChanged: p.mode !== q.mode});
  }
  const metricDeltas = {};
  for (const key of Object.keys(METRICS)) {
    const x = left.metrics[key], y = right.metrics[key];
    if (x !== y) metricDeltas[key] = finite(x) && finite(y) ? Math.abs(x - y) : null;
  }
  return {windows, metricDeltas, sameEpisode: left.digest === right.digest,
    sameMotion: isDeepStrictEqual(a.trace.poses, b.trace.poses) && isDeepStrictEqual(left.ticks, right.ticks) &&
      isDeepStrictEqual(left.exposures.map(exposureInput), right.exposures.map(exposureInput))};
}

/** Two independent captures. Only a repeat of the same policy must also match after frame 16. */
export function compareFirstClip(a, b) {
  const identity = ({source, inputs, episode: e}) => ({
    page: source.page, requested: source.requested, browser: source.browser, inputs,
    seed: e.seed, hazard: e.hazard, robot: e.robot, generation: e.generation, physics: e.physics,
    backend: e.physicsBackend, renderer: e.renderer, route: e.rendererRoute, params: e.params,
    model: e.predictions[0]?.model, samples: e.samples,
  });
  same(identity(a), identity(b), 'camera inputs');
  same(a.trace.device, b.trace.device, 'camera inputs.device');
  const first = a.episode, second = b.episode;
  const repeated = first.policy === second.policy;
  if (repeated) same(a.frames.length, b.frames.length, 'same-arm trace length');
  const count = repeated ? a.frames.length : 16;
  same(first.initial, second.initial, 'initial pose');
  for (const {trace, episode, source, inputs, frames} of [a, b]) {
    check(hash(source.page) && source.browser && source.requested === 'webgl' &&
      episode.rendererRoute === 'webgl' && episode.renderer === 'WebGPU-backed' &&
      episode.predictions[0]?.model === 'badas3-webgpu' && hash(inputs.checkpointSha256),
      'missing trained route or source');
    check(episode.predictions[0].frame === 16 && finite(episode.predictions[0].risk) &&
      nonnegative(episode.predictions[0].speed), 'missing first prediction or input speed');
    // Older first-clip archives predate the explicit capture horizon.
    if (source.traceFrames !== undefined) same(frames.length, source.traceFrames, 'declared trace length');
    if (source.doubleRead) same(frames.length, episode.samples, 'double-read trace length');
    check(trace.device?.length === 4 && trace.poses.length === (frames.length - 1) * 4 && trace.stages.length === frames.length &&
      (frames.length === 16 || frames.length === episode.samples) && episode.ticks.length >= trace.poses.length &&
      episode.exposures.length >= frames.length, 'incomplete camera observations');
    check(episode.ticks.slice(0, 60).every((tick, i) => tick.tick === i + 1), 'unordered pre-action tick');
    for (const [i, stage] of trace.stages.entries()) {
      if (source.doubleRead || stage.secondRaw !== undefined) {
        check(hash(stage.raw) && stage.secondRaw === stage.raw, 'missing or different second GPU readback at frame ' + (i + 1));
      }
    }
  }
  same(a.trace.poses.slice(0, 60), b.trace.poses.slice(0, 60), 'accepted pose');
  same(first.ticks.slice(0, 60), second.ticks.slice(0, 60), 'pre-action tick');
  const exposures = e => e.exposures.slice(0, 16).map(exposureInput);
  same(exposures(first), exposures(second), 'pre-action exposure');
  const {difference, bounds} = compareRgb(a.frames.slice(0, count), b.frames.slice(0, count), count);
  // ADE uses future motion. Compare the reply before looking at the action it caused.
  const prediction = ({latencyMs: _latency, trajectoryAdeM: _ade, ...p}) => p;
  for (let i = 0; i < count; i++) {
    if (i >= 16) {
      const interval = entries => entries.slice((i - 1) * 4, i * 4);
      same(interval(a.trace.poses), interval(b.trace.poses), 'accepted pose at frame ' + (i + 1));
      same(interval(first.ticks), interval(second.ticks), 'mechanics at frame ' + (i + 1));
      same(exposureInput(first.exposures[i]), exposureInput(second.exposures[i]), 'exposure at frame ' + (i + 1));
    }
    const x = a.trace.stages[i], y = b.trace.stages[i];
    for (const key of ['state', 'camera', 'scene', 'draws', 'count']) same(x[key], y[key], 'frame ' + (i + 1) + '.' + key);
    for (const {trace, episode, frames} of [a, b]) {
      const stage = trace.stages[i], exposure = episode.exposures[i];
      check(stage.state?.overview?.length === 16 && stage.tick === i * 4 && exposure.tick === stage.tick && exposure.frame === i + 1 &&
        exposure.timeS === i / 8 && stage.count > 0, 'missing draw or unordered exposure ' + (i + 1));
      if (stage.raw !== sha256(frames[i])) {
        if (difference?.frame === i + 1) return {difference, bounds, stage: 'worker RGB differs from readback'};
        throw new Error('GPU readback differs from worker RGB at frame ' + (i + 1));
      }
    }
    if (difference?.frame === i + 1) {
      return {difference, bounds, stage: 'GPU readback', bothReadTwice: !!(a.source.doubleRead && b.source.doubleRead),
        impact: repeated ? replayImpact(a, b) : null};
    }
    if ((i + 1) % 16 === 0) {
      // Both byte streams have matched through this window, including each raw readback.
      const window = (i + 1) / 16;
      const digest = clipHash(a.frames, i + 1);
      for (const e of [first, second]) {
        const reply = e.predictions[window - 1];
        check(reply?.frame === i + 1 && reply.model === 'badas3-webgpu' &&
          finite(reply.risk) && nonnegative(reply.speed), 'missing or invalid prediction at frame ' + (i + 1));
        if (window === 1) same(e.firstClipSha256, digest, 'first clip SHA-256');
        same(reply.clipSha256, digest, 'clip ' + window + ' SHA-256');
      }
      same(prediction(first.predictions[window - 1]), prediction(second.predictions[window - 1]),
        'prediction at frame ' + (i + 1));
    }
  }
  if (repeated) {
    for (let i = Math.floor(count / 16); i < first.predictions.length; i++) {
      same(first.predictions[i].clipSha256, second.predictions[i]?.clipSha256, 'same-arm clip ' + (i + 1));
    }
    const digest = episodeDigest(first);
    same(digest, episodeDigest(second), 'same-arm episode digest');
    for (const e of [first, second]) {
      if (e.digest !== undefined) same(e.digest, digest, 'recorded episode digest');
    }
  }
  return {difference: null, clip: first.firstClipSha256, repeated, bytes: count * 256 * 256 * 3};
}

/** Everything about an episode that must repeat exactly: no wall clock, latency or rate. */
export function episodeDigest(episode) {
  const {exposures, predictions, ticks, metrics, initial, applied, fall} = episode;
  return sha256(canonical({initial, applied, fall: fall ?? null, metrics,
    exposures: exposures.map(({wallMs: _wallMs, ...e}) => e), predictions: predictions.map(withoutLatency), ticks}));
}

/** Report the first different leaf, including missing keys and array entries. */
function same(actual, expected, field) {
  if (isDeepStrictEqual(actual, expected)) return;
  if (actual && expected && typeof actual === 'object' && typeof expected === 'object' &&
      Array.isArray(actual) === Array.isArray(expected)) {
    for (const k of new Set([...Object.keys(expected), ...Object.keys(actual)])) {
      same(actual[k], expected[k], field + (Array.isArray(expected) ? '[' + k + ']' : '.' + k));
    }
  }
  check(false, field + ' differs');
}

/** Values exposed by getStats() after the worker has accepted the trained checkpoint. */
export function studyInputs(physics, params) {
  const appearance = Object.fromEntries(Object.entries(params).filter(([k]) => k.startsWith('appearance_'))
    .map(([k, value]) => [k.slice('appearance_'.length), Number(value)]));
  return {checkpointSha256: 'ef0e12517cbea460e644e8aa6153f52923306b1cc7651fc74ed5551688c011c7',
    worldAcceptance: physics === 'world' ? 'off' : 'scene', speedInput: params.speed_source ?? 'ground-truth',
    speedNoiseStdMps: Number(params.speed_noise_std_mps ?? 0), speedBias: Number(params.speed_bias ?? 0),
    appearance: Object.keys(appearance).length ? appearance : null};
}

/** Separate the capture identity from the repeatable episode digest: a sweep's default level must
 * still reproduce a base episode even though the plans differ. */
export function captureIdentity(plan, runner) {
  const {replication, page_sha256, inputs, factor, capture_set} = runner;
  return {replication, plan_sha256: planSha256(plan), page_sha256, inputs, factor,
    ...(capture_set !== undefined && {capture_set})};
}

/** Fail at the first incompatible arm, before admitting another page or reusing a saved result. */
export function checkPair(base, other) {
  same(other.initial, base.initial, 'Every arm must start at the same pose, goal, hazards and clock');
  same(other.robot, base.robot, 'paired robot');
  same(other.simS, base.simS, 'paired duration');
  same(other.firstClipSha256, base.firstClipSha256, 'Every arm must see the same first clip');
  same(other.predictions[0].mode, base.predictions[0].mode, 'first prediction mode');
  same(other.predictions[0].risk, base.predictions[0].risk, 'first prediction risk');
}

const scientificArm = ({wallS: _wallS, loadS: _loadS, ...arm}) => arm;
const binding = (capture, hazard, {binding_sha256: _binding, ...arm}) =>
  sha256(canonical({capture, hazard, arm: scientificArm(arm)}));

/** The only projection used by the recorder and the offline verifier. */
export function armSummary(e) {
  const arm = {seed: e.seed, policy: e.policy, firstClipSha256: e.firstClipSha256, digest: e.digest, metrics: e.metrics,
    samples: e.samples, simS: e.simS, wallS: e.wallS, loadS: e.loadS, applied: e.applied, fall: e.fall,
    initial: e.initial, predictions: e.predictions.map(withoutLatency)};
  if (e.capture) arm.binding_sha256 = binding(e.capture, e.hazard, arm);
  return arm;
}

function checkPredictions(arm, plan, key) {
  const {windows, frames_per_window: frames} = plan.horizon;
  check(arm.samples === windows * frames + 1, key + ' samples');
  check(arm.simS === windows * frames / 8, key + ' simS');
  check(Array.isArray(arm.predictions) && arm.predictions.length === windows, key + ' predictions.length');
  const robot = plan.robot + '-01';
  check(Array.isArray(arm.initial?.roster) && arm.initial.roster.includes(robot), key + ' initial.roster');
  for (const [i, p] of arm.predictions.entries()) {
    const field = key + ' predictions[' + i + ']', frame = (i + 1) * frames;
    check(p?.frame === frame, field + '.frame');
    check(p.exposureTick === (frame - 1) * 4, field + '.exposureTick');
    check(p.captureS === (frame - 1) / 8, field + '.captureS');
    check(p.robot === robot && Number.isSafeInteger(p.generation) && p.generation > 0, field + '.robot/generation');
    check(p.model === 'badas3-webgpu' && p.controlSteps === 64 && p.dtS === .1, field + '.model/controlSteps/dtS');
    check(p.speedSource === 'sensor' && nonnegative(p.speed), field + '.speed');
    check(Number.isInteger(p.mode) && p.mode >= 0 && p.mode < 6, field + '.mode');
    check(nonnegative(p.risk) && p.risk <= 1 && finite(p.riskLogit), field + '.risk/riskLogit');
    check(p.trajectoryAdeM === null || nonnegative(p.trajectoryAdeM), field + '.trajectoryAdeM');
    check(hash(p.clipSha256), field + '.clipSha256');
  }
  check(arm.predictions[0].clipSha256 === arm.firstClipSha256, key + ' first clip firstClipSha256');
  same(arm.applied, arm.policy === 'observe' ? [] : arm.predictions.map(p => p.frame), key + ' applied');
  check(arm.fall === null || (plan.physics === 'world' && Number.isSafeInteger(arm.fall?.tick) && arm.fall.tick > 0 &&
    arm.fall.id === robot && typeof arm.fall.leg === 'string' && Object.hasOwn(arm.fall, 'contact_link') &&
    Object.hasOwn(arm.fall, 'contact_with') && arm.fall.in_horizon === (arm.fall.tick <= (arm.samples - 1) * 4)), key + ' fall');
}

/** Re-score exactly the registered window. A legacy episode can be checked against its observations,
 * but cannot establish its page, checkpoint, acceptance settings or replication. */
export function verifyEpisode(e, row, policy, plan, runner) {
  const key = row.hazard + '/' + row.seed + '/' + policy, arm = row.arms[policy], world = plan.physics === 'world';
  for (const [field, value] of Object.entries({hazard: row.hazard, seed: row.seed, policy, physics: plan.physics})) {
    check(e[field] === value, 'wrong episode for ' + key + ' ' + field);
  }
  const identity = {archetype: plan.robot, robot: plan.robot + '-01', params: runner.params, physicsBackend: PLANAR_ENGINE,
    worldStanding: world, renderer: 'WebGPU-backed', rendererRoute: 'webgl'};
  for (const [field, value] of Object.entries(identity)) same(e[field], value, key + ' ' + field);
  same(e.capture, runner.replication ? captureIdentity(plan, runner) : undefined, key + ' capture');
  checkPredictions(e, plan, key);
  check(Array.isArray(e.exposures) && e.exposures.length === e.samples, key + ' exposures.length');
  check(Array.isArray(e.ticks) && e.ticks.length === 4 * (e.samples - 1), key + ' ticks.length (incomplete digest)');
  for (const [i, x] of e.exposures.entries()) {
    const field = key + ' exposures[' + i + ']', model = i - i % plan.horizon.frames_per_window;
    check(x?.frame === i + 1 && x.tick === 4 * i && x.timeS === i / 8, field + '.frame/tick/timeS');
    check(x.modelFrame === model && x.appliedFrame === (policy === 'observe' ? 0 : model), field + '.modelFrame/appliedFrame');
    for (const name of ['xM', 'yM', 'yawRad', 'clearanceM', 'speedMps', 'bumperN', 'remainingM']) {
      check(finite(x[name]), field + '.' + name);
    }
    check(x.speedMps >= 0 && x.bumperN >= 0 && typeof x.shield === 'boolean', field + '.speedMps/bumperN/shield');
    check(typeof x.goal === 'string' && Array.isArray(x.goalXY) && x.goalXY.length === 2 && x.goalXY.every(finite),
      field + '.goal/goalXY');
  }
  const start = e.exposures[0];
  for (const [k, value] of Object.entries({tick: 0, timeS: 0, x: start.xM, y: start.yM, yaw: start.yawRad,
    goal: start.goal, goalXY: start.goalXY, engine: PLANAR_ENGINE})) same(e.initial[k], value, key + ' initial.' + k);
  check(hash(e.initial.patrol_world?.family_sha256), key + ' initial.patrol_world.family_sha256');
  check(e.initial.hazards && Object.values(e.initial.hazards).every(v => typeof v === 'boolean'), key + ' initial.hazards');
  same(Object.keys(e.initial.hazards).filter(h => e.initial.hazards[h]), e.initial.patrol_world.active_hazards,
    key + ' initial.hazards');
  for (const [i, p] of e.predictions.entries()) {
    const field = key + ' predictions[' + i + ']';
    check(p.generation === e.generation, field + '.generation');
    check(Math.abs(p.speed - e.exposures[p.frame - 1].speedMps) <= 1e-5, field + '.speed');
  }
  for (const [i, t] of e.ticks.entries()) {
    const field = key + ' ticks[' + i + ']';
    check(t?.tick === i + 1 && t.id === e.robot, field + '.tick/id');
    check(nonnegative(t.peakN) && nonnegative(t.impulseNs), field + '.peakN/impulseNs');
    check(world ? t.generation === e.generation && t.build === 1 && t.substepS > 0 && finite(t.substepS) && finite(t.clearanceM)
      : t.dtS === 1 / 32 && t.impulseNs === t.peakN * t.dtS, field + ' physics');
  }
  const metrics = episodeMetrics({...e, fromFrame: plan.policy_window.from_frame,
    contactSource: world ? 'world-bumper-per-tick' : 'planar-pgs-pre-acceptance'});
  same(e.metrics, metrics, key + ' episode metrics');
  same(arm.metrics, metrics, key + ' episode metrics');
  same(scientificArm(arm), scientificArm(armSummary(e)), key);
  check(e.digest === episodeDigest(e), key + ' episode digest');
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

/** Project the whole registered schedule, including groups with no observations. Missing seeds
 * contribute neither zero differences nor exclusions. Preserve the order of the bootstrap inputs. */
export function summarize(rows, plan) {
  const groups = new Map(plan.hazards.map(h => [h, []]));
  for (const row of rows) {
    check(groups.has(row.hazard), 'unplanned hazard ' + row.hazard);
    groups.get(row.hazard).push(row);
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
    const seeds = group.map(r => r.seed).sort((a, b) => a - b);
    const {first, pairs} = plan.seeds;
    check(seeds.every((s, i) => Number.isInteger(s) && s >= first && s < first + pairs && s !== seeds[i - 1]),
      k + ' duplicate or unplanned seed');
    let next = first;
    for (const seed of seeds) {
      if (seed !== next) break;
      next++;
    }
    const excluded = group.filter(r => r.status === 'excluded').map(r => r.seed).sort((a, b) => a - b);
    const unmeasured = Object.fromEntries(planMetrics(plan).map(m => [m, included
      .filter(r => !finite(r.differences.apply_minus_observe[m])).map(r => r.seed).sort((a, b) => a - b)]));
    out[k] = {pairs: group.length, included: included.length, excluded: excluded.length, contrasts,
      coverage: {scheduled: pairs, first_seed: first, missing: pairs - seeds.length,
        first_missing: next < first + pairs ? next : null, excluded_seeds: excluded, unmeasured}};
  }
  return out;
}

/** Check the arithmetic of old reports before replacing their subset verdict in memory. */
function historicalFalsifier(summary, plan) {
  const minimumN = 10;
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

/** The interval rule covers all five apply-minus-observe metrics. Only the primary metric is
 * confirmatory. Controls calibrate the range and never enter that decision. */
export function falsifier(summary, plan, runner) {
  validatePlan(plan);
  check(runner === undefined || (runner && typeof runner === 'object' && !Array.isArray(runner)),
    'the registered plan alone sets the minimum');
  const minimum = plan.exclusion.minimum_included_per_hazard, contrast = 'apply_minus_observe';
  const groups = {}, descriptive = [], calibration = [], metrics = planMetrics(plan), seen = [];
  let first = null;
  for (const hazard of plan.hazards) {
    const s = summary[hazard], c = s?.coverage;
    if (s?.pairs) seen.push(hazard);
    const cells = s?.contrasts[contrast];
    const usable = Object.fromEntries(metrics.map(m => [m, cells?.[m]?.n ?? 0]));
    const short = metrics.find(m => usable[m] < minimum || !cells[m].ci);
    const accounted = c && c.scheduled === plan.seeds.pairs && c.first_seed === plan.seeds.first &&
      c.missing === 0 && s.pairs === plan.seeds.pairs;
    const status = !s?.pairs ? 'absent' : !accounted ? 'interrupted' : !s.included ? 'all-excluded' :
      short ? 'undersized' : 'complete';
    groups[hazard] = {status, scheduled: plan.seeds.pairs, seen: s?.pairs ?? 0, included: s?.included ?? 0,
      excluded: s?.excluded ?? 0, missing: c?.missing ?? plan.seeds.pairs, usable};
    if (!first && status !== 'complete') {
      const seed = c?.first_missing ?? c?.unmeasured[short]?.[0] ?? c?.excluded_seeds[0] ?? plan.seeds.first;
      first = {hazard, seed, metric: short ?? plan.primary.metric, status};
    }
    for (const [name, observations] of Object.entries(s?.contrasts ?? {})) {
      for (const [metric, st] of Object.entries(observations)) {
        if (st.n < minimum || !st.ci || (st.ci[0] <= 0 && st.ci[1] >= 0)) continue;
        const list = name === contrast ? descriptive : calibration;
        list.push({group: hazard, contrast: name, metric, n: st.n, mean: st.mean, ci: st.ci});
      }
    }
  }
  const reason = first?.status ?? (runner?.stopped ? 'stopped replication' :
    plan.factors ? 'factor comparison required' : plan.physics === 'world' ? 'descriptive world check' :
      runner && !runner.replication ? 'legacy replication unknown' : null);
  const detected = reason ? [] : descriptive.filter(d => d.metric === plan.primary.metric);
  const verdict = reason ? 'not evaluated: ' + reason : detected.length ? 'primary interval excludes zero' :
    descriptive.length ? 'only descriptive secondary intervals exclude zero' : 'no detectable effect at this scale';
  return {scope: reason ? 'descriptive' : 'study', minimum_n: minimum, contrast, primary_metric: plan.primary.metric,
    required_groups: plan.hazards, seen_groups: seen, groups, first_ineligible: first, every_group_sized: !first,
    detected, descriptive, calibration, verdict};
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

function conditions({page_sha256, robot, params, factor, replication, inputs, capture_set}) {
  return {page_sha256, robot, params, factor, replication, inputs, capture_set};
}

const firstArm = (report) => {
  const row = report.pairs.find(p => p.status === 'included') ?? report.pairs[0];
  return row.hazard + '/' + row.seed + '/' + (row.status === 'included' ? report.plan.plan.arms[0] : 'excluded');
};

function validateRunner(runner, plan, key) {
  check(runner?.robot === plan.robot, key + ' runner.robot');
  check(hash(runner.page_sha256), key + ' runner.page_sha256');
  const {params, factor, replication, inputs} = runner;
  check(params && typeof params === 'object' && !Array.isArray(params), key + ' runner.params');
  if (plan.factors) {
    const declared = plan.factors[factor?.name]?.levels?.[factor?.level];
    check(declared && typeof declared === 'object', key + ' runner.factor');
    same(factor, {name: factor.name, level: factor.level, params: declared}, key + ' runner.factor');
    same(params, declared, key + ' runner.params');
  } else {
    same(params, {}, key + ' runner.params');
    same(factor, null, key + ' runner.factor');
    same(plan.speed, speedProvenance(params), key + ' plan.speed');
  }
  if (replication !== undefined || inputs !== undefined) {
    check(validReplication(replication), key + ' runner.replication');
    same(inputs, studyInputs(plan.physics, params), key + ' runner.inputs');
  }
  validateBatch(plan, {first: runner.first_seed, pairs: runner.pairs, hazards: runner.hazards, robot: runner.robot});
  check(runner.stopped === undefined || typeof runner.stopped === 'boolean', key + ' runner.stopped');
  if (runner.capture_set !== undefined) {
    check(replication && hash(runner.capture_set), key + ' runner.capture_set');
    check(!runner.stopped, key + ' cannot combine a stopped capture set');
  }
  if (runner.batches !== undefined) {
    check(Array.isArray(runner.batches) && runner.batches.length, key + ' runner.batches');
    for (const [i, batch] of runner.batches.entries()) {
      const field = key + ' runner.batches[' + i + ']';
      same(conditions(batch), conditions(runner), field);
      validateRunner(batch, plan, field);
    }
    check(Boolean(runner.stopped) === runner.batches.some(b => b.stopped), key + ' inconsistent stopped replication');
  }
}

const leaves = r => r.batches ? r.batches.flatMap(leaves) : [r];

/** Check each batch against its own evidence before joining. A prior verification label is never inherited. */
export function mergeReports(reports, readEpisode) {
  check(Array.isArray(reports) && reports.length > 0, 'batches to merge');
  const [first] = reports, plan = first.plan.plan, seen = new Set(), pairs = [], exclusions = [];
  let checked = 0;
  for (const r of reports) {
    validateReport(r, readEpisode);
    const key = firstArm(r);
    check(r.runner, key + ' runner');
    check(r.plan.sha256 === first.plan.sha256, 'batches share one plan');
    same(conditions(r.runner), conditions(first.runner), key + ' batches must share the page build and runner');
    for (const p of r.pairs) {
      const key = p.hazard + '/' + p.seed;
      check(!seen.has(key), 'pair ' + key + ' appears in two batches');
      seen.add(key);
      pairs.push(p);
      if (readEpisode && p.status === 'included') checked += plan.arms.length;
    }
    exclusions.push(...r.exclusions);
  }
  const legacy = !first.runner.replication;
  // Historical split summaries remain available for descriptive replay only.
  check(!legacy || !readEpisode || reports.length === 1, firstArm(first) + ' missing replication identity in legacy batches');
  const order = (a, b) => plan.hazards.indexOf(a.hazard) - plan.hazards.indexOf(b.hazard) || a.seed - b.seed;
  pairs.sort(order);
  exclusions.sort(order);
  const batches = reports.flatMap(r => leaves(r.runner)).sort((a, b) => canonical(a).localeCompare(canonical(b)));
  const summary = summarize(pairs, plan), starts = reports.map(r => r.runner.started), ends = reports.map(r => r.runner.finished);
  const status = !readEpisode ? 'summary-only' : legacy ? 'legacy-insufficient-provenance' :
    checked ? 'episodes-verified' : 'no-included-episodes';
  const runner = {...batches[0], started: starts.sort()[0], finished: ends.sort().at(-1),
    hazards: plan.hazards.filter(h => pairs.some(p => p.hazard === h)), first_seed: Math.min(...pairs.map(p => p.seed)),
    pairs: new Set(pairs.map(p => p.seed)).size, batches, stopped: batches.some(b => b.stopped)};
  return validateReport({schema: REPORT_SCHEMA, reality: 'no-claim', physics: first.physics, speed: first.speed,
    plan: {...first.plan, path: reports.map(r => r.plan.path).sort()[0]},
    verification: {status, checked, verified: legacy ? 0 : checked, ...(legacy && {limitation: 'missing replication and capture inputs'})},
    runner, pairs, exclusions, summary, falsifier: falsifier(summary, plan, runner)});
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
export function validateReport(report, readEpisode) {
  check(report?.schema === REPORT_SCHEMA, 'schema');
  check(report.reality === 'no-claim', 'reality must be no-claim');
  check(typeof report.speed === 'string' && report.speed.length > 0, 'speed provenance');
  check(/^[a-f0-9]{64}$/.test(report.plan?.sha256) && report.plan.sha256 === planSha256(report.plan.plan), 'plan hash');
  validatePlan(report.plan.plan);
  check(Array.isArray(report.pairs) && Array.isArray(report.exclusions), 'pairs and exclusions');
  const plan = report.plan.plan, metrics = planMetrics(plan);
  const seen = new Set(), exclusions = new Map();
  check(report.pairs.length > 0, 'empty report');
  const first = firstArm(report), {runner} = report;
  same(report.physics, physicsSection(plan.physics, plan.robot), first + ' physics backend/physics');
  if (runner || readEpisode) {
    validateRunner(runner, plan, first);
    same(report.speed, speedProvenance(runner.params), first + ' speed');
    if (runner.batches) {
      same(runner.hazards, plan.hazards.filter(h => report.pairs.some(p => p.hazard === h)), first + ' runner.hazards');
      same(runner.first_seed, Math.min(...report.pairs.map(p => p.seed)), first + ' runner.first_seed');
      same(runner.pairs, new Set(report.pairs.map(p => p.seed)).size, first + ' runner.pairs');
    }
  }
  const batches = runner && leaves(runner);
  if (runner?.capture_set) {
    check(report.pairs.length === batches.reduce((n, b) => n + b.hazards.length * b.pairs, 0),
      first + ' incomplete capture schedule');
  }
  for (const row of report.pairs) {
    const key = row.hazard + '/' + row.seed;
    check(Number.isInteger(row.seed) && row.seed >= plan.seeds.first && row.seed < plan.seeds.first + plan.seeds.pairs &&
      plan.hazards.includes(row.hazard), 'unregistered pair ' + key);
    check(!seen.has(key), 'duplicate pair ' + key);
    seen.add(key);
    if (batches) {
      check(batches.some(b => b.hazards.includes(row.hazard) && row.seed >= b.first_seed &&
        row.seed < b.first_seed + b.pairs && row.index === row.seed - b.first_seed), key + ' runner seed/index');
    }
    if (row.status === 'excluded') {
      check(typeof row.reason === 'string' && row.reason.startsWith('Excluded patrol seed ' + row.seed + ': ') &&
        /^Excluded patrol seed \d+: \S+ obstructed at tick zero$/.test(row.reason) && !row.arms && !row.differences,
        'exclusion reason for ' + key);
      exclusions.set(key, row);
      continue;
    }
    check(row.status === 'included', 'pair status');
    same(Object.keys(row.arms ?? {}).sort(), [...plan.arms].sort(), key + ' arms');
    const shas = new Set();
    for (const arm of plan.arms) {
      const a = row.arms[arm], id = key + '/' + arm;
      check(a && hash(a.firstClipSha256) && hash(a.digest), id + ' firstClipSha256/digest');
      check(a.seed === row.seed, id + ' seed');
      same(a.initial, row.arms.observe?.initial, id + ' initial');
      if (a.initial) {
        const world = a.initial.patrol_world;
        const hazard = row.hazard === 'door' ? world?.door : row.hazard;
        check(world?.seed === row.seed && hazard &&
          canonical(world.active_hazards) === canonical(hazard === 'none' ? [] : [hazard]), id + ' patrol world');
      }
      check(a.policy === arm || (!runner?.replication && a.policy === undefined), id + ' policy');
      if (a.predictions !== undefined || runner?.replication) checkPredictions(a, plan, id);
      for (const m of metrics) check(a.metrics?.[m] === null || finite(a.metrics?.[m]), id + ' metric ' + m);
      if (readEpisode) verifyEpisode(readEpisode(row, arm), row, arm, plan, runner);
      if (runner?.replication) {
        same(a.binding_sha256, binding(captureIdentity(plan, runner), row.hazard, a), id + ' binding_sha256');
      } else check(a.binding_sha256 === undefined, id + ' missing runner.replication');
      shas.add(a.firstClipSha256);
    }
    check(shas.size === 1, 'every arm sees the same first clip');
    if (runner?.capture_set) {
      for (const policy of plan.arms) checkPair(row.arms.observe, row.arms[policy]);
    }
    same(row.differences, pairRow(row, plan).differences, key + '/' + plan.contrasts[0][0] + ' differences');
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
  const decision = falsifier(summary, plan, runner ?? {});
  if (!runner?.replication && report.falsifier && !Object.hasOwn(report.falsifier, 'scope')) {
    // Old reports stored only observed groups. Validate the original arithmetic and verdict
    // without allowing them to stand in for the registered decision.
    const old = {};
    for (const {hazard} of report.pairs) {
      const {coverage: _coverage, ...stats} = summary[hazard];
      old[hazard] = stats;
    }
    same(report.summary, old, 'historical summary');
    same(report.falsifier, historicalFalsifier(old, plan), 'historical falsifier');
    return {...report, summary, falsifier: decision, verification: {status: 'summary-only', limitation: 'legacy replication unknown'}};
  }
  check(canonical(report.summary) === canonical(summary), 'summary differs from paired observations');
  check(canonical(report.falsifier) === canonical(decision), 'inconsistent falsifier verdict');
  return report;
}
