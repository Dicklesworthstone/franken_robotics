/** Exercise the running full-CAD kitchen against its local pretrained checkpoint. */
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(new URL('../../web/package.json', import.meta.url))('playwright-core');

function checkLieReference({ raw, target, fusion, steer }, room) {
  const steering = Math.max(-0.6, Math.min(0.6, steer));
  const requested = 0.55 * steering;
  const dyaw = target.yaw - raw.yaw;
  const turn = Math.atan2(Math.sin(dyaw), Math.cos(dyaw));
  if (fusion.station_frame_held) {
    assert.deepEqual(target, raw, 'Camera steering must preserve the hand target at a precision station');
    assert.equal(fusion.evasion_offset_m, 0);
    return;
  }
  assert(Math.abs(turn - 0.42 * steering) < 1e-8, 'The steering proposal must rotate the actual Lie reference');
  // A wall can absorb part of the requested translation. In the room interior the entire offset must arrive.
  const offset = fusion.evasion_offset_m;
  assert(Number.isFinite(offset) && offset >= Math.min(0, requested) - 1e-8 && offset <= Math.max(0, requested) + 1e-8);
  const margin = 0.45 + Math.abs(requested);
  if (target.x > margin && target.x < room.width_m - margin && target.y > margin && target.y < room.depth_m - margin) {
    assert(Math.abs(offset - requested) < 1e-8, 'Interior steering must reach the lateral reference in full');
  }
}

const { values } = parseArgs({ options: {
  url: { type: 'string', default: 'http://127.0.0.1:18795/kitchen/?wm_ws=/ws' },
  robot: { type: 'string', default: 'humanoid' },
  peer: { type: 'string' },
  physics: { type: 'string' },
  renderer: { type: 'string' },
  'from-catalog': { type: 'boolean', default: false },
  'compare-motion': { type: 'boolean', default: false },
  'swap-peer-to': { type: 'string' },
  screenshot: { type: 'string' },
  video: { type: 'string' },
} });
const browser = await chromium.launch({
  channel: 'chrome', headless: true,
  args: ['--use-gl=angle', '--use-angle=metal', '--enable-gpu', '--enable-unsafe-webgpu', '--ignore-gpu-blocklist'],
});
try {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  // Inspect the first clip on the wire, before its trained control can change
  // the trajectory. Each eye must supply its own complete RGB at the same tick.
  const firstClips = new Map(), simultaneous = new Map(), exposures = new Map();
  page.on('websocket', ws => ws.on('framesent', ({payload}) => {
    if (typeof payload !== 'string') return;
    const frame = JSON.parse(payload);
    if (frame.type !== 'crew_fpv' && frame.type !== 'fpv') return;
    const key = frame.robot_id + '/' + frame.generation;
    exposures.set(key + '/' + frame.frame_seq, {timeS: frame.capture_time_s, tick: frame.exposure_tick, speed: frame.sensor_speed_mps});
    exposures.delete(key + '/' + (frame.frame_seq - 96));
    if (frame.type !== 'crew_fpv') return;
    const pixels = Buffer.from(frame.rgb_base64, 'base64');
    const sample = {bytes: pixels.length, digest: createHash('sha256').update(pixels).digest('hex')};
    if (frame.frame_seq <= 16) {
      if (!firstClips.has(key)) firstClips.set(key, new Map());
      firstClips.get(key).set(frame.frame_seq, sample);
    }
    if (!simultaneous.has(frame.exposure_tick)) simultaneous.set(frame.exposure_tick, new Map());
    simultaneous.get(frame.exposure_tick).set(key, sample.digest);
    if (simultaneous.size > 64) simultaneous.delete(simultaneous.keys().next().value);
  }));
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
    if (!prediction || applied?.robot_id !== id || applied.source !== 'badas3-mps' ||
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
      generation: prediction.generation, applied, inferenceCount: s.fpvInferences,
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
  const result = await firstObservation.jsonValue();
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
  const measured = exposures.get(result.robot + '/' + result.generation + '/' + result.applied.frame_seq);
  assert(Number.isSafeInteger(measured?.tick));
  assert.equal(result.captureTimeS, measured.timeS);
  assert.equal(result.applied.capture_time_s, measured.timeS);
  assert.equal(result.applied.exposure_tick, measured.tick);
  assert(measured.tick <= result.applied.received_tick);
  assert.equal(result.speedSource, 'sensor');
  assert.equal(result.speed, Math.fround(measured.speed));
  assert.deepEqual(result.fusion.proposal, {steering_rad: result.control.steering_rad, speed_mps: result.control.target_speed_mps});
  assert.equal(result.applied.tick, result.applied.received_tick + 1, 'The first step after receipt must consume the result');
  assert(result.applied.tick > boundary.tick);
  assert.equal(result.latentChannels, 1408);
  assert.equal(result.groups, 16);
  assert(result.norm > 0 && Number.isFinite(result.norm));
  assert.deepEqual(result.modes, Array(6).fill(64));
  assert.equal(result.chosen, 1);
  assert(result.fusion.used_wm && result.admitted && result.motors > 0 && result.floorMu > 0);
  assert.equal(result.fusion.frame_seq, result.applied.frame_seq);
  checkLieReference(result, room);
  const nextObservation = await page.waitForFunction(({ id, after }) => {
    const k = window.__KITCHEN_DEMO__, p = k.getLatestWm(), applied = k.getStats().lastAppliedPrediction;
    if (!p || applied?.robot_id !== id || p.frame_seq !== applied.frame_seq || p.frame_seq <= after) return false;
    return { source: p.model_source, frameSeq: p.frame_seq, captureTimeS: p.capture_time_s,
      inferenceCount: k.getStats().fpvInferences,
      speed: p.speed_mps, speedSource: p.speed_source, risk: p.collision_risk, plan: p.control_plan,
      receivedTick: applied.received_tick,
      latentDelta: p.latent_delta, latencyMs: p.latency_ms };
  }, { id: robot, after: result.applied.frame_seq }, { timeout: 150000 });
  const second = await nextObservation.jsonValue();
  const wallBetweenWindowsS = (performance.now() - firstResultWall) / 1000;
  const duration = second.captureTimeS - result.captureTimeS;
  if (!crew) assert.equal(second.frameSeq % 16, 0);
  assert.equal(duration, (second.frameSeq - result.applied.frame_seq) / 8);
  assert(second.inferenceCount > result.inferenceCount);
  assert.equal(second.speedSource, 'sensor');
  const secondExposure = exposures.get(robot + '/' + result.generation + '/' + second.frameSeq);
  assert.equal(second.speed, Math.fround(secondExposure.speed));
  assert.equal(second.plan.length, 64);
  assert(second.latentDelta > 0, 'Moving eye-camera windows must exhibit a measured change in pooled features');
  // The selected worker may already be docked. Observe a real steering change on a travelling robot as well.
  // Three native eye renders can advance the service clock at 0.05x while the crew collects stock.
  const motionTimeoutMs = result.rendererRoute === 'webgpu' ? 650_000 : 150_000;
  const moving = await page.waitForFunction(() => {
    const k = window.__KITCHEN_DEMO__, stats = k.getStats();
    for (const r of k.getLatestState().robots) {
      const eye = stats.crewCameras?.find(c => c.robot === r.id);
      const applied = eye?.applied ?? (r.id === stats.focalRobot ? stats.lastAppliedPrediction : null);
      const steer = r.wm_fusion.proposal?.steering_rad;
      if (applied?.source !== 'badas3-mps' || !r.wm_fusion.used_wm || r.wm_fusion.station_frame_held ||
          applied.frame_seq !== r.wm_fusion.frame_seq || !Number.isFinite(steer) || Math.abs(steer) < 1e-6) continue;
      return {robot: r.id, applied, steer, fusion: r.wm_fusion, raw: r.raw_subgoal_blender_m, target: r.desired_pose_blender_m};
    }
    return false;
  }, undefined, {timeout: motionTimeoutMs});
  const movingReference = await moving.jsonValue();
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
  let allCameras, firstClipDigests, pausedEyes;
  if (crew) {
    const each = await page.waitForFunction(() => {
      const demo = window.__KITCHEN_DEMO__, {crewCameras} = demo.getStats(), fleet = demo.getLatestState().robots;
      return crewCameras.length === fleet.length && crewCameras.every(c => {
        const r = fleet.find(entry => entry.id === c.robot), a = c.applied;
        return a?.robot_id === c.robot && a.generation === c.generation && a.source === 'badas3-mps' &&
          a.tick === a.received_tick + 1 && r?.wm_fusion.used_wm && r.wm_fusion.frame_seq === a.frame_seq &&
          Number.isFinite(c.latentNorm) && c.latentNorm > 0;
      }) && crewCameras;
    }, undefined, {timeout:150000});
    allCameras = await each.jsonValue();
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
    return s.fpvRobot === id && s.lastAppliedPrediction?.robot_id === id && s.lastAppliedPrediction.source === 'badas3-mps';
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
  assert.equal(peer.previousUsedModel, crew);
  assert.deepEqual(peer.activeRobots.sort(), crew ? [...initial.robotIds].sort() : [peerId]);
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
    assert(before.fusion.used_wm && before.camera.applied?.source === 'badas3-mps');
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
      return c?.applied?.generation === generation && c.applied.source === 'badas3-mps' &&
        c.applied.frame_seq >= 16 && c.applied.tick === c.applied.received_tick + 1 &&
        r.wm_fusion.used_wm && r.wm_fusion.frame_seq === c.applied.frame_seq && c.applied;
    }, {id: peerId, generation: after.camera.generation}, {timeout: 150000});
    replacement = {robot: peerId, from: before.kind, to: after.kind, pausedTick: before.tick,
      retired: before.camera.applied, resumed: await fresh.jsonValue()};
  }
  assert.deepEqual(errors, []);
  let controlReplay;
  if (values['compare-motion']) {
    const predictions = [
      { ...result, source: result.applied.source, frameSeq: result.applied.frame_seq },
      second,
    ].map(p => ({model_source: p.source, frame_seq: p.frameSeq, collision_risk: p.risk,
      control_plan: p.plan, capture_time_s: p.captureTimeS, latency_ms: p.latencyMs,
      received_tick: p.receivedTick ?? p.applied.received_tick}));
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
} finally {
  await browser.close();
}
