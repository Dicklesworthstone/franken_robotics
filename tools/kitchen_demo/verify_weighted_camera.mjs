/** Exercise the running full-CAD kitchen against its local pretrained checkpoint. */
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { parseArgs } from 'node:util';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');
const { values } = parseArgs({ options: {
  url: { type: 'string', default: 'http://127.0.0.1:18795/kitchen/?wm_ws=/ws' },
  robot: { type: 'string', default: 'humanoid' },
  physics: { type: 'string' },
  renderer: { type: 'string' },
  'from-catalog': { type: 'boolean', default: false },
  'compare-motion': { type: 'boolean', default: false },
  screenshot: { type: 'string' },
} });
const browser = await chromium.launch({
  channel: 'chrome', headless: true,
  args: ['--use-gl=angle', '--use-angle=metal', '--enable-gpu', '--enable-unsafe-webgpu', '--ignore-gpu-blocklist'],
});
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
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
  await page.waitForFunction(() => {
    const s = window.__KITCHEN_DEMO__?.getStats();
    return s?.renderReady && s.wmMode === 'nexar-hf';
  }, undefined, { timeout: 45000 });

  if (addFromPicker) {
    await page.locator('#archetype-select').selectOption(values.robot);
    await page.locator('#add-robot').click();
  }
  const initial = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  const robot = initial.focalRobot;
  if (addFromPicker) assert.equal(initial.robotCount, initial.fleetPreset === 'service' ? 4 : 5);
  if (values['compare-motion']) assert.equal(initial.fleetPreset,'patrol',
    'The isolated fleet replay uses the patrol route. Set scenario=patrol in --url to reproduce those initial conditions.');
  assert.equal(initial.robotArchetypes[initial.robotIds.indexOf(robot)], values.robot);
  assert.equal(initial.wmSource, null);

  await page.waitForFunction(() => window.__KITCHEN_DEMO__.getStats().waitingForPrediction,
    undefined, { timeout: 150000 });
  const boundary = await page.evaluate(() => {
    const k = window.__KITCHEN_DEMO__;
    const eye = document.querySelector('#fpv-canvas').getContext('2d').getImageData(0, 0, 256, 256);
    const levels = new Set();
    for (let i = 0; i < eye.data.length; i += 64) levels.add(eye.data[i]);
    return { tick: k.getStats().tick, robot: k.getStats().fpvRobot, levels: levels.size };
  });
  assert.equal(boundary.robot, robot);
  assert(boundary.levels > 8, 'Eye camera must show scene detail');
  await page.waitForFunction(id => {
    const s = window.__KITCHEN_DEMO__.getStats();
    return s.lastAppliedPrediction?.robot_id === id && s.lastAppliedPrediction.source === 'badas3-mps';
  }, robot, { timeout: 150000 });
  const firstResultWall = performance.now();

  const result = await page.evaluate(() => {
    const k = window.__KITCHEN_DEMO__;
    const prediction = k.getLatestWm();
    const s = k.getStats();
    const fleet = k.getLatestState().robots;
    const r = fleet.find(entry => entry.id === s.focalRobot);
    return {
      robot: r.id, archetype: r.archetype_id, renderer: s.rendererBackend, rendererFallbacks: s.rendererFallbacks,
      physics: s.physicsBackend, displayFps: s.fps, simulationRate: s.simSecondsPerWallSecond,
      generation: prediction.generation, applied: s.lastAppliedPrediction,
      latentChannels: prediction.latent_channels, groups: prediction.latent_summary.length,
      norm: prediction.latent_norm, modes: prediction.candidate_trajectories.map(arc => arc.points.length),
      chosen: prediction.candidate_trajectories.filter(arc => arc.chosen).length,
      risk: prediction.collision_risk, steer: prediction.steering_rad, speed: prediction.speed_mps, acceleration: prediction.accel_mps2,
      captureTimeS: prediction.capture_time_s,
      latencyMs: prediction.latency_ms, fusion: r.wm_fusion, admitted: r.lie_control.cayley_admitted,
      floorMu: r.mechanics.contact.mu_floor, motors: r.mechanics.actuators.length,
      baselinePeers: fleet.filter(entry => entry.id !== r.id && entry.wm_fusion.used_wm === false &&
        entry.wm_fusion.frame_seq === 0).length,
    };
  });
  assert.equal(result.robot, robot);
  if (values.renderer) assert.equal(result.renderer, values.renderer, result.rendererFallbacks.join('\n'));
  if (values.physics) {
    assert.equal(result.physics, values.physics);
    assert.equal(result.baselinePeers, initial.robotCount - 1);
  }
  assert.equal(result.generation, initial.cameraGeneration);
  assert.equal(result.applied.generation, result.generation);
  assert.equal(result.applied.frame_seq, 16);
  assert.equal(result.captureTimeS, 15 / 8);
  assert.equal(result.applied.tick, result.applied.received_tick + 1, 'The first step after receipt must consume the result');
  assert(result.applied.tick > boundary.tick);
  assert.equal(result.latentChannels, 1408);
  assert.equal(result.groups, 16);
  assert(result.norm > 0 && Number.isFinite(result.norm));
  assert.deepEqual(result.modes, Array(6).fill(64));
  assert.equal(result.chosen, 1);
  assert(result.fusion.used_wm && result.admitted && result.motors > 0 && result.floorMu > 0);
  assert(Math.abs(result.fusion.evasion_offset_m - result.steer * 0.55) < 1e-7,
    'The selected trajectory heading must reach the Lie reference offset');
  await page.waitForFunction(() => window.__KITCHEN_DEMO__.getStats().lastAppliedPrediction?.frame_seq === 32,
    undefined, { timeout: 150000 });
  const wallBetweenWindowsS = (performance.now() - firstResultWall) / 1000;
  const second = await page.evaluate(() => {
    const p = window.__KITCHEN_DEMO__.getLatestWm();
    return { source: p.model_source, frameSeq: p.frame_seq, captureTimeS: p.capture_time_s,
      speed: p.speed_mps, acceleration: p.accel_mps2, risk: p.collision_risk, steer: p.steering_rad,
      latentDelta: p.latent_delta, latencyMs: p.latency_ms };
  });
  const duration = second.captureTimeS - result.captureTimeS;
  assert.equal(duration, 2);
  assert(Math.abs(second.acceleration - (second.speed - result.speed) / duration) < 1e-6);
  assert(second.latentDelta > 0, 'Moving eye-camera windows must exhibit a measured change in pooled features');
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
  const peerId = initial.robotIds.find(id => id !== robot);
  assert(peerId, 'Camera handoff requires a second robot in the kitchen');
  await page.locator(`#fleet button.robot[data-robot="${peerId}"]`).click();
  const startPeer = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  assert.equal(startPeer.focalRobot, peerId);
  assert(startPeer.cameraGeneration > result.generation && startPeer.submittedFrames < 16);
  assert.equal(startPeer.lastAppliedPrediction, null);
  await page.waitForFunction(id => {
    const s = window.__KITCHEN_DEMO__.getStats();
    return s.lastAppliedPrediction?.robot_id === id && s.lastAppliedPrediction.source === 'badas3-mps';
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
  assert.equal(peer.applied.frame_seq, 16);
  assert.equal(peer.applied.tick, peer.applied.received_tick + 1);
  assert.equal(peer.channels, 1408);
  assert(peer.latentNorm > 0 && Number.isFinite(peer.latentNorm));
  assert.equal(peer.previousUsedModel, false);
  assert.deepEqual(peer.activeRobots, [peerId]);
  // Returning to the first robot starts another camera generation with no stale prediction.
  await page.locator(`#fleet button.robot[data-robot="${robot}"]`).click();
  const reset = await page.evaluate(() => window.__KITCHEN_DEMO__.getStats());
  assert(reset.cameraGeneration > result.generation && reset.submittedFrames < 16);
  assert.equal(reset.wmSource, null);
  assert.equal(reset.lastAppliedPrediction, null);
  assert.deepEqual(errors, []);
  let controlReplay;
  if (values['compare-motion']) {
    const predictions = [
      { ...result, source: result.applied.source, frameSeq: result.applied.frame_seq },
      second,
    ].map(p => ({
      source: p.source, frame_seq: p.frameSeq, collision_risk: p.risk, steering_rad: p.steer,
      accel_mps2: p.acceleration, speed_mps: p.speed, latency_ms: p.latencyMs,
    }));
    const input = { robot, archetype: result.archetype, preset:initial.fleetPreset, backend: result.physics, warmupSteps: result.applied.received_tick, predictions };
    const replay = fileURLToPath(new URL('./verify_control_response.ts', import.meta.url));
    controlReplay = JSON.parse(execFileSync('bun', [replay], { input: JSON.stringify(input), encoding: 'utf8', timeout: 30000 }));
  }
  console.log(JSON.stringify({ ...result, second, peer, wallBetweenWindowsS, controlReplay, observedCameraLevels: boundary.levels, resetGeneration: reset.cameraGeneration }));
} finally {
  await browser.close();
}
