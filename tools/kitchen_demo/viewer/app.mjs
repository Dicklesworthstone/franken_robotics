import * as THREE from 'three';
import {OrbitControls} from 'three/addons/controls/OrbitControls.js';
import {createKitchenRenderer, FPV_INTERVAL_MS, FPV_SIZE} from './f3d_renderer.mjs';
import {GUIDE_LAYER, INTERIOR_LAYER, loadKitchen} from './kitchen_scene.mjs';
import {createFleet, ROBOTS} from './robots.mjs';

const $ = id => document.getElementById(id);
const text = (id, value) => { if ($(id).textContent !== String(value)) $(id).textContent = value; };
const initials = {TUG: 'T', OMNI: 'O', SCOUT: 'Q', MANIP: 'M'};
const colorHex = color => `#${color.toString(16).padStart(6, '0')}`;
const pretty = word => (word ?? '').replaceAll('_', ' ').replaceAll('rollin', 'roll-in');
const fmt = (value, digits, unit = '') => Number.isFinite(value) ? value.toFixed(digits) + unit : '—';
const press = (button, down) => button.setAttribute('aria-pressed', String(down));
const hazardButtons = [...document.querySelectorAll('[data-hazard]')];
const fpvCanvas = $('fpv-canvas');
const fpvContext = fpvCanvas.getContext('2d', {alpha: false});
const fpvImage = fpvContext.createImageData(FPV_SIZE, FPV_SIZE);
const rgb = new Uint8Array(FPV_SIZE * FPV_SIZE * 3);
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
const robotButtons = new Map();
const rendererOption = new URLSearchParams(location.search).get('renderer');
const rendererRequest = ['webgpu', 'webgl'].includes(rendererOption) ? rendererOption : 'auto';

let state = {robots: [], hazards: {}};
let wm = null;
let wmMode = null;
let health = null;
let focal = 'ackermann-tug-01';
let pendingFocal = null;
let socket = null;
let receivedAt = -Infinity;
let stateTransport = null;
let shuttingDown = false;
let reconnectTimer;
let reconnectDelay = 350;
let pollTimer;
let healthTimer;
let animation;
let resizeWatch;
let kitchen;
let fleet;
let view;
let controls;
let failure = null;
let tracking = false;
let showGuides = true;
let hideHud = false;
let needsResize = false;
let fps = 0;
let latestFrame = 0;
let fpvFrames = 0;
let fpvSent = 0;
let fpvSentAt = -Infinity;
let fpvRobot = null;
let fpvPostPending = false;
let fpvReadPending = null;
let fpvReadError = null;
let fpvTransport = null;
let nextFpv = 0;
let nextHud = 0;
const pixelRequests = [];

const camera = new THREE.PerspectiveCamera(42, 1, 0.08, 150);
camera.layers.enable(GUIDE_LAYER);
const onboard = new THREE.PerspectiveCamera(76, 1, 0.045, 45);
onboard.layers.enable(INTERIOR_LAYER);
const projection = new THREE.Vector3();
const trackTarget = new THREE.Vector3();
const trackDelta = new THREE.Vector3();

for (const [id, robot] of Object.entries(ROBOTS)) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'robot';
  button.dataset.robot = id;
  button.style.setProperty('--robot', colorHex(robot.color));
  button.innerHTML = `<span class="robot-icon" aria-hidden="true">${initials[robot.short]}</span>
    <span><span class="robot-name">${robot.label}</span><span class="robot-drive">${robot.drive}</span></span>
    <span class="robot-speed">—</span>`;
  button.addEventListener('click', () => report(selectFocal(id)));
  $('fleet').append(button);
  robotButtons.set(id, button);
}

function announce(message) {
  text('notice', message);
  $('notice').hidden = !message;
}

function report(promise) { void promise.catch(error => announce(error.message)); }

async function sendCommand(payload) {
  const response = await fetch('/api/command', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify(payload),
    signal: AbortSignal.timeout(3500),
  });
  if (!response.ok) throw new Error(`Command failed · HTTP ${response.status}`);
  const result = await response.json();
  if (result.ok === false) throw new Error(result.error ?? 'Simulation rejected command');
  announce('');
  return result;
}

async function selectFocal(robotId) {
  if (!Object.hasOwn(ROBOTS, robotId)) throw new Error(`Unknown robot · ${robotId}`);
  const previous = focal;
  focal = robotId;
  nextFpv = 0;
  clearFpv();
  const selection = {robotId, expires: performance.now() + 4000};
  pendingFocal = selection;
  updateHud(performance.now());
  try {
    return await sendCommand({cmd: 'select_focal', robot_id: robotId});
  } catch (error) {
    if (pendingFocal === selection) { focal = previous; pendingFocal = null; }
    throw error;
  }
}

function setGoal(robotId, destination) {
  if (destination === undefined) [robotId, destination] = [focal, robotId];
  const target = typeof destination === 'string' && destination.length > 0
    ? {waypoint: destination}
    : Array.isArray(destination) && destination.length === 3 && destination.every(Number.isFinite)
      ? {pos_m: destination} : null;
  if (!Object.hasOwn(ROBOTS, robotId) || !target) return Promise.reject(new Error('Select a robot and a valid destination'));
  return sendCommand({cmd: 'set_goal', robot_id: robotId, ...target});
}

function toggleHazard(hazard, active = !state.hazards?.[hazard]) {
  if (!hazardButtons.some(button => button.dataset.hazard === hazard) || typeof active !== 'boolean') {
    return Promise.reject(new Error('Choose a known hazard and a boolean state'));
  }
  return sendCommand({cmd: 'toggle_hazard', hazard, active});
}

function getMainCanvasPixels() {
  if (!view || failure) return Promise.reject(new Error('The kitchen renderer is unavailable'));
  return new Promise((resolve, reject) => pixelRequests.push({resolve, reject}));
}

function getStats() {
  return {
    sceneId: kitchen?.manifest.scene_id ?? null,
    assetLoaded: Boolean(kitchen),
    renderReady: Boolean(view) && !failure,
    renderer: view?.label ?? null, rendererRoute: view?.route ?? null,
    rendererBackend: view?.backend ?? null, rendererRequested: rendererRequest,
    rendererFallbacks: view?.attempts.slice() ?? [],
    threeRevision: THREE.REVISION,
    tick: state.tick ?? null, robotCount: state.robots.length, robotIds: state.robots.map(robot => robot.id),
    focalRobot: focal, hazards: {...state.hazards},
    doors: Object.fromEntries((kitchen?.doors ?? []).map(hinge => [hinge.door.name, hinge.angle])),
    speedrackVisible: kitchen?.rack.visible ?? false,
    stateTransport, stateLive: performance.now() - receivedAt < 2000,
    wmMode, wmSource: wm?.model_source ?? wm?.source ?? null,
    fpvFrames, fpvFramesSent: fpvSent, fpvRobot, fpvTransport,
    fpvFrameShape: [FPV_SIZE, FPV_SIZE, 3],
    serverFpvFramesReceived: health?.fpv_frames_received ?? null,
    wmInferences: health?.wm_inferences ?? null,
    fps: Number(fps.toFixed(1)), ...fleet?.routes(), error: failure,
  };
}

window.__KITCHEN_DEMO__ = {getStats, setGoal, toggleHazard, selectFocal, getMainCanvasPixels};

function acceptState(packet, transport) {
  const next = packet.state ?? packet;
  if (!Array.isArray(next.robots)) return;
  state = next;
  wm = packet.wm ?? next.wm ?? wm;
  wmMode = packet.wm_mode ?? next.wm_mode ?? wmMode;
  const focus = packet.focal_robot ?? next.focal_robot;
  if (Object.hasOwn(ROBOTS, focus)) {
    if (pendingFocal && (focus === pendingFocal.robotId || performance.now() >= pendingFocal.expires)) pendingFocal = null;
    if (!pendingFocal && focal !== focus) {
      focal = focus;
      nextFpv = 0;
      clearFpv();
    }
  }
  stateTransport = transport;
  receivedAt = performance.now();
}

function connect() {
  if (shuttingDown) return;
  const url = new URL('/ws', location.href);
  url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const connection = new WebSocket(url);
  socket = connection;
  connection.addEventListener('message', event => {
    try {
      const packet = JSON.parse(event.data);
      if (packet.type === 'state') {
        reconnectDelay = 350;
        acceptState(packet, 'WebSocket');
      }
    } catch (error) {
      console.warn('Kitchen state packet', error);
    }
  });
  connection.addEventListener('close', () => {
    if (socket !== connection || shuttingDown) return;
    socket = null;
    reconnectTimer = setTimeout(connect, reconnectDelay);
    reconnectDelay = Math.min(reconnectDelay * 2, 4500);
  });
}

async function getJson(path) {
  const response = await fetch(path, {cache: 'no-store', signal: AbortSignal.timeout(2000)});
  return response.ok ? response.json() : null;
}

async function pollState() {
  try {
    if (stateTransport !== 'WebSocket' || performance.now() - receivedAt > 600) {
      const started = performance.now();
      const next = await getJson('/api/state');
      if (next && receivedAt <= started) acceptState(next, 'HTTP');
    }
  } catch {
    // The status display ages out while the server reconnects.
  } finally {
    if (!shuttingDown) pollTimer = setTimeout(pollState, 260);
  }
}

async function pollHealth() {
  try {
    const next = await getJson('/api/health');
    if (next) {
      health = next;
      wmMode = next.wm_mode ?? wmMode;
    }
  } catch {
    // State freshness, rather than a health request, drives the connection lamp.
  } finally {
    if (!shuttingDown) healthTimer = setTimeout(pollHealth, 1250);
  }
}

function clearFpv() {
  fpvContext.clearRect(0, 0, FPV_SIZE, FPV_SIZE);
  fpvRobot = null;
  fpvSentAt = -Infinity;
  text('fpv-robot', 'No camera');
}

function encodeRgb() {
  if (typeof rgb.toBase64 === 'function') return rgb.toBase64();
  let bytes = '';
  for (let i = 0; i < rgb.length; i += 8192) bytes += String.fromCharCode(...rgb.subarray(i, i + 8192));
  return btoa(bytes);
}

function streamFpv(robotId, exposure) {
  const useSocket = socket?.readyState === WebSocket.OPEN;
  // Keep at most one HTTP upload or roughly two queued socket frames.
  if (useSocket ? socket.bufferedAmount > 525_000 : fpvPostPending) return;
  const payload = {robot_id: robotId, ...exposure, width: FPV_SIZE, height: FPV_SIZE, rgb_base64: encodeRgb()};
  const record = transport => {
    fpvSent++;
    if (robotId === focal) {
      fpvSentAt = performance.now();
      fpvTransport = transport;
    }
  };
  if (useSocket) {
    socket.send(JSON.stringify({type: 'fpv', ...payload}));
    record('WebSocket');
  } else {
    fpvPostPending = true;
    fetch('/api/fpv-frame', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify(payload),
      signal: AbortSignal.timeout(1600),
    }).then(async response => {
      if (response.ok && (await response.json()).accepted !== false) record('HTTP');
    }).catch(() => {}).finally(() => { fpvPostPending = false; });
  }
}

function publishOnboard(pixels, bottomUp, robotId, exposure) {
  for (let y = 0; y < FPV_SIZE; y++) {
    const srcRow = bottomUp ? FPV_SIZE - 1 - y : y;
    for (let x = 0; x < FPV_SIZE; x++) {
      const i = (y * FPV_SIZE + x) * 4;
      const src = (srcRow * FPV_SIZE + x) * 4;
      for (let channel = 0; channel < 3; channel++) {
        fpvImage.data[i + channel] = pixels[src + channel];
        rgb[i / 4 * 3 + channel] = pixels[src + channel];
      }
      fpvImage.data[i + 3] = 255;
    }
  }
  fpvContext.putImageData(fpvImage, 0, 0);
  fpvFrames++;
  fpvRobot = robotId;
  text('fpv-robot', robotId);
  streamFpv(robotId, exposure);
}

async function captureOnboard(rig, robotId) {
  const robot = state.robots.find(r => r.id === robotId);
  if (!robot) return;
  const exposure = {sensor_speed_mps: robot.velocity.speed_mps, capture_time_s: state.sim_time_s};
  rig.camera.getWorldPosition(onboard.position);
  rig.camera.getWorldQuaternion(onboard.quaternion);
  const activeView = view;
  const {readback} = await activeView.renderFpv(onboard);
  // GPU mapping can finish after the next overhead draw. Keep the target
  // reserved until it finishes and discard frames from a retired camera.
  const pending = readback.then(pixels => {
    if (!shuttingDown && view === activeView && robotId === focal) {
      publishOnboard(pixels, activeView.fpvBottomUp, robotId, exposure);
    }
  }).catch(error => {
    if (!shuttingDown && view === activeView) fpvReadError = error;
  }).finally(() => {
    if (fpvReadPending === pending) fpvReadPending = null;
  });
  fpvReadPending = pending;
}

function updateHud(now) {
  const live = now - receivedAt < 2000;
  const robot = state.robots.find(entry => entry.id === focal);
  const wmFresh = now - fpvSentAt < 1600 && fpvRobot === focal;
  $('connection').dataset.live = String(live);
  text('connection-text', live ? `Simulation live · ${stateTransport}`
    : stateTransport ? 'Simulation reconnecting' : 'Awaiting simulation');
  $('fpv-status').dataset.live = String(wmFresh);
  text('fpv-status-text', wmFresh ? `RGB · ${fpvTransport}` : fpvRobot ? 'Stream paused' : 'Awaiting pose');
  text('fleet-count', `${state.robots.length} / 4`);
  for (const [id, button] of robotButtons) {
    const current = state.robots.find(entry => entry.id === id);
    press(button, id === focal);
    button.disabled = !live || !current;
    button.querySelector('.robot-speed').textContent = fmt(current?.velocity?.speed_mps, 2);
  }
  $('waypoint').disabled = $('send-goal').disabled = !live || !robot || !$('waypoint').options.length;
  $('track').disabled = !robot;
  for (const button of hazardButtons) {
    button.disabled = !live;
    press(button, Boolean(state.hazards?.[button.dataset.hazard]));
  }
  text('focal-name', ROBOTS[focal].label);
  const destination = robot?.goal_waypoint ?? (robot?.goal_pos_m ? 'custom target' : null);
  text('mission', destination ? `To ${pretty(destination)}` : robot ? 'Holding position' : 'Awaiting robot poses');
  text('speed', fmt(robot?.velocity?.speed_mps, 2, ' m/s'));
  text('risk', fmt(Number.isFinite(robot?.wm_fusion?.collision_risk) ? robot.wm_fusion.collision_risk * 100 : undefined, 0, '%'));
  text('clearance', fmt(robot?.wm_fusion?.min_clearance_m, 2, ' m'));
  text('pose-error', fmt(robot?.lie_control?.log_error_norm, 2));
  text('world-model', wm?.model_source ?? wm?.source ?? wmMode ?? '—');
  text('latency', fmt(wm?.latency_ms, 0, ' ms'));
  text('tick', state.tick ?? '—');
  const routes = fleet?.routes();
  text('route-label', routes?.plannedCount
    ? routes.hasGuides ? 'Plan ribbons · dashed goal guides' : 'Plan ribbons · corridor edges'
    : routes?.hasGuides ? 'Goal guides · corridor edges' : 'Waypoints · corridor edges');
}

function showOverview() {
  tracking = false;
  press($('overview'), true);
  press($('track'), false);
  const {width_m, depth_m} = kitchen.manifest.room_shell;
  const center = new THREE.Vector3(width_m / 2, 0.18, -depth_m / 2);
  const offset = new THREE.Vector3(10.7, 24.2, 17.3);
  if ($('viewport').clientWidth < $('viewport').clientHeight) offset.multiplyScalar(1.22);
  camera.position.copy(center).add(offset);
  camera.lookAt(center);
  controls?.target.copy(center);
  controls?.update();
}

function trackRig(rig, dt) {
  if (!tracking || !rig?.root.visible) return;
  trackTarget.copy(rig.root.position).y += 0.35;
  trackDelta.subVectors(trackTarget, controls.target).multiplyScalar(1 - Math.exp(-6 * dt));
  camera.position.add(trackDelta);
  controls.target.add(trackDelta);
}

function placePin(rig) {
  const pin = $('focal-pin');
  pin.hidden = hideHud || !showGuides || !rig?.root.visible;
  if (pin.hidden) return;
  projection.copy(rig.root.position);
  projection.y += 1.36;
  projection.project(camera);
  pin.hidden = Math.abs(projection.x) > 0.94 || Math.abs(projection.y) > 0.85 || Math.abs(projection.z) > 1;
  if (pin.hidden) return;
  const {clientWidth, clientHeight} = $('viewport');
  pin.style.left = `${(projection.x + 1) * clientWidth / 2}px`;
  pin.style.top = `${(1 - projection.y) * clientHeight / 2}px`;
  pin.style.setProperty('--pin', colorHex(ROBOTS[focal].color));
  text('focal-pin', ROBOTS[focal].short);
}

function finishPixelRequests() {
  if (!pixelRequests.length) return;
  const pending = pixelRequests.splice(0);
  try {
    const canvas = view.renderer.domElement;
    const capture = document.createElement('canvas');
    capture.width = canvas.width;
    capture.height = canvas.height;
    const context = capture.getContext('2d');
    context.drawImage(canvas, 0, 0);
    const pixels = context.getImageData(0, 0, capture.width, capture.height);
    for (const {resolve} of pending) resolve(pixels);
  } catch (error) {
    for (const {reject} of pending) reject(error);
  }
}

function configureView() {
  controls?.dispose();
  controls = new OrbitControls(camera, view.renderer.domElement);
  controls.enableDamping = !reducedMotion.matches;
  controls.dampingFactor = 0.08;
  controls.maxPolarAngle = Math.PI / 2.07;
  controls.minDistance = 1.5;
  controls.maxDistance = 58;
  controls.target.set(kitchen.manifest.room_shell.width_m / 2, 0.18, -kitchen.manifest.room_shell.depth_m / 2);
  controls.update();
  text('renderer-badge', `${view.label} · ${view.backend}`);
  $('renderer-badge').title = view.attempts.join('\n') || `Three.js r${THREE.REVISION}`;
}

function fatal(error) {
  failure = error.message;
  text('stage-message', failure);
  $('stage-message').hidden = false;
  text('renderer-badge', 'Renderer stopped');
  for (const {reject} of pixelRequests.splice(0)) reject(error);
  console.error(error);
}

async function renderFrame(now) {
  if (shuttingDown) return;
  const elapsed = latestFrame ? now - latestFrame : 16.7;
  latestFrame = now;
  fps = fps ? fps * 0.92 + 0.08 * 1000 / Math.max(1, elapsed) : 1000 / elapsed;
  const dt = Math.min(elapsed / 1000, 0.1);
  try {
    if (fpvReadError) {
      const error = fpvReadError;
      fpvReadError = null;
      throw error;
    }
    if (needsResize) { view.resize(); needsResize = false; }
    fleet.update(state.robots, focal, dt);
    kitchen.updateHazards(state, reducedMotion.matches ? 1 : dt);
    const rig = fleet.rigs.get(focal);
    trackRig(rig, dt);
    controls.update();
    await view.render();
    finishPixelRequests();
    placePin(rig);
    if (!fpvReadPending && now >= nextFpv && rig?.root.visible && now - receivedAt < 2000) {
      nextFpv = now + FPV_INTERVAL_MS;
      await captureOnboard(rig, focal);
    }
    if (now >= nextHud) {
      nextHud = now + 125;
      updateHud(now);
    }
  } catch (error) {
    if (shuttingDown) return;
    if (view.route === 'webgl2') { fatal(error); return; }
    const attempts = [...view.attempts, `${view.label} render/readback: ${error.message}`];
    const nextRoute = view.route === 'webgpu' ? 'webgl' : 'webgl2';
    view.dispose();
    try {
      view = await createKitchenRenderer($('viewport'), kitchen.scene, camera, nextRoute, attempts);
      tracking = false;
      configureView();
      showOverview();
    } catch (fallbackError) {
      fatal(fallbackError);
      return;
    }
  }
  if (!shuttingDown) animation = requestAnimationFrame(renderFrame);
}

$('goal-form').addEventListener('submit', event => {
  event.preventDefault();
  report(setGoal(focal, $('waypoint').value));
});
for (const button of hazardButtons) {
  button.addEventListener('click', () => report(toggleHazard(button.dataset.hazard)));
}
$('overview').addEventListener('click', () => { if (controls) showOverview(); });
$('track').addEventListener('click', () => {
  const rig = fleet?.rigs.get(focal);
  if (!rig?.root.visible || !controls) return;
  tracking = true;
  press($('overview'), false);
  press($('track'), true);
  controls.target.copy(rig.root.position).y += 0.35;
  camera.position.copy(controls.target).add(new THREE.Vector3(2.75, 2.9, 3.55));
  controls.update();
});
$('guides').addEventListener('click', () => {
  showGuides = !showGuides;
  press($('guides'), showGuides);
  if (showGuides) camera.layers.enable(GUIDE_LAYER);
  else camera.layers.disable(GUIDE_LAYER);
  $('route-key').hidden = !showGuides || hideHud;
});
$('hide-hud').addEventListener('click', () => {
  hideHud = !hideHud;
  press($('hide-hud'), hideHud);
  text('hide-hud', hideHud ? 'Show HUD' : 'Hide HUD');
  for (const id of ['monitor', 'telemetry']) $(id).hidden = hideHud;
  $('route-key').hidden = !showGuides || hideHud;
});

function stop() {
  shuttingDown = true;
  clearTimeout(reconnectTimer);
  clearTimeout(pollTimer);
  clearTimeout(healthTimer);
  socket?.close();
  cancelAnimationFrame(animation);
  resizeWatch?.disconnect();
  controls?.dispose();
  view?.dispose();
  for (const {reject} of pixelRequests.splice(0)) reject(new Error('The viewer closed'));
}

// Keep a cached page resumable when the browser puts it in the back-forward cache.
window.addEventListener('pagehide', event => { if (!event.persisted) stop(); });

async function start() {
  connect();
  void pollState();
  void pollHealth();
  kitchen = await loadKitchen();
  if (shuttingDown) return;
  const {width_m, depth_m} = kitchen.manifest.room_shell;
  text('room-size', `${width_m.toFixed(1)} × ${depth_m.toFixed(1)} m`);
  for (const {node} of kitchen.waypoints) $('waypoint').add(new Option(pretty(node), node));
  fleet = createFleet(kitchen.scene);
  showOverview();
  text('stage-message', 'Preparing lighting and geometry…');
  view = await createKitchenRenderer($('viewport'), kitchen.scene, camera, rendererRequest);
  if (shuttingDown) { view.dispose(); return; }
  configureView();
  resizeWatch = new ResizeObserver(() => { needsResize = true; });
  resizeWatch.observe($('viewport'));
  $('stage-message').hidden = true;
  animation = requestAnimationFrame(renderFrame);
}

start().catch(error => { if (!shuttingDown) fatal(error); });
