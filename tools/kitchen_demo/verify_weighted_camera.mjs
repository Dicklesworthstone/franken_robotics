/** Exercise the running full-CAD kitchen against its on-device checkpoint. */
import assert from 'node:assert/strict';
import {checkLieReference, observeCheckpointWorker, watchTravel} from './observe_checkpoint_worker.mjs';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');

// Keep the prediction and its application from a single page task. Fetching the heads
// again later can pair an older controller step with an already replaced clip.
function appliedWindow({prediction, ...sample}, robot, generation, exposures) {
  const {applied, fusion} = sample;
  assert.equal(prediction.model_source, 'badas3-webgpu');
  assert.equal(prediction.robot_id, robot);
  assert.equal(prediction.generation, generation);
  assert.equal(applied.source, prediction.model_source);
  for (const key of ['robot_id', 'generation', 'frame_seq', 'capture_time_s', 'exposure_tick']) {
    assert.equal(applied[key], prediction[key], 'Mismatched applied camera ' + key);
  }
  assert(fusion.used_wm && fusion.frame_seq === prediction.frame_seq);
  const exposure = exposures.get(robot + '/' + generation + '/' + prediction.frame_seq);
  assert(Number.isSafeInteger(exposure?.tick) && exposure.tick <= applied.received_tick);
  assert.equal(prediction.exposure_tick, exposure.tick);
  assert.equal(prediction.capture_time_s, exposure.timeS);
  assert.equal(prediction.speed_source, 'sensor');
  assert.equal(prediction.speed_mps, Math.fround(exposure.speed));
  assert.equal(applied.tick, applied.received_tick + 1, 'The first step after receipt must consume the result');
  return [sample, {...prediction, received_tick: applied.received_tick}];
}

async function verifyPausedPreview(page, before) {
  await page.waitForFunction(({tick, frames}) => {
    const s = window.__KITCHEN_DEMO__.getStats();
    if (s.error || s.checkpointError) throw Error(s.error || s.checkpointError);
    return s.wmMode === 'paused' && s.tick > tick && s.fpvFrames > frames && s.fpvRobot === s.focalRobot;
  }, {tick: before.tick, frames: before.fpvFrames}, {timeout: 45000});
  const s = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  assert.equal(s.stateLive, true);
  assert.equal(s.serviceCameraHold, null);
  assert.equal(s.checkpointPrecision, null);
  assert.equal(s.lastAppliedPrediction, null);
  assert.equal(s.submittedFrames, 0);
  assert.deepEqual(s.crewCameras, []);
  return s;
}

async function verifyMobileDeferral(browser, url, expectedManifest) {
  const phone = await browser.newPage({viewport: {width: 390, height: 844}, isMobile: true, hasTouch: true});
  const errors = [], requests = [];
  phone.on('pageerror', error => errors.push(error.message));
  phone.context().on('request', req => {
    const path = new URL(req.url()).pathname;
    if (path.startsWith('/kitchen/badas/')) requests.push(path);
  });
  const mobileUrl = new URL(url);
  mobileUrl.searchParams.delete('badas');
  await phone.goto(mobileUrl.href);
  await phone.waitForFunction(() => window.__KITCHEN_DEMO__?.getStats().renderReady, null, {timeout: 150000});
  const preview = await verifyPausedPreview(phone, {tick: 0, fpvFrames: 0});
  assert.equal(preview.mobileOptimized, true);
  assert.deepEqual(requests, []);
  const load = phone.locator('#checkpoint-retry');
  assert.match(await load.textContent(), /Load BADAS 3\.0 \(\d+ MB\)/);
  // Hold the real request open while the visitor cancels. No model pieces
  // should reach the phone, even on a fast local server.
  let release;
  const pending = new Promise(resolve => { release = resolve; });
  await phone.context().route('**/kitchen/badas/*/manifest.json', async route => {
    await pending;
    await route.abort();
  });
  try {
    const manifest = phone.context().waitForEvent('request', req => new URL(req.url()).pathname === expectedManifest);
    await load.click();
    await manifest;
    const cancel = phone.locator('#checkpoint-continue');
    assert.equal(await cancel.textContent(), 'Cancel download');
    await cancel.click();
  } finally {
    release();
  }
  const resumed = await verifyPausedPreview(phone, await phone.evaluate(() => window.__KITCHEN_DEMO__.getStats()));
  assert.deepEqual(requests, [expectedManifest]);
  assert.deepEqual(errors, []);
  console.log(JSON.stringify({mobilePreview: preview.fpvFrames, cancelledAtTick: resumed.tick, requests}));
  await phone.close();
}

async function verifyDesktopDeferralAndFailure(browser, url, expectedManifest) {
  const page = await browser.newPage({viewport: {width: 1280, height: 800}});
  const errors = [], requests = [];
  page.on('pageerror', error => errors.push(error.message));
  page.context().on('request', req => {
    const path = new URL(req.url()).pathname;
    if (path.startsWith('/kitchen/badas/')) requests.push(path);
  });
  const address = new URL(url);
  address.searchParams.delete('badas');
  await page.goto(address.href);
  await page.waitForFunction(() => window.__KITCHEN_DEMO__?.getStats().renderReady, null, {timeout: 150000});
  const preview = await verifyPausedPreview(page, {tick: 0, fpvFrames: 0});
  assert.equal(preview.mobileOptimized, false);
  assert.deepEqual(requests, [], 'The desktop kitchen must not download BADAS unasked');

  // Alter just one byte of the served manifest. Its JSON still parses,
  // so only the pin check can catch this before weights are requested.
  await page.context().route('**/kitchen/badas/*/manifest.json', async route => {
    const response = await route.fetch();
    await route.fulfill({response, body: (await response.text()) + ' '});
  });
  const load = page.locator('#checkpoint-retry');
  await load.click();
  await page.waitForFunction(() => window.__KITCHEN_DEMO__.getStats().wmMode === 'unavailable');
  const failed = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  assert.match(failed.checkpointError, /manifest SHA-256 mismatch/);
  assert.equal(await load.textContent(), 'Retry model loading');
  await page.waitForFunction(({tick, frames}) => {
    const s = window.__KITCHEN_DEMO__.getStats();
    if (s.error) throw Error(s.error);
    return s.tick > tick && s.fpvFrames > frames && s.fpvRobot === s.focalRobot;
  }, {tick: failed.tick, frames: failed.fpvFrames}, {timeout: 45000});
  const live = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  assert.equal(live.serviceCameraHold, null);
  assert.equal(live.lastAppliedPrediction, null);
  assert.equal(live.submittedFrames, 0);
  assert.deepEqual(live.crewCameras, []);
  assert.deepEqual(requests, [expectedManifest]);
  await page.locator('#checkpoint-continue').click();
  await verifyPausedPreview(page, live);
  assert.deepEqual(errors, []);
  console.log(JSON.stringify({desktopPreview: preview.fpvFrames, refused: failed.checkpointError,
    ticksAfterFailure: live.tick - failed.tick, requests}));
  await page.close();
}

const { values } = parseArgs({ options: {
  url: { type: 'string', default: 'http://127.0.0.1:18795/kitchen/' },
  robot: { type: 'string', default: 'humanoid' },
  peer: { type: 'string' },
  physics: { type: 'string' },
  renderer: { type: 'string' },
  'from-catalog': { type: 'boolean', default: false },
  'live-start': { type: 'boolean', default: false },
  'compare-motion': { type: 'boolean', default: false },
  'swap-peer-to': { type: 'string' },
  screenshot: { type: 'string' },
  video: { type: 'string' },
} });
const browser = await chromium.launch({
  channel: 'chrome', headless: true,
  args: [
    ...(process.platform === 'darwin' ? ['--use-gl=angle', '--use-angle=metal'] : []),
    '--enable-gpu', '--enable-unsafe-webgpu', '--ignore-gpu-blocklist',
  ],
});
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  // Delay only the first real manifest. A warm cache or fast network must
  // not turn this into a test of an already initialized kitchen.
  const manifest = '**/kitchen/badas/*/manifest.json';
  let releaseManifest, requested;
  if (values['live-start']) {
    const gate = new Promise(resolve => { releaseManifest = resolve; });
    requested = page.context().waitForEvent('request', {
      predicate: req => /\/kitchen\/badas\/[a-f0-9]{64}\/manifest\.json$/.test(req.url()), timeout: 150000,
    });
    await page.context().route(manifest, async route => {
      await gate;
      await route.continue();
    }, {times: 1});
  }
  // Inspect the first clip on the wire, before its trained control can change
  // the trajectory. Each eye must supply its own complete RGB at the same tick.
  const firstClips = new Map(), simultaneous = new Map(), exposures = new Map();
  await observeCheckpointWorker(page, {sent(frame) {
    const key = frame.robot_id + '/' + frame.generation;
    exposures.set(key + '/' + frame.frame_seq, {timeS: frame.capture_time_s, tick: frame.exposure_tick, speed: frame.sensor_speed_mps});
    exposures.delete(key + '/' + (frame.frame_seq - 96));
    const pixels = Buffer.from(frame.rgb_base64, 'base64');
    const sample = {bytes: pixels.length, digest: createHash('sha256').update(pixels).digest('hex')};
    if (frame.frame_seq <= 16) {
      if (!firstClips.has(key)) firstClips.set(key, new Map());
      firstClips.get(key).set(frame.frame_seq, sample);
    }
    if (!simultaneous.has(frame.exposure_tick)) simultaneous.set(frame.exposure_tick, new Map());
    simultaneous.get(frame.exposure_tick).set(key, sample.digest);
    if (simultaneous.size > 64) simultaneous.delete(simultaneous.keys().next().value);
  }});
  const url = new URL(values.url);
  const addFromPicker = !values['from-catalog'] && url.searchParams.get('robot') !== values.robot;
  if (values['from-catalog']) {
    await page.goto(new URL('/', url).href);
    assert.match(values.robot, /^[a-z][a-z0-9-]*$/);
    await page.locator('[data-fig="stage"]').scrollIntoViewIfNeeded();
    await page.locator('[data-fig="stage"][data-ready]').waitFor({ timeout: 45000 });
    const body = page.locator(`.stage-list [data-robot-id="${values.robot}"]`);
    await body.click();
    const link = page.locator(`.stage a[href*="/kitchen/?robot=${encodeURIComponent(values.robot)}"]`);
    await link.click();
    await page.waitForURL(address => address.pathname === '/kitchen/' && address.searchParams.get('robot') === values.robot);
  } else {
    await page.goto(url.href);
  }
  // BADAS is optional. Unless the address asks for it, load it the way a visitor does.
  await page.waitForFunction(() => {
    const s = window.__KITCHEN_DEMO__?.getStats();
    if (s?.error || s?.checkpointError) throw new Error(s.error || s.checkpointError);
    return s?.renderReady && (s.wmMode !== 'paused' || !document.getElementById('checkpoint-retry').hidden);
  }, undefined, {timeout: 150000});
  if (await page.evaluate(() => window.__KITCHEN_DEMO__.getStats().wmMode) === 'paused') await page.locator('#checkpoint-retry').click();
  if (values['live-start']) {
    try {
      const request = await requested;
      const before = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
      assert.equal(before.wmMode, 'loading');
      assert.equal(before.evaluationLockstep, false);
      await page.waitForFunction(({tick, frames}) => {
        const s = window.__KITCHEN_DEMO__.getStats();
        if (s.error || s.checkpointError) throw Error(s.error || s.checkpointError);
        return s.tick >= tick + 8 && s.fpvFrames > frames && s.fpvRobot === s.focalRobot;
      }, {tick: before.tick, frames: before.fpvFrames}, {timeout: 45000});
      const during = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
      assert.equal(during.checkpointBytes, 0);
      assert.equal(during.serviceCameraHold, null);
      assert.equal(during.stateLive, true);
      assert.equal(during.lastAppliedPrediction, null);
      assert.equal(during.submittedFrames, 0, 'A preview must never enter a trained window');
      console.log(JSON.stringify({liveStart: {manifest: new URL(request.url()).pathname,
        ticks: during.tick - before.tick, previews: during.fpvFrames - before.fpvFrames}}));
    } finally {
      releaseManifest();
    }
  }
  await page.waitForFunction(() => {
    const s = window.__KITCHEN_DEMO__?.getStats();
    if (s?.checkpointError) throw new Error(s.checkpointError);
    return s?.renderReady && s.wmMode === 'webgpu';
  }, undefined, { timeout: 900000 });

  if (addFromPicker) {
    await page.locator('#archetype-select').selectOption(values.robot);
    await page.locator('#add-robot').click();
  }
  const initial = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  if (values['live-start']) {
    assert.match(initial.checkpointPrecision, /^(wgsl-q[4567]a(64|128)-f32|q[4678]-f32)$/);
    assert.equal(initial.checkpointManifestSha256, new URL((await requested).url()).pathname.split('/').at(-2));
    assert.equal(initial.checkpointBytes, initial.checkpointTotal);
    assert.ok(initial.checkpointBytes > 0 && initial.checkpointBytes < 0.3 * 4_114_094_731);
  }
  const scene = await page.request.get(new URL('/kitchen/assets/commissary_catering_3200.scene3d.v1.json', url).href);
  assert(scene.ok(), 'The served room geometry must be available');
  const {room_shell: room} = await scene.json();
  assert(room.width_m > 0 && room.depth_m > 0);
  const robot = initial.focalRobot;
  const crew = initial.crewCameras?.length > 0;
  if (crew) assert.deepEqual(initial.crewCameras.map(c => c.robot).sort(), [...initial.robotIds].sort());
  if (addFromPicker) assert.equal(initial.robotCount, initial.fleetPreset === 'service' ? 4 : 5);
  if (values['compare-motion']) assert.equal(initial.fleetPreset,'patrol',
    'The isolated fleet replay uses the patrol route. Set scenario=patrol in --url to reproduce those initial conditions.');
  assert.equal(initial.robotArchetypes[initial.robotIds.indexOf(robot)], values.robot);
  assert.equal(initial.wmSource, null);
  const travel = await page.evaluateHandle(watchTravel);
  if (values.video) {
    await page.screencast.start({ path: resolve(values.video), size: { width: 1440, height: 900 } });
    await page.locator('#inspect').click();
  }

  await page.waitForFunction(() => window.__KITCHEN_DEMO__.getStats().waitingForPrediction,
    undefined, { timeout: 150000 });
  const boundary = await page.evaluate(() => {
    const k = window.__KITCHEN_DEMO__;
    const eye = document.querySelector('#fpv-canvas').getContext('2d').getImageData(0, 0, 256, 256);
    const levels = new Set();
    for (let i = 0; i < eye.data.length; i += 64) levels.add(eye.data[i]);
    const s = k.getStats();
    return { tick: s.tick, robot: s.fpvRobot, levels: levels.size, priorSeq: s.lastAppliedPrediction?.frame_seq ?? 0 };
  });
  assert.equal(boundary.robot, robot);
  assert(boundary.levels > 8, 'Eye camera must show scene detail');
  const firstObservation = await page.waitForFunction(({ id, after }) => {
    const k = window.__KITCHEN_DEMO__;
    const prediction = k.getLatestWm();
    const s = k.getStats();
    const applied = s.lastAppliedPrediction;
    if (!prediction || applied?.robot_id !== id || applied.source !== 'badas3-webgpu' ||
      applied.frame_seq !== prediction.frame_seq || applied.frame_seq <= after) return false;
    const state = k.getLatestState(), fleet = state.robots;
    const r = fleet.find(entry => entry.id === s.focalRobot);
    const index = Math.floor((state.sim_time_s - 1/32 - prediction.capture_time_s + 1e-9) / 0.1);
    const control = prediction.control_plan[index];
    return {
      robot: r.id, archetype: r.archetype_id, renderer: s.rendererBackend, rendererRoute: s.rendererRoute,
      rendererFallbacks: s.rendererFallbacks,
      physics: s.physicsBackend, displayFps: s.fps, simulationRate: s.simSecondsPerWallSecond,
      cameraRender: s.cameraRender, opticalFallback: s.opticalFallback,
      prediction, generation: prediction.generation, applied, inferenceCount: s.fpvInferences,
      latentChannels: prediction.latent_channels, groups: prediction.latent_summary.length,
      norm: prediction.latent_norm, modes: prediction.candidate_trajectories.map(arc => arc.points.length),
      chosen: prediction.candidate_trajectories.filter(arc => arc.chosen).length,
      risk: prediction.collision_risk, steer: control.steering_rad, speed: prediction.speed_mps, speedSource: prediction.speed_source,
      acceleration: control.accel_mps2, control, index, plan: prediction.control_plan,
      captureTimeS: prediction.capture_time_s,
      latencyMs: prediction.latency_ms, fusion: r.wm_fusion, admitted: r.lie_control.cayley_admitted,
      raw: r.raw_subgoal_blender_m, target: r.desired_pose_blender_m,
      floorMu: r.mechanics.contact.mu_floor, motors: r.mechanics.actuators.length,
      baselinePeers: fleet.filter(entry => entry.id !== r.id && entry.wm_fusion.used_wm === false &&
        entry.wm_fusion.frame_seq === 0).length,
    };
  }, { id: robot, after: boundary.priorSeq }, { timeout: 150000 });
  const [result, firstPrediction] = appliedWindow(await firstObservation.jsonValue(), robot, initial.cameraGeneration, exposures);
  const firstResultWall = performance.now();
  assert.equal(result.robot, robot);
  if (values.renderer) assert.equal(result.renderer, values.renderer, result.rendererFallbacks.join('\n'));
  if (values.physics) {
    assert.equal(result.physics, values.physics);
    if (!crew) assert.equal(result.baselinePeers, initial.robotCount - 1);
  }
  assert.equal(result.generation, initial.cameraGeneration);
  assert.equal(result.applied.generation, result.generation);
  assert(result.applied.frame_seq >= 16 && (crew || result.applied.frame_seq % 16 === 0));
  assert.deepEqual(result.fusion.proposal, {steering_rad: result.control.steering_rad, speed_mps: result.control.target_speed_mps});
  assert(result.applied.tick > boundary.tick);
  assert.equal(result.latentChannels, 1408);
  assert.equal(result.groups, 16);
  assert(result.norm > 0 && Number.isFinite(result.norm));
  assert.deepEqual(result.modes, [64, 64, 64, 64, 64, 64]);
  assert.equal(result.chosen, 1);
  assert(result.fusion.used_wm && result.admitted && result.motors > 0 && result.floorMu > 0);
  assert.equal(result.fusion.frame_seq, result.applied.frame_seq);
  checkLieReference(result, room);
  const nextObservation = await page.waitForFunction(({ id, after }) => {
    const k = window.__KITCHEN_DEMO__, p = k.getLatestWm(), applied = k.getStats().lastAppliedPrediction;
    if (!p || applied?.robot_id !== id || p.frame_seq !== applied.frame_seq || p.frame_seq <= after) return false;
    const fusion = k.getLatestState().robots.find(r => r.id === id).wm_fusion;
    return { prediction: p, applied, fusion, source: p.model_source, frameSeq: p.frame_seq, captureTimeS: p.capture_time_s,
      inferenceCount: k.getStats().fpvInferences,
      speed: p.speed_mps, speedSource: p.speed_source, risk: p.collision_risk, plan: p.control_plan,
      receivedTick: applied.received_tick,
      latentDelta: p.latent_delta, latencyMs: p.latency_ms };
  }, { id: robot, after: result.applied.frame_seq }, { timeout: 150000 });
  const [second, secondPrediction] = appliedWindow(await nextObservation.jsonValue(), robot, initial.cameraGeneration, exposures);
  const wallBetweenWindowsS = (performance.now() - firstResultWall) / 1000;
  if (!crew) assert.equal(second.frameSeq % 16, 0);
  // A live download can end after a fractional 1/30 s preview tick.
  // Verify the integer cadence and advance that exact time origin by the
  // controller's 1/32 s steps to avoid cancellation in the timestamp delta.
  const ticks = 4 * (second.frameSeq - result.applied.frame_seq);
  assert.equal(second.applied.exposure_tick - result.applied.exposure_tick, ticks);
  let expectedTime = result.captureTimeS;
  for (let i = 0; i < ticks; i++) expectedTime += 1 / 32;
  assert.equal(second.captureTimeS, expectedTime);
  assert(second.inferenceCount > result.inferenceCount);
  assert.equal(second.plan.length, 64);
  assert(second.latentDelta > 0, 'Moving eye-camera windows must exhibit a measured change in pooled features');
  // The selected worker may already be docked. Observe a real steering change on a travelling robot as well.
  // Three native eye renders can advance the service clock at 0.05x while the crew collects stock.
  const motionTimeoutMs = result.rendererRoute === 'webgpu' ? 650_000 : 150_000;
  const moving = await page.waitForFunction(observation => observation.sample, travel, {timeout: motionTimeoutMs});
  const movingReference = await moving.jsonValue();
  await travel.dispose();
  checkLieReference(movingReference, room);
  if (values.screenshot) {
    const guides = page.locator('#guides');
    if (await guides.getAttribute('aria-pressed') === 'true') await guides.click();
    await page.locator('#inspect').click();
    await page.waitForFunction(() => {
      const s = window.__KITCHEN_DEMO__.getStats();
      return s.viewMode === 'inspect' && s.cameraSettled;
    }, undefined, { timeout: 45000 });
    await page.screenshot({ path: values.screenshot });
  }
  const peerId = initial.robotIds.find((id, index) =>
    id !== robot && (!values.peer || initial.robotArchetypes[index] === values.peer));
  assert(peerId, 'Camera handoff requires a second robot in the kitchen');
  async function observeCrew(focus) {
    // Live eyes take turns. On a fast clock the first eye's control can
    // expire before the last one returns. Witness two new applications per
    // eye while each is actually steering. Keep the simultaneous check for
    // the original verification path.
    const turns = values['live-start'] && await page.evaluateHandle(() =>
      new Map(window.__KITCHEN_DEMO__.getStats().crewCameras.map(c =>
        [c.robot, {generation: c.generation, after: c.frames, count: 0}])));
    const each = await page.waitForFunction(({turns, focus}) => {
      const demo = window.__KITCHEN_DEMO__, stats = demo.getStats(), {crewCameras} = stats;
      const fleet = demo.getLatestState().robots;
      if (stats.error || stats.checkpointError) throw Error(stats.error || stats.checkpointError);
      if (stats.focalRobot !== focus) throw Error('Selected camera changed while verifying controls');
      if (!fleet.length || crewCameras.length !== fleet.length) return false;
      const fresh = crewCameras.filter(c => {
        const r = fleet.find(entry => entry.id === c.robot), a = c.applied;
        return a?.robot_id === c.robot && a.generation === c.generation && a.source === 'badas3-webgpu' &&
          a.tick === a.received_tick + 1 && r?.wm_fusion.used_wm && r.wm_fusion.frame_seq === a.frame_seq &&
          Number.isFinite(c.latentNorm) && c.latentNorm > 0;
      });
      if (!turns) return fresh.length === fleet.length && crewCameras;
      if (turns.size !== fleet.length) throw Error('Camera roster changed during live verification');
      for (const c of fresh) {
        const turn = turns.get(c.robot);
        if (turn?.generation !== c.generation) throw Error('Camera identity changed during live verification');
        const seq = c.applied.frame_seq;
        if (seq <= turn.after || seq > c.frames || c.frames - seq > 32) continue;
        turn.after = seq;
        turn.count++;
      }
      return [...turns.values()].every(turn => turn.count >= 2) && crewCameras;
    }, {turns, focus}, {timeout:150000});
    const cameras = await each.jsonValue();
    await each.dispose();
    if (turns) await turns.dispose();
    return cameras;
  }
  let allCameras, firstClipDigests, pausedEyes;
  if (crew) {
    allCameras = await observeCrew(robot);
    const eyes = allCameras.map(c => c.robot + '/' + c.generation), clips = eyes.map(key => firstClips.get(key));
    for (const clip of clips) assert(clip?.size === 16 && [...clip.values()].every(f => f.bytes === 256 * 256 * 3),
      'Each eye must supply a full 16-frame RGB clip');
    const shared = [...simultaneous.values()].filter(frame => eyes.every(key => frame.has(key)));
    assert(shared.length >= 16, 'The live crew must share at least 16 native exposure ticks');
    for (const tick of shared) assert.equal(new Set(eyes.map(key => tick.get(key))).size, eyes.length,
      'Distinct robot eyes must retain their own pixels at each shared exposure');
    firstClipDigests = Object.fromEntries(clips.map((clip, i) => [allCameras[i].robot,
      createHash('sha256').update(Array.from({length:16}, (_, n) => clip.get(n + 1).digest).join('')).digest('hex')]));
    assert(new Set(allCameras.map(c => c.latentNorm)).size > 1, 'Independent optical views must yield different encoder outputs');
    await page.locator('#pause-sim').click();
    assert.equal(await page.locator('#pause-sim').getAttribute('aria-pressed'), 'true');
    // Inspect all eyes in a single browser task. No render, socket callback or physics tick can
    // supply pixels between the clicks. Hash the captured DOM pixels after restoring the initial focus.
    const inspection = await page.evaluate(async original => {
      const demo = window.__KITCHEN_DEMO__, start = demo.getStats();
      const counters = s => s.crewCameras.map(c => [c.robot, c.generation, c.frames, c.inferences, c.applied]);
      const images = start.robotIds.filter(id => id !== original).concat(original).map(id => {
        document.querySelector(`#fleet button.robot[data-robot="${id}"]`).click();
        const s = demo.getStats(), p = demo.getLatestWm();
        const pixels = document.querySelector('#fpv-canvas').getContext('2d').getImageData(0, 0, 256, 256).data;
        const rgb = new Uint8Array(256 * 256 * 3);
        for (let src = 0, dst = 0; dst < rgb.length; src += 4, dst += 3) {
          rgb[dst] = pixels[src]; rgb[dst + 1] = pixels[src + 1]; rgb[dst + 2] = pixels[src + 2];
        }
        return {id, rgb, eye: s.fpvRobot, focused: s.focalRobot, exposure: s.fpvExposure, tick: s.tick,
          counters: counters(s), displayedFrames: s.fpvFrames, status: document.querySelector('#fpv-status-text').textContent,
          applied: s.lastAppliedPrediction, model: p?.robot_id, channels: p?.latent_channels};
      });
      const rows = await Promise.all(images.map(async ({rgb, ...record}) => ({
        ...record, digest: Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', rgb)),
          byte => byte.toString(16).padStart(2, '0')).join(''),
      })));
      return {tick: start.tick, displayedFrames: start.fpvFrames, counters: counters(start), rows};
    }, robot);
    pausedEyes = inspection.rows.map(({id, exposure, digest, ...row}) => {
      assert.equal(row.focused, id);
      assert.equal(row.eye, id);
      assert.equal(row.model, id);
      assert.equal(row.channels, 1408);
      assert.equal(row.tick, inspection.tick);
      assert.equal(row.displayedFrames, inspection.displayedFrames);
      assert.deepEqual(row.counters, inspection.counters);
      const [, generation, frames] = inspection.counters.find(([robotId]) => robotId === id);
      assert.equal(exposure.robot_id, id);
      assert.equal(exposure.generation, generation);
      assert.equal(exposure.frame_seq, frames);
      const key = id + '/' + generation, wire = exposures.get(key + '/' + frames);
      assert.equal(exposure.exposure_tick, wire.tick);
      assert.equal(exposure.capture_time_s, wire.timeS);
      assert.equal(simultaneous.get(wire.tick)?.get(key), digest, 'Displayed RGB must equal the actual submitted frame');
      assert.equal(row.status, `Paused · frame ${frames} · tick ${wire.tick}`);
      assert.equal(row.applied.robot_id, id);
      assert.equal(row.applied.generation, generation);
      assert.equal(row.applied.tick, row.applied.received_tick + 1);
      return {robot: id, generation, frame: frames, tick: wire.tick, digest};
    });
    assert.equal(new Set(pausedEyes.map(eye => eye.digest)).size, pausedEyes.length);
    await page.locator('#pause-sim').click();
  }
  await page.locator(`#fleet button.robot[data-robot="${peerId}"]`).click();
  const startPeer = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  assert.equal(startPeer.focalRobot, peerId);
  if (crew) {
    const prior = allCameras.find(c => c.robot === peerId);
    assert.equal(startPeer.cameraGeneration, prior.generation);
    assert(startPeer.lastAppliedPrediction.frame_seq >= prior.applied.frame_seq);
  } else {
    assert(startPeer.cameraGeneration > result.generation && startPeer.submittedFrames < 16);
    assert.equal(startPeer.lastAppliedPrediction, null);
  }
  await page.waitForFunction(id => {
    const s = window.__KITCHEN_DEMO__.getStats();
    return s.fpvRobot === id && s.lastAppliedPrediction?.robot_id === id && s.lastAppliedPrediction.source === 'badas3-webgpu';
  }, peerId, { timeout: 150000 });
  const peer = await page.evaluate(previousId => {
    const k = window.__KITCHEN_DEMO__, s = k.getStats(), p = k.getLatestWm(), fleet = k.getLatestState().robots;
    return { robot: s.fpvRobot, generation: p.generation, applied: s.lastAppliedPrediction,
      channels: p.latent_channels, latentNorm: p.latent_norm, speed: p.speed_mps, risk: p.collision_risk,
      previousUsedModel: fleet.find(r => r.id === previousId).wm_fusion.used_wm,
      activeRobots: fleet.filter(r => r.wm_fusion.used_wm).map(r => r.id) };
  }, robot);
  assert.equal(peer.robot, peerId);
  assert.equal(peer.generation, startPeer.cameraGeneration);
  assert(peer.applied.frame_seq >= 16 && (crew || peer.applied.frame_seq % 16 === 0));
  assert.equal(peer.applied.tick, peer.applied.received_tick + 1);
  const peerExposure = exposures.get(peer.robot + '/' + peer.generation + '/' + peer.applied.frame_seq);
  assert(Number.isSafeInteger(peerExposure?.tick));
  assert.equal(peer.applied.exposure_tick, peerExposure.tick);
  assert.equal(peer.applied.capture_time_s, peerExposure.timeS);
  assert.equal(peer.channels, 1408);
  assert(peer.latentNorm > 0 && Number.isFinite(peer.latentNorm));
  if (crew && values['live-start']) {
    // Under the new focus even the *unselected* bodies must apply new
    // predictions. No old "last applied" indicator can satisfy this check.
    const afterSwitch = await observeCrew(peerId);
    assert.deepEqual(afterSwitch.map(c => c.robot).sort(), [...initial.robotIds].sort());
    for (const camera of afterSwitch) {
      const before = allCameras.find(c => c.robot === camera.robot);
      assert.equal(camera.generation, before.generation);
      assert(camera.applied.frame_seq > before.frames);
    }
  } else {
    assert.equal(peer.previousUsedModel, crew);
    assert.deepEqual(peer.activeRobots.sort(), crew ? [...initial.robotIds].sort() : [peerId]);
  }
  if (values.video) {
    await page.locator('#eye-pov').click();
    await page.waitForFunction(after => {
      const s = window.__KITCHEN_DEMO__.getStats();
      return s.viewMode === 'eye' && s.lastAppliedPrediction?.frame_seq > after;
    }, peer.applied.frame_seq, { timeout: 150000 });
    await page.screencast.stop();
  }
  await page.locator(`#fleet button.robot[data-robot="${robot}"]`).click();
  const reset = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  if (crew) {
    assert.equal(reset.cameraGeneration, result.generation);
    assert(reset.lastAppliedPrediction.frame_seq >= second.frameSeq);
  } else {
    assert(reset.cameraGeneration > result.generation && reset.submittedFrames < 16);
    assert.equal(reset.wmSource, null);
    assert.equal(reset.lastAppliedPrediction, null);
  }
  assert.deepEqual(errors, []);
  let replacement;
  if (values['swap-peer-to']) {
    assert(crew && initial.fleetPreset === 'patrol', 'Use a patrol crew so the peer can change body without dropping food');
    await page.waitForFunction(id => window.__KITCHEN_DEMO__.getStats().fpvRobot === id, robot);
    await page.locator('#pause-sim').click();
    assert.equal(await page.locator('#pause-sim').getAttribute('aria-pressed'), 'true');
    const changed = await page.evaluate(async ({id, kind}) => {
      const demo = window.__KITCHEN_DEMO__;
      const sample = () => {
        const s = demo.getStats(), r = demo.getLatestState().robots.find(body => body.id === id);
        return {tick: s.tick, focused: s.fpvRobot, source: s.fpvTransport, kind: r.archetype_id,
          camera: s.crewCameras.find(c => c.robot === id), fusion: r.wm_fusion,
          other: s.crewCameras.filter(c => c.robot !== id).map(c => [c.robot, c.generation, c.applied])};
      };
      const before = sample();
      await demo.setArchetype(id, before.kind);
      const reselected = sample();
      await demo.setArchetype(id, kind);
      const after = sample();
      await demo.selectFocal(id);
      const empty = demo.getStats();
      await demo.selectFocal(before.focused);
      return {before, reselected, after, replacementEye: {robot: empty.focalRobot, image: empty.fpvRobot,
        exposure: empty.fpvExposure, model: empty.wmSource}};
    }, {id: peerId, kind: values['swap-peer-to']});
    const {before, reselected, after} = changed;
    assert.notEqual(before.kind, values['swap-peer-to']);
    assert.deepEqual(reselected, before, 'Reselecting an installed body must preserve its eye and controls');
    assert(before.fusion.used_wm && before.camera.applied?.source === 'badas3-webgpu');
    assert.equal(after.tick, before.tick);
    assert.equal(after.kind, values['swap-peer-to']);
    assert.equal(after.focused, robot);
    assert.equal(after.source, before.source);
    assert.deepEqual(after.other, before.other);
    assert(after.camera.generation > before.camera.generation);
    assert.equal(after.camera.applied, null);
    assert.equal(after.fusion.used_wm, false);
    assert.equal(after.fusion.frame_seq, 0);
    assert.deepEqual(changed.replacementEye, {robot: peerId, image: null, exposure: null, model: null});
    await page.locator('#pause-sim').click();
    const fresh = await page.waitForFunction(({id, generation}) => {
      const k = window.__KITCHEN_DEMO__, s = k.getStats();
      const c = s.crewCameras.find(eye => eye.robot === id);
      const r = k.getLatestState().robots.find(body => body.id === id);
      return c?.applied?.generation === generation && c.applied.source === 'badas3-webgpu' &&
        c.applied.frame_seq >= 16 && c.applied.tick === c.applied.received_tick + 1 &&
        r.wm_fusion.used_wm && r.wm_fusion.frame_seq === c.applied.frame_seq && c.applied;
    }, {id: peerId, generation: after.camera.generation}, {timeout: 150000});
    replacement = {robot: peerId, from: before.kind, to: after.kind, pausedTick: before.tick,
      retired: before.camera.applied, resumed: await fresh.jsonValue()};
  }
  assert.deepEqual(errors, []);
  let controlReplay;
  if (values['compare-motion']) {
    const predictions = [firstPrediction, secondPrediction];
    const input = { robot, archetype: result.archetype, preset:initial.fleetPreset, backend: result.physics, warmupSteps: result.applied.received_tick, predictions };
    const replay = fileURLToPath(new URL('./verify_control_response.ts', import.meta.url));
    controlReplay = JSON.parse(execFileSync('bun', [replay], { input: JSON.stringify(input), encoding: 'utf8', timeout: 30000 }));
  }
  const final = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  const finalRenderer = {backend: final.rendererBackend, fallbacks: final.rendererFallbacks};
  console.log(JSON.stringify({ ...result, second, peer, allCameras, firstClipDigests, pausedEyes, movingReference, replacement, wallBetweenWindowsS, controlReplay, observedCameraLevels: boundary.levels, resetGeneration: reset.cameraGeneration, finalRenderer }));
  if (values.renderer) {
    assert.deepEqual(finalRenderer.fallbacks, result.rendererFallbacks,
      'Renderer fell back after the first trained prediction: ' + finalRenderer.fallbacks.join('\n'));
    assert.equal(finalRenderer.backend, values.renderer, finalRenderer.fallbacks.join('\n'));
  }
  if (values['live-start']) {
    const pause = page.locator('#checkpoint-continue');
    assert.equal(await pause.textContent(), 'Pause BADAS');
    await pause.click();
    await verifyPausedPreview(page, await page.evaluate(() => window.__KITCHEN_DEMO__.getStats()));
    assert.deepEqual(errors, []);
    const current = page.url();
    await page.close();
    await verifyMobileDeferral(browser, current, new URL((await requested).url()).pathname);
    await verifyDesktopDeferralAndFailure(browser, current, new URL((await requested).url()).pathname);
  }
} finally {
  await browser.close();
}
