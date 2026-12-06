import * as THREE from 'three';
import {OrbitControls} from 'three/addons/controls/OrbitControls.js';
// @ts-ignore resolved cleanly as static /kitchen ESM modules on the worker
import {createKitchenRenderer, FPV_INTERVAL_MS, FPV_SIZE} from '/kitchen/f3d_renderer.mjs';
// @ts-ignore resolved cleanly as static /kitchen ESM modules on the worker
import {GUIDE_LAYER, INTERIOR_LAYER, loadKitchen} from '/kitchen/kitchen_scene.mjs';
// @ts-ignore resolved cleanly as static /kitchen ESM modules on the worker
import {createFleet, ROBOTS} from '/kitchen/robots.mjs';
import {CommissaryFleetController, manifestFromKitchenFiles, type FleetPacket, type HazardKey} from './lie_fleet';
import {FpvWorldModel, type WmPrediction} from './badas_edge';

const $ = (id: string) => document.getElementById(id)!;
const text = (id: string, value: string | number) => {
  const el = $(id);
  if (el.textContent !== String(value)) el.textContent = String(value);
};
const initials: Record<string, string> = {TUG: 'T', OMNI: 'O', SCOUT: 'Q', MANIP: 'M'};
const colorHex = (color: number) => `#${color.toString(16).padStart(6, '0')}`;
const pretty = (word?: string | null) => (word ?? '').replaceAll('_', ' ').replaceAll('rollin', 'roll-in');
const fmt = (value: number | undefined, digits: number, unit = '') =>
  typeof value === 'number' && Number.isFinite(value) ? value.toFixed(digits) + unit : '—';
const press = (button: HTMLElement, down: boolean) => button.setAttribute('aria-pressed', String(down));

const hazardButtons = [...document.querySelectorAll<HTMLButtonElement>('[data-hazard]')];
const fpvCanvas = $('fpv-canvas') as HTMLCanvasElement;
const fpvContext = fpvCanvas.getContext('2d', {alpha: false})!;
const fpvImage = fpvContext.createImageData(FPV_SIZE, FPV_SIZE);
const rgb = new Uint8Array(FPV_SIZE * FPV_SIZE * 3);
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
const robotButtons = new Map<string, HTMLButtonElement>();
const query = new URLSearchParams(location.search);
const rendererOption = query.get('renderer');
const rendererRequest = rendererOption && ['webgpu', 'webgl', 'webgl2'].includes(rendererOption) ? rendererOption : 'auto';
const externalWsUrl = query.get('wm_ws');

const edgeModel = new FpvWorldModel();
let controller: CommissaryFleetController | null = null;
let state: FleetPacket | {robots: any[]; hazards: Record<string, boolean>; tick?: number} = {robots: [], hazards: {}};
let wm: WmPrediction | null = null;
let wmMode: string = externalWsUrl ? 'remote-ws' : 'browser-edge';
let focal = 'ackermann-tug-01';
let socket: WebSocket | null = null;
let remoteLive = false;
let receivedAt = -Infinity;
let stateTransport: string | null = null;
let shuttingDown = false;
let animation = 0;
let resizeWatch: ResizeObserver | null = null;
let kitchen: any;
let fleet: any;
let view: any;
let controls: OrbitControls | null = null;
let failure: string | null = null;
let tracking = false;
let showGuides = true;
let hideHud = false;
let needsResize = false;
let fps = 0;
let latestFrame = 0;
let fpvFrames = 0;
let fpvInferences = 0;
let fpvSentAt = -Infinity;
let fpvRobot: string | null = null;
let fpvReadPending: Promise<void> | null = null;
let fpvReadError: Error | null = null;
let fpvTransport: string | null = null;
let nextFpv = 0;
let nextHud = 0;
const pixelRequests: Array<{resolve: (pixels: ImageData) => void; reject: (err: unknown) => void}> = [];

const camera = new THREE.PerspectiveCamera(42, 1, 0.08, 150);
camera.layers.enable(GUIDE_LAYER);
const onboard = new THREE.PerspectiveCamera(76, 1, 0.045, 45);
onboard.layers.enable(INTERIOR_LAYER);
const projection = new THREE.Vector3();
const trackTarget = new THREE.Vector3();
const trackDelta = new THREE.Vector3();

for (const [id, robot] of Object.entries<any>(ROBOTS)) {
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

function announce(message: string) {
  text('notice', message);
  $('notice').hidden = !message;
}

function report(promise: Promise<unknown>) {
  void promise.catch((error: Error) => announce(error.message));
}

async function sendCommand(payload: Record<string, unknown>) {
  if (remoteLive && socket?.readyState === WebSocket.OPEN) {
    socket.send(JSON.stringify({type: 'command', ...payload}));
    announce('');
    return {ok: true};
  }
  if (!controller) throw new Error('Kitchen simulation is still initializing');
  if (payload.cmd === 'select_focal') {
    controller.selectFocal(String(payload.robot_id));
  } else if (payload.cmd === 'set_goal') {
    if (typeof payload.waypoint === 'string') {
      controller.setGoalWaypoint(String(payload.robot_id), payload.waypoint);
    } else if (Array.isArray(payload.pos_m)) {
      controller.setGoalPosition(String(payload.robot_id), payload.pos_m as [number, number, number]);
    }
  } else if (payload.cmd === 'toggle_hazard') {
    controller.toggleHazard(payload.hazard as HazardKey, Boolean(payload.active));
  } else if (payload.cmd === 'reset') {
    controller.reset();
    edgeModel.reset();
  }
  state = controller.snapshot();
  receivedAt = performance.now();
  announce('');
  return state;
}

async function selectFocal(robotId: string) {
  if (!Object.hasOwn(ROBOTS, robotId)) throw new Error(`Unknown robot · ${robotId}`);
  focal = robotId;
  nextFpv = 0;
  clearFpv();
  updateHud(performance.now());
  return sendCommand({cmd: 'select_focal', robot_id: robotId});
}

function setGoal(robotId: string, destination?: string | number[]) {
  if (destination === undefined) {
    destination = robotId;
    robotId = focal;
  }
  const target = typeof destination === 'string' && destination.length > 0
    ? {waypoint: destination}
    : Array.isArray(destination) && destination.length === 3 && destination.every(Number.isFinite)
      ? {pos_m: destination} : null;
  if (!Object.hasOwn(ROBOTS, robotId) || !target) return Promise.reject(new Error('Select a robot and a valid destination'));
  return sendCommand({cmd: 'set_goal', robot_id: robotId, ...target});
}

function toggleHazard(hazard: HazardKey, active = !state.hazards?.[hazard]) {
  if (!hazardButtons.some((button) => button.dataset.hazard === hazard) || typeof active !== 'boolean') {
    return Promise.reject(new Error('Choose a known hazard and a boolean state'));
  }
  return sendCommand({cmd: 'toggle_hazard', hazard, active});
}

function getMainCanvasPixels(): Promise<ImageData> {
  if (!view || failure) return Promise.reject(new Error('The kitchen renderer is unavailable'));
  return new Promise((resolve, reject) => pixelRequests.push({resolve, reject}));
}

function getStats() {
  return {
    sceneId: kitchen?.manifest?.scene_id ?? null,
    assetLoaded: Boolean(kitchen),
    renderReady: Boolean(view) && !failure,
    renderer: view?.label ?? null,
    rendererRoute: view?.route ?? null,
    rendererBackend: view?.backend ?? null,
    rendererRequested: rendererRequest,
    rendererFallbacks: view?.attempts?.slice() ?? [],
    threeRevision: THREE.REVISION,
    tick: state.tick ?? null,
    robotCount: state.robots.length,
    robotIds: state.robots.map((robot) => robot.id),
    focalRobot: focal,
    hazards: {...state.hazards},
    doors: Object.fromEntries((kitchen?.doors ?? []).map((hinge: any) => [hinge.door.name, hinge.angle])),
    speedrackVisible: kitchen?.rack?.visible ?? false,
    stateTransport,
    stateLive: performance.now() - receivedAt < 2000,
    wmMode,
    wmSource: wm?.model_source ?? null,
    fpvFrames,
    fpvInferences,
    fpvRobot,
    fpvTransport,
    fpvFrameShape: [FPV_SIZE, FPV_SIZE, 3],
    fps: Number(fps.toFixed(1)),
    ...fleet?.routes(),
    error: failure,
  };
}

function getLatestState() {
  return state;
}

function getLatestWm() {
  return wm;
}

(window as any).__KITCHEN_DEMO__ = {
  getStats,
  getLatestState,
  getLatestWm,
  setGoal,
  toggleHazard,
  selectFocal,
  getMainCanvasPixels,
};

function connectExternalWs() {
  if (!externalWsUrl || shuttingDown) return;
  try {
    const conn = new WebSocket(externalWsUrl);
    socket = conn;
    conn.addEventListener('open', () => {
      remoteLive = true;
      stateTransport = 'WebSocket';
    });
    conn.addEventListener('message', (event) => {
      try {
        const packet = JSON.parse(String(event.data));
        if (packet.type === 'state' && Array.isArray(packet.state?.robots)) {
          state = packet.state;
          wm = packet.wm ?? wm;
          wmMode = packet.wm_mode ?? 'remote-ws';
          receivedAt = performance.now();
          stateTransport = 'WebSocket';
        }
      } catch {
        // Ignore malformed external frames cleanly.
      }
    });
    conn.addEventListener('close', () => {
      remoteLive = false;
      stateTransport = 'Lie SE(3) + Edge FPV';
    });
    conn.addEventListener('error', () => {
      remoteLive = false;
    });
  } catch {
    remoteLive = false;
  }
}

function clearFpv() {
  fpvContext.clearRect(0, 0, FPV_SIZE, FPV_SIZE);
  fpvRobot = null;
  fpvSentAt = -Infinity;
  text('fpv-robot', 'No camera');
}

function encodeRgb() {
  let bytes = '';
  for (let i = 0; i < rgb.length; i += 8192) bytes += String.fromCharCode(...rgb.subarray(i, i + 8192));
  return btoa(bytes);
}

function publishOnboard(pixels: Uint8Array, bottomUp: boolean, robotId: string) {
  for (let y = 0; y < FPV_SIZE; y++) {
    const srcRow = bottomUp ? FPV_SIZE - 1 - y : y;
    for (let x = 0; x < FPV_SIZE; x++) {
      const i = (y * FPV_SIZE + x) * 4;
      const src = (srcRow * FPV_SIZE + x) * 4;
      for (let channel = 0; channel < 3; channel++) {
        const val = pixels[src + channel]!;
        fpvImage.data[i + channel] = val;
        rgb[(i / 4) * 3 + channel] = val;
      }
      fpvImage.data[i + 3] = 255;
    }
  }
  fpvContext.putImageData(fpvImage, 0, 0);
  fpvFrames++;
  fpvRobot = robotId;
  text('fpv-robot', robotId);

  if (remoteLive && socket?.readyState === WebSocket.OPEN && socket.bufferedAmount < 525_000) {
    socket.send(JSON.stringify({type: 'fpv', robot_id: robotId, width: FPV_SIZE, height: FPV_SIZE, rgb_base64: encodeRgb()}));
    fpvSentAt = performance.now();
    fpvTransport = 'WebSocket · BADAS';
  } else {
    wm = edgeModel.infer(rgb, FPV_SIZE, FPV_SIZE, fpvFrames);
    fpvInferences++;
    fpvSentAt = performance.now();
    fpvTransport = 'Edge · FPV Pixels';
  }
}

async function captureOnboard(rig: any, robotId: string) {
  rig.camera.getWorldPosition(onboard.position);
  rig.camera.getWorldQuaternion(onboard.quaternion);
  const activeView = view;
  const {readback} = await activeView.renderFpv(onboard);
  const pending = (readback as Promise<Uint8Array>)
    .then((pixels) => {
      if (!shuttingDown && view === activeView && robotId === focal) {
        publishOnboard(pixels, activeView.fpvBottomUp, robotId);
      }
    })
    .catch((error: Error) => {
      if (!shuttingDown && view === activeView) fpvReadError = error;
    })
    .finally(() => {
      if (fpvReadPending === pending) fpvReadPending = null;
    });
  fpvReadPending = pending;
}

function updateHud(now: number) {
  const live = now - receivedAt < 2000;
  const robot = state.robots.find((entry) => entry.id === focal);
  const wmFresh = now - fpvSentAt < 1600 && fpvRobot === focal;
  $('connection').dataset.live = String(live);
  text('connection-text', live ? `Simulation live · ${stateTransport ?? 'SE(3)'}` : 'Awaiting simulation');
  $('fpv-status').dataset.live = String(wmFresh);
  text('fpv-status-text', wmFresh ? `RGB · ${fpvTransport}` : fpvRobot ? 'Stream paused' : 'Awaiting pose');
  text('fleet-count', `${state.robots.length} / 4`);
  for (const [id, button] of robotButtons) {
    const current = state.robots.find((entry) => entry.id === id);
    press(button, id === focal);
    button.disabled = !live || !current;
    button.querySelector('.robot-speed')!.textContent = fmt(current?.velocity?.speed_mps, 2);
  }
  const wpSelect = $('waypoint') as HTMLSelectElement;
  const dispatchBtn = $('send-goal') as HTMLButtonElement;
  wpSelect.disabled = dispatchBtn.disabled = !live || !robot || !wpSelect.options.length;
  ($('track') as HTMLButtonElement).disabled = !robot;
  for (const button of hazardButtons) {
    button.disabled = !live;
    const hazardKey = button.dataset.hazard as HazardKey;
    press(button, Boolean(state.hazards?.[hazardKey]));
  }
  text('focal-name', (ROBOTS as any)[focal].label);
  const destination = robot?.goal_waypoint ?? (robot?.goal_pos_m ? 'custom target' : null);
  text('mission', destination ? `To ${pretty(destination)}` : robot ? 'Holding position' : 'Awaiting robot poses');
  text('speed', fmt(robot?.velocity?.speed_mps, 2, ' m/s'));
  text('risk', fmt(Number.isFinite(robot?.wm_fusion?.collision_risk) ? robot.wm_fusion.collision_risk * 100 : undefined, 0, '%'));
  text('clearance', fmt(robot?.wm_fusion?.min_clearance_m, 2, ' m'));
  text('pose-error', fmt(robot?.lie_control?.log_error_norm, 2));
  text('world-model', wm?.model_source ?? wmMode);
  text('latency', fmt(wm?.latency_ms, 1, ' ms'));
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

function trackRig(rig: any, dt: number) {
  if (!tracking || !rig?.root.visible || !controls) return;
  trackTarget.copy(rig.root.position).y += 0.35;
  trackDelta.subVectors(trackTarget, controls.target).multiplyScalar(1 - Math.exp(-6 * dt));
  camera.position.add(trackDelta);
  controls.target.add(trackDelta);
}

function placePin(rig: any) {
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
  pin.style.setProperty('--pin', colorHex((ROBOTS as any)[focal].color));
  text('focal-pin', (ROBOTS as any)[focal].short);
}

function finishPixelRequests() {
  if (!pixelRequests.length) return;
  const pending = pixelRequests.splice(0);
  try {
    const canvas = view.renderer.domElement as HTMLCanvasElement;
    const capture = document.createElement('canvas');
    capture.width = canvas.width;
    capture.height = canvas.height;
    const context = capture.getContext('2d')!;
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

function fatal(error: Error) {
  failure = error.message;
  text('stage-message', failure);
  $('stage-message').hidden = false;
  text('renderer-badge', 'Renderer stopped');
  for (const {reject} of pixelRequests.splice(0)) reject(error);
  console.error(error);
}

async function renderFrame(now: number) {
  if (shuttingDown) return;
  const elapsed = latestFrame ? now - latestFrame : 16.7;
  latestFrame = now;
  fps = fps ? fps * 0.92 + (0.08 * 1000) / Math.max(1, elapsed) : 1000 / Math.max(1, elapsed);
  const dt = Math.min(elapsed / 1000, 0.05);

  try {
    if (fpvReadError) {
      const error = fpvReadError;
      fpvReadError = null;
      throw error;
    }
    if (needsResize) {
      view.resize();
      needsResize = false;
    }
    if (!remoteLive && controller) {
      state = controller.step(dt, {
        collision_risk: wm?.collision_risk ?? 0.05,
        steering_rad: wm?.steering_rad ?? 0,
        accel_mps2: wm?.accel_mps2 ?? 0,
        speed_mps: wm?.speed_mps ?? 0.95,
        source: wm?.model_source ?? 'badas-fpv-edge',
        frame_seq: wm?.frame_seq ?? 0,
        latency_ms: wm?.latency_ms ?? 1,
      });
      stateTransport = 'Lie SE(3) + Edge FPV';
      receivedAt = now;
    }

    fleet.update(state.robots, focal, dt);
    kitchen.updateHazards(state, reducedMotion.matches ? 1 : dt);
    const rig = fleet.rigs.get(focal);
    trackRig(rig, dt);
    controls?.update();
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
  } catch (error: any) {
    if (shuttingDown) return;
    if (view.route === 'webgl2') {
      fatal(error);
      return;
    }
    const attempts = [...view.attempts, `${view.label} render/readback: ${error.message}`];
    const nextRoute = view.route === 'webgpu' ? 'webgl' : 'webgl2';
    view.dispose();
    try {
      view = await createKitchenRenderer($('viewport'), kitchen.scene, camera, nextRoute, attempts);
      tracking = false;
      configureView();
      showOverview();
    } catch (fallbackError: any) {
      fatal(fallbackError);
      return;
    }
  }
  if (!shuttingDown) animation = requestAnimationFrame(renderFrame);
}

$('goal-form').addEventListener('submit', (event) => {
  event.preventDefault();
  report(setGoal(focal, ($('waypoint') as HTMLSelectElement).value));
});
for (const button of hazardButtons) {
  button.addEventListener('click', () => report(toggleHazard(button.dataset.hazard as HazardKey)));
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
  socket?.close();
  cancelAnimationFrame(animation);
  resizeWatch?.disconnect();
  controls?.dispose();
  view?.dispose();
  for (const {reject} of pixelRequests.splice(0)) reject(new Error('The viewer closed'));
}

window.addEventListener('pagehide', (event) => {
  if (!event.persisted) stop();
});

async function start() {
  connectExternalWs();
  kitchen = await loadKitchen();
  if (shuttingDown) return;
  controller = new CommissaryFleetController(manifestFromKitchenFiles(kitchen.metadata, kitchen.manifest));
  state = controller.snapshot();
  stateTransport = 'Lie SE(3) + Edge FPV';
  receivedAt = performance.now();

  const {width_m, depth_m} = kitchen.manifest.room_shell;
  text('room-size', `${width_m.toFixed(1)} × ${depth_m.toFixed(1)} m`);
  const wpSelect = $('waypoint') as HTMLSelectElement;
  for (const {node} of kitchen.waypoints) wpSelect.add(new Option(pretty(node), node));
  fleet = createFleet(kitchen.scene);
  showOverview();
  text('stage-message', 'Preparing lighting and geometry…');
  view = await createKitchenRenderer($('viewport'), kitchen.scene, camera, rendererRequest);
  if (shuttingDown) {
    view.dispose();
    return;
  }
  configureView();
  resizeWatch = new ResizeObserver(() => {
    needsResize = true;
  });
  resizeWatch.observe($('viewport'));
  $('stage-message').hidden = true;
  animation = requestAnimationFrame(renderFrame);
}

start().catch((error: Error) => {
  if (!shuttingDown) fatal(error);
});
