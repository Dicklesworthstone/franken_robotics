/** Measure the robot body model's effect on the safety labels before changing it
 * (frob-kitchen-safety-capsule-clearance-gate-7n1w2).
 *
 *   node tools/kitchen_demo/capsule_clearance_gate.mjs --service svc-world.jsonl [--service ...] \
 *     --patrol episodes/none-s1-observe.json [--patrol ...] --out gate.json --log windows.jsonl
 *
 * Inputs are recorded captures that carry both body models at every 8 Hz camera reading: the headless service shift's
 * `--body-models` log (every robot) and the paired study's episode captures (`--episodes`, the focal robot), each
 * reading with the catalog disc's and the posed solids' clearance and time to contact against the same fixture boxes,
 * robot discs and staff discs (web/src/kitchen/posed_clearance.ts).
 *
 * A label window starts at each reading with a full 6.4 s horizon of readings after it. Its clearance bin is that of
 * the least clearance over the horizon (bins < 0.15, 0.15-0.30, 0.30-0.60, > 0.60 m) and it is a near miss when a
 * reading within the horizon has a time to contact in (ttc_s_above, ttc_s_below) while closing at closing_mps_at_least
 * (registries/kitchen_safety_labels.json). The rule, declared before measuring: adopt posed solids as the label
 * default only if 10 % or more of all windows change their clearance bin or their near-miss assignment; otherwise
 * keep discs and record the measured bias in the label spec.
 */
import assert from 'node:assert/strict';
import {appendFileSync, readFileSync, writeFileSync} from 'node:fs';
import {parseArgs} from 'node:util';

const spec = JSON.parse(readFileSync(new URL('../../registries/kitchen_safety_labels.json', import.meta.url), 'utf8'));
export const BINS_M = [0.15, 0.30, 0.60];
export const ADOPT_AT = 0.10;
const HORIZON_S = spec.grid.step_s * spec.grid.steps;
const READING_S = 0.125;

export const bin = m => (m < BINS_M[0] ? 0 : m < BINS_M[1] ? 1 : m < BINS_M[2] ? 2 : 3);
export function nearMiss(model) {
  const {ttc_s_below, ttc_s_above, closing_mps_at_least} = spec.near_miss;
  return model.ttc_s !== null && model.ttc_s > ttc_s_above && model.ttc_s < ttc_s_below &&
    (model.ttc_speed_mps ?? 0) >= closing_mps_at_least;
}

/** One robot's consecutive readings: [{t, disc, posed, ...}] in time order, 8 Hz. */
export function windows(readings) {
  const out = [], per = Math.round(HORIZON_S / READING_S);
  // Track the longest contiguous run ending at each index (strictly increasing, no skipped > 1.5*READING_S).
  const run = new Int32Array(readings.length);
  for (let i = 0; i < readings.length; i++) {
    if (i === 0) {
      run[i] = 1;
    } else {
      const step = readings[i].t - readings[i - 1].t;
      run[i] = step > 0 && step <= 1.5 * READING_S ? run[i - 1] + 1 : 1;
    }
  }
  for (let i = 0; i + per < readings.length; i++) {
    if (run[i + per] < per + 1) continue;
    const span = readings.slice(i, i + per + 1);
    // A gap in the readings (a camera generation change, a robot swap) breaks the horizon.
    if (Math.abs(span.at(-1).t - span[0].t - per * READING_S) > READING_S / 2) continue;
    const least = key => Math.min(...span.map(r => r[key].clearance_m));
    const disc = {min_clearance_m: least('disc'), near_miss: span.some(r => nearMiss(r.disc))};
    const posed = {min_clearance_m: least('posed'), near_miss: span.some(r => nearMiss(r.posed))};
    out.push({t: span[0].t, disc, posed, bin_changed: bin(disc.min_clearance_m) !== bin(posed.min_clearance_m),
      near_miss_changed: disc.near_miss !== posed.near_miss});
  }
  return out;
}

const quantileSorted = (sorted, q) => sorted.length ? sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))] : null;

export function tally(windowRows, readings) {
  const n = windowRows.length, share = f => n ? windowRows.filter(f).length / n : null;
  const bias = readings.map(r => r.posed.clearance_m - r.disc.clearance_m);
  const sortedBias = [...bias].sort((a, b) => a - b);
  const changedReading = readings.filter(r => bin(r.disc.clearance_m) !== bin(r.posed.clearance_m)).length;
  return {readings: readings.length, windows: n,
    bin_changed: share(w => w.bin_changed), near_miss_changed: share(w => w.near_miss_changed),
    any_changed: share(w => w.bin_changed || w.near_miss_changed),
    near_miss_disc: share(w => w.disc.near_miss), near_miss_posed: share(w => w.posed.near_miss),
    reading_bin_changed: readings.length ? changedReading / readings.length : null,
    clearance_bias_m: {mean: bias.length ? bias.reduce((a, b) => a + b, 0) / bias.length : null,
      p05: quantileSorted(sortedBias, .05), median: quantileSorted(sortedBias, .5),
      p95: quantileSorted(sortedBias, .95), min: sortedBias.length ? sortedBias[0] : null}};
}

/** Group by (source, robot), build windows once, and decide. */
export function gate(groups, logWindows) {
  const byScenario = new Map(), all = {windows: [], readings: []};
  const perRobot = [];
  for (const g of groups) {
    const w = windows(g.readings);
    logWindows?.(g, w);
    perRobot.push({source: g.source, scenario: g.scenario, robot: g.robot, archetype: g.archetype, ...tally(w, g.readings)});
    const s = byScenario.get(g.scenario) ?? {windows: [], readings: []};
    s.windows.push(...w); s.readings.push(...g.readings);
    byScenario.set(g.scenario, s);
    all.windows.push(...w); all.readings.push(...g.readings);
  }
  const overall = tally(all.windows, all.readings);
  return {schema: 'frob.kitchen.capsule-clearance-gate/1', reality: 'no-claim', label_spec: spec.id,
    rule: `adopt posed solids if at least ${ADOPT_AT * 100}% of label windows change clearance bin or near-miss assignment`,
    bins_m: BINS_M, horizon_s: HORIZON_S,
    scenarios: Object.fromEntries([...byScenario].map(([k, v]) => [k, tally(v.windows, v.readings)])), overall, per_robot: perRobot,
    decision: overall.any_changed === null ? 'not evaluated' : overall.any_changed >= ADOPT_AT ? 'adopt posed solids' : 'keep discs'};
}

function serviceGroups(path) {
  const rows = readFileSync(path, 'utf8').trim().split('\n').map(l => JSON.parse(l)).filter(r => r.posed);
  const groups = new Map();
  for (const r of rows) {
    const key = r.id;
    if (!groups.has(key)) groups.set(key, {source: path, scenario: 'service-' + r.physics, robot: r.id, archetype: r.archetype, readings: []});
    groups.get(key).readings.push({t: r.t, disc: r.disc, posed: r.posed, carried: r.carried, job: r.job});
  }
  return [...groups.values()];
}

function patrolGroup(path) {
  const e = JSON.parse(readFileSync(path, 'utf8'));
  const readings = e.exposures.filter(x => x.bodyModels?.posed).map(x => ({t: x.timeS, disc: x.bodyModels.disc, posed: x.bodyModels.posed}));
  return {source: path, scenario: 'patrol-' + (e.worldStanding ? 'world' : 'planar'), robot: e.robot, archetype: e.archetype, readings};
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const {values} = parseArgs({options: {service: {type: 'string', multiple: true, default: []},
    patrol: {type: 'string', multiple: true, default: []}, out: {type: 'string'}, log: {type: 'string'}}});
  assert(values.out, 'Write the report with --out');
  const groups = [...values.service.flatMap(serviceGroups), ...values.patrol.map(patrolGroup)];
  // Serialize the same windows we score. Keep the temporary string bounded
  // and avoid opening and closing the output file once per camera reading.
  const report = gate(groups, ({source, scenario, robot}, rows) => {
    if (!values.log) return;
    const batch = 512;
    for (let start = 0; start < rows.length; start += batch) {
      const lines = rows.slice(start, start + batch).map(w => JSON.stringify({source, scenario, robot, ...w}));
      appendFileSync(values.log, lines.join('\n') + '\n');
    }
  });
  writeFileSync(values.out, JSON.stringify(report, null, 1) + '\n');
  console.log(JSON.stringify({decision: report.decision, overall: report.overall,
    scenarios: Object.fromEntries(Object.entries(report.scenarios).map(([k, v]) => [k, {windows: v.windows, any_changed: v.any_changed,
      bin_changed: v.bin_changed, near_miss_changed: v.near_miss_changed, median_bias_m: v.clearance_bias_m.median}]))}));
}
