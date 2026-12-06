import * as THREE from 'three';
import {OrbitControls} from 'three/addons/controls/OrbitControls.js';
import {RoomEnvironment} from 'three/examples/jsm/environments/RoomEnvironment.js';
// @ts-ignore resolved cleanly as static /kitchen ESM modules on the worker
import {createKitchenRenderer, FPV_INTERVAL_MS, FPV_SIZE} from '/kitchen/f3d_renderer.mjs';
// @ts-ignore resolved cleanly as static /kitchen ESM modules on the worker
import {GUIDE_LAYER, INTERIOR_LAYER, loadKitchen} from '/kitchen/kitchen_scene.mjs';
import {KitchenCadFleet} from './body_mesh';
import {ARCHETYPE_CATALOG, ARCHETYPE_LIST} from './frankensim_physics';
import {
  CAYLEY_BOUND_SQUARED,
  CommissaryFleetController,
  manifestFromKitchenFiles,
  type FleetPacket,
  type HazardKey,
  type RobotPacket,
} from './lie_fleet';
import {FpvWorldModel, type WmPrediction} from './badas_edge';

const $ = (id: string) => document.getElementById(id)!;
const text = (id: string, value: string | number) => {
  const el = $(id);
  if (el.textContent !== String(value)) el.textContent = String(value);
};
const pretty = (word?: string | null) => (word ?? '').replaceAll('_', ' ').replaceAll('rollin', 'roll-in');
const fmt = (value: number | undefined, digits: number, unit = '') =>
  typeof value === 'number' && Number.isFinite(value) ? value.toFixed(digits) + unit : '—';
const press = (button: HTMLElement, down: boolean) => button.setAttribute('aria-pressed', String(down));

const hazardButtons = [...document.querySelectorAll<HTMLButtonElement>('[data-hazard]')];
const fpvCanvas = $('fpv-canvas') as HTMLCanvasElement;
const fpvContext = fpvCanvas.getContext('2d', {alpha: false})!;
const fpvImage = fpvContext.createImageData(FPV_SIZE, FPV_SIZE);
const fpvOverlay = $('fpv-overlay-canvas') as HTMLCanvasElement;
const fpvOverlayCtx = fpvOverlay.getContext('2d')!;
const wmPatchCanvas = $('wm-patch-canvas') as HTMLCanvasElement;
const wmPatchCtx = wmPatchCanvas.getContext('2d')!;
const wmTrajCanvas = $('wm-traj-canvas') as HTMLCanvasElement;
const wmTrajCtx = wmTrajCanvas.getContext('2d')!;
const wmSparkCanvas = $('wm-spark-canvas') as HTMLCanvasElement;
const wmSparkCtx = wmSparkCanvas.getContext('2d')!;

const rgb = new Uint8Array(FPV_SIZE * FPV_SIZE * 3);
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
const query = new URLSearchParams(location.search);
const rendererOption = query.get('renderer');
const rendererRequest =
  rendererOption && ['webgpu', 'webgl', 'webgl2'].includes(rendererOption) ? rendererOption : 'auto';
const externalWsUrl = query.get('wm_ws');

const edgeModel = new FpvWorldModel();
let controller: CommissaryFleetController | null = null;
let state: FleetPacket | {robots: RobotPacket[]; hazards: Record<string, boolean>; tick?: number} = {
  robots: [],
  hazards: {},
};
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
let cadFleet: KitchenCadFleet | null = null;
let view: any;
let controls: OrbitControls | null = null;
let envPmrem: THREE.PMREMGenerator | null = null;
let envTarget: THREE.WebGLRenderTarget | null = null;
let failure: string | null = null;
let tracking = false;
let showGuides = true;
let showHeatmap = true;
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
let rosterSignature = '';
let actuatorSignature = '';
const pixelRequests: Array<{resolve: (pixels: ImageData) => void; reject: (err: unknown) => void}> = [];

const camera = new THREE.PerspectiveCamera(42, 1, 0.08, 150);
camera.layers.enable(GUIDE_LAYER);
const onboard = new THREE.PerspectiveCamera(76, 1, 0.04, 45);
onboard.layers.enable(INTERIOR_LAYER);
const projection = new THREE.Vector3();
const trackTarget = new THREE.Vector3();
const trackDelta = new THREE.Vector3();
const raycaster = new THREE.Raycaster();
const pointerNdc = new THREE.Vector2();
let pointerDownXY: [number, number] | null = null;

// Populate all 18 landing-page archetypes cleanly in selector
const archetypeSelect = $('archetype-select') as HTMLSelectElement;
for (const spec of ARCHETYPE_LIST) {
  archetypeSelect.add(new Option(`${spec.name} · ${spec.dof} DoF`, spec.id));
}

function announce(message: string) {
  text('notice', message);
  $('notice').hidden = !message;
}

function report(promise: Promise<unknown>) {
  void promise.catch((error: Error) => announce(error.message));
}

function syncFleetRoster() {
  const sig = state.robots.map((r) => `${r.id}:${r.archetype_id}:${r.color}`).join('|');
  if (sig === rosterSignature) {
    for (const r of state.robots) {
      const btn = document.querySelector<HTMLButtonElement>(`#fleet button.robot[data-robot="${r.id}"]`);
      if (!btn) continue;
      press(btn, r.id === focal);
      btn.disabled = false;
      const spd = btn.querySelector('.robot-speed');
      if (spd) spd.textContent = fmt(r.velocity?.speed_mps, 2);
    }
    return;
  }
  rosterSignature = sig;
  const host = $('fleet');
  host.innerHTML = '';
  for (const r of state.robots) {
    const row = document.createElement('div');
    row.className = 'robot-row';
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'robot';
    button.dataset.robot = r.id;
    button.style.setProperty('--robot', r.color ?? '#47d4a8');
    press(button, r.id === focal);
    button.innerHTML = `<span class="robot-icon" aria-hidden="true">${r.short}</span>
      <span><span class="robot-name">${r.label}</span><span class="robot-drive">${r.drive}</span></span>
      <span class="robot-speed">${fmt(r.velocity?.speed_mps, 2)}</span>`;
    button.addEventListener('click', () => report(selectFocal(r.id)));
    row.append(button);
    if (state.robots.length > 1 && !['ackermann-tug-01', 'omni-courier-01', 'quadruped-spot-01', 'mobile-manip-01'].includes(r.id)) {
      const rm = document.createElement('button');
      rm.type = 'button';
      rm.className = 'robot-remove';
      rm.title = `Remove ${r.label}`;
      rm.textContent = '×';
      rm.addEventListener('click', () => report(removeRobot(r.id)));
      row.append(rm);
    }
    host.append(row);
  }
  const focused = state.robots.find((r) => r.id === focal);
  if (focused?.archetype_id) archetypeSelect.value = focused.archetype_id;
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
  } else if (payload.cmd === 'set_archetype') {
    controller.setRobotArchetype(String(payload.robot_id), String(payload.archetype_id));
    edgeModel.reset();
    clearFpv();
  } else if (payload.cmd === 'add_robot') {
    focal = controller.addRobot(String(payload.archetype_id));
    edgeModel.reset();
    clearFpv();
  } else if (payload.cmd === 'remove_robot') {
    controller.removeRobot(String(payload.robot_id));
    focal = controller.focal_robot;
    edgeModel.reset();
    clearFpv();
  } else if (payload.cmd === 'reset') {
    controller.reset();
    edgeModel.reset();
  }
  state = controller.snapshot();
  receivedAt = performance.now();
  announce('');
  syncFleetRoster();
  updateHud(performance.now());
  return state;
}

async function selectFocal(robotId: string) {
  if (!state.robots.some((r) => r.id === robotId)) throw new Error(`Unknown robot · ${robotId}`);
  focal = robotId;
  nextFpv = 0;
  clearFpv();
  const r = state.robots.find((entry) => entry.id === robotId);
  if (r?.archetype_id) archetypeSelect.value = r.archetype_id;
  syncFleetRoster();
  updateHud(performance.now());
  return sendCommand({cmd: 'select_focal', robot_id: robotId});
}

function setArchetype(robotId: string, archetypeId?: string) {
  if (archetypeId === undefined) {
    archetypeId = robotId;
    robotId = focal;
  }
  if (!ARCHETYPE_CATALOG[archetypeId]) return Promise.reject(new Error(`Unknown archetype · ${archetypeId}`));
  return sendCommand({cmd: 'set_archetype', robot_id: robotId, archetype_id: archetypeId});
}

function addRobot(archetypeId: string) {
  if (!ARCHETYPE_CATALOG[archetypeId]) return Promise.reject(new Error(`Unknown archetype · ${archetypeId}`));
  return sendCommand({cmd: 'add_robot', archetype_id: archetypeId});
}

function removeRobot(robotId: string) {
  return sendCommand({cmd: 'remove_robot', robot_id: robotId});
}

function setGoal(robotId: string, destination?: string | number[]) {
  if (destination === undefined) {
    destination = robotId;
    robotId = focal;
  }
  const target =
    typeof destination === 'string' && destination.length > 0
      ? {waypoint: destination}
      : Array.isArray(destination) && destination.length === 3 && destination.every(Number.isFinite)
        ? {pos_m: destination}
        : null;
  if (!state.robots.some((r) => r.id === robotId) || !target) {
    return Promise.reject(new Error('Select a robot and a valid destination'));
  }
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
    robotArchetypes: state.robots.map((robot) => robot.archetype_id),
    archetypeCount: ARCHETYPE_LIST.length,
    focalRobot: focal,
    hazards: {...state.hazards},
    doors: Object.fromEntries((kitchen?.doors ?? []).map((hinge: any) => [hinge.door.name, hinge.angle])),
    speedrackVisible: kitchen?.rack?.visible ?? false,
    wetFloorVisible: kitchen?.wetSpill?.visible ?? false,
    stateTransport,
    stateLive: performance.now() - receivedAt < 2000,
    wmMode,
    wmSource: wm?.model_source ?? null,
    wmWindowFill: wm?.window_fill ?? 0,
    wmLatentNorm: wm?.latent_norm ?? 0,
    fpvFrames,
    fpvInferences,
    fpvRobot,
    fpvTransport,
    fpvFrameShape: [FPV_SIZE, FPV_SIZE, 3],
    fps: Number(fps.toFixed(1)),
    ...cadFleet?.routes(),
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
  setArchetype,
  addRobot,
  removeRobot,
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
      stateTransport = 'Frankensim + BADAS + SE(3)';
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
  fpvOverlayCtx.clearRect(0, 0, FPV_SIZE, FPV_SIZE);
  fpvRobot = null;
  fpvSentAt = -Infinity;
  text('fpv-robot', 'No camera');
}

function encodeRgb() {
  let bytes = '';
  for (let i = 0; i < rgb.length; i += 8192) bytes += String.fromCharCode(...rgb.subarray(i, i + 8192));
  return btoa(bytes);
}

function drawWmVisualizers(pred: WmPrediction | null) {
  // 1. Attention heatmap over FPV camera
  fpvOverlayCtx.clearRect(0, 0, FPV_SIZE, FPV_SIZE);
  if (pred && pred.patch_risk_16x16?.length === 256) {
    const G = 16;
    if (showHeatmap) {
      const cellPx = FPV_SIZE / G;
      for (let gy = 0; gy < G; gy++) {
        for (let gx = 0; gx < G; gx++) {
          const val = pred.patch_risk_16x16[gy * G + gx]!;
          if (val < 0.16) continue;
          const alpha = Math.min(0.55, val * 0.62);
          const r = val > 0.45 ? 255 : 242;
          const g = val > 0.55 ? 85 : 195;
          const b = val > 0.55 ? 72 : 95;
          fpvOverlayCtx.fillStyle = `rgba(${r},${g},${b},${alpha.toFixed(2)})`;
          fpvOverlayCtx.fillRect(gx * cellPx, gy * cellPx, cellPx, cellPx);
        }
      }
    }

    // 2. 16x16 Spatial Token Risk Matrix canvas
    const w = wmPatchCanvas.width;
    const h = wmPatchCanvas.height;
    wmPatchCtx.clearRect(0, 0, w, h);
    const cw = w / G;
    const ch = h / G;
    for (let gy = 0; gy < G; gy++) {
      for (let gx = 0; gx < G; gx++) {
        const v = pred.patch_risk_16x16[gy * G + gx]!;
        const r = Math.round(v > 0.45 ? 255 : 35 + 210 * v * 2);
        const g = Math.round(v > 0.6 ? 220 * (1 - v) : 130 + 110 * (1 - Math.abs(v - 0.35)));
        const b = Math.round(135 * (1 - v));
        wmPatchCtx.fillStyle = `rgb(${r},${g},${b})`;
        wmPatchCtx.fillRect(gx * cw + 0.5, gy * ch + 0.5, cw - 1, ch - 1);
      }
    }
  }

  // 3. 5 Candidate Trajectory Rollouts in Ego (Forward-Left) frame
  const tw = wmTrajCanvas.width;
  const th = wmTrajCanvas.height;
  wmTrajCtx.clearRect(0, 0, tw, th);
  wmTrajCtx.strokeStyle = '#1f3138';
  wmTrajCtx.lineWidth = 1;
  for (const rFrac of [0.35, 0.7]) {
    wmTrajCtx.beginPath();
    wmTrajCtx.arc(tw / 2, th - 10, tw * rFrac * 0.65, Math.PI, Math.PI * 2);
    wmTrajCtx.stroke();
  }
  wmTrajCtx.fillStyle = '#eef1e9';
  wmTrajCtx.beginPath();
  wmTrajCtx.arc(tw / 2, th - 10, 4, 0, Math.PI * 2);
  wmTrajCtx.fill();

  const scaleM = (th - 20) / 2.35;
  for (const arc of pred?.candidate_trajectories ?? []) {
    wmTrajCtx.beginPath();
    wmTrajCtx.moveTo(tw / 2, th - 10);
    for (const [fx, ly] of arc.points) {
      // +fx forward = up (-y canvas), +ly left = left (-x canvas)
      wmTrajCtx.lineTo(tw / 2 - ly * scaleM, th - 10 - fx * scaleM);
    }
    wmTrajCtx.strokeStyle = arc.chosen ? '#5df2be' : arc.risk > 0.48 ? '#ff5e52' : '#f2c37f';
    wmTrajCtx.lineWidth = arc.chosen ? 2.6 : 1.25;
    wmTrajCtx.stroke();
  }

  // 4. Latent surprise Δz_t sparkline
  const sw = wmSparkCanvas.width;
  const sh = wmSparkCanvas.height;
  wmSparkCtx.clearRect(0, 0, sw, sh);
  const hist = pred?.latent_history ?? [];
  if (hist.length > 1) {
    wmSparkCtx.beginPath();
    for (let i = 0; i < hist.length; i++) {
      const x = (i / Math.max(1, hist.length - 1)) * (sw - 8) + 4;
      const y = sh - 4 - Math.min(1, hist[i]!) * (sh - 8);
      if (i === 0) wmSparkCtx.moveTo(x, y);
      else wmSparkCtx.lineTo(x, y);
    }
    wmSparkCtx.strokeStyle = '#5df2be';
    wmSparkCtx.lineWidth = 1.6;
    wmSparkCtx.stroke();
  }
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
  text('fpv-robot', `${robotId} eye`);

  if (remoteLive && socket?.readyState === WebSocket.OPEN && socket.bufferedAmount < 525_000) {
    socket.send(
      JSON.stringify({type: 'fpv', robot_id: robotId, width: FPV_SIZE, height: FPV_SIZE, rgb_base64: encodeRgb()}),
    );
    fpvSentAt = performance.now();
    fpvTransport = 'WebSocket · BADAS';
  } else {
    wm = edgeModel.infer(rgb, FPV_SIZE, FPV_SIZE, fpvFrames);
    fpvInferences++;
    fpvSentAt = performance.now();
    fpvTransport = 'FPV → BADAS';
  }
  drawWmVisualizers(wm);
}

async function captureOnboard(robotId: string) {
  if (!cadFleet?.readEyeCamera(robotId, onboard.position, onboard.quaternion)) return;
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
  text('connection-text', live ? `Live · ${stateTransport ?? 'Frankensim + SE(3)'}` : 'Awaiting simulation');
  $('fpv-status').dataset.live = String(wmFresh);
  text('fpv-status-text', wmFresh ? `RGB · ${fpvTransport}` : fpvRobot ? 'Stream paused' : 'Awaiting pose');
  text('fleet-count', `${state.robots.length} / 8`);

  syncFleetRoster();

  const wpSelect = $('waypoint') as HTMLSelectElement;
  const dispatchBtn = $('send-goal') as HTMLButtonElement;
  wpSelect.disabled = dispatchBtn.disabled = !live || !robot || !wpSelect.options.length;
  ($('swap-archetype') as HTMLButtonElement).disabled = !live || !robot;
  ($('add-robot') as HTMLButtonElement).disabled = !live || state.robots.length >= 8;
  ($('track') as HTMLButtonElement).disabled = !robot;
  for (const button of hazardButtons) {
    button.disabled = !live;
    const hazardKey = button.dataset.hazard as HazardKey;
    press(button, Boolean(state.hazards?.[hazardKey]));
  }

  text('focal-name', robot ? robot.label : 'Focal robot');
  text(
    'focal-arch-meta',
    robot ? `${robot.archetype_id} · ${robot.dof} DoF · ${robot.mass_kg.toFixed(0)} kg` : '—',
  );
  const destination = robot?.goal_waypoint ?? (robot?.goal_pos_m ? 'custom target' : null);
  text('mission', destination ? `Patrol → ${pretty(destination)} · ${robot?.motion_class ?? ''}` : 'Awaiting poses');
  text('speed', fmt(robot?.velocity?.speed_mps, 2, ' m/s'));
  text(
    'risk',
    fmt(
      Number.isFinite(robot?.wm_fusion?.collision_risk) ? robot!.wm_fusion.collision_risk * 100 : undefined,
      0,
      '%',
    ),
  );
  text('clearance', fmt(robot?.wm_fusion?.min_clearance_m, 2, ' m'));
  text('pose-error', fmt(robot?.lie_control?.log_error_norm, 2));

  // BADAS World Model readout
  text('wm-ring-fill', `Ring ${wm?.window_fill ?? 0}/${wm?.window_capacity ?? 16}`);
  text('wm-risk-pct', wm ? `${(wm.collision_risk * 100).toFixed(0)}%` : '—');
  text('wm-steer-bias', wm ? `${(wm.steering_rad >= 0 ? '+' : '') + wm.steering_rad.toFixed(2)} rad` : '—');
  text('wm-latent-norm', wm ? `${wm.latent_norm.toFixed(2)} / ${wm.latent_delta.toFixed(2)}` : '—');

  // SE(3) Lie + Frankensim Contact bars
  if (robot) {
    const cayleySq = robot.lie_control.cayley_omega_h ** 2;
    const cayleyPct = Math.min(100, (cayleySq / CAYLEY_BOUND_SQUARED) * 100);
    const cayleyEl = $('cayley-bar-fill');
    cayleyEl.style.width = `${cayleyPct.toFixed(1)}%`;
    cayleyEl.style.background = cayleyPct > 85 ? '#f2c37f' : '#5df2be';
    text('cayley-val', `${cayleySq.toFixed(4)} (${robot.lie_control.cayley_substeps}×)`);

    const muPct = Math.min(100, robot.mechanics.contact.friction_utilization * 100);
    const muEl = $('friction-bar-fill');
    muEl.style.width = `${muPct.toFixed(1)}%`;
    muEl.style.background = robot.mechanics.contact.slip_ratio > 0.02 ? '#ff695d' : muPct > 80 ? '#f2c37f' : '#5df2be';
    text(
      'friction-val',
      `µ=${robot.mechanics.contact.mu_floor.toFixed(2)} (${(robot.mechanics.contact.slip_ratio * 100).toFixed(0)}% slip)`,
    );

    const lin = robot.velocity.linear_mps;
    const wz = robot.velocity.angular_rps[2];
    text('lie-twist-readout', `v=[${lin[0].toFixed(2)}, ${lin[1].toFixed(2)}] m/s · ωz=${wz.toFixed(2)} r/s`);

    // Per-actuator torque telemetry
    const acts = robot.mechanics.actuators;
    const aSig = `${robot.id}:${acts.map((a) => a.name).join(',')}`;
    const host = $('actuator-bars');
    if (aSig !== actuatorSignature) {
      actuatorSignature = aSig;
      host.innerHTML = acts
        .map(
          (a, idx) =>
            `<div class="act-item"><span class="act-name">${a.name}</span><span class="act-val" id="act-val-${idx}">—</span></div>`,
        )
        .join('');
    }
    acts.forEach((a, idx) => {
      const valEl = document.getElementById(`act-val-${idx}`);
      if (valEl) valEl.textContent = `${a.torque_nm >= 0 ? '+' : ''}${a.torque_nm.toFixed(1)} N·m`;
    });

    text('mech-power', fmt(robot.lie_control.power_w, 1, ' W'));
    text('lie-chart', robot.lie_control.chart);
  }

  text('world-model', wm?.model_source ?? wmMode);
  text('latency', fmt(wm?.latency_ms, 1, ' ms'));
  text('tick', state.tick ?? '—');
  const routes = cadFleet?.routes();
  text(
    'route-label',
    routes?.plannedCount
      ? 'Eye frustum · BADAS rollout arcs · SE(3) twist'
      : 'Click any robot in 3D to inspect closed-loop control',
  );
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

function trackFocal(dt: number) {
  if (!tracking || !controls || !cadFleet) return;
  const vis = cadFleet.visuals.get(focal);
  if (!vis) return;
  trackTarget.copy(vis.container.position);
  trackTarget.y += Math.max(0.32, vis.body.height * 0.9);
  trackDelta.subVectors(trackTarget, controls.target).multiplyScalar(1 - Math.exp(-6 * dt));
  camera.position.add(trackDelta);
  controls.target.add(trackDelta);
}

function placePin() {
  const pin = $('focal-pin');
  const pos = new THREE.Vector3();
  const visible = Boolean(cadFleet?.labelAnchor(focal, pos));
  pin.hidden = hideHud || !showGuides || !visible;
  if (pin.hidden) return;
  projection.copy(pos).project(camera);
  pin.hidden = Math.abs(projection.x) > 0.94 || Math.abs(projection.y) > 0.85 || Math.abs(projection.z) > 1;
  if (pin.hidden) return;
  const {clientWidth, clientHeight} = $('viewport');
  pin.style.left = `${((projection.x + 1) * clientWidth) / 2}px`;
  pin.style.top = `${((1 - projection.y) * clientHeight) / 2}px`;
  const r = state.robots.find((entry) => entry.id === focal);
  pin.style.setProperty('--pin', r?.color ?? '#f2c37f');
  text('focal-pin', r ? `${r.short} · ${r.label}` : focal);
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

function raycastRobotAt(clientX: number, clientY: number): string | null {
  if (!cadFleet || !view?.renderer?.domElement) return null;
  const rect = (view.renderer.domElement as HTMLElement).getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return null;
  pointerNdc.set(((clientX - rect.left) / rect.width) * 2 - 1, -((clientY - rect.top) / rect.height) * 2 + 1);
  raycaster.setFromCamera(pointerNdc, camera);
  const hits = raycaster.intersectObjects(cadFleet.group.children, true);
  for (const hit of hits) {
    let cur: THREE.Object3D | null = hit.object;
    while (cur) {
      if (typeof cur.userData?.robotId === 'string') return cur.userData.robotId;
      cur = cur.parent;
    }
  }
  return null;
}

function bindViewportSelection(canvas: HTMLElement) {
  canvas.addEventListener('pointerdown', (e) => {
    pointerDownXY = [e.clientX, e.clientY];
  });
  canvas.addEventListener('pointermove', (e) => {
    const hovered = raycastRobotAt(e.clientX, e.clientY);
    canvas.style.cursor = hovered ? 'pointer' : 'grab';
  });
  canvas.addEventListener('pointerup', (e) => {
    if (!pointerDownXY) return;
    const dist = Math.hypot(e.clientX - pointerDownXY[0], e.clientY - pointerDownXY[1]);
    pointerDownXY = null;
    if (dist > 6) return;
    const clickedRobot = raycastRobotAt(e.clientX, e.clientY);
    if (clickedRobot && clickedRobot !== focal) {
      void report(selectFocal(clickedRobot));
    }
  });
}

function configureView() {
  controls?.dispose();
  controls = new OrbitControls(camera, view.renderer.domElement);
  controls.enableDamping = !reducedMotion.matches;
  controls.dampingFactor = 0.08;
  controls.maxPolarAngle = Math.PI / 2.07;
  controls.minDistance = 1.1;
  controls.maxDistance = 58;
  controls.target.set(kitchen.manifest.room_shell.width_m / 2, 0.18, -kitchen.manifest.room_shell.depth_m / 2);
  controls.update();

  // Add metallic/clearcoat reflection environment for `three-kit.ts` machined steel & lacquer shells
  if (view.route !== 'webgpu' && view.renderer instanceof THREE.WebGLRenderer) {
    try {
      envTarget?.dispose();
      envPmrem?.dispose();
      envPmrem = new THREE.PMREMGenerator(view.renderer);
      envTarget = envPmrem.fromScene(new RoomEnvironment(), 0.04);
      kitchen.scene.environment = envTarget.texture;
      kitchen.scene.environmentIntensity = 0.45;
    } catch {
      // Keep rendering cleanly without PMREM if context restricts offscreen target
    }
  }

  bindViewportSelection(view.renderer.domElement as HTMLElement);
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
      stateTransport = 'Frankensim + BADAS + SE(3)';
      receivedAt = now;
    }

    cadFleet?.sync(state.robots, focal, wm, showGuides);
    kitchen.updateHazards(state, reducedMotion.matches ? 1 : dt);
    trackFocal(dt);
    controls?.update();
    await view.render();
    finishPixelRequests();
    placePin();
    if (!fpvReadPending && now >= nextFpv && cadFleet?.visuals.has(focal) && now - receivedAt < 2000) {
      nextFpv = now + FPV_INTERVAL_MS;
      await captureOnboard(focal);
    }
    if (now >= nextHud) {
      nextHud = now + 100;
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
$('swap-archetype').addEventListener('click', () => {
  report(setArchetype(focal, archetypeSelect.value));
});
$('add-robot').addEventListener('click', () => {
  report(addRobot(archetypeSelect.value));
});
$('fpv-heatmap-toggle').addEventListener('click', () => {
  showHeatmap = !showHeatmap;
  press($('fpv-heatmap-toggle'), showHeatmap);
  drawWmVisualizers(wm);
});
for (const button of hazardButtons) {
  button.addEventListener('click', () => report(toggleHazard(button.dataset.hazard as HazardKey)));
}
$('overview').addEventListener('click', () => {
  if (controls) showOverview();
});
$('track').addEventListener('click', () => {
  const vis = cadFleet?.visuals.get(focal);
  if (!vis || !controls) return;
  tracking = true;
  press($('overview'), false);
  press($('track'), true);
  controls.target.copy(vis.container.position).y += Math.max(0.32, vis.body.height * 0.9);
  camera.position.copy(controls.target).add(new THREE.Vector3(2.35, 2.35, 3.05));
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
  $('pipeline-dock').hidden = hideHud;
  $('route-key').hidden = !showGuides || hideHud;
});

function stop() {
  shuttingDown = true;
  socket?.close();
  cancelAnimationFrame(animation);
  resizeWatch?.disconnect();
  controls?.dispose();
  envTarget?.dispose();
  envPmrem?.dispose();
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
  stateTransport = 'Frankensim + BADAS + SE(3)';
  receivedAt = performance.now();

  const {width_m, depth_m} = kitchen.manifest.room_shell;
  text('room-size', `${width_m.toFixed(1)} × ${depth_m.toFixed(1)} m`);
  const wpSelect = $('waypoint') as HTMLSelectElement;
  for (const {node} of kitchen.waypoints) wpSelect.add(new Option(pretty(node), node));
  cadFleet = new KitchenCadFleet();
  kitchen.scene.add(cadFleet.group);
  syncFleetRoster();
  showOverview();
  text('stage-message', 'Preparing lighting and 18 CAD archetypes…');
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
