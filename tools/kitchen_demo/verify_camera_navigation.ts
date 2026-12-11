/** Run with bun tools/kitchen_demo/verify_camera_navigation.ts after building web/out.
 * Counterfactual optics at matched native poses. The evaluator alone knows where the chef is. */
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {createReadStream} from 'node:fs';
import {createRequire} from 'node:module';
import {join, resolve, sep} from 'node:path';
import {BadasPipe} from './badas_pipe.mjs';
import {cameraCommand} from '../../web/src/kitchen/weighted_camera';
import {initKitchenWasm} from '../../web/src/kitchen/badas_edge';
import {CommissaryFleetController, quatFromRpy} from '../../web/src/kitchen/lie_fleet';

const web = resolve(import.meta.dir, '../../web');
const weights = join(process.env.BADAS3_MODEL ?? '/Volumes/SANDISK_SSD/scratch/badas3-3.10.0', 'model.safetensors');
const checkpoint = createHash('sha256');
for await (const bytes of createReadStream(weights)) checkpoint.update(bytes);
const checkpointSha256 = checkpoint.digest('hex');
assert.equal(checkpointSha256, 'ef0e12517cbea460e644e8aa6153f52923306b1cc7651fc74ed5551688c011c7');
const {chromium} = createRequire(join(web, 'package.json'))('playwright-core');
const bundle = await Bun.build({entrypoints: ['body_mesh', 'lie_fleet'].map(name => join(web, 'src/kitchen', name + '.ts')),
  target: 'browser', external: ['three', 'three/*', 'node:*'], naming: '[name].js'});
assert(bundle.success, bundle.logs.join('\n'));
const modules = new Map(bundle.outputs.map(blob => ['/' + blob.path.split('/').at(-1), blob]));
const site = join(web, 'out');
const template = await Bun.file(join(site, 'kitchen/index.html')).text();
const importMap = template.match(/<script type="importmap">[\s\S]*?<\/script>/)?.[0];
assert(importMap, 'Kitchen build has no renderer import map');
const server = Bun.serve({hostname: '127.0.0.1', port: 0, async fetch(req) {
  const path = new URL(req.url).pathname;
  if (path === '/') return new Response(importMap + '<div id="view" style="width:256px;height:256px"></div>',
    {headers: {'content-type': 'text/html'}});
  if (modules.has(path)) return new Response(modules.get(path), {headers: {'content-type': 'text/javascript'}});
  const local = resolve(site, '.' + path);
  if (!local.startsWith(site + sep)) return new Response(null, {status: 404});
  const file = Bun.file(local);
  return await file.exists() ? new Response(file) : new Response(null, {status: 404});
}});

const browser = await chromium.launch({channel: 'chrome', headless: true});
try {
  const page = await browser.newPage();
  await page.goto(server.url.href);
  const capture = await page.evaluate(async () => {
    const [T, {GLTFLoader}, {KitchenCadFleet}, {CommissaryFleetController, manifestFromKitchenFiles, quatFromRpy},
      {loadKitchen, INTERIOR_LAYER}, {createKitchenRenderer}] = await Promise.all([
      import('three'), import('three/addons/loaders/GLTFLoader.js'), import('/body_mesh.js'), import('/lie_fleet.js'),
      import('/kitchen/kitchen_scene.mjs'), import('/kitchen/f3d_renderer.mjs')]);
    const kitchen = await loadKitchen(), cad = new KitchenCadFleet();
    kitchen.scene.add(cad.group);
    const map = manifestFromKitchenFiles(kitchen.metadata, kitchen.manifest);
    const fleet = new CommissaryFleetController(map);
    for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
    const r = fleet.robots[0];
    fleet.setRobotArchetype(r.id, 'mecanum');
    r.pose = {t: [7.362, 6.5, 0], q: quatFromRpy(0, 0, Math.PI / 2)}; r.yaw_rad = Math.PI / 2;
    fleet.setTaskPath(r.id, [[7.362, 10.5, 0]], 'Advance along central aisle');
    const eye = new T.PerspectiveCamera(76, 1, .04, 45);
    eye.layers.enable(INTERIOR_LAYER);
    const sync = (s: any) => {
      cad.sync(s.robots, r.id, null, false, true);
      if (!cad.readEyeCamera(r.id, eye.position, eye.quaternion)) throw Error('No chassis eye');
      eye.updateMatrixWorld();
    };
    sync(fleet.snapshot());
    const chef = (await new GLTFLoader().loadAsync('/kitchen/staff/chef_rig_p50.glb')).scene;
    kitchen.scene.add(chef);
    // A stationary opaque partition in the aisle. The hidden chef walks behind its right half.
    const panel = new T.Mesh(new T.BoxGeometry(1.8, 2.6, .08), new T.MeshStandardMaterial({color: 0x79838a}));
    panel.position.set(7.99, 1.3, -10.55);
    kitchen.scene.add(panel);
    const view = await createKitchenRenderer(document.getElementById('view'), kitchen.scene, eye, 'webgl');
    const rows = [];
    try {
      for (let i = 0; i < 16; i++) {
        let state;
        for (let n = 0; n < 4; n++) state = fleet.step(1 / 32, {source: 'idle'});
        if (state.engine_backend !== 'rust-wasm-delassus-frob-lie') throw Error('Native physics required');
        sync(state);
        const frames: string[] = [];
        for (const condition of ['empty', 'hidden', 'visible']) {
          chef.visible = condition !== 'empty';
          chef.position.set((condition === 'hidden' ? 8.21 : 6.32) + .06 * Math.sin(i / 6), 0, -11.45);
          const rgba = await (await view.renderFpv(eye, state.tick)).readback;
          const rgb = new Uint8Array(256 * 256 * 3);
          for (let y = 0; y < 256; y++) for (let x = 0; x < 256; x++) {
            const k = 4 * ((view.fpvBottomUp ? 255 - y : y) * 256 + x);
            const out = 3 * (256 * y + x);
            rgb[out] = rgba[k]; rgb[out + 1] = rgba[k + 1]; rgb[out + 2] = rgba[k + 2];
          }
          frames.push(rgb.toBase64());
        }
        rows.push({frames, time: state.sim_time_s, speed: state.robots[0].velocity.speed_mps});
      }
      return {rows, renderer: view.route, body: r.archetype_id, map, pose: fleet.snapshot().robots[0].pose_blender_m};
    } finally { view.dispose(); }
  });

  const clips = [0, 1, 2].map(i => capture.rows.map((row: any) => Buffer.from(row.frames[i], 'base64')));
  assert(clips[0].every((frame: Buffer, i: number) => frame.equals(clips[1][i])), 'A hidden chef leaked into the RGB observation');
  assert(capture.rows.at(-1).speed > .15, 'The approaching chassis must still be moving at the decision');
  assert(clips[0].every((frame: Buffer, i: number) => !frame.equals(clips[2][i])), 'Chef should be visible in every exposed frame');
  const digest = (frames: Buffer[]) => createHash('sha256').update(Buffer.concat(frames)).digest('hex');
  console.log(JSON.stringify({robot: capture.body, renderer: capture.renderer, checkpointSha256, empty: digest(clips[0]),
    hidden: digest(clips[1]), visible: digest(clips[2]), speed_mps: capture.rows.at(-1).speed}));

  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const pipe = await BadasPipe.start('nexar-hf');
  try {
    const outcomes = [];
    for (const clip of [clips[0], clips[2]]) {
      pipe.resetFrames();
      for (const [i, rgb] of clip.entries()) pipe.pushRgbFrame(rgb, capture.rows[i].time, capture.rows[i].speed);
      const deadline = performance.now() + 90_000;
      while (!pipe.latest && !pipe.error && performance.now() < deadline) await Bun.sleep(50);
      const p = pipe.latest;
      assert(!pipe.error && p?.speed_source === 'sensor', pipe.error ?? 'Checkpoint did not return a sensor-speed plan');
      assert(Math.abs(p.speed_mps - capture.rows.at(-1).speed) < 1e-5);
      const next = new CommissaryFleetController(capture.map);
      for (const peer of next.robots.slice(1)) next.removeRobot(peer.id);
      const r = next.robots[0]!;
      next.setRobotArchetype(r.id, capture.body);
      r.pose = {t: [7.362, 6.5, 0], q: quatFromRpy(0, 0, Math.PI / 2)}; r.yaw_rad = Math.PI / 2;
      next.setTaskPath(r.id, [[7.362, 10.5, 0]], 'Advance along central aisle');
      next.selectFocal(r.id);
      let state = next.snapshot();
      const idle = {source: 'idle', steering_rad: 0, speed_mps: 0, accel_mps2: 0, collision_risk: 0, frame_seq: 0, latency_ms: 0};
      for (let n = 0; n < 64; n++) state = next.step(1 / 32, idle);
      assert(Math.hypot(state.robots[0]!.pose_blender_m.x - capture.pose.x, state.robots[0]!.pose_blender_m.y - capture.pose.y) < 1e-6);
      for (let n = 0; n < 16; n++) state = next.step(1 / 32, cameraCommand(p, p.capture_time_s + n / 32));
      assert(state.engine_backend === 'rust-wasm-delassus-frob-lie');
      const body = state.robots[0]!;
      outcomes.push({source: p.model_source, mode: p.trajectory_best_mode, risk: p.collision_risk,
        navigation: body.wm_fusion.navigation_basis, control: p.control_plan[0], x: body.pose_blender_m.x,
        y: body.pose_blender_m.y, yaw: body.pose_blender_m.yaw});
    }
    const [empty, visible] = outcomes;
    const deltaM = Math.hypot(visible.x - empty.x, visible.y - empty.y);
    console.log(JSON.stringify({empty, visible, deltaM, deltaYaw: visible.yaw - empty.yaw}));
    assert.notDeepEqual(visible.control, empty.control, 'Seeing the chef did not change the selected control');
    assert(deltaM > .001, 'Selected controls must produce at least 1 mm of measured chassis separation');
  } finally {await pipe.close();}
} finally {await browser.close(); server.stop();}
