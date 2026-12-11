/** Compare the same physical patrol with observation and application of native BADAS controls.
 * Against a running pretrained web kitchen: node tools/kitchen_demo/evaluate_camera_policy.mjs --windows 8
 * The JSON report contains fixed-clock exposure samples. Wall rates include on-device inference.
 */
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {createRequire} from 'node:module';
import {parseArgs} from 'node:util';
import {observeCheckpointWorker} from './observe_checkpoint_worker.mjs';

const {chromium} = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');
const {values} = parseArgs({options: {
  url: {type: 'string', default: 'http://127.0.0.1:18795/kitchen/'},
  robot: {type: 'string', default: 'optimus'},
  hazard: {type: 'string', default: 'none'},
  seed: {type: 'string'},
  windows: {type: 'string', default: '4'},
}});
const windows = Number(values.windows), framesPerWindow = 16, target = windows * framesPerWindow + 1;
assert(Number.isInteger(windows) && windows >= 2 && windows <= 60, 'Choose 2 through 60 inference windows');
assert(['none', 'wet_floor', 'speedrack_aisle', 'door'].includes(values.hazard), 'Choose none, wet_floor, speedrack_aisle or door');

async function episode(browser, policy) {
  const url = new URL(values.url);
  if (values.seed !== undefined) url.searchParams.set('seed', values.seed);
  if (values.hazard === 'door') assert(url.searchParams.has('seed'), 'The patrol family chooses a fitted door by seed');
  for (const [key, value] of Object.entries({scenario: 'patrol', cameras: 'selected', evaluation: 'lockstep',
    cameraPolicy: policy, robot: values.robot, renderer: 'webgl'})) url.searchParams.set(key, value);
  if (values.hazard === 'none') url.searchParams.delete('hazard');
  else url.searchParams.set('hazard', values.hazard);
  const context = await browser.newContext({viewport: {width: 1280, height: 800}});
  try {
    const page = await context.newPage(), wire = new Map(), predictions = [], errors = [];
    let clip = createHash('sha256'), seq = 0;
    page.on('pageerror', error => errors.push(error.message));
    await observeCheckpointWorker(page, {
      sent(f) {
        if (f.frame_seq > target) return;
        if (f.frame_seq !== ++seq) errors.push('Noncontiguous selected-camera frame ' + f.frame_seq);
        const pixels = Buffer.from(f.rgb_base64, 'base64');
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
          latencyMs: r.latency_ms, risk: r.collision_risk});
      },
    });
    await page.addInitScript(limit => {
      const rows = [];
      window.__policyEvaluationRows = rows;
      window.__KITCHEN_RGB_EXPOSURE__ = sample => {
        const demo = window.__KITCHEN_DEMO__;
        if (!demo || rows.length === limit) return;
        const stats = demo.getStats(), frame = stats.submittedFrames;
        if (!frame || stats.wmMode !== 'webgpu') return;
        const body = demo.getLatestState().robots.find(r => r.id === sample.robot_id);
        const {rgb_base64, ...bodySample} = sample;
        rows.push({...bodySample, frame, wallMs: performance.now(), archetype: body.archetype_id,
          goal: body.goal_waypoint, goalXY: body.goal_pos_m.slice(0, 2), engine: stats.physicsBackend,
          renderer: stats.rendererBackend, rendererRoute: stats.rendererRoute,
          roster: stats.robotIds, hazards: stats.hazards, patrolWorld: stats.patrolWorld, policy: stats.cameraPolicy, lockstep: stats.evaluationLockstep,
          latestModelFrame: demo.getLatestWm()?.frame_seq ?? 0});
      };
    }, target);
    await page.goto(url.href, {waitUntil: 'domcontentloaded', timeout: 45000});
    const ready = await page.waitForFunction(() => {
      const stats = window.__KITCHEN_DEMO__?.getStats();
      if (stats?.error || stats?.checkpointError) throw new Error(stats.error || stats.checkpointError);
      return stats?.renderReady && stats.wmMode === 'webgpu' && {
        mode: stats.wmMode, policy: stats.cameraPolicy, lockstep: stats.evaluationLockstep, preset: stats.fleetPreset,
      };
    }, undefined, {timeout: 900000});
    assert.deepEqual(await ready.jsonValue(), {mode: 'webgpu', policy, lockstep: true, preset: 'patrol'},
      'The evaluation requires a live pretrained worker and policy-aware, lockstep patrol build');
    await page.waitForFunction(n => window.__policyEvaluationRows.length >= n ||
      Boolean(window.__KITCHEN_DEMO__?.getStats().error), target, {timeout: 120_000 + windows * 25_000});
    const rows = await page.evaluate(() => window.__policyEvaluationRows);
    assert.deepEqual(errors, []);
    assert.equal(rows.length, target, 'The requested physical exposure horizon must complete');
    const first = rows[0], end = rows.at(-1);
    assert.equal(first.archetype, values.robot);
    assert.equal(first.exposure_tick, 0, 'The complete patrol must start at its first physical exposure');
    assert.equal(wire.size, target);
    for (const [i, row] of rows.entries()) {
      const source = wire.get(i + 1);
      assert.equal(row.frame, i + 1);
      assert.deepEqual(row.patrolWorld, first.patrolWorld, 'The patrol family must remain fixed across all exposures');
      assert.equal(row.policy, policy); assert.equal(row.lockstep, true);
      const activeHazards = Object.keys(row.hazards).filter(key => row.hazards[key]);
      assert.deepEqual(activeHazards, values.hazard === 'none' ? [] : [values.hazard === 'door' ? row.patrolWorld.door : values.hazard],
        'The requested hazard must be the only active hazard throughout the episode');
      if (row.exposure_tick > 0) assert.equal(row.engine, 'rust-wasm-delassus-frob-lie');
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
    assert.deepEqual(applied, policy === 'apply' ? predictions.map(r => r.frame) : []);
    const gap = (row, goal) => Math.hypot(row.x_m - goal[0], row.y_m - goal[1]);
    let pathM = 0, progressM = 0, goalTransitions = 0;
    for (let i = 1; i < rows.length; i++) {
      const before = rows[i - 1], after = rows[i];
      pathM += Math.hypot(after.x_m - before.x_m, after.y_m - before.y_m);
      progressM += gap(before, before.goalXY) - gap(after, before.goalXY);
      if (before.goal !== after.goal) goalTransitions++;
    }
    const simS = end.capture_time_s - first.capture_time_s, wallS = (end.wallMs - first.wallMs) / 1000;
    assert.equal(first.patrolWorld?.seed, url.searchParams.has('seed') ? Number(url.searchParams.get('seed')) : null);
    assert.match(first.patrolWorld.family_sha256, /^[a-f0-9]{64}$/);
    return {policy, hazard: values.hazard, robot: first.robot_id, archetype: first.archetype, generation: first.generation,
      physicsBackend: end.engine, renderer: end.renderer, rendererRoute: end.rendererRoute,
      initial: {tick: first.exposure_tick, timeS: first.capture_time_s, x: first.x_m, y: first.y_m, yaw: first.yaw_rad,
        goal: first.goal, goalXY: first.goalXY, engine: first.engine, hazards: first.hazards, roster: first.roster,
        ...(first.patrolWorld && {patrol_world: first.patrolWorld})},
      samples: rows.length, simS, wallS, sampledPathM: pathM, goalProgressM: progressM, goalTransitions,
      final: {x: end.x_m, y: end.y_m, yaw: end.yaw_rad, goal: end.goal, remainingM: gap(end, end.goalXY)},
      minClearanceM: Math.min(...rows.map(r => r.clearance_m)), shieldSamples: rows.filter(r => r.shield_active).length,
      bumperSamples: rows.filter(r => r.bumper_force_n > 0).length, peakBumperN: Math.max(...rows.map(r => r.bumper_force_n)),
      wallInferencesPerS: predictions.length / wallS, simInferencesPerS: predictions.length / simS, applied, predictions,
      exposures: rows.map(r => ({frame: r.frame, tick: r.exposure_tick, timeS: r.capture_time_s,
        xM: r.x_m, yM: r.y_m, yawRad: r.yaw_rad, speedMps: r.sensor_speed_mps, goal: r.goal,
        remainingM: gap(r, r.goalXY), clearanceM: r.clearance_m, shield: r.shield_active,
        bumperN: r.bumper_force_n, modelFrame: r.latestModelFrame, appliedFrame: r.applied_frame_seq}))};
  } finally { await context.close(); }
}

const browser = await chromium.launch({channel: 'chrome', headless: true,
  args: ['--use-gl=angle', ...(process.platform === 'darwin' ? ['--use-angle=metal'] : []),
    '--enable-gpu', '--ignore-gpu-blocklist']});
try {
  const observed = await episode(browser, 'observe'), applied = await episode(browser, 'apply');
  assert.deepEqual(observed.initial, applied.initial, 'Both policies must start at the same pose, goal, hazards and clock');
  assert.equal(observed.robot, applied.robot);
  assert.equal(observed.simS, applied.simS);
  assert.equal(observed.predictions[0].clipSha256, applied.predictions[0].clipSha256,
    'Both policies must see the same RGB before their controls diverge');
  assert.equal(observed.predictions[0].mode, applied.predictions[0].mode);
  assert.equal(observed.predictions[0].risk, applied.predictions[0].risk);
  console.log(JSON.stringify({observed, applied, difference: {goalProgressM: applied.goalProgressM - observed.goalProgressM,
    minClearanceM: applied.minClearanceM - observed.minClearanceM, shieldSamples: applied.shieldSamples - observed.shieldSamples,
    bumperSamples: applied.bumperSamples - observed.bumperSamples}}));
} finally { await browser.close(); }
