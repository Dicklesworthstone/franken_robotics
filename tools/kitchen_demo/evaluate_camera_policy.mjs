/** Compare the same physical patrol under observation, application and a negative control of native BADAS controls.
 * Against a running pretrained web kitchen (a built site served on 127.0.0.1):
 *   One pair:  node tools/kitchen_demo/evaluate_camera_policy.mjs --seed 0 --hazard speedrack_aisle --windows 2
 *   Independent diagnostic, one fresh directory per launch (no report or retry):
 *     node tools/kitchen_demo/evaluate_camera_policy.mjs --first-clip DIR --arm control --seed 8 \
 *       --hazard speedrack_aisle --physics planar --windows 8
 *   Add --trace-all for a later divergence between repeats of the same arm. Add --double-read
 *   to copy each eye target twice, without redrawing it. Only the original goes to the worker.
 *   This changes GPU traffic, so retain an ordinary pair as a timing control.
 *   Compare independent directories without launching a browser or merging any study samples:
 *     node tools/kitchen_demo/evaluate_camera_policy.mjs --compare-clips DIR1 --compare-clips DIR2
 *   Different arms must share the 16 pre-action frames. Repeating one arm requires identical
 *   recorded RGB (including the final exposure with no model reply) and an exact episode digest.
 *   Even one changed byte exits 1. The plan's tie_tolerance applies only to statistical sign tests.
 *   bounds counts observed differences in this pair. impact gives absolute changes for differing
 *   windows and study metrics only when both full traces match their own readback and clip hashes
 *   and episode digests. Matching duplicate transfers narrow the cause to the render or earlier.
 *   The pre-registered paired study (pair i uses patrol seed S+i in every arm):
 *     node tools/kitchen_demo/evaluate_camera_policy.mjs --plan tools/kitchen_demo/paired_study_plan.json \
 *       --replication run-01 --hazard none --seed 1 --pairs 10 --out report.json --log pairs.jsonl
 *   Keep one --episodes DIR per replication and factor (default .paired-ID beside the report).
 *   Resume with the same options. Use a new --out for each disjoint split. Requires flock.
 *   An existing --log is preserved. A restarted invocation logs to a fresh, suffixed file.
 *   Rerun one pair of a report and require every arm to repeat bit for bit:
 *     node tools/kitchen_demo/evaluate_camera_policy.mjs --rerun report.json --hazard none --seed 3
 *   One report from batches of a study, e.g. one run per hazard (no browser; the statistics are computed again):
 *     node tools/kitchen_demo/evaluate_camera_policy.mjs --merge none.json --merge wet_floor.json --out study.json
 *   If the study saved raw arms with --episodes DIR, pass --episodes DIR to --merge to re-score them before writing.
 * The JSON report contains fixed-clock exposure samples. Wall rates include on-device inference.
 */
import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {appendFileSync, existsSync, mkdirSync, openSync, readFileSync, realpathSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
import {createRequire} from 'node:module';
import {parseArgs} from 'node:util';
import {observeCheckpointWorker} from './observe_checkpoint_worker.mjs';
import {pageFailure, runBatch, writeNew} from './study_recovery.mjs';
import {armSummary, captureIdentity, checkPair, compareFirstClip, episodeDigest, episodeMetrics, falsifier, mergeReports, physicsSection,
  PLANAR_ENGINE, planSha256, REPORT_SCHEMA, sha256, speedProvenance, studyInputs, summarize,
  validateBatch, validatePlan, validateReport, validReplication, verifyEpisode} from './paired_study.mjs';

const {values} = parseArgs({options: {
  url: {type: 'string', default: 'http://127.0.0.1:18795/kitchen/'},
  robot: {type: 'string', default: 'optimus'},
  hazard: {type: 'string'},
  seed: {type: 'string'},
  windows: {type: 'string'},
  physics: {type: 'string'},
  plan: {type: 'string'},
  replication: {type: 'string'},
  pairs: {type: 'string'},
  out: {type: 'string'},
  log: {type: 'string'},
  rerun: {type: 'string'},
  merge: {type: 'string', multiple: true, default: []},
  /** Extra page query parameters, e.g. --param speed_noise_std_mps=0.05 (a sweep factor level). */
  param: {type: 'string', multiple: true, default: []},
  concurrency: {type: 'string', default: '1'},
  profile: {type: 'string'},
  episodes: {type: 'string'},
  'first-clip': {type: 'string'},
  'trace-all': {type: 'boolean'},
  'double-read': {type: 'boolean'},
  'compare-clips': {type: 'string', multiple: true},
  arm: {type: 'string'},
}});
const framesPerWindow = 16;
const diagnostic = values['first-clip'];
const doubleRead = values['double-read'] ?? false;
assert(!doubleRead || (diagnostic && values['trace-all']), 'Use --double-read with --first-clip DIR --trace-all');
const comparison = values['compare-clips'];
if (comparison) {
  assert(comparison.length === 2 && new Set(comparison.map(dir => realpathSync(dir))).size === 2 &&
    process.argv.slice(2).every(arg => !arg.startsWith('--') || arg === '--compare-clips' || arg.startsWith('--compare-clips=')),
  'Use --compare-clips with two independent directories and no other options');
}
if (diagnostic !== undefined || values.arm !== undefined || values['trace-all']) {
  assert(diagnostic && ['observe', 'apply', 'control'].includes(values.arm) &&
    Number.isSafeInteger(Number(values.seed)) && !values.merge.length &&
    ['plan', 'replication', 'pairs', 'episodes', 'out', 'rerun'].every(k => values[k] === undefined),
  'A first-clip diagnostic needs its own fresh directory, arm and seed, outside any study');
  mkdirSync(diagnostic);
}
function saveDiagnostic(name, bytes) {
  writeFileSync(join(diagnostic, name), bytes, {flag: 'wx'});
}
if (values.rerun !== undefined) {
  assert(values.rerun && !values.merge.length &&
    ['plan', 'episodes', 'replication', 'out', 'pairs'].every(k => values[k] === undefined),
  'A rerun cannot supply original study episodes or report outputs');
}
const pageParams = Object.fromEntries(values.param.map(kv => {
  const at = kv.indexOf('=');
  assert(at > 0, 'A page parameter is key=value');
  return [kv.slice(0, at), kv.slice(at + 1)];
}));
for (const key of ['scenario', 'seed', 'hazard', 'cameras', 'evaluation', 'cameraPolicy', 'robot', 'renderer', 'physics',
  'worldAcceptance']) assert(!(key in pageParams), 'The study sets ' + key + ' itself');

let logFile;
function logLine(record) {
  const line = JSON.stringify({at: new Date().toISOString(), ...record});
  if (values.log) {
    if (logFile === undefined) {
      const path = existsSync(values.log) ? values.log + '.' + randomUUID() : values.log;
      logFile = openSync(path, 'wx');
      if (path !== values.log) console.error(JSON.stringify({event: 'fresh-log', path}));
    }
    appendFileSync(logFile, line + '\n');
  }
  console.error(line);
}

/** Truncated-horizon average displacement of the selected BADAS mode against the robot's own later path, in its
 * forward-left frame at the exposure; steps after the episode's last exposure are not scored. */
function trajectoryAde(prediction, exposures) {
  const path = prediction.trajectory_xy?.[prediction.trajectory_best_mode];
  const origin = exposures.find(e => e.timeS === prediction.capture_time_s);
  if (!Array.isArray(path) || !origin) return null;
  const end = exposures.at(-1).timeS, c = Math.cos(origin.yawRad), s = Math.sin(origin.yawRad);
  let sum = 0, n = 0;
  for (const [j, [forward, left]] of path.entries()) {
    const t = origin.timeS + 0.1 * (j + 1);
    if (t > end + 1e-9) break;
    const k = Math.min(exposures.length - 2, Math.floor((t - exposures[0].timeS) * 8 + 1e-9));
    const a = exposures[k], b = exposures[k + 1], w = (t - a.timeS) * 8;
    const x = a.xM + w * (b.xM - a.xM) - origin.xM, y = a.yM + w * (b.yM - a.yM) - origin.yM;
    sum += Math.hypot(c * x + s * y - forward, -s * x + c * y - left);
    n++;
  }
  return n ? sum / n : null;
}

async function episode(context, {policy, hazard, seed, windows, physics, params, capture, fromFrame = framesPerWindow}) {
  const target = windows * framesPerWindow + 1;
  const traceFrames = diagnostic ? (values['trace-all'] ? target : framesPerWindow) : 0;
  const url = new URL(values.url);
  if (capture) assert(!url.search && !url.hash, 'A study sets all parameters from its plan');
  for (const [key, value] of Object.entries(params)) url.searchParams.set(key, value);
  if (seed !== undefined) url.searchParams.set('seed', String(seed));
  if (hazard === 'door') assert(url.searchParams.has('seed'), 'The patrol family chooses a fitted door by seed');
  for (const [key, value] of Object.entries({scenario: 'patrol', cameras: 'selected', evaluation: 'lockstep',
    cameraPolicy: policy, robot: values.robot, renderer: 'webgl'})) url.searchParams.set(key, value);
  if (physics) url.searchParams.set('physics', physics);
  // The world arm: the focal world robot moves only by its feet; the scene no longer cuts its motion.
  if (physics === 'world') url.searchParams.set('worldAcceptance', 'off');
  if (hazard === 'none') url.searchParams.delete('hazard');
  else url.searchParams.set('hazard', hazard);
  const page = await context.newPage(), opened = performance.now();
  try {
    const wire = new Map(), predictions = [], errors = [], pageErrors = [];
    let clip = createHash('sha256'), seq = 0;
    page.on('pageerror', error => pageErrors.push(error.message));
    await observeCheckpointWorker(page, {
      sent(f) {
        if (f.frame_seq > target) return;
        if (f.frame_seq !== ++seq) errors.push('Noncontiguous selected-camera frame ' + f.frame_seq);
        const pixels = Buffer.from(f.rgb_base64, 'base64');
        if (seq <= traceFrames) {
          saveDiagnostic(`frame-${seq}.rgb`, pixels);
          logLine({event: 'exposure', policy, seed, frame: seq, tick: f.exposure_tick, speed: f.sensor_speed_mps,
            timeS: f.capture_time_s, sha256: sha256(pixels)});
        }
        if (pixels.length !== 256 * 256 * 3) errors.push('Incomplete RGB frame ' + f.frame_seq);
        clip.update(pixels);
        const terminal = f.frame_seq % framesPerWindow === 0;
        wire.set(f.frame_seq, {robot: f.robot_id, generation: f.generation, tick: f.exposure_tick,
          timeS: f.capture_time_s, speed: f.sensor_speed_mps, clipSha256: terminal ? clip.digest('hex') : null});
        if (terminal) clip = createHash('sha256');
      },
      received(packet) {
        if (packet.prediction.frame_seq >= target) return;
        const r = packet.prediction;
        predictions.push({robot: packet.robot_id, generation: packet.generation, frame: r.frame_seq,
          model: r.model_source, speedSource: r.speed_source, speed: r.speed_mps, captureS: r.capture_time_s,
          mode: r.trajectory_best_mode, controlSteps: r.control_plan?.length, dtS: r.control_dt_s,
          latencyMs: r.latency_ms, risk: r.collision_risk, riskLogit: r.risk_logit,
          raw: {trajectory_xy: r.trajectory_xy,
            trajectory_best_mode: r.trajectory_best_mode, capture_time_s: r.capture_time_s}});
      },
    });
    await page.addInitScript(({limit, robot, trace, doubleRead}) => {
      const rows = [], ticks = [], worldTicks = [];
      Object.assign(globalThis, {__policyEvaluationRows: rows, __policyEvaluationTicks: ticks, __policyEvaluationWorldTicks: worldTicks});
      const recorder = sample => {
        const demo = globalThis.__KITCHEN_DEMO__;
        if (!demo || rows.length === limit) return;
        const stats = demo.getStats(), frame = stats.submittedFrames;
        if (!frame || stats.wmMode !== 'webgpu') return;
        const body = demo.getLatestState().robots.find(r => r.id === sample.robot_id);
        const {rgb_base64: _pixels, ...bodySample} = sample;
        rows.push({...bodySample, frame, wallMs: performance.now(), archetype: body.archetype_id,
          goal: body.goal_waypoint, goalXY: body.goal_pos_m.slice(0, 2), engine: stats.physicsBackend,
          renderer: stats.rendererBackend, rendererRoute: stats.rendererRoute, worldBuilds: stats.worldPhysics?.builds ?? null,
          inputs: {checkpointSha256: stats.checkpointSha256, worldAcceptance: stats.worldAcceptance,
            speedInput: stats.speedInput, speedNoiseStdMps: stats.speedNoiseStdMps, speedBias: stats.speedBias,
            appearance: stats.appearance},
          roster: stats.robotIds, hazards: stats.hazards, patrolWorld: stats.patrolWorld, policy: stats.cameraPolicy,
          lockstep: stats.evaluationLockstep, worldAcceptance: stats.worldAcceptance, latestModelFrame: demo.getLatestWm()?.frame_seq ?? 0});
      };
      // Every mechanics tick of the focal body: its contact force before acceptance (planar) ...
      recorder.onTick = (packet, dt) => {
        if (rows.length === limit) return;
        const bodies = packet.robots.filter(r => r.archetype_id === robot);
        if (bodies.length !== 1) return;
        const b = bodies[0], force = b.mechanics.contact.bumper_force_n;
        ticks.push({tick: packet.tick, id: b.id, dtS: dt, peakN: force, impulseNs: force * dt,
          with: null, link: null, point: b.contact_point_world_m ?? null, physics: b.joints.physics ?? 'planar'});
      };
      // ... and, standing in FrankenSim's world, the world's own per-tick peak pair force and impulse.
      recorder.onWorldTick = (id, generation, tick, build, s) => {
        if (rows.length === limit) return;
        worldTicks.push({tick, id, generation, build, peakN: s.contact_peak_n, impulseNs: s.contact_impulse_ns,
          with: s.contact_with, link: s.contact_link, substepS: s.substep_s, clearanceM: s.clearance_m});
      };
      // Both body models with each exposure (frob-kitchen-safety-capsule-clearance-gate-7n1w2); descriptive only.
      recorder.bodyModels = true;
      if (trace) {
        const stages = [], poses = [], draw = [];
        let recording = false;
        const digest = async value => {
          const bytes = value instanceof Uint8Array ? value : new TextEncoder().encode(JSON.stringify(value));
          return new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)).toHex();
        };
        // Observe the WebGPU commands of the actual eye pass, including the webgl facade.
        const bundles = new WeakMap(), pass = GPURenderPassEncoder.prototype, bundle = GPURenderBundleEncoder.prototype;
        for (const op of ['draw', 'drawIndexed', 'drawIndirect', 'drawIndexedIndirect']) {
          const submit = pass[op], encode = bundle[op];
          pass[op] = function (...args) {
            if (recording) draw.push([op, ...args]);
            return Reflect.apply(submit, this, args);
          };
          bundle[op] = function (...args) {
            if (!bundles.has(this)) bundles.set(this, []);
            bundles.get(this).push([op, ...args]);
            return Reflect.apply(encode, this, args);
          };
        }
        const finish = bundle.finish, execute = pass.executeBundles;
        bundle.finish = function (...args) {
          const result = Reflect.apply(finish, this, args);
          bundles.set(result, bundles.get(this) ?? []);
          return result;
        };
        pass.executeBundles = function (batch) {
          if (recording) for (const item of batch) draw.push(...bundles.get(item));
          return Reflect.apply(execute, this, [batch]);
        };
        const onTick = recorder.onTick;
        recorder.onTick = (packet, dt) => {
          if (packet.tick <= (trace - 1) * 4) poses.push(digest(packet.robots.map(r => [r.id, r.pose_blender_m, r.joints])));
          onTick(packet, dt);
        };
        let history, device, second;
        const observed = new WeakSet();
        recorder.beforeEye = (tick, overview, renderer) => {
          recording = tick <= (trace - 1) * 4;
          if (!recording) return;
          second = undefined;
          if (doubleRead && !observed.has(renderer)) {
            observed.add(renderer);
            const read = renderer.readRenderTargetPixelsAsync;
            renderer.readRenderTargetPixelsAsync = function (target, x, y, w, h, buffer, ...rest) {
              const original = Reflect.apply(read, this, arguments);
              if (!recording || w !== 256 || h !== 256 || !(buffer instanceof Uint8Array)) return original;
              // Submit both transfers before the next exposure can reuse the target. Do not
              // feed the extra copy to the camera, advance the clock or redraw the scene.
              const copy = read.call(this, target, x, y, w, h, new Uint8Array(buffer.length), ...rest);
              return Promise.all([original, copy]).then(([first, other]) => {
                second = other;
                return first;
              });
            };
          }
          const info = renderer._device?.adapterInfo;
          if (info) device = [info.vendor, info.architecture, info.device, info.description];
          history = {frame: renderer.info.frame ?? renderer.info.render?.frame,
            overview: overview.matrixWorld.toArray(), shadows: renderer.shadowMap.type};
        };
        recorder.afterEye = (tick, scene, eye, pixels, bottomUp) => {
          if (!recording) return;
          recording = false;
          const nodes = [];
          scene.traverseVisible(o => {
            if (!o.isMesh && !o.isLight && !o.isLine) return;
            const m = o.material;
            nodes.push([o.name, o.type, o.matrixWorld.elements, o.renderOrder, o.layers.mask,
              o.geometry?.attributes.position?.count, o.geometry?.index?.count, m?.type, m?.color?.getHex(), m?.opacity,
              o.instanceMatrix?.array, o.skeleton?.boneMatrices]);
          });
          const rgbHash = rgba => {
            const rgb = new Uint8Array(256 * 256 * 3);
            for (let y = 0, j = 0; y < 256; y++) {
              let i = (bottomUp ? 255 - y : y) * 1024;
              for (let x = 0; x < 256; x++, i += 4) {
                rgb[j++] = rgba[i]; rgb[j++] = rgba[i + 1]; rgb[j++] = rgba[i + 2];
              }
            }
            return digest(rgb);
          };
          const camera = [eye.matrixWorld.elements, eye.matrixWorldInverse.elements, eye.projectionMatrix.elements];
          const count = draw.length, state = history;
          stages.push(Promise.all([digest(camera), digest(nodes), digest(draw.splice(0)), rgbHash(pixels),
            second && rgbHash(second)])
            .then(([camera, scene, draws, raw, secondRaw]) => ({tick, camera, scene, draws, count, raw, secondRaw, state})));
        };
        globalThis.__firstClipTrace = async () => ({device, poses: await Promise.all(poses), stages: await Promise.all(stages)});
      }
      globalThis.__KITCHEN_RGB_EXPOSURE__ = recorder;
    }, {limit: target, robot: values.robot, trace: traceFrames, doubleRead});
    const response = await page.goto(url.href, {waitUntil: 'domcontentloaded', timeout: 45000});
    if (diagnostic) {
      assert(response?.ok() && response.url() === url.href);
      saveDiagnostic('source.json', JSON.stringify({page: sha256(await response.body()), requested: 'webgl',
        browser: context.browser()?.version(), url: url.href, traceFrames, doubleRead}));
    }
    if (capture) {
      if (!response?.ok()) throw new Error('Kitchen page load failed: ' + response?.status());
      assert(response.url() === url.href, 'The registered kitchen URL must load directly');
      assert.equal(sha256(await response.body()), capture.page_sha256, 'Page build changed during study');
    }
    // The first page of a fresh profile downloads and verifies the 4.1 GB checkpoint; report its progress each minute.
    let ready;
    for (const loadDeadline = performance.now() + 2_400_000; !ready;) {
      try {
        ready = await page.waitForFunction(() => {
          const stats = globalThis.__KITCHEN_DEMO__?.getStats();
          if (stats?.error) return {failure: stats.error, submitted: stats.submittedFrames};
          if (stats?.checkpointError) throw new Error(stats.checkpointError);
          return stats?.renderReady && stats.wmMode === 'webgpu' && {
            mode: stats.wmMode, policy: stats.cameraPolicy, lockstep: stats.evaluationLockstep, preset: stats.fleetPreset,
          };
        }, undefined, {timeout: 60_000});
      } catch (error) {
        if (error?.name !== 'TimeoutError' || performance.now() > loadDeadline) throw error;
        logLine({event: 'episode-loading', policy, hazard, seed, wallS: (performance.now() - opened) / 1000,
          ...await page.evaluate(() => {
            const s = globalThis.__KITCHEN_DEMO__?.getStats();
            return s ? {status: s.checkpointStatus, bytes: s.checkpointBytes, total: s.checkpointTotal, render: s.renderReady,
              mode: s.wmMode} : {status: 'page script not started'};
          }).catch(e => ({status: 'unreadable: ' + e.message}))});
      }
    }
    const loadS = (performance.now() - opened) / 1000;
    const loaded = await ready.jsonValue();
    if (loaded.failure) throw pageFailure(loaded.failure, seed, loaded.submitted, seq);
    assert.deepEqual(loaded, {mode: 'webgpu', policy, lockstep: true, preset: 'patrol'},
      'The evaluation requires a live pretrained worker and policy-aware, lockstep patrol build');
    logLine({event: 'episode-ready', policy, hazard, seed, loadS});
    // Progress every 60 s of wall time; the horizon must finish within its budget.
    const deadline = performance.now() + 600_000 + windows * 300_000;
    for (;;) {
      const done = await page.waitForFunction(n => globalThis.__policyEvaluationRows.length >= n ||
        Boolean(globalThis.__KITCHEN_DEMO__?.getStats().error), target, {timeout: 60_000}).then(() => true, error => {
          if (error.name !== 'TimeoutError') throw error;
          return false;
        });
      if (done) break;
      const rowsSoFar = await page.evaluate(() => globalThis.__policyEvaluationRows.length);
      logLine({event: 'episode-progress', policy, hazard, seed, rows: rowsSoFar, of: target,
        wallS: (performance.now() - opened) / 1000});
      if (performance.now() >= deadline) throw new Error('Physical exposure horizon timed out');
    }
    const failure = await page.evaluate(() => globalThis.__KITCHEN_DEMO__.getStats().error);
    if (failure) throw pageFailure(failure, seed, null, seq);
    if (pageErrors.length) throw new Error(pageErrors.join('; '));
    const {rows, ticks: planarTicks, worldTicks, fall} = await page.evaluate(() => ({
      rows: globalThis.__policyEvaluationRows, ticks: globalThis.__policyEvaluationTicks,
      worldTicks: globalThis.__policyEvaluationWorldTicks,
      fall: globalThis.__KITCHEN_DEMO__.getStats().worldPhysics?.fleetFall ?? null}));
    if (diagnostic) {
      const trace = await page.evaluate(() => globalThis.__firstClipTrace());
      saveDiagnostic('trace.json', JSON.stringify(trace));
      if (doubleRead) {
        assert.equal(trace.stages.length, target);
        for (const [i, stage] of trace.stages.entries()) {
          assert.equal(stage.secondRaw, stage.raw, 'Second GPU readback differs or is missing at frame ' + (i + 1));
        }
      }
    }
    assert.deepEqual(errors, []);
    assert.equal(rows.length, target, 'The requested physical exposure horizon must complete');
    const first = rows[0], end = rows.at(-1);
    if (diagnostic) saveDiagnostic('inputs.json', JSON.stringify(first.inputs));
    assert.equal(first.archetype, values.robot);
    assert.equal(first.exposure_tick, 0, 'The complete patrol must start at its first physical exposure');
    assert.equal(wire.size, target);
    for (const [i, row] of rows.entries()) {
      const source = wire.get(i + 1);
      assert.equal(row.frame, i + 1);
      if (capture) assert.deepEqual(row.inputs, capture.inputs, 'The live page must use the declared study inputs');
      assert.deepEqual(row.patrolWorld, first.patrolWorld, 'The patrol family must remain fixed across all exposures');
      assert.equal(row.policy, policy); assert.equal(row.lockstep, true);
      const activeHazards = Object.keys(row.hazards).filter(key => row.hazards[key]);
      assert.deepEqual(activeHazards, hazard === 'none' ? [] : [hazard === 'door' ? row.patrolWorld.door : hazard],
        'The requested hazard must be the only active hazard throughout the episode');
      if (row.exposure_tick > 0) assert.equal(row.engine, PLANAR_ENGINE);
      if (physics === 'planar') assert.equal(row.worldBuilds, null, 'The planar arm must not stand any robot in the world');
      if (physics === 'world') {
        // The world builds its robots at the first step after the tick-zero exposure.
        if (row.exposure_tick > 0) assert(row.worldBuilds > 0, 'The world arm must stand the focal robot in FrankenSim\'s world');
        assert.equal(row.worldAcceptance, 'off', 'The world arm must not cut the focal robot\'s motion');
      }
      assert.equal(row.rendererRoute, 'webgl');
      assert.equal(row.renderer, 'WebGPU-backed');
      assert.equal(row.robot_id, first.robot_id); assert.equal(row.generation, first.generation);
      assert.equal(source.robot, row.robot_id); assert.equal(source.generation, row.generation);
      assert.equal(source.tick, row.exposure_tick); assert.equal(source.timeS, row.capture_time_s);
      assert.equal(source.speed, row.sensor_speed_mps);
      assert(Number.isFinite(source.speed) && source.speed >= 0);
      assert.equal(row.exposure_tick - first.exposure_tick, 4 * i);
      assert(Math.abs(row.capture_time_s - first.capture_time_s - i / 8) < 1e-7);
      assert.equal(typeof row.shield_active, 'boolean');
      assert([row.x_m, row.y_m, row.yaw_rad, row.clearance_m, row.bumper_force_n, ...row.goalXY].every(Number.isFinite));
      assert(Number.isSafeInteger(row.applied_frame_seq) && row.applied_frame_seq >= 0);
      if (row.applied_frame_seq) assert(row.applied_frame_seq <= row.latestModelFrame);
    }
    assert.equal(predictions.length, windows);
    for (const [i, r] of predictions.entries()) {
      assert.equal(r.frame, (i + 1) * framesPerWindow);
      const source = wire.get(r.frame);
      assert.equal(r.robot, source.robot); assert.equal(r.generation, source.generation);
      assert.equal(r.model, 'badas3-webgpu'); assert.equal(r.speedSource, 'sensor');
      assert.equal(r.dtS, 0.1); assert.equal(r.controlSteps, 64);
      assert(Number.isInteger(r.mode) && r.mode >= 0 && r.mode < 6 && Number.isFinite(r.latencyMs));
      assert(Math.abs(r.speed - source.speed) <= 1e-5);
      assert(Math.abs(r.captureS - source.timeS) < 1e-7);
      assert(rows.some(row => row.latestModelFrame === r.frame), 'Browser must accept each trained reply');
      r.clipSha256 = source.clipSha256;
      r.exposureTick = source.tick;
    }
    const applied = [...new Set(rows.map(row => row.applied_frame_seq).filter(Boolean))];
    assert.deepEqual(applied, policy === 'observe' ? [] : predictions.map(r => r.frame),
      'Apply and the control act on each trained reply in turn; observe never does');
    assert.equal(first.patrolWorld?.seed, url.searchParams.has('seed') ? Number(url.searchParams.get('seed')) : null);
    assert.match(first.patrolWorld.family_sha256, /^[a-f0-9]{64}$/);
    const exposures = rows.map(r => ({frame: r.frame, tick: r.exposure_tick, timeS: r.capture_time_s,
      xM: r.x_m, yM: r.y_m, yawRad: r.yaw_rad, speedMps: r.sensor_speed_mps, goal: r.goal, goalXY: r.goalXY,
      remainingM: Math.hypot(r.x_m - r.goalXY[0], r.y_m - r.goalXY[1]), clearanceM: r.clearance_m, shield: r.shield_active,
      bumperN: r.bumper_force_n, modelFrame: r.latestModelFrame, appliedFrame: r.applied_frame_seq, wallMs: r.wallMs,
      bodyModels: r.body_models ?? null}));
    // The horizon's mechanics ticks: after the first exposure, through the last.
    const inHorizon = t => t.tick > first.exposure_tick && t.tick <= end.exposure_tick;
    const world = physics === 'world';
    const ticks = (world ? worldTicks : planarTicks).filter(inHorizon).map(({point: _point, physics: _, ...t}) => t);
    const expected = end.exposure_tick - first.exposure_tick;
    assert.deepEqual(ticks.map(t => t.tick), Array.from({length: expected}, (_, i) => first.exposure_tick + i + 1),
      'Every mechanics tick of the horizon must be read once');
    assert(ticks.every(t => t.id === first.robot_id && Number.isFinite(t.peakN) && t.peakN >= 0 &&
      Number.isFinite(t.impulseNs) && t.impulseNs >= 0), 'Contact readings belong to the focal robot and are finite');
    const scored = predictions.map(({raw, ...p}) => ({...p, trajectoryAdeM: trajectoryAde(raw, exposures)}));
    let fallRecord = null;
    if (fall) {
      const at = worldTicks.find(t => t.tick >= fall.tick && t.id === fall.id);
      fallRecord = {tick: fall.tick, id: fall.id, leg: fall.leg, contact_link: at?.link ?? null, contact_with: at?.with ?? null,
        in_horizon: fall.tick <= end.exposure_tick};
    }
    const result = {policy, hazard, seed, physics: physics ?? 'default', params, robot: first.robot_id,
      ...(capture && {capture: {...capture, inputs: first.inputs}}),
      archetype: first.archetype, generation: first.generation,
      physicsBackend: end.engine, worldStanding: world, renderer: end.renderer, rendererRoute: end.rendererRoute,
      initial: {tick: first.exposure_tick, timeS: first.capture_time_s, x: first.x_m, y: first.y_m, yaw: first.yaw_rad,
        goal: first.goal, goalXY: first.goalXY, engine: first.engine, hazards: first.hazards, roster: first.roster,
        ...(first.patrolWorld && {patrol_world: first.patrolWorld})},
      samples: rows.length, simS: end.capture_time_s - first.capture_time_s, wallS: (end.wallMs - first.wallMs) / 1000, loadS,
      firstClipSha256: predictions[0].clipSha256, applied, fall: fallRecord,
      predictions: scored, exposures, ticks};
    result.metrics = episodeMetrics({exposures, ticks, predictions: scored, fromFrame,
      contactSource: world ? 'world-bumper-per-tick' : 'planar-pgs-pre-acceptance'});
    result.digest = episodeDigest(result);
    return result;
  } finally { await page.close(); }
}

/** Standalone diagnostics never enter the study retry or publication path. */
async function pair(context, {hazard, seed, windows, physics, params, arms, fromFrame, plan, runner}) {
  if (values.episodes) assert(!existsSync(join(values.episodes, '.study.json')), 'Reserved study episode directory');
  const out = {};
  const capture = runner && captureIdentity(plan, runner);
  for (const policy of arms) {
    const result = await episode(context, {policy, hazard, seed, windows, physics, params, fromFrame, capture});
    if (capture) verifyEpisode(result, {hazard, seed, arms: {[policy]: armSummary(result)}}, policy, plan, runner);
    if (policy !== arms[0]) checkPair(out[arms[0]], result);
    if (values.episodes) writeNew(join(values.episodes, `${hazard}-s${seed}-${policy}.json`), result);
    out[policy] = result;
  }
  return out;
}

function readJson(path) {
  try {
    return JSON.parse(readFileSync(path, 'utf8'));
  } catch (error) {
    throw new Error('Cannot read ' + path + ': ' + error.message, {cause: error});
  }
}

async function study(context, plan, planPath) {
  const hash = planSha256(plan);
  const hazards = values.hazard ? values.hazard.split(',') : plan.hazards;
  const first = values.seed !== undefined ? Number(values.seed) : plan.seeds.first;
  const pairs = values.pairs !== undefined ? Number(values.pairs) : plan.seeds.pairs;
  validateBatch(plan, {first, pairs, hazards, robot: values.robot});
  assert(!values.windows || Number(values.windows) === plan.horizon.windows, 'The plan fixes the horizon');
  assert(!values.physics || values.physics === plan.physics, 'The plan fixes the physics');
  assert(values.out, 'A study writes its report with --out');
  // A sweep plan pre-registers its factor levels: run only those, and name the one this run is.
  let factor = null;
  if (plan.factors) {
    for (const [name, spec] of Object.entries(plan.factors)) {
      for (const [level, params] of Object.entries(spec.levels)) {
        if (JSON.stringify(Object.entries(params).sort()) === JSON.stringify(Object.entries(pageParams).sort())) {
          factor = factor ?? {name, level, params};
        }
      }
    }
    assert(factor, 'The page parameters must be one of the sweep plan\'s declared factor levels');
  } else assert.deepEqual(pageParams, {}, 'A study without declared factors runs the page as authored');
  // The page names its content-hashed scripts, so its hash identifies the build every episode ran on.
  const index = await fetch(values.url, {signal: AbortSignal.timeout(45_000)});
  assert(index.ok, 'The kitchen page must be served');
  const pageSha256 = createHash('sha256').update(Buffer.from(await index.arrayBuffer())).digest('hex');
  const runner = {url: values.url, page_sha256: pageSha256, robot: values.robot, params: pageParams, factor,
    replication: values.replication, inputs: studyInputs(plan.physics, pageParams), hazards, first_seed: first, pairs};
  logLine({event: 'plan', path: planPath, sha256: hash, hazards, first_seed: first, pairs, params: pageParams, factor,
    replication: runner.replication, page_sha256: pageSha256, inputs: runner.inputs});
  const report = (rows, recorded) => {
    const summary = summarize(rows, plan);
    const exclusions = rows.filter(r => r.status === 'excluded').map(({hazard, seed, reason}) => ({hazard, seed, reason}));
    return {schema: REPORT_SCHEMA, reality: 'no-claim', speed: speedProvenance(pageParams),
      physics: physicsSection(plan.physics, values.robot), plan: {path: planPath, sha256: hash, plan},
      runner: recorded, pairs: rows, exclusions, summary, falsifier: falsifier(summary, plan, recorded)};
  };
  const concurrency = Number(values.concurrency);
  assert(Number.isInteger(concurrency) && concurrency >= 1 && concurrency <= 4, 'Choose 1 to 4 concurrent pairs');
  const directory = values.episodes ?? join(dirname(values.out), '.paired-' + runner.replication);
  const final = await runBatch({directory, out: values.out, plan, runner, concurrency, report, log: logLine,
    capture: address => episode(context, {...address, windows: plan.horizon.windows, physics: plan.physics,
      params: pageParams, fromFrame: plan.policy_window.from_frame})});
  logLine({event: 'summary', out: values.out, directory, falsifier: final.falsifier,
    included: final.pairs.length - final.exclusions.length, excluded: final.exclusions.length});
  return final;
}

async function rerun(context) {
  const report = validateReport(readJson(values.rerun));
  const plan = report.plan.plan, seed = Number(values.seed), hazard = values.hazard;
  const row = report.pairs.find(r => r.seed === seed && r.hazard === hazard);
  assert(row && row.status === 'included', 'Rerun an included pair of the report');
  assert(report.runner.replication, 'Legacy report lacks replication and checkpoint evidence');
  assert.equal(values.robot, plan.robot);
  assert(!values.episodes, 'A rerun cannot supply original study episodes');
  const arms = await pair(context, {hazard, seed, windows: plan.horizon.windows, physics: plan.physics,
    params: report.runner.params, arms: plan.arms, fromFrame: plan.policy_window.from_frame, plan, runner: report.runner});
  const result = {event: 'rerun', report: values.rerun, plan_sha256: report.plan.sha256, hazard, seed,
    arms: Object.fromEntries(plan.arms.map(a => [a, {reported: row.arms[a].digest, rerun: arms[a].digest,
      identical: row.arms[a].digest === arms[a].digest}]))};
  logLine(result);
  console.log(JSON.stringify(result));
  assert(Object.values(result.arms).every(a => a.identical), 'A rerun of the pair must repeat every arm bit for bit');
}

function printReport(report) {
  console.log(JSON.stringify({out: values.out, plan_sha256: report.plan.sha256, page_sha256: report.runner.page_sha256,
    verification: report.verification, falsifier: report.falsifier,
    summary: Object.fromEntries(Object.entries(report.summary).map(([h, s]) => [h, {included: s.included, excluded: s.excluded,
      contrasts: Object.fromEntries(Object.entries(s.contrasts).map(([c, m]) => [c, Object.fromEntries(Object.entries(m)
        .map(([k, v]) => [k, {n: v.n, mean: v.mean, ci: v.ci, sign_p: v.sign.p}]))]))}]))}));
}

if (comparison) {
  const [a, b] = comparison.map(dir => {
    const trace = readJson(join(dir, 'trace.json'));
    assert(trace.stages.length <= 60 * framesPerWindow + 1, 'Invalid camera horizon');
    return {source: readJson(join(dir, 'source.json')), inputs: readJson(join(dir, 'inputs.json')),
      episode: readJson(join(dir, 'diagnostic.json')), trace,
      frames: trace.stages.map((_, i) => readFileSync(join(dir, `frame-${i + 1}.rgb`)))};
  });
  const result = compareFirstClip(a, b);
  console.log(JSON.stringify({seed: a.episode.seed, arms: [a.episode.policy, b.episode.policy], allowedChangedBytes: 0,
    speed: a.episode.predictions[0].speed, risk: a.episode.predictions[0].risk, ...result}));
  process.exit(result.difference ? 1 : 0);
}

if (values.merge.length) {
  assert(values.out, 'Write the merged report with --out');
  const merged = mergeReports(values.merge.map(readJson), values.episodes ? (row, policy) => {
    try {
      return readJson(`${values.episodes}/${row.hazard}-s${row.seed}-${policy}.json`);
    } catch (error) {
      throw new Error(`${row.hazard}/${row.seed}/${policy} raw episode: ${error.message}`, {cause: error});
    }
  } : undefined);
  const {status, checked, verified} = merged.verification;
  logLine({event: status, plan_sha256: merged.plan.sha256, page_sha256: merged.runner.page_sha256,
    replication: merged.runner.replication, checked, verified});
  if (status === 'legacy-insufficient-provenance') {
    const row = merged.pairs.find(p => p.status === 'included') ?? merged.pairs[0];
    throw new Error(`${row.hazard}/${row.seed}/${merged.plan.plan.arms[0]} legacy capture lacks replication, page and checkpoint inputs`);
  }
  writeNew(values.out, merged);
  printReport(merged);
  process.exit(0);
}

if (values.plan) assert(validReplication(values.replication),
  'Predeclare --replication ID for this attempt and use it across all splits');
const {chromium} = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');
const launch = {channel: 'chrome', headless: true,
  args: ['--use-gl=angle', ...(process.platform === 'darwin' ? ['--use-angle=metal'] : []),
    '--enable-gpu', '--ignore-gpu-blocklist']};
// One context: pages share only the verified checkpoint cache (the worker re-hashes every read). `--profile DIR`
// keeps that cache between runs, so a later run does not download the 4.1 GB checkpoint again.
const browser = values.profile ? null : await chromium.launch(launch);
const context = values.profile
  ? await chromium.launchPersistentContext(values.profile, {...launch, viewport: {width: 1280, height: 800}})
  : await browser.newContext({viewport: {width: 1280, height: 800}});
try {
  if (values.rerun) await rerun(context);
  else if (diagnostic) {
    const windows = Number(values.windows ?? 8), seed = Number(values.seed), hazard = values.hazard ?? 'speedrack_aisle';
    assert(Number.isInteger(windows) && windows >= 2 && windows <= 60);
    const result = await episode(context, {policy: values.arm, hazard, seed, windows, physics: values.physics, params: pageParams});
    saveDiagnostic('diagnostic.json', JSON.stringify(result));
    logLine({event: 'diagnostic', seed, policy: result.policy, route: result.rendererRoute, renderer: result.renderer,
      model: result.predictions[0].model, clip: result.firstClipSha256, digest: result.digest, wallS: result.wallS});
  }
  else if (values.plan) {
    const plan = validatePlan(readJson(values.plan));
    printReport(await study(context, plan, values.plan));
  } else {
    const windows = Number(values.windows ?? 4), hazard = values.hazard ?? 'none';
    assert(Number.isInteger(windows) && windows >= 2 && windows <= 60, 'Choose 2 through 60 inference windows');
    assert(['none', 'wet_floor', 'speedrack_aisle', 'door'].includes(hazard), 'Choose none, wet_floor, speedrack_aisle or door');
    const seed = values.seed === undefined ? undefined : Number(values.seed);
    const {observe: observed, apply: applied} = await pair(context, {hazard, seed, windows, physics: values.physics,
      params: pageParams, arms: ['observe', 'apply']});
    const legacy = e => ({...e, goalProgressM: e.metrics.goal_progress_m, minClearanceM: e.metrics.min_clearance_m,
      shieldSamples: e.exposures.filter(x => x.shield).length, bumperSamples: e.metrics.bumper_samples,
      peakBumperN: Math.max(...e.exposures.map(x => x.bumperN))});
    const o = legacy(observed), a = legacy(applied);
    console.log(JSON.stringify({observed: o, applied: a, speed: speedProvenance(pageParams), reality: 'no-claim',
      difference: {goalProgressM: a.goalProgressM - o.goalProgressM, minClearanceM: a.minClearanceM - o.minClearanceM,
        shieldSamples: a.shieldSamples - o.shieldSamples, bumperSamples: a.bumperSamples - o.bumperSamples,
        contactImpulseNs: a.metrics.contact_impulse_ns - o.metrics.contact_impulse_ns}}));
  }
} finally { await context.close(); await browser?.close(); }
