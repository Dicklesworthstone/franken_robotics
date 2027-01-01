import * as THREE from 'three';
import {OrbitControls} from 'three/addons/controls/OrbitControls.js';
import {RoomEnvironment} from 'three/examples/jsm/environments/RoomEnvironment.js';
// @ts-ignore resolved cleanly as static /kitchen ESM modules on the worker
import {createKitchenRenderer, FPV_SIZE} from '/kitchen/f3d_renderer.mjs';
// @ts-ignore resolved cleanly as static /kitchen ESM modules on the worker
import {GUIDE_LAYER, INTERIOR_LAYER, loadKitchen} from '/kitchen/kitchen_scene.mjs';
import {KitchenCadFleet} from './body_mesh';
import {measureEyeCalibration} from './eye_calibration';
import {EyeSafetyHistory, eyeWorldSample, patrolWorldClearance, type EyeSafetyLabel} from './eye_safety';
import {kitchenRobotBody} from './contact_footprints';
import {meshesFor} from '../figures/three-kit';
import {ARCHETYPE_CATALOG, ARCHETYPE_LIST} from './frankensim_physics';
import {
  CAYLEY_BOUND_SQUARED,
  CommissaryFleetController,
  manifestFromKitchenFiles,
  type FleetPacket,
  type HazardKey,
  type RobotPacket,
  type WmStepInput,
} from './lie_fleet';
import {initKitchenWasm, type WmPrediction} from './badas_edge';
import {BADAS_CHECKPOINT_SHA256, CLIP_FRAMES, FRAME_PERIOD_S, OPTICAL_STEP_S, CrewCameras, WeightedCamera, badasControlAt, browserCheckpoint, cameraCommand, negativeControlCommand, encodeCameraRgb, fixedMechanicsSteps, requireKitchenCheckpoint, restoreCameraImage, type AppliedPrediction, type CameraExposure, type CrewCamera} from './weighted_camera';
import {batchStaticMeshes, shareEquipmentChassisBuffers} from './static_meshes';
import {fixtureMaterialSetup} from './fixture_materials';
import {rendererBadge} from './renderer_badge';
import {createMealWorkcell, type MealWorkcell} from './meal_workcell';
import {mealCrew} from './meal_service';
import {ServiceContacts} from './meal_contacts';
import {loadKitchenWorld} from './frankensim_world';
import {WORLD_ARCHETYPES, WorldFleet, type FixtureTwinAsset} from './world_fleet';
import {worldRobotModels} from './world_models';
import {initPhysicsSwitch, updateWorldView, useWorldPhysics, worldContactStats, worldOptionsFrom, worldSlipStats, worldTorqueStats} from './world_view';
import {WorldWorkerFleet} from './world_worker_fleet';
import {encoderKind, noisySpeed, SpeedOdometry, speedSettings} from './odometry';
import {parsePatrolSeed, patrolRecord, patrolWorld, type PatrolWorld} from './patrol_world_family';
import {appearanceSettings, applySceneAppearance, applyViewAppearance, type Appearance} from './appearance';
import {uncutFocalWorldRobot} from './study_arms';
import {bodyModels, committedBody, floorBoxes, STAFF_DISC_M} from './posed_clearance';
import {detectKitchenDevice, resolveKitchenProfile} from './device_profile';
import {CheckpointWatchdog} from './checkpoint_watchdog';
/** The world worker's bundle path, defined by src/build.ts. */
declare const __KITCHEN_WORLD_WORKER__: string | undefined;
import {hasCadSoles, SOLE_FLOOR_MARGIN_M} from './sole_contact';

const $ = (id: string) => document.getElementById(id)!;
function label(value: string, className = '') {
  const node = document.createElement('span');
  node.className = className;
  node.textContent = value;
  return node;
}
const text = (id: string, value: string | number) => {
  const el = $(id);
  if (el.textContent !== String(value)) el.textContent = String(value);
};
const pretty = (word?: string | null) => (word ?? '').replaceAll('_', ' ').replaceAll('rollin', 'roll-in');
const fmt = (value: number | undefined, digits: number, unit = '') =>
  typeof value === 'number' && Number.isFinite(value) ? value.toFixed(digits) + unit : '—';
function formatContactGap(m: number | undefined) {
  if (m === undefined) return '—';
  const distance = Math.abs(m);
  if (distance < 0.05e-6) return '≈0 µm';
  const label = distance < 0.0001 ? `${(1e6 * distance).toFixed(1)} µm` : `${(1000 * distance).toFixed(2)} mm`;
  return (m < 0 ? '−' : '+') + label;
}
const press = (button: HTMLElement, down: boolean) => button.setAttribute('aria-pressed', String(down));

let prepareFixtureMaterials: ReturnType<typeof fixtureMaterialSetup> | undefined;

const hazardButtons = [...document.querySelectorAll<HTMLButtonElement>('[data-hazard]')];
const scenarioButtons = [...document.querySelectorAll<HTMLButtonElement>('[data-scenario]')];
// While it loads, the kitchen paints some sixty textures on 2D canvases. Painted on the GPU, they took Chrome's graphics process to about
// 2 GB and doubled the start time; painted on the CPU, it stays near 1 GB. When that memory runs out, Chrome refuses the whole site WebGL.
HTMLCanvasElement.prototype.getContext = new Proxy(HTMLCanvasElement.prototype.getContext, {
  apply: (target, canvas, [kind, options]) =>
    Reflect.apply(target, canvas, [kind, kind === '2d' ? {willReadFrequently: true, ...options} : options]),
});
const fpvCanvas = $('fpv-canvas') as HTMLCanvasElement;
const fpvContext = fpvCanvas.getContext('2d', {alpha: false})!;
const fpvImage = fpvContext.createImageData(FPV_SIZE, FPV_SIZE);
const wmPatchCanvas = $('wm-patch-canvas') as HTMLCanvasElement;
const wmPatchCtx = wmPatchCanvas.getContext('2d')!;
const wmTrajCanvas = $('wm-traj-canvas') as HTMLCanvasElement;
const wmTrajCtx = wmTrajCanvas.getContext('2d')!;
const wmSparkCanvas = $('wm-spark-canvas') as HTMLCanvasElement;
const wmSparkCtx = wmSparkCanvas.getContext('2d')!;
const lieDiagramCanvas = $('lie-diagram-canvas') as HTMLCanvasElement;
const lieDiagramCtx = lieDiagramCanvas.getContext('2d')!;
const frictionConeCanvas = $('friction-cone-canvas') as HTMLCanvasElement;
const frictionConeCtx = frictionConeCanvas.getContext('2d')!;

const rgb = new Uint8Array(FPV_SIZE * FPV_SIZE * 3);
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
const query = new URLSearchParams(location.search);
let speedInput: ReturnType<typeof speedSettings> = {source: 'ground-truth', sigma: 0, bias: 0};
/** A paired-study appearance factor level (`appearance_*`); null renders the kitchen as authored. */
let appearance: Appearance | null = null;
const odometers = new WeakMap<WeightedCamera, SpeedOdometry>();
const requestedRobot = query.get('robot');
const launchRobot = ARCHETYPE_LIST.find(spec => spec.id === requestedRobot);
const menuSelect = $('meal-menu') as HTMLSelectElement;
const crewSelect = $('meal-crew') as HTMLSelectElement;
const openingSelect = $('meal-opening') as HTMLSelectElement;
function selectedMealMenu(value: string | null = menuSelect.value) {
  return value === 'soup-and-broccoli' ? 'soup-and-broccoli' : 'minestrone';
}
const evaluateLockstep = query.get('evaluation') === 'lockstep';
const checkpoint = browserCheckpoint(query);
const checkpointSize = checkpoint.download < 1e9 ? `${Math.ceil(checkpoint.download / 1e6)} MB`
  : `${(checkpoint.download / 1e9).toFixed(2)} GB`;
const checkpointLabel = checkpoint.precision === 'fp32' ? 'FP32' : `${checkpoint.bits}-bit WGSL`;
const observeCamera = evaluateLockstep && query.get('cameraPolicy') === 'observe';
/** The paired study's negative control arm: ignore risk and drive at the maximum allowed speed on each reply. */
const controlCamera = evaluateLockstep && query.get('cameraPolicy') === 'control';
const cameraPolicy = observeCamera ? 'observe' : controlCamera ? 'control' : 'apply';
/** `worldAcceptance=off` (paired study world arm): the focal robot standing in FrankenSim's world moves only by its
 * feet; the scene no longer cuts its predicted motion to the collision-free fraction. Peers keep their acceptance. */
const worldAcceptanceOff = query.get('worldAcceptance') === 'off';
const selectedEvaluation = evaluateLockstep && query.get('cameras') === 'selected';
const deviceProfile = resolveKitchenProfile(detectKitchenDevice(), query);
const rendererRequest = deviceProfile.rendererRequest;
let badasDeferred = deviceProfile.deferBadas;
const MOBILE_FPV_PREVIEW_INTERVAL_MS = 250;
let nextPreviewAt = 0;
let fpvPreviewFailed = false;
let webglContextLost = false;
// A browser short of graphics memory may never hand a lost context back; a fresh canvas gets its own.
const CONTEXT_RESTORE_MS = 2_000;
let contextRebuildAt = 0, contextRebuildWaitMs = CONTEXT_RESTORE_MS;

const emptyCamera = new WeightedCamera();
const crewCameras = new CrewCameras();
let opticalStream = emptyCamera;
let controller: CommissaryFleetController | null = null;
let patrolContacts: ServiceContacts | null = null;
/** The scene's contact world in either scenario (posed robot solids for a recorder that asks for both body models). */
let sceneContacts: ServiceContacts | null = null;
const bodyChoices = new WeakMap<object, symbol>();
let meal: MealWorkcell | null = null;
let state: FleetPacket | {robots: RobotPacket[]; hazards: Record<string, boolean>; tick?: number} = {
  robots: [],
  hazards: {},
};
let wm: WmPrediction | null = null;
let workerMode: 'webgpu' | null = null;
let workerStatus = badasDeferred
  ? `The kitchen runs without BADAS. To add its predictions, load the model (${checkpointSize}, kept in this browser).`
  : 'Loading BADAS on this device';
let modelError: string | null = null;
let checkpointBytes = 0;
let checkpointTotal = 0;
let focal = 'ackermann-tug-01';
let checkpointWorker: Worker | null = null;
const checkpointWatchdog = new CheckpointWatchdog();
let applied: AppliedPrediction | null = null;
let receivedAt = -Infinity;
let stateTransport: string | null = null;
let shuttingDown = false;
let animation = 0;
let resizeWatch: ResizeObserver | null = null;
let kitchen: any;
let cadFleet: KitchenCadFleet | null = null;
let view: any;
let controls: OrbitControls | null = null;
let envTarget: THREE.WebGLRenderTarget | null = null;
let envRenderer: unknown = null;
let failure: string | null = null;
type CameraView = 'overview' | 'top' | 'track' | 'inspect' | 'eye' | 'pass' | 'station';
let viewMode: CameraView = 'overview';
let activeScenario: 'shift' | 'squeeze' | 'wet_skid' | 'blocked_aisle' = 'shift';
let timeScale: 0.25 | 1 | 2 = 1;
let stepOnce = false;
let simPaused = false;
let serviceRemainderS = 0;
let userOrbiting = false;
let prevFollowPos: THREE.Vector3 | null = null;
let glideTargetPos: THREE.Vector3 | null = null;
let glideTargetLook: THREE.Vector3 | null = null;
let showGuides = true;
let hideHud = false;
let restoreRobotPanel = false;
let needsResize = false;
let fps = 0;
let simRate = 0;
let sampleWallMs = 0;
let sampleSimS = 0;
let sampleRenders = 0;
let latestFrame = 0;
let fpvFrames = 0;
let fpvInferences = 0;
let fpvSentAt = -Infinity;
let fpvRobot: string | null = null;
let fpvReadPending: Promise<void> | null = null;
let fpvReadError: Error | null = null;
let fpvTransport: string | null = null;
let nextHud = 0;
let renderedRoster = '';
let renderedActuators = '';
let renderedPins = '';
const pixelRequests: Array<{resolve: (pixels: ImageData) => void; reject: (err: unknown) => void}> = [];

const camera = new THREE.PerspectiveCamera(42, 1, 0.18, 88);
camera.layers.enable(GUIDE_LAYER);
const onboard = new THREE.PerspectiveCamera(76, 1, 0.04, 45);
onboard.layers.enable(INTERIOR_LAYER);
const projection = new THREE.Vector3();
const raycaster = new THREE.Raycaster();
const pointerNdc = new THREE.Vector2();
let pointerDownXY: [number, number] | null = null;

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

function setViewMode(mode: CameraView) {
  if (mode !== 'pass' && mode !== 'station' && restoreRobotPanel) {
    restoreRobotPanel = false;
    setPanelHidden(false);
  }
  viewMode = mode;
  needsResize = true;
  prevFollowPos = null;
  glideTargetPos = null;
  glideTargetLook = null;
  press($('overview'), mode === 'overview');
  press($('top-plan'), mode === 'top');
  press($('track'), mode === 'track');
  press($('inspect'), mode === 'inspect');
  press($('eye-pov'), mode === 'eye');
  press($('meal-view'), mode === 'pass');
  if (mode !== 'station') ($('meal-station-view') as HTMLSelectElement).value = '';
  if (controls) controls.enabled = mode !== 'eye';
  if (mode === 'eye') camera.layers.enable(INTERIOR_LAYER);
  else camera.layers.disable(INTERIOR_LAYER);
  const desiredNear = mode === 'eye' ? 0.045 : mode === 'inspect' ? 0.08 : 0.18;
  const desiredFov = mode === 'eye' ? 76 : mode === 'inspect' ? 38 : 42;
  if (camera.near !== desiredNear || camera.fov !== desiredFov) {
    camera.near = desiredNear;
    camera.fov = desiredFov;
    camera.updateProjectionMatrix();
  }
}

function syncFleetRoster() {
  const rosterKey = state.robots.map((r) => `${r.id}:${r.archetype_id}:${r.color}`).join('|');
  if (rosterKey === renderedRoster) {
    for (const r of state.robots) {
      const btn = document.querySelector<HTMLButtonElement>(`#fleet button.robot[data-robot="${r.id}"]`);
      if (!btn) continue;
      press(btn, r.id === focal);
      btn.disabled = false;
      const spd = btn.querySelector('.robot-speed');
      const nextSpd = fmt(r.velocity?.speed_mps, 2);
      if (spd && spd.textContent !== nextSpd) spd.textContent = nextSpd;
    }
    return;
  }
  renderedRoster = rosterKey;
  const host = $('fleet');
  host.replaceChildren();
  for (const r of state.robots) {
    const row = document.createElement('div');
    row.className = 'robot-row';
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'robot';
    button.dataset.robot = r.id;
    button.style.setProperty('--robot', r.color ?? '#47d4a8');
    press(button, r.id === focal);
    const icon = label(r.short, 'robot-icon'), identity = document.createElement('span');
    icon.setAttribute('aria-hidden', 'true');
    identity.append(label(r.label, 'robot-name'), label(r.drive, 'robot-drive'));
    button.append(icon, identity, label(fmt(r.velocity?.speed_mps, 2), 'robot-speed'));
    button.addEventListener('click', () => report(selectFocal(r.id)));
    row.append(button);
    if (
      state.robots.length > 1 &&
      !['ackermann-tug-01', 'omni-courier-01', 'quadruped-spot-01', 'mobile-manip-01'].includes(r.id)
    ) {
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

function selectLaunchRobot(service?: MealWorkcell, addMissing = true) {
  const fleet = controller;
  if (!fleet || fleet.serviceMode === 'human') return;
  if (launchRobot) {
    const existing = fleet.robots.find(robot => robot.archetype_id === launchRobot.id);
    if (existing) fleet.selectFocal(existing.id);
    else if (addMissing) {
      if (service) service.addStandbyRobot(launchRobot.id);
      else fleet.addRobot(launchRobot.id);
    }
  }
  const selected = fleet.robots.find(robot => robot.id === fleet.focal_robot);
  if (selected) archetypeSelect.value = selected.archetype_id;
}

/** A seeded reset must restore both the contact geometry and the camera scene before exposure one. */
function setupPatrol(fleet: CommissaryFleetController) {
  selectLaunchRobot();
  const member = fleet.patrolWorld;
  const requested = query.get('hazard');
  const hazard = requested === 'door' && member ? member.door : requested;
  if (hazard === 'wet_floor' || hazard === 'speedrack_aisle' ||
      member && (hazard === 'combi_door' || hazard === 'walkin_door')) {
    fleet.toggleHazard(hazard, true);
  }
  fleet.checkPatrolStart();
  if (member || hazard === 'speedrack_aisle') kitchen.rack.userData.deployment = hazard === 'speedrack_aisle' ? 1 : 0;
  if (member) {
    for (const hinge of kitchen.doors) {
      hinge.angle = hinge.hazard === hazard ? hinge.joint.angle_max_rad : hinge.joint.angle_min_rad;
    }
  }
}

async function sendCommand(payload: Record<string, unknown>) {
  if (!controller) throw new Error('Kitchen simulation is still initializing');
  if (payload.cmd === 'select_focal') {
    controller.selectFocal(String(payload.robot_id));
    if (focal !== controller.focal_robot) {
      focal = controller.focal_robot;
      clearFpv();
    }
  } else if (payload.cmd === 'set_goal') {
    const id = String(payload.robot_id);
    const goal = typeof payload.waypoint === 'string' ? payload.waypoint : payload.pos_m as [number, number, number];
    if (!meal?.dispatchRobot(id, goal)) {
      if (typeof goal === 'string') controller.setGoalWaypoint(id, goal);
      else controller.setGoalPosition(id, goal);
    }
  } else if (payload.cmd === 'return_to_service') {
    if (!meal?.running) throw new Error('Start a meal service before returning a robot to the crew');
    meal.returnToService(String(payload.robot_id));
  } else if (payload.cmd === 'toggle_hazard') {
    const hazard = payload.hazard as HazardKey, active = Boolean(payload.active);
    const removing = controller.hazards[hazard] && !active;
    controller.toggleHazard(hazard, active);
    // A rolling or swinging fixture withdraws over subsequent ticks. Its whole return stroke
    // belongs in the same clip. Fixed hazards still rebuild the articulated world on removal.
    const world = controller.worldPhysics;
    const continuous = hazard !== 'wet_floor' && controller.movingFixtures !== undefined &&
      (!world || world.movingBoxSupport);
    if (removing && !continuous) clearFpv(true);
  } else if (payload.cmd === 'set_scenario') {
    meal?.stop();
    activeScenario = payload.scenario as typeof activeScenario;
    patrolContacts?.reset();
    controller.setScenario(activeScenario);
    clearFpv(true);
    for (const b of scenarioButtons) press(b, b.dataset.scenario === activeScenario);
  } else if (payload.cmd === 'set_archetype') {
    const id = String(payload.robot_id), archetype = String(payload.archetype_id);
    const robot = controller.robots.find(r => r.id === id);
    if (!robot) throw new Error(`Unknown robot · ${id}`);
    const choice = Symbol();
    bodyChoices.set(robot, choice);
    // Reselecting the current body supersedes an older mesh request and keeps its load and camera.
    if (robot.archetype_id === archetype) return state;
    await meshesFor(kitchenRobotBody(archetype));
    // A later choice, shift reset, or removal supersedes a slow pack fetch.
    if (shuttingDown || !controller.robots.includes(robot) || bodyChoices.get(robot) !== choice) return state;
    meal?.assertRobotCanChange(id);
    controller.setRobotArchetype(id, archetype);
    meal?.bodyChanged(id);
    clearFpv(id);
  } else if (payload.cmd === 'add_robot') {
    const archetype = String(payload.archetype_id);
    const roster = controller.robots;
    await meshesFor(kitchenRobotBody(archetype));
    if (shuttingDown || controller.robots !== roster) return state;
    focal = meal?.running ? meal.addStandbyRobot(archetype) : controller.addRobot(archetype);
    clearFpv();
  } else if (payload.cmd === 'remove_robot') {
    meal?.assertRobotCanChange(String(payload.robot_id));
    controller.removeRobot(String(payload.robot_id));
    meal?.bodyChanged(String(payload.robot_id));
    focal = controller.focal_robot;
    clearFpv();
  } else if (payload.cmd === 'reset') {
    if (controller.preset === 'service' && meal) {
      meal.start(mealCrew(crewSelect.value), selectedMealMenu(), openingSelect.value === 'pass' ? 'pass' : 'storage');
    } else {
      // The outgoing patrol's committed links can occupy a spawn cell. Retire them
      // before the first placement query, keeping the kitchen's static solids.
      patrolContacts?.reset();
      controller.reset();
      if (controller.patrolWorld) {
        setupPatrol(controller);
        kitchen.updateHazards(controller.snapshot(), 0);
      } else selectLaunchRobot();
      focal = controller.focal_robot;
      clearFpv(true);
    }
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
  const r = state.robots.find((entry) => entry.id === robotId);
  if (r?.archetype_id) archetypeSelect.value = r.archetype_id;
  const result = await sendCommand({cmd: 'select_focal', robot_id: robotId});
  if (viewMode === 'pass' || viewMode === 'station') enterFollowPreset('inspect');
  return result;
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

function returnToService(robotId = focal) {
  return sendCommand({cmd: 'return_to_service', robot_id: robotId});
}

function toggleHazard(hazard: HazardKey, active = !state.hazards?.[hazard]) {
  if (!hazardButtons.some((button) => button.dataset.hazard === hazard) || typeof active !== 'boolean') {
    return Promise.reject(new Error('Choose a known hazard and a boolean state'));
  }
  return sendCommand({cmd: 'toggle_hazard', hazard, active});
}

function setScenario(scenario: 'shift' | 'squeeze' | 'wet_skid' | 'blocked_aisle') {
  return sendCommand({cmd: 'set_scenario', scenario});
}

function getMainCanvasPixels(): Promise<ImageData> {
  if (!view || failure) return Promise.reject(new Error('The kitchen renderer is unavailable'));
  return new Promise((resolve, reject) => pixelRequests.push({resolve, reject}));
}

function physicsBackend(): string | null {
  return 'engine_backend' in state && typeof state.engine_backend === 'string' ? state.engine_backend : null;
}

function serviceCameraHold() {
  if (!controller?.robots.length || badasDeferred) return null;
  return crewCameras.clockHold(evaluateLockstep, Boolean(workerMode && checkpointWorker));
}

function displayedExposure() {
  if (fpvRobot !== focal || fpvRobot !== opticalStream.robot) return undefined;
  return opticalStream.lastSubmission?.frame;
}

function patrolGeometry(member: PatrolWorld) {
  if (!kitchen) return null;
  const hinge = kitchen.doors.find((h: {hazard: string}) => h.hazard === member.door);
  const floorPosition = (node: THREE.Object3D) => {
    const pos = node.getWorldPosition(new THREE.Vector3());
    return [pos.x, -pos.z];
  };
  return {rack: {visible: kitchen.rack.visible, centerM: floorPosition(kitchen.rack)},
    wet: {visible: kitchen.wetSpill.visible, centerM: floorPosition(kitchen.wetSpill.children[0])},
    door: {hazard: member.door, node: hinge.door.name, pivotM: floorPosition(hinge.door), angleRad: hinge.angle}};
}

function getStats() {
  const image = displayedExposure();
  return {
    sceneId: kitchen?.manifest?.scene_id ?? null,
    assetLoaded: Boolean(kitchen),
    renderReady: Boolean(view) && !failure,
    renderer: view?.label ?? null,
    rendererRoute: view?.route ?? null,
    rendererBackend: view?.backend ?? null,
    physicsBackend: physicsBackend(),
    worldPhysics: controller?.worldPhysics ? {builds: controller.worldPhysics.builds, stepMs: controller.worldPhysics.lastStepMs,
      movingBoxSupport: controller.worldPhysics.movingBoxSupport === true,
      ...(controller.worldPhysics instanceof WorldWorkerFleet ? {worst: controller.worldPhysics.worst, firstFall: controller.worldPhysics.firstFall,
        mergedS: controller.worldPhysics.mergedS, droppedS: controller.worldPhysics.droppedS} : {}),
      ...(controller.worldPhysics instanceof WorldFleet ? {pairs: controller.worldPhysics.diagnostics().pairs ?? []} : {}),
      contacts: worldContactStats(controller.worldPhysics, controller.robots.map(r => r.id)),
      torques: worldTorqueStats(controller.worldPhysics, controller.robots.map(r => r.id)),
      slip: worldSlipStats(controller.worldPhysics, controller.robots.map(r => r.id)),
      fleetFall: controller.worldFall} : null,
    selfContacts: [...(cadFleet?.visuals ?? [])].flatMap(([robot, rig]) =>
      (rig.selfContacts ?? []).map(c => ({
        robot, a: c.a.link, aShape: c.a.shape, b: c.b.link, bShape: c.b.shape,
        gapM: c.gap_m, trialGapM: c.gap_m, committedGapM: c.committed_gap_m ?? null, toi: c.toi,
      }))),
    fleetPreset: controller?.preset ?? null,
    equipmentFixtures: [...(kitchen?.equipment?.fixtures.keys() ?? [])],
    meal: meal?.snapshot() ?? null,
    rendererRequested: rendererRequest,
    rendererFallbacks: view?.attempts?.slice() ?? [],
    threeRevision: THREE.REVISION,
    viewMode,
    cameraSettled: !glideTargetPos,
    tick: state.tick ?? null,
    robotCount: state.robots.length,
    robotIds: state.robots.map((robot) => robot.id),
    robotArchetypes: state.robots.map((robot) => robot.archetype_id),
    focalSoles: cadFleet?.visuals.get(focal)?.soles?.reading ?? null,
    archetypeCount: ARCHETYPE_LIST.length,
    focalRobot: focal,
    hazards: {...state.hazards},
    ...(controller && !controller.serviceMode && {patrolWorld: patrolRecord(controller.patrolWorld, controller.hazards),
      ...(controller.patrolWorld && {patrolGeometry: patrolGeometry(controller.patrolWorld)})}),
    doors: Object.fromEntries((kitchen?.doors ?? []).map((hinge: any) => [hinge.door.name, hinge.angle])),
    speedrackVisible: kitchen?.rack?.visible ?? false,
    wetFloorVisible: kitchen?.wetSpill?.visible ?? false,
    stateTransport,
    stateLive: Boolean(controller && view && !failure && !serviceCameraHold() && !simPaused),
    mobileOptimized: deviceProfile.isMobile,
    wmMode: workerMode ?? (badasDeferred ? 'paused' : modelError ? 'unavailable' : 'loading'),
    checkpointStatus: workerStatus, checkpointError: modelError, checkpointBytes, checkpointTotal,
    checkpointSha256: workerMode ? BADAS_CHECKPOINT_SHA256 : null,
    checkpointManifestSha256: workerMode ? checkpoint.digest : null,
    checkpointPrecision: workerMode ? checkpoint.precision : null,
    cameraPolicy, evaluationLockstep: evaluateLockstep,
    worldAcceptance: worldAcceptanceOff ? 'off' : 'scene',
    speedInput: speedInput.source, speedNoiseStdMps: speedInput.sigma, speedBias: speedInput.bias, appearance,
    serviceCameraHold: serviceCameraHold(),
    wmSource: wm?.model_source ?? null,
    wmWindowFill: opticalStream.windowFill,
    wmLatentNorm: wm?.latent_norm ?? 0,
    cameraGeneration: opticalStream.generation,
    submittedFrames: opticalStream.sent,
    waitingForPrediction: Boolean(workerMode && opticalStream.waiting),
    lastAppliedPrediction: applied,
    fpvFrames,
    fpvInferences: crewCameras.streams.get(focal)?.inferences ?? fpvInferences,
    crewCameras: [...crewCameras.streams.values()].map(({camera, inferences, applied}) => ({
      robot: camera.robot, generation: camera.generation, frames: camera.sent, inferences, applied,
      clipBlake3: camera.latest?.clip_blake3, modelSource: camera.latest?.model_source,
      speedSource: camera.latest?.speed_source, controlSteps: camera.latest?.control_plan?.length,
      latentNorm: camera.latest?.latent_norm, steeringRad: camera.latest?.steering_rad,
    })),
    fpvRobot,
    fpvExposure: image ? {robot_id: image.robot_id, generation: image.generation, frame_seq: image.frame_seq,
      exposure_tick: image.exposure_tick, capture_time_s: image.capture_time_s} : null,
    fpvTransport,
    fpvFrameShape: [FPV_SIZE, FPV_SIZE, 3],
    cameraRender: view?.route === 'webgpu' ? 'pipelined WebGPU' :
      view?.route === 'webgl2' ? 'pipelined WebGL2' : 'individual',
    fps: Number(fps.toFixed(1)),
    simSecondsPerWallSecond: Number(simRate.toFixed(2)),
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
  returnToService,
  toggleHazard,
  setScenario,
  selectFocal,
  setArchetype,
  addRobot,
  removeRobot,
  getMainCanvasPixels,
};

function checkpointFailed(message: string) {
  checkpointWatchdog.stop();
  checkpointWorker?.terminate();
  checkpointWorker = null;
  workerMode = null;
  workerStatus = message;
  modelError = message;
  crewCameras.roster([], 0);
  clearFpv();
  if (failure) {
    // Renderer startup can fail before there is a first frame to refresh the panel.
    text('checkpoint-status', workerStatus);
    $('checkpoint-status').hidden = false;
    $('checkpoint-retry').hidden = true;
    $('checkpoint-continue').hidden = true;
    return;
  }
  updateHud(performance.now());
}

function continueWithoutBadas() {
  checkpointWatchdog.stop();
  checkpointWorker?.terminate();
  checkpointWorker = null;
  workerMode = null;
  modelError = null;
  badasDeferred = true;
  nextPreviewAt = 0;
  workerStatus = 'BADAS paused · kitchen running live with FrankenSim physics and SE(3) control.';
  crewCameras.roster([], 0);
  clearFpv();
  updateHud(performance.now());
}

function startCheckpoint() {
  if (shuttingDown || failure || checkpointWorker) return;
  badasDeferred = false;
  modelError = null;
  checkpointBytes = checkpointTotal = 0;
  workerStatus = 'Loading BADAS on this device';
  try {
    if (!navigator.gpu) throw new Error('On-device BADAS needs a WebGPU-enabled browser and a compatible device.');
    const worker = new Worker('/kitchen/badas_webgpu_worker.mjs', {type: 'module', name: 'Kitchen BADAS 3.0'});
    checkpointWorker = worker;
    checkpointWatchdog.start(performance.now(), !document.hidden);
    worker.addEventListener('message', (event) => {
      if (checkpointWorker !== worker || shuttingDown) return;
      try {
        const packet = event.data;
        if (packet.type === 'checkpoint_progress') {
          checkpointWatchdog.progress(packet, performance.now());
          if (workerMode && packet.phase === 'inference' && packet.stage === 'batch-end') syncCheckpointWaiting();
        } else if (packet.type === 'loading') {
          checkpointWatchdog.progress(packet, performance.now());
          checkpointBytes = Number(packet.loaded_bytes) || 0;
          checkpointTotal = Number(packet.total_bytes) || 0;
          workerStatus = checkpointTotal ? `Loading BADAS on this device · ${(checkpointBytes / 1e9).toFixed(2)} / ${(checkpointTotal / 1e9).toFixed(2)} GB` : 'Initializing BADAS on this device';
        } else if (packet.type === 'ready' && !workerMode) {
          requireKitchenCheckpoint(packet, checkpoint);
          checkpointWatchdog.ready(performance.now());
          workerMode = 'webgpu';
          workerStatus = `BADAS 3.0 · WebGPU · ${checkpointLabel}`;
          clearFpv(true);
        } else if (packet.type === 'crew_prediction' && workerMode) {
          const tick = controller?.tick ?? 0;
          const result = crewCameras.accept(packet, workerMode, tick);
          syncCheckpointWaiting();
          if (result && result.robot_id === focal) {
            wm = result;
            fpvInferences++;
            drawWmVisualizers(result);
          }
        } else if (workerMode && (packet.type === 'crew_restart' || packet.type === 'crew_reject')) {
          crewCameras.updateWindow(packet);
          syncCheckpointWaiting();
        } else if (packet.type === 'error') {
          throw new Error(String(packet.error || 'BADAS inference stopped'));
        }
      } catch (error) {
        checkpointFailed(error instanceof Error ? error.message : 'Invalid BADAS worker reply');
      }
    });
    worker.addEventListener('error', event => {
      if (checkpointWorker === worker && !shuttingDown) checkpointFailed(event.message || 'The on-device BADAS worker stopped');
    });
    worker.addEventListener('messageerror', () => {
      if (checkpointWorker === worker && !shuttingDown) checkpointFailed('The on-device BADAS reply could not be read');
    });
    worker.postMessage({type: 'init', manifest_url: `/kitchen/badas/${checkpoint.digest}/manifest.json`,
      manifest_sha256: checkpoint.digest, realtime: !evaluateLockstep});
    updateHud(performance.now());
  } catch (error) {
    checkpointFailed(error instanceof Error ? error.message : 'The on-device BADAS worker could not start');
  }
}

function syncCheckpointWaiting() {
  checkpointWatchdog.syncWaiting([...crewCameras.streams.values()].some(stream => stream.camera.waiting), performance.now());
}

function clearFpv(renew: true | string | false = false) {
  safetyHistory?.reset();
  previousStaffPositions.clear();
  const nowS = controller?.sim_time_s ?? 0;
  if (workerMode && controller && checkpointWorker) {
    const old = new Map(crewCameras.streams);
    const cameras = crewCameras.roster(controller.robots.filter(r => !selectedEvaluation || r.id === focal).map(r => r.id), nowS, renew);
    if (cameras) {
      for (const [id, stream] of old) {
        if (!crewCameras.streams.has(id)) {
          checkpointWorker.postMessage({type: 'crew_untrack', robot_id: id, generation: stream.camera.generation});
        }
      }
      for (const row of cameras) {
        if (old.get(row.robot_id)?.camera.generation !== row.generation) checkpointWorker.postMessage({type: 'crew_track', ...row});
      }
      syncCheckpointWaiting();
    }
    const focused = crewCameras.streams.get(focal);
    // A peer may have joined, changed body, or left while this eye is paused on a valid frame.
    if (focused && focused.camera === opticalStream) return;
    opticalStream = focused?.camera ?? emptyCamera;
  } else {
    opticalStream = emptyCamera;
  }
  const stream = crewCameras.streams.get(focal);
  wm = stream?.camera.latest ?? null;
  applied = stream?.applied ?? null;
  drawWmVisualizers(wm);
  const held = stream?.camera.lastSubmission;
  if (held) {
    restoreCameraImage(held.frame.rgb_base64, fpvImage.data);
    showOnboardImage(focal, held.atMs);
    fpvTransport = 'On-device BADAS';
  } else {
    fpvContext.clearRect(0, 0, FPV_SIZE, FPV_SIZE);
    fpvRobot = null;
    fpvTransport = null;
    fpvSentAt = -Infinity;
    nextPreviewAt = 0;
    text('fpv-robot', 'No camera');
  }
}

function drawLieDiagram(robot: RobotPacket | undefined) {
  const w = lieDiagramCanvas.width;
  const h = lieDiagramCanvas.height;
  lieDiagramCtx.clearRect(0, 0, w, h);
  const cx = w * 0.5;
  const cy = h * 0.72;

  // Background range rings
  lieDiagramCtx.strokeStyle = '#1b2c34';
  lieDiagramCtx.lineWidth = 1.25;
  for (const r of [36, 74, 114]) {
    lieDiagramCtx.beginPath();
    lieDiagramCtx.arc(cx, cy, r, Math.PI, Math.PI * 2);
    lieDiagramCtx.stroke();
  }
  lieDiagramCtx.strokeStyle = '#1e3038';
  lieDiagramCtx.beginPath();
  lieDiagramCtx.moveTo(14, cy);
  lieDiagramCtx.lineTo(w - 14, cy);
  lieDiagramCtx.moveTo(cx, 16);
  lieDiagramCtx.lineTo(cx, h - 12);
  lieDiagramCtx.stroke();

  if (!robot) return;

  // Body pose triad at g = (0, 0, 0) pointing straight up (-Y canvas = body +X forward)
  lieDiagramCtx.strokeStyle = '#7b97a0';
  lieDiagramCtx.lineWidth = 2;
  lieDiagramCtx.beginPath();
  lieDiagramCtx.moveTo(cx, cy);
  lieDiagramCtx.lineTo(cx, cy - 48);
  lieDiagramCtx.stroke();
  lieDiagramCtx.fillStyle = '#f0f4ee';
  lieDiagramCtx.beginPath();
  lieDiagramCtx.arc(cx, cy, 5, 0, Math.PI * 2);
  lieDiagramCtx.fill();

  // Compute local displacement to raw waypoint g_des & BADAS-warped g_ref in body frame
  const p = robot.pose_blender_m;
  const rawDes = robot.raw_subgoal_blender_m ?? robot.goal_pose_blender_m;
  const des = robot.desired_pose_blender_m ?? robot.goal_pose_blender_m;
  const cos = Math.cos(-p.yaw);
  const sin = Math.sin(-p.yaw);
  const scale = Math.min(w, h) * 0.22;
  const toBodyCanvas = (wx: number, wy: number): [number, number] => {
    const dxW = wx - p.x;
    const dyW = wy - p.y;
    const bx = cos * dxW - sin * dyW;
    const by = sin * dxW + cos * dyW;
    return [
      Math.max(18, Math.min(w - 18, cx - by * scale)),
      Math.max(30, Math.min(h - 22, cy - bx * scale)),
    ];
  };
  const [rx, ry] = toBodyCanvas(rawDes.x, rawDes.y);
  const [tx, ty] = toBodyCanvas(des.x, des.y);

  // Raw waypoint g_wp (dashed slate)
  lieDiagramCtx.strokeStyle = '#9aaeb4';
  lieDiagramCtx.lineWidth = 1.6;
  lieDiagramCtx.setLineDash([4, 4]);
  lieDiagramCtx.beginPath();
  lieDiagramCtx.moveTo(cx, cy);
  lieDiagramCtx.lineTo(rx, ry);
  lieDiagramCtx.stroke();
  lieDiagramCtx.setLineDash([]);
  lieDiagramCtx.fillStyle = '#9aaeb4';
  lieDiagramCtx.beginPath();
  lieDiagramCtx.arc(rx, ry, 4, 0, Math.PI * 2);
  lieDiagramCtx.fill();

  // BADAS-warped SE(3) target frame g_ref + geodesic pull curve
  lieDiagramCtx.strokeStyle = '#f2c37f';
  lieDiagramCtx.lineWidth = 2.4;
  lieDiagramCtx.beginPath();
  lieDiagramCtx.moveTo(cx, cy);
  lieDiagramCtx.quadraticCurveTo(cx, (cy + ty) * 0.52, tx, ty);
  lieDiagramCtx.stroke();

  lieDiagramCtx.fillStyle = '#f2c37f';
  lieDiagramCtx.beginPath();
  lieDiagramCtx.arc(tx, ty, 5.2, 0, Math.PI * 2);
  lieDiagramCtx.fill();

  // Body twist command vector (vx, vy) after WM fusion + Cayley step
  const vx = robot.velocity.linear_mps[0];
  const vy = robot.velocity.linear_mps[1];
  const wz = robot.velocity.angular_rps[2];
  const wx = cx - vy * 86;
  const wy = cy - vx * 86;
  lieDiagramCtx.strokeStyle = '#5df2be';
  lieDiagramCtx.lineWidth = 3.2;
  lieDiagramCtx.beginPath();
  lieDiagramCtx.moveTo(cx, cy);
  lieDiagramCtx.lineTo(wx, wy);
  lieDiagramCtx.stroke();
  lieDiagramCtx.fillStyle = '#5df2be';
  lieDiagramCtx.beginPath();
  lieDiagramCtx.arc(wx, wy, 4.5, 0, Math.PI * 2);
  lieDiagramCtx.fill();

  // Yaw twist indicator arc at top
  if (Math.abs(wz) > 0.03) {
    lieDiagramCtx.strokeStyle = '#60c8ff';
    lieDiagramCtx.lineWidth = 2.2;
    const sweep = Math.max(-1.3, Math.min(1.3, -wz * 0.8));
    lieDiagramCtx.beginPath();
    lieDiagramCtx.arc(cx, cy, 42, -Math.PI / 2, -Math.PI / 2 + sweep, sweep < 0);
    lieDiagramCtx.stroke();
  }

  // Labels (non-overlapping top banner + smart g_wp/g_ref separation)
  lieDiagramCtx.font = '600 11px monospace';
  lieDiagramCtx.fillStyle = '#a3b8bf';
  lieDiagramCtx.fillText('g(0)', cx + 8, cy + 5);
  const wpCloseToRef = Math.hypot(rx - tx, ry - ty) < 28;
  lieDiagramCtx.fillStyle = '#9aaeb4';
  lieDiagramCtx.fillText(
    'g_wp',
    Math.max(8, Math.min(w - 38, rx - (wpCloseToRef ? 34 : 14))),
    Math.max(32, ry + (wpCloseToRef ? 13 : -7)),
  );
  lieDiagramCtx.fillStyle = '#f2c37f';
  lieDiagramCtx.fillText('g_ref', Math.max(8, Math.min(w - 42, tx + 7)), Math.max(32, ty - 6));
  lieDiagramCtx.fillStyle = '#5df2be';
  lieDiagramCtx.fillText(`ξ ||log||=${robot.lie_control.log_error_norm.toFixed(2)}`, 10, 16);
  lieDiagramCtx.fillStyle = '#60c8ff';
  lieDiagramCtx.fillText(`ωz ${wz >= 0 ? '+' : ''}${wz.toFixed(2)}`, 10, h - 10);
}

function drawFrictionCone(robot: RobotPacket | undefined) {
  const w = frictionConeCanvas.width;
  const h = frictionConeCanvas.height;
  frictionConeCtx.clearRect(0, 0, w, h);
  const cx = w / 2;
  const cy = h * 0.48;
  const maxR = Math.min(w, h) * 0.37;

  // Crosshair & reference dry (µ=0.78) outer envelope ring
  frictionConeCtx.strokeStyle = '#1d2f37';
  frictionConeCtx.lineWidth = 1.25;
  frictionConeCtx.beginPath();
  frictionConeCtx.arc(cx, cy, maxR, 0, Math.PI * 2);
  frictionConeCtx.moveTo(cx - maxR - 10, cy);
  frictionConeCtx.lineTo(cx + maxR + 10, cy);
  frictionConeCtx.moveTo(cx, cy - maxR - 10);
  frictionConeCtx.lineTo(cx, cy + maxR + 10);
  frictionConeCtx.stroke();

  frictionConeCtx.font = '10px monospace';
  frictionConeCtx.fillStyle = '#68828c';
  frictionConeCtx.fillText('Dry µ=0.78', 8, 16);

  if (!robot) return;

  const mu = robot.mechanics.contact.mu_floor;
  const coneR = Math.max(12, maxR * (mu / 0.78));
  const slip = robot.mechanics.contact.slip_ratio;
  const util = robot.mechanics.contact.friction_utilization;
  const bumperN = robot.mechanics.contact.bumper_force_n;

  // Active Coulomb boundary circle scaled by active floor µ
  frictionConeCtx.fillStyle = slip > 0.02 ? 'rgba(255, 105, 93, 0.16)' : 'rgba(93, 242, 190, 0.09)';
  frictionConeCtx.beginPath();
  frictionConeCtx.arc(cx, cy, coneR, 0, Math.PI * 2);
  frictionConeCtx.fill();
  frictionConeCtx.strokeStyle = slip > 0.02 ? '#ff695d' : util > 0.78 ? '#f2c37f' : '#5df2be';
  frictionConeCtx.lineWidth = 2.2;
  frictionConeCtx.beginPath();
  frictionConeCtx.arc(cx, cy, coneR, 0, Math.PI * 2);
  frictionConeCtx.stroke();

  // Realized tangential traction vector F_t = (fx, fy) inside cone
  const lim = Math.max(1, robot.mechanics.contact.friction_cone_limit_n);
  const fxN = (robot.mechanics.contact.traction_fx_n ?? robot.mechanics.contact.traction_force_n) / lim;
  const fyN = (robot.mechanics.contact.traction_fy_n ?? 0) / lim;
  const mag = Math.hypot(fxN, fyN);
  const clampScale = mag > 1 ? 1 / mag : 1;
  const px = cx - fyN * clampScale * coneR;
  const py = cy - fxN * clampScale * coneR;

  frictionConeCtx.strokeStyle = slip > 0.02 ? '#ff695d' : '#f2c37f';
  frictionConeCtx.lineWidth = 3;
  frictionConeCtx.beginPath();
  frictionConeCtx.moveTo(cx, cy);
  frictionConeCtx.lineTo(px, py);
  frictionConeCtx.stroke();

  frictionConeCtx.fillStyle = slip > 0.02 ? '#ff695d' : '#eef1e9';
  frictionConeCtx.beginPath();
  frictionConeCtx.arc(px, py, 4.6, 0, Math.PI * 2);
  frictionConeCtx.fill();

  frictionConeCtx.font = '600 11px monospace';
  frictionConeCtx.fillStyle = bumperN > 6 ? '#ff695d' : slip > 0.02 ? '#f2c37f' : '#b6c6cb';
  frictionConeCtx.textAlign = 'center';
  frictionConeCtx.fillText(
    bumperN > 6
      ? `CONTACT ${bumperN.toFixed(0)} N`
      : slip > 0.02
        ? `TRACTION LOSS ${(slip * 100).toFixed(0)}% (µ=${mu.toFixed(2)})`
        : `µ=${mu.toFixed(2)} · Util ${(util * 100).toFixed(0)}%`,
    cx,
    h - 10,
  );
  frictionConeCtx.textAlign = 'left';
}

function drawWmVisualizers(pred: WmPrediction | null) {
  const w = wmPatchCanvas.width;
  const h = wmPatchCanvas.height;
  wmPatchCtx.clearRect(0, 0, w, h);
  if (pred && pred === opticalStream.latest) {
    // The pool tap has channel coordinates, not image coordinates.
    const groups = pred.latent_summary;
    const peak = Math.max(...groups, 1e-8);
    const barWidth = w / groups.length;
    wmPatchCtx.fillStyle = '#5df2be';
    groups.forEach((v, i) => {
      const height = v * (h - 4) / peak;
      wmPatchCtx.fillRect(i * barWidth + 1, h - height, barWidth - 2, height);
    });
  }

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

  const arcs = pred?.candidate_trajectories ?? [];
  let scaleM = (th - 34) / 2.35;
  if (pred && pred === opticalStream.latest) {
    // BADAS trajectories cover 6.4 s of road travel. Fit the real meter coordinates to the panel.
    for (const arc of arcs) for (const [forward, left] of arc.points) {
      if (forward > 0) scaleM = Math.min(scaleM, (th - 22) / forward);
      if (forward < 0) scaleM = Math.min(scaleM, 14 / -forward);
      if (left !== 0) scaleM = Math.min(scaleM, (tw / 2 - 6) / Math.abs(left));
    }
  }
  // Draw the chosen mode last so overlapping lower-probability paths do not obscure it.
  for (const arc of [...arcs].sort((a, b) => Number(a.chosen) - Number(b.chosen))) {
    wmTrajCtx.beginPath();
    wmTrajCtx.moveTo(tw / 2, th - 14);
    for (const [fx, ly] of arc.points) {
      wmTrajCtx.lineTo(tw / 2 - ly * scaleM, th - 14 - fx * scaleM);
    }
    const lawful = (arc as { ka266_lawful?: boolean }).ka266_lawful !== false;
    wmTrajCtx.strokeStyle = arc.chosen ? '#5df2be' : !lawful ? '#993d35' : arc.risk > 0.48 ? '#ff5e52' : '#f2c37f';
    wmTrajCtx.lineWidth = arc.chosen ? 3.2 : 1.6;
    wmTrajCtx.stroke();
  }
  if (arcs.length) {
    wmTrajCtx.fillStyle = '#b6c6cb';
    wmTrajCtx.font = '11px monospace';
    wmTrajCtx.fillText(`${((th - 22) / scaleM).toFixed(1)} m horizon`, 6, 15);
  }

  const modeBarsEl = document.getElementById('wm-mode-bars');
  if (modeBarsEl) {
    if (!arcs.length) {
      modeBarsEl.replaceChildren();
    } else {
      const probs = pred && pred === opticalStream.latest && opticalStream.latest.mode_probabilities?.length === arcs.length
        ? opticalStream.latest.mode_probabilities
        : null;
      modeBarsEl.replaceChildren(...arcs.map((arc, idx) => {
          const p = probs ? probs[idx]! : arc.prob;
          const pctStr = typeof p === 'number' ? `${(p * 100).toFixed(0)}%` : `r${(arc.risk * 100).toFixed(0)}%`;
          const steerDeg = ((arc.steer_rad * 180) / Math.PI).toFixed(0);
          const lawful = (arc as { ka266_lawful?: boolean }).ka266_lawful !== false;
          const mode = document.createElement('div');
          mode.className = 'wm-mode-pill';
          mode.dataset.chosen = String(arc.chosen);
          mode.dataset.lawful = String(lawful);
          mode.append(label(`M${idx + 1} (${Number(steerDeg) >= 0 ? '+' : ''}${steerDeg}°)`), label(pctStr));
          return mode;
        }));
    }
  }

  const sw = wmSparkCanvas.width;
  const sh = wmSparkCanvas.height;
  wmSparkCtx.clearRect(0, 0, sw, sh);
  const hist = pred?.latent_history ?? [];
  if (hist.length > 1) {
    const peak = Math.max(1, ...hist);
    wmSparkCtx.beginPath();
    for (let i = 0; i < hist.length; i++) {
      const x = (i / Math.max(1, hist.length - 1)) * (sw - 8) + 4;
      const y = sh - 4 - (hist[i]! / peak) * (sh - 8);
      if (i === 0) wmSparkCtx.moveTo(x, y);
      else wmSparkCtx.lineTo(x, y);
    }
    wmSparkCtx.strokeStyle = '#5df2be';
    wmSparkCtx.lineWidth = 1.6;
    wmSparkCtx.stroke();
  }
}

function showOnboardImage(robotId: string, capturedAtMs: number) {
  const robot = state.robots.find(r => r.id === robotId);
  fpvContext.putImageData(fpvImage, 0, 0);
  fpvRobot = robotId;
  fpvSentAt = capturedAtMs;
  text('fpv-robot', robot ? `${robot.label} (${robot.short}) Eye` : `${robotId} eye`);
}

interface EvaluationLabels {
  x_m: number; y_m: number; yaw_rad: number;
  shield_active: boolean; clearance_m: number; bumper_force_n: number; applied_frame_seq: number;
  body_models?: ReturnType<typeof bodyModels>;
}
interface EyeSource {
  generation: number; scene: string; renderer: string; physics: string | null; camera_mode: string; camera_model: string | null;
  patrol_world?: ReturnType<typeof patrolRecord>;
  speed_source?: 'odometry';
  speed_estimator?: 'wheel' | 'stance-foot';
  speed_noise_std_mps?: number;
  speed_noise_seed?: number;
  speed_bias?: number;
}
type BodyExposure = CameraExposure & {
  generation: number; speedMps: number; labels: EvaluationLabels; calibration?: ReturnType<typeof measureEyeCalibration>;
  source?: EyeSource;
};

type RecordedEye = EvaluationLabels & {
  robot_id: string; generation: number; exposure_tick: number; capture_time_s: number; sensor_speed_mps: number;
  width: number; height: number; rgb_base64: string; calibration?: ReturnType<typeof measureEyeCalibration>;
  source?: EyeSource; world_safety?: EyeSafetyLabel & {fixture_geometry: 'cad-twins' | 'fixture-boxes'};
};
let safetyHistory: EyeSafetyHistory<RecordedEye> | undefined;
const previousStaffPositions = new Map<string, [number, number, number]>();

function exposureRecorder() {
  type Recorder = ((sample: RecordedEye) => void) & {
    calibrated?: boolean;
    /** Record both body models' clearance and time to contact with each exposure (`posed_clearance.ts`). */
    bodyModels?: boolean;
    worldSafetyRobot?: string;
    onWorldTick?: (id: string, generation: number, tick: number, build: number,
      sample: NonNullable<ReturnType<typeof eyeWorldSample>>) => void;
    /** Every accepted mechanics tick (planar or world), for a closed-loop evaluation's per-tick contact record. */
    onTick?: (packet: FleetPacket, dt: number) => void;
    /** Optional first-clip diagnostics. Observe the original draw and copy, never render a second view. */
    beforeEye?: (tick: number, overview: THREE.Camera, renderer: unknown) => void;
    afterEye?: (tick: number, scene: THREE.Scene, eye: THREE.Camera, pixels: Uint8Array, bottomUp: boolean) => void;
  };
  return (window as Window & {__KITCHEN_RGB_EXPOSURE__?: Recorder}).__KITCHEN_RGB_EXPOSURE__;
}

function sampleRecordedWorld(packet: FleetPacket, dt: number) {
  // Read each mechanical tick, including those between camera frames. A camera
  // replacement gets a new odometer even if the robot's ID is reused.
  const world = controller?.worldPhysics;
  if (speedInput.source === 'odometry') {
    for (const robot of packet.robots) {
      const camera = crewCameras.streams.get(robot.id)?.camera;
      if (!camera) continue;
      const meter = odometers.get(camera) ?? new SpeedOdometry();
      meter.update(robot, world instanceof WorldFleet ? world : undefined, packet.sim_time_s);
      odometers.set(camera, meter);
    }
  }
  const recorder = exposureRecorder(), id = recorder?.worldSafetyRobot ?? (recorder?.onWorldTick && focal);
  recorder?.onTick?.(packet, dt);
  if (!recorder || !id) return;
  if (!(world instanceof WorldFleet) || !world.has(id) || Math.abs(dt - OPTICAL_STEP_S) > 1e-9) {
    safetyHistory?.reset();
    previousStaffPositions.clear();
    return;
  }
  if (safetyHistory?.robot !== id) {
    safetyHistory = new EyeSafetyHistory(id);
    previousStaffPositions.clear();
  }
  const sample = eyeWorldSample(packet, world, id, controller!.map, meal?.acceptedStaff ?? [],
    previousStaffPositions, controller!.fixtureStepS, at => committedSolids(id, at));
  if (!sample) { safetyHistory.reset(); return; }
  const camera = crewCameras.streams.get(id)?.camera;
  if (camera?.robot !== id) { safetyHistory.reset(); return; }
  // The counterfactual recorder scores every mechanical tick, even between exposures. The policy has
  // already run and receives neither this observation nor the future contact labels.
  recorder.onWorldTick?.(id, camera.generation, packet.tick, world.builds, sample);
  if (!recorder.worldSafetyRobot) return;
  safetyHistory.observe(packet.tick, packet.sim_time_s, camera.generation, world.builds, sample,
    (frame, label) => recorder({...frame, world_safety: {...label, fixture_geometry: world.twinned ? 'cad-twins' : 'fixture-boxes'}}));
}

/** A robot's link solids, and those of anything it carries, as the scene committed them (moved to `at` if given). */
function committedSolids(id: string, at?: {x: number; y: number; yaw: number}) {
  if (!sceneContacts) return [];
  return committedBody(sceneContacts.world, id, Object.keys(sceneContacts.last?.agents.get(id)?.carried ?? {}), at);
}

/** The exposed robot's clearance and time to contact as its catalog disc and as its posed solids (with anything it
 * carries), against the same fixture boxes, robot discs and staff discs. */
function exposureBodyModels(body: RobotPacket) {
  const spec = ARCHETYPE_CATALOG[body.archetype_id]!, packet = state as FleetPacket;
  const solids = committedSolids(body.id);
  const boxes = floorBoxes(packet.obstacles_active ?? [], controller!.map, spec.height_m, packet.moving_fixtures !== undefined);
  const people = (meal?.acceptedStaff ?? []).map(f => ({id: f.staff_id, x: f.root.x, y: f.root.y, r: STAFF_DISC_M, vx: 0, vy: 0}));
  const moving = packet.moving_fixtures ? {fixtures: packet.moving_fixtures, heightM: spec.height_m, dt: OPTICAL_STEP_S} : undefined;
  return bodyModels(body, state.robots, boxes, people, solids, moving);
}

function publishOnboard(pixels: Uint8Array, bottomUp: boolean, robotId: string, exposure: BodyExposure, stream: CrewCamera) {
  if (!checkpointWorker || !workerMode) return;
  const visible = robotId === focal;
  for (let y = 0; y < FPV_SIZE; y++) {
    const srcRow = bottomUp ? FPV_SIZE - 1 - y : y;
    for (let x = 0; x < FPV_SIZE; x++) {
      const i = (y * FPV_SIZE + x) * 4;
      const src = (srcRow * FPV_SIZE + x) * 4;
      for (let channel = 0; channel < 3; channel++) {
        const val = pixels[src + channel]!;
        if (visible) fpvImage.data[i + channel] = val;
        rgb[(i / 4) * 3 + channel] = val;
      }
      if (visible) fpvImage.data[i + 3] = 255;
    }
  }
  const optical = stream.camera;
  // Evaluation labels travel to the optional recorder only. The model receives RGB and speed.
  const recorder = exposureRecorder();
  const encoded = encodeCameraRgb(rgb);
  const worker = checkpointWorker;
  optical.frame(encoded, exposure, frame => worker.postMessage({...frame, type: 'crew_fpv'}));
  if (optical.waiting) checkpointWatchdog.waiting(performance.now());
  stream.nextSampleS += FRAME_PERIOD_S;
  if (recorder) {
    const frame = {robot_id: robotId, generation: exposure.generation, exposure_tick: exposure.tick,
      capture_time_s: exposure.timeS, sensor_speed_mps: exposure.speedMps, width: FPV_SIZE, height: FPV_SIZE,
      rgb_base64: encoded, source: exposure.source, ...(exposure.calibration && {calibration: exposure.calibration}), ...exposure.labels};
    if (recorder.worldSafetyRobot === robotId && controller?.worldPhysics instanceof WorldFleet && controller.worldPhysics.has(robotId)) {
      safetyHistory?.expose(frame);
    } else recorder(frame);
  }
  if (visible) {
    fpvFrames++;
    showOnboardImage(robotId, optical.lastSubmission!.atMs);
    fpvTransport = 'On-device BADAS';
    drawWmVisualizers(wm);
  }
}

async function captureOnboard(robotId: string, stream: CrewCamera) {
  if (!controller || !cadFleet?.readEyeCamera(robotId, onboard.position, onboard.quaternion)) return;
  const activeView = view;
  const generation = stream.camera.generation;
  // Bind the pixels to the accepted pose before the asynchronous GPU copy or a roster change.
  const body = state.robots.find(r => r.id === robotId);
  if (!body) return;
  const pose = body.pose_blender_m;
  const recorder = exposureRecorder();
  const odometry = speedInput.source === 'odometry';
  const estimator = encoderKind(body.archetype_id, controller.worldPhysics instanceof WorldFleet);
  const seed = controller.patrolWorld?.seed ?? 0;
  const measured = odometers.get(stream.camera)?.speed ?? 0;
  if (odometry && (estimator === 'unsupported' || !Number.isFinite(measured))) {
    fatal(new Error('Odometry ' + (estimator === 'unsupported' ? 'unsupported for ' : 'lost foot support for ') + robotId));
    return;
  }
  // Off (no noise, no bias), the reading is exactly the source's speed.
  const speedMps = noisySpeed(odometry ? measured : body.velocity.speed_mps, speedInput.sigma, seed, controller.tick, robotId,
    speedInput.bias);
  const readout = speedInput.sigma > 0 || speedInput.bias !== 0;
  let clearance = body.wm_fusion.min_clearance_m;
  if (recorder && !controller.serviceMode) {
    clearance = body.joints.physics === 'frankensim-world' && 'obstacles_active' in state
      ? patrolWorldClearance(state, body, controller.map)
      : controller.patrolCameraClearance(robotId) ?? clearance;
  }
  const exposure: BodyExposure = {tick: controller.tick, timeS: controller.sim_time_s, generation, speedMps,
    source: recorder ? {generation, scene: kitchen.manifest.scene_id, renderer: activeView.label, physics: physicsBackend(),
      ...(odometry && estimator !== 'unsupported' && {speed_source: 'odometry', speed_estimator: estimator,
        speed_noise_std_mps: speedInput.sigma, speed_noise_seed: seed}),
      ...(readout && {speed_noise_std_mps: speedInput.sigma, speed_noise_seed: seed}),
      ...(speedInput.bias !== 0 && {speed_bias: speedInput.bias}),
      camera_mode: workerMode ?? 'disconnected',
      camera_model: stream.camera.latest?.model_source ?? null,
      ...(!controller.serviceMode && {patrol_world: patrolRecord(controller.patrolWorld, controller.hazards)})} : undefined,
    calibration: recorder?.calibrated ? measureEyeCalibration(onboard, pose, FPV_SIZE, FPV_SIZE,
      body.joints.physics === 'frankensim-world' ? body.joints.world_root : undefined) : undefined,
    labels: {x_m: pose.x, y_m: pose.y, yaw_rad: pose.yaw, shield_active: body.wm_fusion.shield_active,
      clearance_m: clearance,
      bumper_force_n: body.mechanics.contact.bumper_force_n,
      applied_frame_seq: body.wm_fusion.used_wm ? body.wm_fusion.frame_seq : 0,
      ...(recorder?.bodyModels && {body_models: exposureBodyModels(body)})}};
  recorder?.beforeEye?.(exposure.tick, camera, activeView.renderer);
  const {readback} = await activeView.renderFpv(onboard, exposure.tick, stream.camera);
  const pending = (readback as Promise<Uint8Array | null>)
    .then((pixels) => {
      if (pixels && !shuttingDown && view === activeView && crewCameras.streams.get(robotId) === stream &&
          stream.camera.ownsReadback(generation, exposure)) {
        recorder?.afterEye?.(exposure.tick, kitchen.scene, onboard, pixels, activeView.fpvBottomUp);
        publishOnboard(pixels, activeView.fpvBottomUp, robotId, exposure, stream);
      }
    })
    .catch((error: Error) => {
      if (!shuttingDown && view === activeView && !webglContextLost) fpvReadError = error;
    })
    .finally(() => {
      if (fpvReadPending === pending) fpvReadPending = null;
    });
  fpvReadPending = pending;
}

const previewSensor = {};

async function captureFocalPreview() {
  if (!controller || !view || !cadFleet?.readEyeCamera(focal, onboard.position, onboard.quaternion)) return;
  const activeView = view;
  const robotId = focal;
  try {
    const {readback} = await activeView.renderFpv(onboard, undefined, previewSensor);
    const pending = (readback as Promise<Uint8Array | null>)
      .then((pixels) => {
        if (!pixels || shuttingDown || view !== activeView || robotId !== focal || workerMode) return;
        for (let y = 0; y < FPV_SIZE; y++) {
          const srcRow = activeView.fpvBottomUp ? FPV_SIZE - 1 - y : y;
          for (let x = 0; x < FPV_SIZE; x++) {
            const i = (y * FPV_SIZE + x) * 4;
            const src = (srcRow * FPV_SIZE + x) * 4;
            fpvImage.data[i] = pixels[src]!;
            fpvImage.data[i + 1] = pixels[src + 1]!;
            fpvImage.data[i + 2] = pixels[src + 2]!;
            fpvImage.data[i + 3] = 255;
          }
        }
        fpvFrames++;
        showOnboardImage(robotId, performance.now());
        fpvTransport = 'Live robot camera';
      })
      .catch(() => {
        // Mobile preview readback is best-effort; never interrupt the main 3D view.
        fpvPreviewFailed = true;
      })
      .finally(() => {
        if (fpvReadPending === pending) fpvReadPending = null;
      });
    fpvReadPending = pending;
  } catch {
    fpvPreviewFailed = true;
  }
}

async function captureCrew(captureS: number) {
  const posed = state;
  const due = [...crewCameras.streams].filter(([id, stream]) =>
    stream.nextSampleS <= captureS + 1e-7 && cadFleet?.visuals.has(id));
  if (!due.length || !checkpointWorker || !workerMode) return;
  const reads: Promise<void>[] = [];
  for (const [id, stream] of due) {
    if (state !== posed || !checkpointWorker || !workerMode) break;
    await captureOnboard(id, stream);
    // Each eye has its own destination, so uninstrumented live streaming can overlap
    // CPU mapping with the next draw. Lockstep evaluation and exposure recorders
    // share the module-level `onboard` camera and `fpvReadPending` across all routes
    // (`webgl2`, `webgpu`, and `webgl`), so serialize readbacks whenever active.
    if (evaluateLockstep || exposureRecorder()) await fpvReadPending;
    else if (fpvReadPending) reads.push(fpvReadPending);
  }
  await Promise.all(reads);
}

function peakStepSlip(contact?: {step_peak_slip_ratio?: number; slip_ratio: number}) {
  return contact?.step_peak_slip_ratio ?? contact?.slip_ratio ?? 0;
}

function updateHud(now: number) {
  const live = Boolean(controller && view && !failure);
  const robot = state.robots.find((entry) => entry.id === focal);
  const wmFresh = now - fpvSentAt < 1600 && fpvRobot === focal;
  const cameraHold = serviceCameraHold();
  $('connection').dataset.live = String(live && !cameraHold && !webglContextLost);
  const awaitingModel = Boolean(workerMode && opticalStream.waiting);
  text('connection-text', failure ? 'Simulation stopped' : webglContextLost ? 'Restoring graphics' : !live ? 'Awaiting simulation' : cameraHold === 'connection' ? modelError ? 'Shift held · BADAS unavailable' : workerStatus :
    cameraHold === 'inference' ? 'Shift held · awaiting prediction' :
    simPaused ? 'Paused' : 'Live · SE(3)');
  if (view && fps > 0 && !failure) {
    text('renderer-badge', rendererBadge(view.label, fps, simRate));
  }
  const heldImage = simPaused ? displayedExposure() : undefined;
  $('fpv-status').dataset.live = String(wmFresh && !simPaused);
  text('fpv-status-text', heldImage ? `Paused · frame ${heldImage.frame_seq}` +
    (heldImage.exposure_tick === undefined ? '' : ` · tick ${heldImage.exposure_tick}`) :
    awaitingModel ? `Streaming · frame ${opticalStream.sent} · inferring` :
    wmFresh ? `RGB · ${fpvTransport}` : fpvRobot ? 'Stream paused' : 'Awaiting pose');
  text('fleet-count', `${state.robots.length} / 8`);

  syncFleetRoster();

  const wpSelect = $('waypoint') as HTMLSelectElement;
  const dispatchBtn = $('send-goal') as HTMLButtonElement;
  wpSelect.disabled = dispatchBtn.disabled = !live || !robot || !wpSelect.options.length;
  $('return-service').hidden = !live || !robot || !meal?.isManuallyDispatched(robot.id);
  ($('swap-archetype') as HTMLButtonElement).disabled = !live || !robot;
  ($('add-robot') as HTMLButtonElement).disabled = !live || controller?.serviceMode === 'human' || state.robots.length >= 8;
  ($('track') as HTMLButtonElement).disabled = !robot;
  ($('inspect') as HTMLButtonElement).disabled = !robot;
  ($('eye-pov') as HTMLButtonElement).disabled = !robot;
  for (const button of hazardButtons) {
    button.disabled = !live;
    const hazardKey = button.dataset.hazard as HazardKey;
    press(button, Boolean(state.hazards?.[hazardKey]));
  }

  text('focal-name', robot ? robot.label : 'Focal robot');
  text(
    'focal-arch-meta',
    robot ? `${robot.archetype_id} · ${robot.dof} DoF · ${robot.mass_kg.toFixed(0)} kg model` : '—',
  );
  const destination = robot?.goal_waypoint ?? (robot?.goal_pos_m ? 'custom target' : null);
  text('mission', destination ? `${meal?.running ? 'Kitchen task' : 'Patrol'} · ${pretty(destination)} · ${robot?.motion_class ?? ''}` : 'Awaiting poses');
  text('speed', fmt(robot?.velocity?.speed_mps, 2, ' m/s'));
  const bumperN = robot?.mechanics?.contact?.bumper_force_n ?? 0;
  const slipNow = peakStepSlip(robot?.mechanics?.contact);
  const shieldEl = $('risk');
  if (!robot) {
    shieldEl.textContent = '—';
    shieldEl.style.color = '';
  } else if (bumperN > 6) {
    shieldEl.textContent = `HIT ${bumperN.toFixed(0)}N`;
    shieldEl.style.color = '#ff695d';
  } else if (slipNow > 0.03) {
    shieldEl.textContent = `LOSS ${(slipNow * 100).toFixed(0)}%`;
    shieldEl.style.color = '#f2c37f';
  } else if (robot?.wm_fusion?.shield_active) {
    shieldEl.textContent = `GUARD ${((robot.wm_fusion.shield_speed_cap ?? robot.wm_fusion.speed_scale) * 100).toFixed(0)}%`;
    shieldEl.style.color = '#f2c37f';
  } else {
    shieldEl.textContent = 'CLEAR';
    shieldEl.style.color = '#5df2be';
  }
  text('clearance', fmt(robot?.wm_fusion?.min_clearance_m, 2, ' m'));
  text('pose-error', fmt(robot?.lie_control?.log_error_norm, 2));
  if (controller) updateWorldView(controller, robot?.id ?? null);

  text('vision-feed-description', !robot ? 'Awaiting a robot camera.'
    : workerMode ? `BADAS reads ${crewCameras.streams.size} independent robot cameras on this device. This view shows the selected robot’s 16-frame clip.`
    : badasDeferred ? 'Live 256 × 256 camera on the selected robot. Load BADAS below for on-device trajectory inference.'
    : evaluateLockstep ? 'Camera capture starts when the trained checkpoint is ready.'
    : 'Live camera preview. The robot follows its nominal route until a fresh prediction arrives.');
  text('control-source-title', observeCamera ? '3. Camera observation · nominal SE(3)' :
    controlCamera ? '3. Negative control · full speed, risk ignored' : '3. BADAS → SE(3) control');
  text('model-title', workerMode ? `2. ${workerStatus}`
    : badasDeferred ? '2. BADAS 3.0 · optional'
    : '2. BADAS 3.0');
  text('checkpoint-status', workerStatus);
  $('checkpoint-status').hidden = !!workerMode;
  const retryBtn = $('checkpoint-retry') as HTMLButtonElement;
  retryBtn.hidden = Boolean(workerMode) || (!modelError && !badasDeferred);
  text('checkpoint-retry', badasDeferred ? `Load BADAS 3.0 (${checkpointSize})` : 'Retry model loading');
  $('checkpoint-continue').hidden = badasDeferred || evaluateLockstep;
  text('checkpoint-continue', workerMode ? 'Pause BADAS' : modelError ? 'Continue without BADAS' : 'Cancel download');
  text('wm-ring-fill', `Clip ${opticalStream.windowFill}/${CLIP_FRAMES}`);
  const arcs = wm?.candidate_trajectories ?? [];
  text('wm-trajectory-label', wm ? `${arcs.length} trajectory modes` : 'Awaiting trajectory');
  const model = opticalStream.latest;
  const mode = model?.candidate_trajectories.findIndex(arc => arc.chosen) ?? -1;
  const choice = model?.mode_probabilities[mode];
  const interval = controller && model ? badasControlAt(model, controller.sim_time_s - OPTICAL_STEP_S) : undefined;
  $('wm-mode-detail').hidden = choice === undefined;
  if (choice !== undefined && model) {
    const controls = interval ? ` · a ${interval.accel_mps2.toFixed(2)} m/s² · κ ${interval.curvature_inv_m.toFixed(3)} m⁻¹` : '';
    const source = model.speed_source !== 'sensor' ? 'Video-estimated' :
      speedInput.source === 'odometry' ? 'Odometry' : 'Ground-truth';
    text('wm-mode-detail', `Mode ${mode + 1} · ${(choice * 100).toFixed(1)}% · ${source} speed ${model.speed_mps.toFixed(2)} m/s${controls}`);
  }
  text('wm-risk-pct', wm ? `${(wm.collision_risk * 100).toFixed(0)}%` : '—');
  const steer = wm?.control_plan ? interval?.steering_rad : wm?.steering_rad;
  text('wm-steer-bias', steer === undefined ? '—' : `${steer >= 0 ? '+' : ''}${(steer * 180 / Math.PI).toFixed(2)}°`);
  text('wm-latent-norm', wm ? `${wm.latent_norm.toFixed(2)} / ${wm.latent_delta.toFixed(2)}` : '—');
  const fusion = robot?.wm_fusion;
  const targetShift = fusion?.used_wm ? fusion.evasion_offset_m * 1000 : null;
  const held = fusion?.station_frame_held === true;
  const rawYaw = robot?.raw_subgoal_blender_m?.yaw, desiredYaw = robot?.desired_pose_blender_m.yaw;
  const yawDelta = rawYaw === undefined || desiredYaw === undefined ? undefined :
    Math.atan2(Math.sin(desiredYaw - rawYaw), Math.cos(desiredYaw - rawYaw)) * 180 / Math.PI;
  const displacement = targetShift === null ? 'Baseline' :
    `Δy ${targetShift >= 0 ? '+' : ''}${targetShift.toFixed(1)} mm`;
  const reference = !robot ? '—' : held ? 'Station pose held' : displacement;
  text('pipe-steer-tag', targetShift === null ? 'Δy · v* → SE(3)' : reference);
  const speedLimit = fusion?.selected_forward_limit_mps ?? fusion?.startup_creep_limit_mps;
  const speedDetail = speedLimit === undefined ? `v ×${(fusion?.speed_scale ?? 1).toFixed(2)}` :
    `limit ${speedLimit.toFixed(2)} m/s` + (fusion?.walk_speed_weight === undefined ? '' :
      ` · ${(100 * fusion.walk_speed_weight).toFixed(0)}% slowdown weight`);
  text('target-shift', targetShift === null || !fusion ? reference : `${reference} · ${speedDetail}`);

  // Update Vision spec box + Dedicated Causal Transform Bridge Card + 4-Corner Split-Mu loads
  text('vision-window-tag', `Clip ${opticalStream.windowFill}/${CLIP_FRAMES}`);
  text('vision-fps-tag', wm ? `${wm.latency_ms.toFixed(1)} ms · #${wm.frame_seq}` : '—');
  text('bridge-source-badge', !robot ? '—' : fusion?.used_wm ? 'BADAS checkpoint' : 'Nominal SE(3)');
  const proposal = fusion?.proposal;
  text('bridge-wm-val', fusion && proposal ? `#${fusion.frame_seq} · Δheading ${proposal.steering_rad >= 0 ? '+' : ''}${(proposal.steering_rad * 180 / Math.PI).toFixed(2)}° · target ${proposal.speed_mps.toFixed(2)} m/s` : 'No WM input');
  text('bridge-shift-val', targetShift === null || yawDelta === undefined ? reference :
    `${reference} · Δψ ${yawDelta >= 0 ? '+' : ''}${yawDelta.toFixed(2)}°`);
  text('bridge-xi-val', robot ? `||log||=${robot.lie_control.log_error_norm.toFixed(2)} · P=${robot.lie_control.power_w.toFixed(0)}W` : '—');
  const bridgeShiftEl = document.getElementById('bridge-step-warp');
  if (bridgeShiftEl) bridgeShiftEl.dataset.active = String(Boolean(fusion?.used_wm &&
    (Math.abs(targetShift ?? 0) > 1 || Math.abs(yawDelta ?? 0) > 0.01)));

  const showSoles = robot && hasCadSoles(robot.archetype_id);
  $('corner-loads').hidden = !robot || Boolean(showSoles);
  $('sole-contacts').hidden = !showSoles;
  const reported = robot && cadFleet?.visuals.get(robot.id)?.selfContacts;
  const self = reported?.length ? reported.reduce((nearest, c) =>
    (c.committed_gap_m ?? Infinity) < (nearest.committed_gap_m ?? Infinity) ? c : nearest) : undefined;
  $('self-contact').hidden = !self;
  if (self) {
    text('self-contact-pair', `${self.a.link} [${self.a.shape}] ↔ ${self.b.link} [${self.b.shape}]`);
    text('self-contact-committed', formatContactGap(self.committed_gap_m));
    text('self-contact-trial', formatContactGap(self.gap_m));
  }
  if (robot && showSoles) {
    const soles = cadFleet?.visuals.get(robot.id)?.soles?.reading;
    for (const side of ['left', 'right'] as const) {
      const foot = soles?.[side];
      const status = !foot ? '' : foot.floorGapM < -SOLE_FLOOR_MARGIN_M ? 'below' : foot.nearFloor ? 'floor' : 'air';
      text('sole-' + side + '-gap', foot ? `${status} ${(1000 * foot.floorGapM).toFixed(1)} mm` : '—');
      text('sole-' + side + '-travel', !foot || foot.stanceTravelM === null ? '—' :
        `${foot.nearFloor ? '' : 'last '}${foot.partialStance ? '≥' : ''}${(1000 * foot.stanceTravelM).toFixed(1)} mm`);
    }
  } else if (robot) {
    const c = robot.mechanics.contact;
    const flLoad = c.fl_load_n ?? c.front_load_n * 0.5;
    const frLoad = c.fr_load_n ?? c.front_load_n * 0.5;
    const rlLoad = c.rl_load_n ?? c.rear_load_n * 0.5;
    const rrLoad = c.rr_load_n ?? c.rear_load_n * 0.5;
    const setCorner = (id: string, muVal: number | undefined, loadVal: number) => {
      const m = muVal ?? c.mu_floor;
      text(id, `µ${m.toFixed(2)} · ${loadVal.toFixed(0)}N`);
      const cell = document.getElementById(id)?.parentElement;
      if (cell) cell.style.borderColor = m < 0.3 ? '#aa4f44' : '#22333b';
    };
    setCorner('corner-fl', c.fl_mu, flLoad);
    setCorner('corner-fr', c.fr_mu, frLoad);
    setCorner('corner-rl', c.rl_mu, rlLoad);
    setCorner('corner-rr', c.rr_mu, rrLoad);
  }

  drawLieDiagram(robot);
  drawFrictionCone(robot);

  if (robot) {
    // Show angular displacement budget sqrt(CAYLEY_BOUND_SQUARED) = 0.20 rad so bar is legible!
    const omegaH = robot.lie_control.cayley_omega_h;
    const boundRad = Math.sqrt(CAYLEY_BOUND_SQUARED);
    const cayleyPct = Math.min(100, Math.max(4, (omegaH / boundRad) * 100));
    const cayleyEl = $('cayley-bar-fill');
    cayleyEl.style.width = `${cayleyPct.toFixed(1)}%`;
    cayleyEl.style.background = cayleyPct > 85 ? '#f2c37f' : '#5df2be';
    text('cayley-val', `${omegaH.toFixed(3)}/${boundRad.toFixed(2)} (${robot.lie_control.cayley_substeps}×)`);

    const muPct = Math.min(100, Math.max(4, robot.mechanics.contact.friction_utilization * 100));
    const muEl = $('friction-bar-fill');
    const bumperN = robot.mechanics.contact.bumper_force_n;
    muEl.style.width = `${muPct.toFixed(1)}%`;
    muEl.style.background = bumperN > 5 || slipNow > 0.02 ? '#ff695d' : muPct > 80 ? '#f2c37f' : '#5df2be';
    text(
      'friction-val',
      bumperN > 5
        ? `µ=${robot.mechanics.contact.mu_floor.toFixed(2)} · HIT ${bumperN.toFixed(0)}N`
        : `µ=${robot.mechanics.contact.mu_floor.toFixed(2)} · ${(slipNow * 100).toFixed(0)}% peak traction loss this step`,
    );

    const lin = robot.velocity.linear_mps;
    const wz = robot.velocity.angular_rps[2];
    text('lie-twist-readout', `vx=${lin[0].toFixed(2)} vy=${lin[1].toFixed(2)} ωz=${wz.toFixed(2)}`);

    const acts = robot.mechanics.actuators as Array<
      | { name: string; force_n: number; max_force_n: number; velocity_mps: number; power_w: number }
      | { name: string; torque_nm: number; max_torque_nm: number; omega_rps: number; power_w: number }
    >;
    const hasNativeForces = acts.some((a) => 'force_n' in a);
    text('actuator-heading', hasNativeForces ? 'Body drive wrench' : 'Modeled actuator torques');
    const actuatorKey = `${robot.id}:${acts.map((a) => a.name).join(',')}`;
    const host = $('actuator-bars');
    if (actuatorKey !== renderedActuators) {
      renderedActuators = actuatorKey;
      host.replaceChildren(...acts.map((a, idx) => {
        const row = document.createElement('div'), bar = document.createElement('div');
        const fill = document.createElement('div'), value = label('—', 'act-val');
        row.className = 'act-item';
        bar.className = 'act-bar';
        fill.className = 'act-fill';
        fill.id = `act-fill-${idx}`;
        value.id = `act-val-${idx}`;
        bar.append(fill);
        row.append(label(a.name, 'act-name'), bar, value);
        return row;
      }));
    }
    acts.forEach((a, idx) => {
      const valEl = document.getElementById(`act-val-${idx}`);
      const fillEl = document.getElementById(`act-fill-${idx}`);
      const isForce = 'force_n' in a;
      const eff = isForce ? a.force_n : a.torque_nm;
      const cap = isForce ? a.max_force_n : a.max_torque_nm;
      const unit = isForce ? ' N' : ' N·m';
      if (valEl) valEl.textContent = `${eff >= 0 ? '+' : ''}${eff.toFixed(1)}${unit}`;
      if (fillEl) {
        const frac = Math.max(-1, Math.min(1, eff / Math.max(1, cap * 0.45)));
        const pct = Math.abs(frac) * 50;
        fillEl.style.left = frac >= 0 ? '50%' : `${50 - pct}%`;
        fillEl.style.width = `${Math.max(2, pct)}%`;
        fillEl.style.background = frac >= 0 ? '#5df2be' : '#f2c37f';
      }
    });

    text('mech-power', fmt(robot.lie_control.power_w, 1, ' W'));
    text('lie-chart', robot.lie_control.chart);
  } else {
    for (const id of ['cayley-val', 'friction-val', 'lie-twist-readout', 'mech-power', 'lie-chart', 'actuator-heading']) text(id, '—');
    $('cayley-bar-fill').style.width = '0%';
    $('friction-bar-fill').style.width = '0%';
    if (renderedActuators) {
      $('actuator-bars').replaceChildren();
      renderedActuators = '';
    }
  }

  text('world-model', wm?.model_source ?? (workerMode ? 'Collecting frames' : badasDeferred ? 'Not loaded' : workerStatus));
  const engine = physicsBackend();
  text('physics-engine', engine === 'rust-wasm-delassus-frob-lie' ? 'Rust / WASM' :
    engine === 'ts-delassus-se3-fallback' ? 'TypeScript' : 'Browser');
  text('applied-frame', applied?.exposure_tick !== undefined
    ? `RGB tick ${applied.exposure_tick} → control ${applied.tick}`
    : applied ? `#${applied.frame_seq} → tick ${applied.tick}` : robot ? 'Baseline' : '—');
  $('applied-frame').title = applied ? [
    `Frame #${applied.frame_seq}`,
    ...(applied.capture_time_s !== undefined ? [`exposed at ${applied.capture_time_s.toFixed(3)} s`] : []),
    `prediction received on tick ${applied.received_tick}`, `applied on tick ${applied.tick}`,
  ].join(' · ') : '';
  text('latency', fmt(wm?.latency_ms, 1, ' ms'));
  text('tick', state.tick ?? '—');
  const routes = cadFleet?.routes();
  text(
    'route-label',
    routes?.plannedCount
      ? 'Camera · predicted paths · SE(3) twist · traction cone'
      : 'Click any robot in 3D to inspect closed-loop control',
  );
}

function showOverview() {
  setViewMode('overview');
  const {width_m, depth_m} = kitchen.manifest.room_shell;
  const center = new THREE.Vector3(width_m / 2, 0.25, -depth_m / 2 + 2.2);
  const offset = new THREE.Vector3(9.6, 18.8, 15.2);
  if ($('viewport').clientWidth < $('viewport').clientHeight) offset.multiplyScalar(1.22);
  const dest = center.clone().add(offset);
  if (reducedMotion.matches || !controls) {
    camera.position.copy(dest);
    controls?.target.copy(center);
    controls?.update();
  } else {
    glideTargetPos = dest;
    glideTargetLook = center;
  }
}

function showStation(dock: {work: [number,number,number]; yaw: number; fixture: string}, pass = false) {
  if (!hideHud) {
    restoreRobotPanel = true;
    setPanelHidden(true);
  }
  setViewMode(pass ? 'pass' : 'station');
  const [x,y,z] = dock.work;
  const forward = new THREE.Vector3(Math.cos(dock.yaw),0,-Math.sin(dock.yaw));
  const along = new THREE.Vector3(Math.sin(dock.yaw),0,Math.cos(dock.yaw));
  const portrait = $('viewport').clientWidth < $('viewport').clientHeight;
  const look = new THREE.Vector3(x,z,-y), dest = new THREE.Vector3();
  if (dock.fixture === 'veg-sink-prep-1') {
    // Look along the drainboard from the basin end so the cook's body leaves the nozzle and tray in view.
    look.addScaledVector(along,-.13).addScaledVector(forward,.085);
    look.y += .086;
    const zoom = portrait ? 1.28 : 1;
    dest.copy(look).addScaledVector(along,-1.24 * zoom).addScaledVector(forward,-.47 * zoom);
    dest.y += .72 * zoom;
  } else {
    look.addScaledVector(along,pass ? -0.36 : 0);
    look.y += .19;
    const distance = portrait ? 3.8 : 2.8;
    dest.copy(look).addScaledVector(forward,pass ? distance : -distance * 0.55).addScaledVector(along,pass ? 0.95 : 1.05);
    dest.y += pass ? 1.8 : 1.16;
    if (!pass && isPointBlockedByFixture(dest.x, -dest.z, dest.y)) dest.addScaledVector(along, -2.10);
  }
  if (reducedMotion.matches || !controls) {
    camera.position.copy(dest);
    controls?.target.copy(look);
    controls?.update();
  } else {
    glideTargetPos = dest;
    glideTargetLook = look;
  }
}

function showTopPlan() {
  setViewMode('top');
  const {width_m, depth_m} = kitchen.manifest.room_shell;
  const center = new THREE.Vector3(width_m / 2, 0, -depth_m / 2 + 1.8);
  const dest = new THREE.Vector3(width_m / 2, 26.5, -depth_m / 2 + 3.4);
  if (reducedMotion.matches || !controls) {
    camera.position.copy(dest);
    controls?.target.copy(center);
    controls?.update();
  } else {
    glideTargetPos = dest;
    glideTargetLook = center;
  }
}

/** Check if a world coordinate (Three Y-up -> Blender Z-up) is inside a wall or tall appliance AABB. */
function isPointBlockedByFixture(bx: number, by: number, bz: number): boolean {
  const obstacles = controller?.activeObstacles() ?? [];
  const margin = 0.4;
  if (bx < 0.35 || bx > kitchen.manifest.room_shell.width_m - 0.35 || by < 0.35 || by > kitchen.manifest.room_shell.depth_m - 0.35) {
    return true;
  }
  for (const obs of obstacles) {
    if (bz > obs.max_m[2] + 0.25 || bz < obs.min_m[2] - 0.25) continue;
    if (bx >= obs.min_m[0] - margin && bx <= obs.max_m[0] + margin && by >= obs.min_m[1] - margin && by <= obs.max_m[1] + margin) {
      return true;
    }
  }
  return false;
}

/** Inspect from the front quarter. Chase follows behind the shoulder. */
function findClearCameraAroundRobot(r: RobotPacket, targetH: number, dist: number, height: number): THREE.Vector3 {
  const p = r.pose_blender_m;
  const offsets = viewMode === 'inspect'
    ? [2.58, -2.58, Math.PI, 2.1, -2.1, 1.35, -1.35, 0.7, -0.7, 0]
    : [0.25, -0.25, 0.78, -0.78, 1.35, -1.35, 2.1, -2.1, Math.PI];
  for (const dYaw of offsets) {
    const yawBack = p.yaw + dYaw;
    const cx = p.x - Math.cos(yawBack) * dist;
    const cy = p.y - Math.sin(yawBack) * dist;
    const cz = targetH + height;
    // Check endpoint and two intermediate sightline points for clear line of sight
    const mx1 = 0.35 * p.x + 0.65 * cx;
    const my1 = 0.35 * p.y + 0.65 * cy;
    const mz1 = 0.35 * targetH + 0.65 * cz;
    const mx2 = 0.68 * p.x + 0.32 * cx;
    const my2 = 0.68 * p.y + 0.32 * cy;
    const mz2 = 0.68 * targetH + 0.32 * cz;
    if (
      !isPointBlockedByFixture(cx, cy, cz) &&
      !isPointBlockedByFixture(mx1, my1, mz1) &&
      !isPointBlockedByFixture(mx2, my2, mz2)
    ) {
      return new THREE.Vector3(cx, cz, -cy);
    }
  }
  return new THREE.Vector3(p.x - Math.cos(p.yaw) * 1.4, targetH + 2.55, -(p.y - Math.sin(p.yaw) * 1.4));
}

function inspectionDockOverlap() {
  if (hideHud || viewMode !== 'inspect') return 0;
  const stage = $('viewport').getBoundingClientRect();
  const dock = $('pipeline-dock').getBoundingClientRect();
  // On desktop the Causal Workbench sits in the right column cleanly beside #viewport (zero overlap)
  if (dock.left >= stage.right - 4 || dock.top >= stage.bottom - 2 || dock.width === 0) return 0;
  return Math.max(0, Math.min(stage.height * 0.55, stage.bottom - dock.top));
}

function followDistance(height: number) {
  if (viewMode !== 'inspect') return Math.max(2.45, height * 2.2);
  const available = 1 - inspectionDockOverlap() / Math.max(1, $('viewport').clientHeight);
  return Math.max(1.65, height * 1.75) / available;
}

function enterFollowPreset(mode: 'track' | 'inspect') {
  const vis = cadFleet?.visuals.get(focal);
  const r = state.robots.find((entry) => entry.id === focal);
  if (!vis || !r || !controls) return;
  setViewMode(mode);
  const heightM = Math.max(0.4, vis.body.height * 1.9);
  const targetH = mode === 'inspect' ? heightM * 0.52 : Math.max(0.32, vis.body.height * 0.85);
  const dist = followDistance(heightM);
  const h = mode === 'inspect' ? Math.max(0.55, heightM * 0.45) : Math.max(1.35, heightM * 0.95);
  const vantage = findClearCameraAroundRobot(r, targetH, dist, h);
  const look = new THREE.Vector3(vis.container.position.x, targetH, vis.container.position.z);
  prevFollowPos = vis.container.position.clone();
  if (reducedMotion.matches) {
    controls.target.copy(look);
    camera.position.copy(vantage);
    controls.update();
  } else {
    glideTargetPos = vantage;
    glideTargetLook = look;
  }
}

function updateActiveCamera(dt: number) {
  if (viewMode === 'eye') {
    cadFleet?.readEyeCamera(focal, camera.position, camera.quaternion);
    return;
  }
  if (glideTargetPos && glideTargetLook && controls) {
    const k = 1 - Math.exp(-8.5 * Math.max(0.008, dt));
    camera.position.lerp(glideTargetPos, k);
    controls.target.lerp(glideTargetLook, k);
    if (camera.position.distanceTo(glideTargetPos) < 0.04 && controls.target.distanceTo(glideTargetLook) < 0.03) {
      glideTargetPos = null;
      glideTargetLook = null;
    }
  }
  if ((viewMode !== 'track' && viewMode !== 'inspect') || !controls || !cadFleet) return;
  const vis = cadFleet.visuals.get(focal);
  const r = state.robots.find((entry) => entry.id === focal);
  if (!vis || !r) return;

  const heightM = Math.max(0.4, vis.body.height * 1.9);
  const targetH = viewMode === 'inspect' ? heightM * 0.52 : Math.max(0.32, vis.body.height * 0.85);
  const curPos = vis.container.position;
  if (!prevFollowPos) prevFollowPos = curPos.clone();

  const stepX = curPos.x - prevFollowPos.x;
  const stepZ = curPos.z - prevFollowPos.z;
  controls.target.x += stepX;
  controls.target.z += stepZ;
  controls.target.y += (targetH - controls.target.y) * Math.min(1, 7 * dt);
  camera.position.x += stepX;
  camera.position.z += stepZ;
  if (glideTargetPos && glideTargetLook) {
    glideTargetPos.x += stepX;
    glideTargetPos.z += stepZ;
    glideTargetLook.x += stepX;
    glideTargetLook.z += stepZ;
  }
  prevFollowPos.copy(curPos);

  if (!userOrbiting && !glideTargetPos) {
    const camBx = camera.position.x;
    const camBy = -camera.position.z;
    const camBz = camera.position.y;
    const midBx = 0.5 * (r.pose_blender_m.x + camBx);
    const midBy = 0.5 * (r.pose_blender_m.y + camBy);
    const midBz = 0.5 * (targetH + camBz);
    if (isPointBlockedByFixture(camBx, camBy, camBz) || isPointBlockedByFixture(midBx, midBy, midBz)) {
      const dist = followDistance(heightM);
      const h = viewMode === 'inspect' ? Math.max(0.55, heightM * 0.45) : Math.max(1.35, heightM * 0.95);
      const safe = findClearCameraAroundRobot(r, targetH, dist, h);
      camera.position.lerp(safe, 1 - Math.exp(-5.5 * dt));
    }
  }
}

function placePins() {
  const host = $('fleet-pins');
  const show = !hideHud && showGuides && viewMode !== 'eye' && Boolean(cadFleet);
  host.hidden = !show;
  if (!show || !cadFleet) return;

  const pinKey = state.robots.map((r) => `${r.id}:${r.short}`).join('|');
  if (pinKey !== renderedPins) {
    renderedPins = pinKey;
    host.replaceChildren();
    for (const r of state.robots) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'pin-chip';
      btn.dataset.pinRobot = r.id;
      btn.style.setProperty('--pin', r.color ?? '#f2c37f');
      btn.addEventListener('click', () => void report(selectFocal(r.id)));
      btn.addEventListener('dblclick', () => {
        void selectFocal(r.id)
          .then(() => enterFollowPreset('inspect'))
          .catch((error: Error) => announce(error.message));
      });
      host.append(btn);
    }
  }

  const {clientWidth, clientHeight} = $('viewport');
  const pos = new THREE.Vector3();
  for (const r of state.robots) {
    const chip = host.querySelector<HTMLButtonElement>(`[data-pin-robot="${r.id}"]`);
    if (!chip) continue;
    const isFocal = r.id === focal;
    if (viewMode === 'inspect' && !isFocal) {
      chip.hidden = true;
      continue;
    }
    const ok = cadFleet.labelAnchor(r.id, pos);
    if (!ok) {
      chip.hidden = true;
      continue;
    }
    projection.copy(pos).project(camera);
    const offscreen = Math.abs(projection.x) > 0.94 || Math.abs(projection.y) > 0.86 || Math.abs(projection.z) > 1;
    chip.hidden = offscreen;
    if (offscreen) continue;
    chip.style.left = `${((projection.x + 1) * clientWidth) / 2}px`;
    chip.style.top = `${((1 - projection.y) * clientHeight) / 2}px`;
    chip.dataset.focal = String(isFocal);
    const hit = r.mechanics.contact.bumper_force_n > 6;
    const slip = peakStepSlip(r.mechanics.contact) > 0.03;
    const pinLabel = isFocal
      ? `${r.short} · ${r.label}${hit ? ' [HIT]' : slip ? ' [SLIP]' : ''}`
      : `${r.short} ${r.velocity.speed_mps.toFixed(2)}`;
    if (chip.textContent !== pinLabel) chip.textContent = pinLabel;
  }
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
    if (e.pointerType !== 'mouse') return;
    const hovered = raycastRobotAt(e.clientX, e.clientY);
    canvas.style.cursor = hovered ? 'pointer' : 'grab';
  });
  canvas.addEventListener('pointerup', (e) => {
    if (!pointerDownXY) return;
    const dist = Math.hypot(e.clientX - pointerDownXY[0], e.clientY - pointerDownXY[1]);
    pointerDownXY = null;
    if (dist > 6) return;
    const clickedRobot = raycastRobotAt(e.clientX, e.clientY);
    if (clickedRobot && (clickedRobot !== focal || viewMode === 'pass' || viewMode === 'station')) {
      void report(selectFocal(clickedRobot));
    }
  });
  canvas.addEventListener('dblclick', (e) => {
    const clickedRobot = raycastRobotAt(e.clientX, e.clientY);
    if (clickedRobot) {
      void selectFocal(clickedRobot)
        .then(() => enterFollowPreset('inspect'))
        .catch((error: Error) => announce(error.message));
    }
  });
}

function installEnvironmentMap(renderer: unknown, route: string) {
  if (route === 'webgpu' || !(renderer instanceof THREE.WebGLRenderer)) return;
  try {
    const pmrem = new THREE.PMREMGenerator(renderer);
    const room = new RoomEnvironment();
    let nextTarget: THREE.WebGLRenderTarget;
    try {
      nextTarget = pmrem.fromScene(room, 0.04);
    } finally {
      room.dispose();
      pmrem.dispose();
    }
    const previousEnv = kitchen?.scene?.environment;
    const previousTarget = envTarget;
    envTarget = nextTarget;
    envRenderer = renderer;
    kitchen.scene.environment = nextTarget.texture;
    kitchen.scene.environmentIntensity = 0.55;
    if (previousEnv && previousEnv !== previousTarget?.texture && previousEnv !== nextTarget.texture && typeof previousEnv.dispose === 'function') {
      previousEnv.dispose();
    }
    previousTarget?.dispose();
  } catch {
    // Keep rendering cleanly without PMREM if restricted
  }
}

function rendererOptions() {
  return {
    isMobile: deviceProfile.isMobile,
    maxPixelRatio: deviceProfile.maxPixelRatio,
    preserveDrawingBuffer: deviceProfile.preserveDrawingBuffer,
    onBeforeFirstRender: (renderer: unknown, route: string) => {
      installEnvironmentMap(renderer, route);
    },
    onContextLost: () => {
      webglContextLost = true;
      contextRebuildAt = performance.now() + contextRebuildWaitMs;
      fps = sampleRenders = sampleWallMs = sampleSimS = 0;
      text('renderer-badge', 'Restoring graphics…');
      text('stage-status', 'Graphics context paused — restoring kitchen view…');
      $('stage-message').hidden = false;
    },
    onContextRestored: (renderer: unknown, route: string) => {
      webglContextLost = false;
      fpvReadError = null;
      contextRebuildWaitMs = CONTEXT_RESTORE_MS;
      fpvPreviewFailed = false;
      nextPreviewAt = 0;
      envRenderer = null;
      installEnvironmentMap(renderer, route);
      if (appearance) {
        kitchen.scene.environmentIntensity = 0.55 * appearance.light_scale;
      }
      needsResize = true;
      $('stage-message').hidden = true;
    },
  };
}

function configureView() {
  controls?.dispose();
  controls = new OrbitControls(camera, view.renderer.domElement);
  controls.enabled = viewMode !== 'eye';
  controls.enableDamping = !reducedMotion.matches;
  controls.dampingFactor = 0.08;
  controls.maxPolarAngle = Math.PI / 2.07;
  controls.minDistance = 1.1;
  controls.maxDistance = 58;
  controls.target.set(kitchen.manifest.room_shell.width_m / 2, 0.25, -kitchen.manifest.room_shell.depth_m / 2 + 2.2);
  controls.addEventListener('start', () => {
    userOrbiting = true;
    glideTargetPos = null;
    glideTargetLook = null;
  });
  controls.addEventListener('end', () => { userOrbiting = false; });
  if (controls.enabled) controls.update();

  if (envRenderer !== view.renderer) {
    installEnvironmentMap(view.renderer, view.route);
  }

  if (appearance) applyViewAppearance(kitchen.scene, view.renderer, appearance);
  bindViewportSelection(view.renderer.domElement as HTMLElement);
  text('renderer-badge', `${view.label} · ${view.backend}`);
  $('renderer-badge').title = view.attempts.join('\n') || `Three.js r${THREE.REVISION}`;
}

/** Draw on a new canvas, from the same camera, when the browser has not restored the lost context. Failing that, try again later. */
async function replaceLostRenderer() {
  const position = camera.position.clone(), look = controls?.target.clone();
  try {
    view.dispose();
    const nextView = await createKitchenRenderer($('viewport'), kitchen.scene, camera, 'webgl2', view.attempts, prepareFixtureMaterials, rendererOptions());
    if (shuttingDown) {
      nextView.dispose();
      return;
    }
    view = nextView;
    webglContextLost = false;
    fpvReadError = null;
    fpvPreviewFailed = false;
    nextPreviewAt = 0;
    needsResize = true;
    configureView();
    if (viewMode !== 'eye') {
      camera.position.copy(position);
      if (look) controls?.target.copy(look);
      controls?.update();
    } else {
      updateActiveCamera(0);
    }
    contextRebuildWaitMs = CONTEXT_RESTORE_MS;
    $('stage-message').hidden = true;
  } catch (error) {
    // Chrome may refuse this page every new canvas for a while after a loss it blames on the page.
    console.warn('Kitchen renderer could not be rebuilt yet:', error);
    text('stage-status', 'Your browser paused 3D graphics. Retry 3D, or open the live 2D patrol.');
    contextRebuildWaitMs = Math.min(30_000, contextRebuildWaitMs * 2);
    contextRebuildAt = performance.now() + contextRebuildWaitMs;
  }
}

function fatal(error: unknown) {
  const message = error instanceof Error && error.message ? error.message : String(error || 'Unexpected simulation error');
  failure = message;
  cancelAnimationFrame(animation);
  text('stage-status', failure);
  $('stage-message').hidden = false;
  text('renderer-badge', 'Renderer stopped');
  $('connection').dataset.live = 'false';
  text('connection-text', 'Simulation stopped');
  const err = error instanceof Error ? error : new Error(message);
  for (const {reject} of pixelRequests.splice(0)) reject(err);
  checkpointFailed(/WebGPU/.test(failure)
    ? 'BADAS needs a working camera renderer. Reload in a WebGPU-enabled browser on a compatible device.'
    : 'BADAS stopped with the simulation. ' + failure);
  console.error(error);
}

async function renderFrame(now: number) {
  if (shuttingDown || failure) return;
  const elapsed = latestFrame ? now - latestFrame : 16.7;
  latestFrame = now;
  // Discard long background pauses. A slow GPU can still advance the requested time in stable mechanics steps.
  const dt = Math.min(elapsed / 1000, 0.5);

  try {
    if (webglContextLost) {
      if (performance.now() >= contextRebuildAt) await replaceLostRenderer();
      if (now >= nextHud) {
        nextHud = now + 200;
        updateHud(now);
      }
      if (!shuttingDown && !failure) animation = requestAnimationFrame(renderFrame);
      return;
    }
    if (fpvReadError) {
      const error = fpvReadError;
      fpvReadError = null;
      throw error;
    }
    if (needsResize) {
      view.resize();
      const viewport = $('viewport');
      const overlap = inspectionDockOverlap();
      if (overlap > 0) {
        camera.setViewOffset(viewport.clientWidth, viewport.clientHeight, 0, overlap / 2, viewport.clientWidth, viewport.clientHeight);
      } else if (camera.view?.enabled) {
        camera.clearViewOffset();
      }
      needsResize = false;
    }
    const cameraHold = serviceCameraHold();
    const sampleAt = controller && crewCameras.streams.size ? crewCameras.nextSampleS : undefined;
    const untilExposureS = sampleAt !== undefined && controller ? sampleAt - controller.sim_time_s : undefined;
    const stepS = untilExposureS !== undefined ? OPTICAL_STEP_S : 1 / 30;
    let simDt = cameraHold || simPaused && !stepOnce ? 0 : (stepOnce ? stepS : dt * timeScale);
    let fixedSteps: number | undefined;
    if (meal?.running || untilExposureS !== undefined) {
      // Each trained camera exposure spans four native mechanics ticks.
      if (simPaused || cameraHold) serviceRemainderS = 0;
      const budget = fixedMechanicsSteps(serviceRemainderS + simDt, stepS, untilExposureS);
      fixedSteps = budget.steps;
      simDt = fixedSteps * stepS;
      serviceRemainderS = budget.remainderS;
    } else serviceRemainderS = 0;
    if (controller && simDt > 1e-7) {
      const crewInputs = new Map<string, WmStepInput>();
      const idle = cameraCommand(null, controller.sim_time_s);
      let substeps = fixedSteps ?? Math.ceil(simDt / (1 / 30));
      const tickS = simDt / substeps;
      // A FrankenSim world slower than the kitchen's clock holds the clock back rather than losing time: a slow frame
      // ticks only as often as the world can step, so the robots, the staff and the meal stay in step (on a slow
      // phone the kitchen runs below real time). Handed a frame's worth of ticks at once, the world's worker merged
      // and then dropped them, and the fleet steered on readings ever further behind: Optimus wandered and fell.
      substeps = Math.min(substeps, controller.worldPhysics?.room() ?? Infinity);
      if (substeps > 0) {
        stepOnce = false;
        for (let n = 0; n < substeps; n++) {
          for (const [id, {camera}] of crewCameras.streams) {
            const sample = controlCamera ? negativeControlCommand(camera.controlPrediction, controller.sim_time_s)
              : cameraCommand(observeCamera ? null : camera.controlPrediction, controller.sim_time_s);
            if (sample.source !== 'idle') crewInputs.set(id, sample);
            else crewInputs.delete(id);
          }
          if (meal) meal.beforeStep(tickS, state as FleetPacket);
          state = controller.step(tickS, idle, crewInputs);
          meal?.afterStep(state);
          sampleRecordedWorld(state, tickS);
          // A loaded stance can begin mid-draw. Stop before advancing the meal on the same support reading.
          if (controller.worldPhysics?.room() === 0) substeps = n + 1;
          if (cadFleet && n + 1 < substeps && (evaluateLockstep || state.robots.some(r => hasCadSoles(r.archetype_id)))) {
            // The workcell has already restored the accepted rig. Patrol normally poses just once per draw; an evaluation
            // poses every tick, so what its cameras see cannot depend on how many ticks a draw spans.
            if (!meal?.running) cadFleet.sync(state.robots, focal, wm, showGuides, viewMode === 'eye', controller.sim_time_s);
            cadFleet.sampleAcceptedSoles(state.tick);
          }
          for (const [id, sample] of crewInputs) {
            const stream = crewCameras.streams.get(id)!;
            const fusion = state.robots.find(r => r.id === id)?.wm_fusion;
            if (!fusion?.used_wm || fusion.frame_seq !== sample.frame_seq || stream.applied?.frame_seq === sample.frame_seq) continue;
            stream.applied = {robot_id: id, generation: stream.camera.generation, frame_seq: sample.frame_seq,
              exposure_tick: stream.camera.latest?.exposure_tick, capture_time_s: stream.camera.latest?.capture_time_s,
              received_tick: stream.receivedTick, tick: controller.tick, source: sample.source};
            if (id === focal) applied = stream.applied;
          }
        }
        stateTransport = 'Local SE(3) controller';
        receivedAt = now;
      }
      simDt = substeps * tickS;
    }

    const posed = state;
    cadFleet?.sync(posed.robots, focal, wm, showGuides, viewMode === 'eye', controller?.sim_time_s);
    meal?.syncVisuals();
    if (state.tick !== undefined) cadFleet?.sampleAcceptedSoles(state.tick);
    kitchen.equipment?.update(meal?.equipmentState() ?? null, simDt);
    const sampleDue = sampleAt !== undefined && controller && controller.sim_time_s + 1e-7 >= sampleAt;
    // The overview and selected eye share the renderer and its directional shadow map.
    // During a seeded evaluation the overview must start at the same pose even if the
    // checkpoint takes longer to load. Advance it once per accepted exposure, never
    // on a redraw while waiting for an inference or between the four mechanics ticks.
    const patrolClock = selectedEvaluation && controller?.patrolWorld && !badasDeferred && !simPaused;
    if (patrolClock && (cameraHold || !sampleDue || fpvReadPending) && !pixelRequests.length) {
      if (now >= nextHud) {
        nextHud = now + 90;
        updateHud(now);
      }
      if (!shuttingDown && !failure) animation = requestAnimationFrame(renderFrame);
      return;
    }
    if (!patrolClock || sampleDue && !cameraHold && !fpvReadPending) {
      updateActiveCamera(patrolClock ? (controller!.tick === 0 ? 0 : FRAME_PERIOD_S) : dt);
      if (controls?.enabled) controls.update();
    }
    const crewExposure = workerMode && controller && !fpvReadPending && sampleDue
      ? {tick: controller.tick, camera: onboard} : undefined;
    await view.render(camera, crewExposure);
    sampleRenders++;
    sampleWallMs += elapsed;
    sampleSimS += simDt;
    if (sampleWallMs >= 1000) {
      fps = (1000 * sampleRenders) / sampleWallMs;
      simRate = (1000 * sampleSimS) / sampleWallMs;
      sampleRenders = 0;
      sampleWallMs = 0;
      sampleSimS = 0;
    }
    finishPixelRequests();
    placePins();
    // A catalog command or shift reset can land while the main draw is on the GPU.
    // Expose only the snapshot whose CAD was actually posed for this draw.
    if (posed === state && !fpvReadPending && !webglContextLost) {
      if (sampleDue && workerMode && controller) await captureCrew(controller.sim_time_s);
      else if (!evaluateLockstep && !workerMode && !fpvPreviewFailed && controller && now >= nextPreviewAt) {
        nextPreviewAt = now + MOBILE_FPV_PREVIEW_INTERVAL_MS;
        await captureFocalPreview();
      }
    }
    if (failure) return;
    if (now >= nextHud) {
      nextHud = now + 90;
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
      const nextView = await createKitchenRenderer($('viewport'), kitchen.scene, camera, nextRoute, attempts, prepareFixtureMaterials, rendererOptions());
      if (shuttingDown) {
        nextView.dispose();
        return;
      }
      view = nextView;
      setViewMode('overview');
      configureView();
      showOverview();
    } catch (fallbackError: any) {
      fatal(fallbackError);
      return;
    }
  }
  if (!shuttingDown && !failure) animation = requestAnimationFrame(renderFrame);
}

$('goal-form').addEventListener('submit', (event) => {
  event.preventDefault();
  report(setGoal(focal, ($('waypoint') as HTMLSelectElement).value));
});
$('return-service').addEventListener('click', () => report(returnToService()));
$('swap-archetype').addEventListener('click', () => {
  report(setArchetype(focal, archetypeSelect.value));
});
$('add-robot').addEventListener('click', () => {
  report(addRobot(archetypeSelect.value));
});
for (const button of hazardButtons) {
  button.addEventListener('click', () => report(toggleHazard(button.dataset.hazard as HazardKey)));
}
for (const button of scenarioButtons) {
  button.addEventListener('click', () => {
    const s = button.dataset.scenario as 'shift' | 'squeeze' | 'wet_skid' | 'blocked_aisle';
    void report(setScenario(s));
  });
}
$('overview').addEventListener('click', () => {
  if (controls) showOverview();
});
$('top-plan').addEventListener('click', () => {
  if (controls) showTopPlan();
});
$('track').addEventListener('click', () => enterFollowPreset('track'));
$('inspect').addEventListener('click', () => enterFollowPreset('inspect'));
$('eye-pov').addEventListener('click', () => {
  if (!cadFleet?.visuals.has(focal)) return;
  setViewMode('eye');
  updateActiveCamera(1);
});
$('speed-scale').addEventListener('click', () => {
  timeScale = timeScale === 1 ? 0.25 : timeScale === 0.25 ? 2 : 1;
  text('speed-scale', `${timeScale}× Speed`);
});
$('pause-sim').addEventListener('click', () => {
  simPaused = !simPaused;
  press($('pause-sim'), simPaused);
  text('pause-sim', simPaused ? 'Resume' : 'Pause');
  $('step-sim').hidden = !simPaused;
});
$('step-sim').addEventListener('click', () => {
  if (simPaused) stepOnce = true;
});
$('reset-sim').addEventListener('click', () => {
  activeScenario = 'shift';
  for (const b of scenarioButtons) press(b, b.dataset.scenario === 'shift');
  void report(sendCommand({cmd: 'reset'}));
});
window.addEventListener('keydown', (e) => {
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement || e.target instanceof HTMLTextAreaElement ||
      (e.target instanceof HTMLElement && e.target.isContentEditable)) return;
  const k = e.key.toLowerCase();
  if (k === 'o') { if (controls) showOverview(); }
  else if (k === 't') { if (controls) showTopPlan(); }
  else if (k === 'f') enterFollowPreset('track');
  else if (k === 'c') enterFollowPreset('inspect');
  else if (k === 'e') $('eye-pov').click();
  else if (k === 'm') $('speed-scale').click();
  else if (k === '.') $('step-sim').click();
  else if (k === 'r') $('reset-sim').click();
  else if (k === 'g') $('guides').click();
  else if (k === 'h') $('hide-hud').click();
  else if (e.code === 'Space') { e.preventDefault(); $('pause-sim').click(); }
  else if (k >= '1' && k <= '8') {
    const target = state.robots[Number(k) - 1];
    if (target) void report(selectFocal(target.id));
  }
});
$('guides').addEventListener('click', () => {
  showGuides = !showGuides;
  press($('guides'), showGuides);
  if (showGuides) camera.layers.enable(GUIDE_LAYER);
  else camera.layers.disable(GUIDE_LAYER);
  $('route-key').hidden = !showGuides || hideHud;
});
function setPanelHidden(hidden: boolean) {
  hideHud = hidden;
  press($('hide-hud'), hideHud);
  text('hide-hud', hideHud ? 'Show Panel' : 'Hide Panel');
  ($('workspace') as HTMLElement).dataset.hudHidden = String(hideHud);
  $('pipeline-dock').hidden = hideHud;
  needsResize = true;
  $('route-key').hidden = !showGuides || hideHud;
}
$('hide-hud').addEventListener('click', () => {
  restoreRobotPanel = false;
  setPanelHidden(!hideHud);
});

const mobileTabButtons = [...document.querySelectorAll<HTMLButtonElement>('#mobile-tabs button[data-tab]')];
for (const btn of mobileTabButtons) {
  btn.addEventListener('click', () => {
    const tab = btn.dataset.tab ?? 'vision';
    ($('workspace') as HTMLElement).dataset.mobileTab = tab;
    for (const b of mobileTabButtons) b.setAttribute('aria-selected', String(b === btn));
    needsResize = true;
  });
}

function stop() {
  shuttingDown = true;
  clearInterval(checkpointTimer);
  checkpointWatchdog.stop();
  meal?.dispose();
  controller?.worldPhysics?.dispose();
  checkpointWorker?.terminate();
  cancelAnimationFrame(animation);
  resizeWatch?.disconnect();
  controls?.dispose();
  envTarget?.dispose();
  envTarget = null;
  envRenderer = null;
  view?.dispose();
  for (const {reject} of pixelRequests.splice(0)) reject(new Error('The viewer closed'));
}

// A stalled renderer must not prevent recovery of a stalled model worker.
const checkpointTimer = setInterval(() => {
  if (!checkpointWorker || shuttingDown) return;
  const message = checkpointWatchdog.check(performance.now());
  if (message) checkpointFailed(message);
}, 1000);
document.addEventListener('visibilitychange', () => checkpointWatchdog.setVisible(!document.hidden, performance.now()));

window.addEventListener('pagehide', (event) => {
  if (!event.persisted) stop();
});

const defaultPhoneVisit = deviceProfile.isMobile && !location.search;

async function start() {
  if (defaultPhoneVisit && (typeof WebGL2RenderingContext === 'undefined' || typeof WebAssembly === 'undefined')) {
    location.replace('/kitchen/patrol/');
    return;
  }
  // The surveyed fixture solids, scene and solver can all load independently.
  const [scene, dynamics, fixtures] = await Promise.all([loadKitchen({
    shadowMapSize: deviceProfile.shadowMapSize,
    maxAnisotropy: deviceProfile.maxAnisotropy,
    useEquipmentTwin: deviceProfile.useEquipmentTwin,
  }), initKitchenWasm(), useWorldPhysics(query) && query.get('worldFixtures') !== 'boxes'
    ? fetch('/kitchen/world/fixture_twins.json').then(r => r.ok ? r.json() as Promise<FixtureTwinAsset> : null).catch(() => null)
    : null]);
  if (shuttingDown) return;
  if (!dynamics) throw new Error('FrankenSim dynamics could not be loaded.');
  kitchen = scene;
  text('stage-status', 'Starting FrankenSim physics…');
  const seed = parsePatrolSeed(query.get('seed'));
  speedInput = speedSettings(query);
  appearance = appearanceSettings(query);
  const practical = query.get('scenario') !== 'patrol' && seed === undefined;
  if (seed !== undefined && query.has('scenario') && query.get('scenario') !== 'patrol') {
    throw new Error('A seed selects a patrol. Remove the conflicting scenario or seed.');
  }
  const member = seed === undefined ? undefined : patrolWorld(seed);
  if (worldAcceptanceOff && (practical || !useWorldPhysics(query))) {
    throw new Error('worldAcceptance=off needs a patrol in world physics');
  }
  kitchen.updateHazards(null,0);
  const props = kitchen.scene.getObjectByName('commissary_rich_props');
  const serviceContacts = new ServiceContacts(kitchen.model,kitchen,props,kitchen.manifest.fixtures);
  sceneContacts = serviceContacts;
  kitchen.equipment?.prepareContacts();
  if (kitchen.equipment) shareEquipmentChassisBuffers(kitchen.equipment.fixtures.values());
  batchStaticMeshes(kitchen.model, kitchen.doors.map(({door}: {door: THREE.Object3D}) => door));
  if (props) batchStaticMeshes(props);
  // The scene also contains the shared robot CAD, cooks and cookware by renderer initialization.
  prepareFixtureMaterials = fixtureMaterialSetup([kitchen.scene]);
  controller = new CommissaryFleetController(manifestFromKitchenFiles(kitchen.metadata, kitchen.manifest), practical ? 'service' : 'patrol',
    ({min_m, max_m, oriented}, replacedId) => serviceContacts.world.placementClear(min_m, max_m,
      new Set(controller?.robots.filter(r => r.id !== replacedId).map(r => r.id)), oriented), true, 'fixed-map', member,
    speedInput.source === 'odometry');
  if (!evaluateLockstep) controller.routePatrolTraffic();
  if (!controller.initializeNativeMechanics()) throw new Error('FrankenSim could not initialize its native mechanics solver.');
  focal = controller.focal_robot;
  state = controller.snapshot();
  stateTransport = 'Local SE(3) controller';
  if (practical) clearFpv();
  receivedAt = performance.now();

  const {width_m, depth_m} = kitchen.manifest.room_shell;
  text('room-size', `${width_m.toFixed(1)} × ${depth_m.toFixed(1)} m`);
  const wpSelect = $('waypoint') as HTMLSelectElement;
  for (const {node} of kitchen.waypoints) wpSelect.add(new Option(pretty(node), node));
  cadFleet = new KitchenCadFleet();
  kitchen.scene.add(cadFleet.group);
  // `?physics=world`: the G1, Optimus and quad-arm stand and walk in FrankenSim's world (world_fleet.ts), their bases
  // moving only by what their feet push under whole-body control.
  // The world runs on its own thread when the site ships its worker bundle (src/build.ts), else in the page.
  initPhysicsSwitch(query, () => meal?.snapshot());
  if (useWorldPhysics(query)) {
    const models = worldRobotModels();
    // `torques=1` reads back the torque each robot joint delivers (getStats().worldPhysics.torques), `slip=1` how far its
    // feet slip (.slip), and `floorzones=shift` wets the floor at the sink and the dish table.
    const worldOptions = worldOptionsFrom(query);
    // Stepping on the page makes seeded RGB histories independent of worker completion order.
    if (!member && speedInput.source !== 'odometry' && typeof __KITCHEN_WORLD_WORKER__ === 'string' && query.get('worldThread') !== 'page') {
      controller.useWorldPhysics(new WorldWorkerFleet(__KITCHEN_WORLD_WORKER__, '/kitchen/world/frob_kitchen_world.js', models, fixtures, worldOptions));
    } else {
      const bindings = await loadKitchenWorld();
      if (shuttingDown) return;
      controller.useWorldPhysics(new WorldFleet(bindings, models, fixtures, worldOptions));
    }
    controller.armPosture = id => cadFleet?.workArmAngles(id) ?? null;
  }
  if (launchRobot && !state.robots.some(robot => robot.archetype_id === launchRobot.id)) {
    await meshesFor(kitchenRobotBody(launchRobot.id));
    if (shuttingDown) return;
  }
  if (practical) {
    text('stage-status', 'Loading the crew, cookware and appliances…');
    meal = await createMealWorkcell({scene:kitchen.scene, manifest:kitchen.manifest, contacts:serviceContacts, controller, cadFleet,
      detailedStaff: deviceProfile.useDetailedStaff,
      clockHeld:()=>serviceCameraHold() !== null,
      onShowPass:dock=>showStation(dock,true), onShowStation:showStation,
      onRosterChange:(crew)=>{
        selectLaunchRobot(meal!, crew === 'hybrid');
        serviceRemainderS=0;
        state=controller!.snapshot();focal=controller!.focal_robot;
        clearFpv(true);syncFleetRoster();if(!focal && view)showOverview();
        updateHud(performance.now());
      }});
    if (shuttingDown) { meal.dispose(); return; }
    menuSelect.value = selectedMealMenu(query.get('menu'));
    meal.start(mealCrew(query.get('crew')), selectedMealMenu(), query.get('opening') === 'pass' ? 'pass' : 'storage');
    for (const button of scenarioButtons) press(button, false);
  } else {
    patrolContacts = serviceContacts;
    setupPatrol(controller);
    const accept = (a: FleetPacket, b: FleetPacket) => serviceContacts.patrol(cadFleet!, a, b);
    controller.setMotionAcceptance(worldAcceptanceOff
      ? uncutFocalWorldRobot(accept, () => focal, id => !!controller?.worldPhysics &&
        WORLD_ARCHETYPES.has(controller.robots.find(r => r.id === id)?.archetype_id ?? '')) : accept,
      { coldRoomDoors: false, articulatedRobots: true, movingFixtures: true });
    state = controller.snapshot();
    kitchen.updateHazards(state, 0);
    focal = controller.focal_robot;
    clearFpv();
    text('meal-status', member ? `Patrol · seed ${member.seed}` : 'Patrol scenario');
    const startService = $('meal-start') as HTMLButtonElement;
    startService.disabled = false;
    startService.onclick = () => {
      const u = new URL(location.href);
      for (const key of ['scenario', 'seed', 'hazard']) u.searchParams.delete(key);
      location.assign(u.href);
    };
  }
  if (requestedRobot && !launchRobot) announce(`Unknown robot “${requestedRobot}”`);
  syncFleetRoster();
  showOverview();
  text('stage-status', 'Preparing kitchen lighting and robot models…');
  // Every eye can see another robot. Prepare every active body before the first
  // submitted exposure or motion step can observe a catalog mesh's loading box.
  await Promise.all(controller.robots.map(robot => meshesFor(kitchenRobotBody(robot.archetype_id))));
  if (shuttingDown) return;
  cadFleet.sync(state.robots, focal, wm, showGuides, false);
  // Chrome may refuse a page its first WebGL context while the graphics process is busy, and grant one a moment later.
  for (let tries = 1; ; tries++) {
    try {
      view = await createKitchenRenderer($('viewport'), kitchen.scene, camera, rendererRequest, [], prepareFixtureMaterials, rendererOptions());
      break;
    } catch (error) {
      if (tries === 4) throw error;
      await new Promise(done => setTimeout(done, 500 * tries));
      if (shuttingDown) return;
    }
  }
  if (shuttingDown) {
    view.dispose();
    return;
  }
  configureView();
  if (launchRobot) {
    cadFleet.sync(state.robots, focal, wm, showGuides, false);
    enterFollowPreset('inspect');
  }
  // Every body of the episode now has its materials; scale them and the lights once, before the first exposure.
  if (appearance) applySceneAppearance(kitchen.scene, appearance);
  resizeWatch = new ResizeObserver(() => {
    needsResize = true;
  });
  resizeWatch.observe($('viewport'));
  resizeWatch.observe($('pipeline-dock'));
  $('stage-message').hidden = true;
  $('checkpoint-retry').addEventListener('click', startCheckpoint);
  $('checkpoint-continue').addEventListener('click', continueWithoutBadas);
  if (badasDeferred) updateHud(performance.now());
  else startCheckpoint();
  animation = requestAnimationFrame(renderFrame);
}

start().catch((error: unknown) => {
  if (shuttingDown) return;
  const message = error instanceof Error ? error.message : String(error ?? '');
  // A refused graphics context cannot render a single 3D frame. Give the
  // default phone visit a working simulation. Never redirect an experiment.
  if (defaultPhoneVisit && /Error creating WebGL context/i.test(message)) {
    location.replace('/kitchen/patrol/');
    return;
  }
  fatal(error);
});
