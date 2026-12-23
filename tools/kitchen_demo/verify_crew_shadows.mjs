// Browser side of verify_equipment --renderer webgl --crew-shadows.
import * as T from 'three';
import {createKitchenRenderer, FPV_SIZE} from '/kitchen/f3d_renderer.mjs';
import {GUIDE_LAYER, INTERIOR_LAYER} from '/kitchen/kitchen_scene.mjs';
import {ServiceContacts} from '/meal_contacts.js';
import {KitchenCadFleet} from '/body_mesh.js';
import {CommissaryFleetController, manifestFromKitchenFiles} from '/lie_fleet.js';
import {fixtureMaterialSetup} from '/fixture_materials.js';
import {batchStaticMeshes} from '/static_meshes.js';
import {meshesFor} from '/three-kit.js';
import {createMealWorkcell} from '/meal_workcell.js';

export async function verifyCrewShadows(k) {
  const check = (ok, message) => { if (!ok) throw new Error(message); };
  const panel = new DOMParser().parseFromString(await (await fetch('/service-page')).text(), 'text/html')
    .getElementById('meal-service');
  panel.hidden = true;
  document.body.append(panel);
  k.updateHazards(null, 0);
  const props = k.scene.getObjectByName('commissary_rich_props');
  const contacts = new ServiceContacts(k.model, k, props, k.manifest.fixtures);
  k.equipment.prepareContacts();
  batchStaticMeshes(k.model, k.doors.map(({door}) => door));
  batchStaticMeshes(props);
  const controller = new CommissaryFleetController(manifestFromKitchenFiles(k.metadata, k.manifest), 'service');
  const cad = new KitchenCadFleet();
  k.scene.add(cad.group);
  const cell = await createMealWorkcell({scene: k.scene, manifest: k.manifest, contacts, controller, cadFleet: cad});
  cell.start('hybrid', 'soup-and-broccoli');
  let state = controller.snapshot();
  cad.sync(state.robots, controller.focal_robot, null, true);
  await Promise.all([...cad.visuals.values()].map(rig => meshesFor(rig.body)));
  cad.sync(state.robots, controller.focal_robot, null, true);
  const dt = 1 / 32;
  cell.beforeStep(dt, state);
  state = controller.step(dt, {source: 'idle', frame_seq: 0, latency_ms: 0, collision_risk: 0,
    steering_rad: 0, accel_mps2: 0, speed_mps: 0});
  cell.afterStep(state);
  cad.sync(state.robots, controller.focal_robot, null, true);
  cell.syncVisuals();
  k.equipment.update(cell.equipmentState(), dt);
  const ids = state.robots.map(robot => robot.id);
  check(ids.join(',') === 'optimus-01,g1-01,quad-arm-01' && ids.every(id => cad.visuals.get(id).meshReadySnapshot),
    'The full three service robot CAD models must be loaded');
  const overview = new T.PerspectiveCamera(42, 1, .18, 88), eye = new T.PerspectiveCamera(76, 1, .04, 45);
  overview.layers.enable(GUIDE_LAYER);
  eye.layers.enable(INTERIOR_LAYER);
  const {width_m, depth_m} = k.manifest.room_shell;
  const center = new T.Vector3(width_m / 2, .25, -depth_m / 2 + 2.2);
  overview.position.copy(center).add(new T.Vector3(9.6, 18.8, 15.2));
  overview.lookAt(center);
  const view = await createKitchenRenderer(document.querySelector('#view'), k.scene, overview, 'webgl', [],
    fixtureMaterialSetup([k.scene]));
  check(view.route === 'webgl' && view.renderer.isF3DRenderer, 'FrankenThreeD facade unavailable: ' + view.attempts.join(' '));
  const sun = [];
  k.scene.traverseVisible(light => { if (light.isDirectionalLight && light.castShadow) sun.push(light); });
  check(sun.length === 1 && sun[0].shadow.mapSize.x === 2048 && sun[0].shadow.mapSize.y === 2048,
    'The commissary must exercise its full directional shadow');
  const canvas = view.renderer.domElement, copy = document.createElement('canvas');
  copy.width = canvas.width;
  copy.height = canvas.height;
  const context = copy.getContext('2d', {willReadFrequently: true});
  const encoder = GPUCommandEncoder.prototype, begin = encoder.beginRenderPass;
  let shadowPasses = 0;
  encoder.beginRenderPass = function(descriptor) {
    // A resumed caster batch loads the same map. Count each actual GPU depth clear once.
    if (descriptor.label === 'f3d-program-shadows' && descriptor.depthStencilAttachment?.depthLoadOp === 'clear') shadowPasses++;
    return begin.call(this, descriptor);
  };
  const same = (a, b) => a.length === b.length && a.every((value, i) => value === b[i]);
  async function group(shared, captureOverview = false, overlap = false) {
    const previous = shadowPasses, started = performance.now();
    await view.render(overview, shared ? {tick: state.tick, camera: eye} : undefined);
    let main;
    if (captureOverview) {
      context.drawImage(canvas, 0, 0);
      main = context.getImageData(0, 0, copy.width, copy.height).data;
    }
    const reads = [], eyeDraws = [];
    for (const id of ids) {
      check(cad.readEyeCamera(id, eye.position, eye.quaternion), 'Missing registered eye ' + id);
      const {readback} = await view.renderFpv(eye, state.tick, cad.visuals.get(id).eyeCamera);
      reads.push(overlap ? readback : await readback);
      eyeDraws.push(view.renderer.info.f3d.nativeDrawCalls);
    }
    const frames = await Promise.all(reads);
    const ms = performance.now() - started;
    const passes = shadowPasses - previous;
    check(passes === (shared ? 1 : 2), 'Unexpected directional GPU depth clears ' + JSON.stringify({shared, passes}));
    return {main, frames, ms, passes, eyeDraws};
  }
  try {
    const reference = await group(false, true);
    const eyes = reference.frames.map(frame => frame.slice());
    check(reference.main.some((v, i) => i % 4 === 0 && v !== reference.main[0]), 'The overview was blank');
    check(eyes.every((pixels, i) => pixels.length === FPV_SIZE * FPV_SIZE * 4 &&
      eyes.slice(i + 1).every(other => !same(other, pixels))), 'The mounted eye images must be distinct');
    const candidate = await group(true, true);
    check(same(reference.main, candidate.main), 'The overview pixels changed');
    check(candidate.frames.every((pixels, i) => same(pixels, eyes[i])), 'A mounted eye changed pixels');
    const pipelined = await group(true, true, true);
    check(same(reference.main, pipelined.main), 'Overlapping camera copies changed the overview');
    check(pipelined.frames.every((pixels, i) => same(pixels, eyes[i])), 'Overlapping copies changed a mounted eye');
    const cooks = k.scene.getObjectByName('kitchen-staff').children;
    const bounds = cooks.map(cook => cook.userData.posedStaffSphere);
    check(bounds.length === 2 && bounds.every(s => s?.isSphere), 'Both fitted cooks need current bounds');
    let unculled;
    try {
      for (const cook of cooks) delete cook.userData.posedStaffSphere;
      unculled = await group(true);
    } finally {
      cooks.forEach((cook, i) => { cook.userData.posedStaffSphere = bounds[i]; });
    }
    check(unculled.frames.every((pixels, i) => same(pixels, eyes[i])), 'Skipping an off-camera cook changed its eye image');
    check(unculled.eyeDraws.every((count, i) => count >= candidate.eyeDraws[i]) &&
      unculled.eyeDraws.some((count, i) => count > candidate.eyeDraws[i]), 'The three cameras must actually skip off-camera skin draws');
    const baselineMs = [], sharedMs = [], pipelinedMs = [];
    for (const shared of [false, true, true, false, true, false, false, true, false, true, true, false]) {
      const result = await group(shared);
      check(result.frames.every((pixels, i) => same(pixels, eyes[i])), 'Timed capture changed pixels');
      (shared ? sharedMs : baselineMs).push(result.ms);
      if (shared) {
        const concurrent = await group(true, false, true);
        check(concurrent.frames.every((pixels, i) => same(pixels, eyes[i])), 'Overlapped read changed pixels');
        pipelinedMs.push(concurrent.ms);
      }
    }
    const median = values => { const sorted = [...values].sort((a, b) => a - b); return (sorted[2] + sorted[3]) / 2; };
    return {route: view.route, tick: state.tick, fixtures: k.equipment.fixtures.size, ids, overviewBytes: reference.main.length,
      rgbaBytesPerEye: eyes.map(p => p.length), baselineShadowPasses: reference.passes, sharedShadowPasses: candidate.passes,
      unculledEyeDraws: unculled.eyeDraws, fittedEyeDraws: candidate.eyeDraws,
      baselineMs, sharedMs, pipelinedMs, baselineMedianMs: median(baselineMs), sharedMedianMs: median(sharedMs),
      pipelinedMedianMs: median(pipelinedMs)};
  } finally {
    encoder.beginRenderPass = begin;
    view.dispose();
  }
}
