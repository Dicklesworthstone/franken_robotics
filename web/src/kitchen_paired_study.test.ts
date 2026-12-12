import {expect, test} from 'bun:test';
import {readFileSync} from 'node:fs';
import * as THREE from 'three';
import {NEGATIVE_CONTROL_SPEED_MPS, cameraCommand, negativeControlCommand} from './kitchen/weighted_camera';
import {APPEARANCE_RANGES, appearanceSettings, applySceneAppearance, applyViewAppearance, kelvinTint} from './kitchen/appearance';
import {KitchenCadFleet} from './kitchen/body_mesh';
import {CommissaryFleetController, manifestFromKitchenFiles, type FleetPacket} from './kitchen/lie_fleet';
import {patrolWorld} from './kitchen/patrol_world_family';
import {uncutFocalWorldRobot} from './kitchen/study_arms';
import {WORLD_ARCHETYPES, WorldFleet} from './kitchen/world_fleet';
import {worldRobotModels} from './kitchen/world_models';
import type {KitchenWorldBindings} from './kitchen/frankensim_world';

const asset = '../static/kitchen/assets/commissary_catering_3200';
const map = manifestFromKitchenFiles(await Bun.file(new URL(asset + '.site_metadata.json', import.meta.url)).json(),
  await Bun.file(new URL(asset + '.scene3d.v1.json', import.meta.url)).json());
async function bindings(): Promise<KitchenWorldBindings> {
  const pkg = new URL('../static/kitchen/world/', import.meta.url);
  const b = await import(new URL('frob_kitchen_world.js', pkg).href);
  b.initSync({module: new WebAssembly.Module(readFileSync(new URL('frob_kitchen_world_bg.wasm', pkg)))});
  return b as KitchenWorldBindings;
}
const IDLE = {collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, source: 'idle', frame_seq: 0, latency_ms: 0};

test('the world arm leaves only the focal world robot uncut by the scene; planar robots keep their cut', async () => {
  // A scene that refuses every proposed motion.
  const refuse = (a: FleetPacket) => new Map(a.robots.map(r => [r.id, 0]));
  async function run(arm: 'scene' | 'world-arm') {
    const fleet = new CommissaryFleetController(map, 'patrol', undefined, false, 'fixed-map', patrolWorld(7));
    const focal = fleet.addRobot('optimus');
    const world = new WorldFleet(await bindings(), worldRobotModels());
    fleet.useWorldPhysics(world);
    const seen: ReadonlyMap<string, number>[] = [];
    const accept = (a: FleetPacket, b: FleetPacket) => refuse(a);
    // Decided by the body, not by the world's roster: the world adds a robot at its first step, after acceptance.
    const wrapped = uncutFocalWorldRobot(accept, () => fleet.focal_robot,
      id => WORLD_ARCHETYPES.has(fleet.robots.find(r => r.id === id)!.archetype_id));
    fleet.setMotionAcceptance(arm === 'scene' ? accept : (a, b) => { const f = wrapped(a, b); seen.push(f); return f; },
      {coldRoomDoors: false, articulatedRobots: true, movingFixtures: false});
    const start = new Map(fleet.snapshot().robots.map(r => [r.id, [r.pose_blender_m.x, r.pose_blender_m.y]]));
    try {
      for (let i = 0; i < 96; i++) fleet.step(1 / 32, IDLE);
    } finally { world.dispose(); }
    const end = fleet.snapshot().robots;
    const moved = new Map(end.map(r => [r.id, Math.hypot(r.pose_blender_m.x - start.get(r.id)![0]!, r.pose_blender_m.y - start.get(r.id)![1]!)]));
    return {focal, moved, seen, standing: end.find(r => r.id === focal)!.joints.physics, peers: end.filter(r => r.id !== focal)};
  }
  const cut = await run('scene'), uncut = await run('world-arm');
  expect(cut.focal).toBe('optimus-01');
  expect(cut.standing).toBe('frankensim-world');
  expect(uncut.standing).toBe('frankensim-world');
  // The focal world robot: held in place by the scene's cut, walking its patrol with the cut removed.
  expect(cut.moved.get(cut.focal)!).toBeLessThan(.05);
  expect(uncut.moved.get(uncut.focal)!).toBeGreaterThan(.15);
  // The planar peers are cut alike in both arms: none moves, and the wrapper passed each its scene fraction.
  for (const peer of uncut.peers) {
    expect(peer.joints.physics).toBeUndefined();
    expect(uncut.moved.get(peer.id)!).toBe(0);
    expect(cut.moved.get(peer.id)!).toBe(0);
  }
  expect(uncut.seen.length).toBeGreaterThan(0);
  for (const fractions of uncut.seen) {
    expect(fractions.has(uncut.focal)).toBe(false);
    expect([...fractions.values()].every(f => f === 0)).toBe(true);
    expect(fractions.size).toBe(uncut.peers.length);
  }
});

test('the world arm wrapper keeps the cut of a focal robot not standing in the world', () => {
  const fractions = new Map([['optimus-01', .25], ['g1-01', .5]]);
  const wrapped = uncutFocalWorldRobot(() => fractions, () => 'optimus-01', () => false);
  expect(wrapped({} as FleetPacket, {} as FleetPacket)).toBe(fractions);
  const inWorld = uncutFocalWorldRobot(() => fractions, () => 'optimus-01', id => id === 'optimus-01');
  expect([...inWorld({} as FleetPacket, {} as FleetPacket)]).toEqual([['g1-01', .5]]);
  expect(fractions.get('optimus-01')).toBe(.25);
});

/** A trained reply whose 64-step plan brakes hard, with a high clip risk and a swerve. */
function trainedReply(captureS: number, frame = 16) {
  const plan = Array.from({length: 64}, (_, i) => ({accel_mps2: -1.5, curvature_inv_m: .4, steering_rad: .3,
    target_speed_mps: Math.max(0, .4 - .15 * i)}));
  return {frame_seq: frame, collision_risk: .9, risk_logit: 2.2, steering_rad: .3, accel_mps2: -1.5, speed_mps: .4,
    speed_source: 'sensor', control_plan: plan, capture_time_s: captureS, latency_ms: 30, model_source: 'badas3-webgpu',
    window_fill: 16, window_capacity: 16, latent_norm: 1, latent_delta: 0, latent_summary: [], latent_history: [],
    patch_risk_16x16: [], candidate_trajectories: [], mode_probabilities: [1, 0, 0, 0, 0, 0]} as any;
}

test('the negative control replaces each trained reply on its own schedule with full speed and no risk', () => {
  expect(negativeControlCommand(null, 3)).toEqual(cameraCommand(null, 3));
  const reply = trainedReply(1.875);
  // Before the exposure and after the plan's 6.4 s it is idle, exactly when the applied reply would be.
  for (const t of [1.8, 1.875 + 6.4]) {
    expect(cameraCommand(reply, t).source).toBe('idle');
    expect(negativeControlCommand(reply, t)).toEqual(cameraCommand(reply, t));
  }
  for (const t of [1.875, 2.5, 8.2]) {
    const applied = cameraCommand(reply, t), control = negativeControlCommand(reply, t);
    expect(applied.source).toBe('badas3-webgpu');
    expect(control).toEqual({collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: NEGATIVE_CONTROL_SPEED_MPS,
      source: 'negative-control', frame_seq: applied.frame_seq, latency_ms: applied.latency_ms});
  }
});

test('appearance is off unless asked for, and refused outside its declared ranges', () => {
  expect(appearanceSettings(new URLSearchParams())).toBeNull();
  expect(appearanceSettings(new URLSearchParams('appearance_light_scale=1&appearance_kelvin=6500'))).toBeNull();
  expect(appearanceSettings(new URLSearchParams('appearance_kelvin=3200&appearance_exposure_ev=-.5')))
    .toEqual({light_scale: 1, kelvin: 3200, exposure_ev: -.5, albedo_scale: 1});
  for (const [key, [lo, hi]] of Object.entries(APPEARANCE_RANGES)) {
    for (const bad of [String(lo - 1e-3), String(hi + 1e-3), '', 'x']) {
      expect(() => appearanceSettings(new URLSearchParams(`appearance_${key}=${bad}`))).toThrow(`appearance_${key}`);
    }
  }
});

test('colour temperature tints lights warm or cool and leaves the reference white alone', () => {
  expect(kelvinTint(6500)).toEqual([1, 1, 1]);
  const warm = kelvinTint(3200), cool = kelvinTint(9000);
  expect(warm[0]).toBe(1);
  expect(warm[2]).toBeLessThan(.7);
  expect(cool[2]).toBe(1);
  expect(cool[0]).toBeLessThan(.95);
});

test('a scene appearance level scales every light and material once, and the view keeps one scale', () => {
  const scene = new THREE.Scene();
  const hemi = new THREE.HemisphereLight(0xffffff, 0x808080, .5), key = new THREE.DirectionalLight(0xffffff, 1.2);
  const shared = new THREE.MeshStandardMaterial({color: new THREE.Color(.5, .6, .9)});
  const own = new THREE.MeshStandardMaterial({color: new THREE.Color(.2, .2, .2)});
  const box = new THREE.BoxGeometry();
  scene.add(hemi, key, new THREE.Mesh(box, shared), new THREE.Mesh(box, shared), new THREE.Mesh(box, [own, shared]));
  const level = {light_scale: 2, kelvin: 3200, exposure_ev: -1, albedo_scale: 1.2};
  expect(applySceneAppearance(scene, level)).toEqual({lights: 2, materials: 2});
  const [r, g, b] = kelvinTint(3200);
  expect(key.intensity).toBeCloseTo(2.4, 12);
  expect(hemi.intensity).toBeCloseTo(1, 12);
  expect(key.color.toArray()).toEqual([r, g, b]);
  expect(hemi.groundColor.b).toBeCloseTo(new THREE.Color(0x808080).b * b, 12);
  // Scaled once although three meshes share it; a channel is capped at white.
  expect(shared.color.toArray().map(v => +v.toFixed(12))).toEqual([.6, .72, 1]);
  expect(own.color.r).toBeCloseTo(.24, 12);
  scene.environmentIntensity = .55;
  const renderer = {toneMappingExposure: .82};
  applyViewAppearance(scene, renderer, level);
  expect(scene.environmentIntensity).toBeCloseTo(1.1, 12);
  expect(renderer.toneMappingExposure).toBeCloseTo(.41, 12);
  // A fallback renderer that kept the scene's environment does not scale it again; a new renderer gets its exposure.
  const fallback = {toneMappingExposure: .82};
  applyViewAppearance(scene, fallback, level);
  expect(scene.environmentIntensity).toBeCloseTo(1.1, 12);
  expect(fallback.toneMappingExposure).toBeCloseTo(.41, 12);
  // A fallback that reset the environment to its authored value is scaled from that value.
  scene.environmentIntensity = .55;
  applyViewAppearance(scene, {toneMappingExposure: .82}, level);
  expect(scene.environmentIntensity).toBeCloseTo(1.1, 12);
});

test('the controller ignores risk for the negative control only, so it drives at the maximum allowed speed', () => {
  function travel(source: string, risk: number) {
    const fleet = new CommissaryFleetController(map, 'patrol', undefined, false, 'fixed-map', patrolWorld(7));
    const id = fleet.addRobot('optimus');
    const start = fleet.snapshot().robots.find(r => r.id === id)!.pose_blender_m;
    const input = {collision_risk: risk, steering_rad: 0, accel_mps2: 0, speed_mps: NEGATIVE_CONTROL_SPEED_MPS, source,
      frame_seq: 16, latency_ms: 0};
    let peak = 0;
    for (let i = 0; i < 64; i++) {
      const body = fleet.step(1 / 32, IDLE, new Map([[id, input]])).robots.find(r => r.id === id)!;
      peak = Math.max(peak, body.velocity.speed_mps);
    }
    const end = fleet.snapshot().robots.find(r => r.id === id)!.pose_blender_m;
    return {moved: Math.hypot(end.x - start.x, end.y - start.y), peak};
  }
  const control = travel('negative-control', .9), cautious = travel('synthetic-camera', .9), calm = travel('synthetic-camera', 0);
  // A high risk slows any other camera input; the negative control is not slowed by it.
  expect(control.moved).toBeGreaterThan(cautious.moved * 1.5);
  expect(control.moved).toBeGreaterThanOrEqual(calm.moved - 1e-9);
  expect(travel('negative-control', 0)).toEqual(control);
});

test('two loads of the page paint the same equipment, so a seeded camera can repeat its images', async () => {
  // Each stroke, with the fill it was drawn in, on every canvas a griddle paints while it is built.
  async function paint(load: string) {
    const strokes: string[] = [], host = globalThis as {document?: unknown}, before = host.document;
    const context = () => {
      const state: Record<string, unknown> = {};
      const gradient = {addColorStop() {}};
      return new Proxy(state, {
        get: (_, k) => k in state ? state[k as string] : (...args: unknown[]) => {
          if (k === 'fillRect') strokes.push(`${args.join(',')} ${state.fillStyle}`);
          return k === 'getImageData' || k === 'createImageData' ? {data: new Uint8ClampedArray(4 * Number(args.at(-2)) * Number(args.at(-1)))}
            : k === 'measureText' ? {width: 10} : gradient;
        },
        set: (_, k, v) => { state[k as string] = v; return true; },
      });
    };
    host.document = {createElement: () => { const c = context(); return {width: 0, height: 0, getContext: () => c}; }};
    try {
      const fixtures = await import(`../static/kitchen/fixtures/kitchen_web_models.mjs?load=${load}`);
      fixtures.buildFixture('NSF-GRIDDLE-48', {w: 1.22, d: .8, h: .4}, 2);
    } finally { host.document = before; }
    return strokes;
  }
  const first = await paint('1'), second = await paint('2');
  // The brushing of the control dials: 900 translucent strokes on each of six.
  expect(first.filter(s => /,254,1 rgba\(255,255,255,/.test(s)).length).toBe(5400);
  expect(new Set(first).size).toBeGreaterThan(5000);
  expect(second).toEqual(first);
});

test('a wet streak the cameras see is laid and fades on the simulated clock, however often the page draws', () => {
  const packet = new CommissaryFleetController(map, 'patrol', undefined, false, 'fixed-map', patrolWorld(1)).snapshot();
  const robots = structuredClone(packet.robots), slipping = robots[0]!;
  slipping.mechanics.contact.slip_ratio = .2;
  slipping.velocity.speed_mps = .5;
  // Each streak's length (the instance's third axis), for the slots in use.
  const lengths = (cad: KitchenCadFleet) => {
    const mesh = cad.group.children.find((o): o is THREE.InstancedMesh => o instanceof THREE.InstancedMesh && o.count === 96)!;
    const m = new THREE.Matrix4(), out: number[] = [];
    for (let i = 0; i < mesh.count; i++) {
      mesh.getMatrixAt(i, m);
      const z = new THREE.Vector3().setFromMatrixColumn(m, 2).length();
      if (z > .01) out.push(+z.toFixed(6)); // The instance matrices are 32-bit.
    }
    return out;
  };
  /** Pose at t = 1 s, then every 1/32 s to 2 s, with `draws` redraws of each pose. */
  function run(draws: number) {
    const cad = new KitchenCadFleet(), at: number[][] = [];
    for (let k = 32; k <= 64; k++) {
      // A collision trial at a proposed pose carries no clock: it lays nothing and fades nothing.
      cad.sync(robots, slipping.id, null, false);
      for (let d = 0; d < draws; d++) cad.sync(robots, slipping.id, null, false, false, k / 32);
      at.push(lengths(cad));
    }
    return {cad, at};
  }
  const once = run(1), often = run(7);
  expect(once.at[0]).toEqual([1, 1]);
  expect(often.at).toEqual(once.at);
  // One simulated second later the standing robot's two streaks have faded by the same 0.27.
  expect(once.at.at(-1)).toEqual([.73, .73]);
  // A reset takes the clock back: the old streaks go, and the slip lays new ones at once.
  once.cad.sync(robots, slipping.id, null, false, false, 0);
  expect(lengths(once.cad)).toEqual([1, 1]);
  const dry = structuredClone(robots);
  dry[0]!.mechanics.contact.slip_ratio = 0;
  once.cad.sync(dry, slipping.id, null, false, false, 5);
  expect(lengths(once.cad)).toEqual([]);
});
