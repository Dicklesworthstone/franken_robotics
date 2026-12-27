import {expect, test} from 'bun:test';
import {Layers, Mesh, Quaternion, Raycaster, Vector3, type Material, type MeshPhysicalMaterial, type Object3D} from 'three';
import {materials} from './figures/three-kit';
import {GUIDE_LAYER, KitchenCadFleet} from './kitchen/body_mesh';
import {ARCHETYPE_CATALOG} from './kitchen/frankensim_physics';
import {CommissaryFleetController} from './kitchen/lie_fleet';

const crew = ['optimus', 'quad-arm'] as const;

test('the two service carriers render the landing selector materials under their own fleet markers', () => {
  const controller = new CommissaryFleetController(undefined, 'service');
  const robots = controller.snapshot().robots.filter(robot => crew.some(type => type === robot.archetype_id));
  const cad = new KitchenCadFleet();
  cad.sync(robots, robots[0]!.id, null, true);
  const catalog = materials();
  const signature = (m: MeshPhysicalMaterial) => [
    m.type, m.color.getHexString(), m.roughness, m.metalness, m.emissive.getHexString(),
    m.emissiveIntensity, m.clearcoat, m.clearcoatRoughness,
  ];
  for (const robot of robots) {
    const rig = cad.visuals.get(robot.id)!;
    const rendered = new Set<Material>();
    rig.modelRoot.traverseVisible(object => {
      if (object instanceof Mesh) {
        for (const material of Array.isArray(object.material) ? object.material : [object.material]) rendered.add(material);
      }
    });
    const used = new Set(rig.body.links.flatMap(link => link.parts.filter(part => !part.coarse).map(part => part.m)));
    expect(used.has('steel') && used.has('lens') && used.has('glow')).toBe(true);
    for (const material of used) {
      expect(rendered.has(rig.mats[material])).toBe(true);
      expect(signature(rig.mats[material] as MeshPhysicalMaterial)).toEqual(signature(catalog[material] as MeshPhysicalMaterial));
    }
    expect(rig.selectionMat.color.getHex()).toBe(rig.colorHex);
  }
  expect(new Set(robots.map(r => cad.visuals.get(r.id)!.colorHex)).size).toBe(2);
});

for (const archetype of crew) {
  test(archetype + ' BADAS eye stays on the left glass with its actual link through the accepted gait', () => {
    const controller = new CommissaryFleetController(undefined, 'service');
    const carrier = controller.robots.find(robot => robot.archetype_id === archetype)!;
    const id = carrier.id;
    controller.setTaskPath(id, [[carrier.pose.t[0], carrier.pose.t[1] + 1.5, 0]], 'turn into the aisle');
    const cad = new KitchenCadFleet();
    const mount = ARCHETYPE_CATALOG[archetype]!.eyeMount;
    const eye = new Vector3(), orientation = new Quaternion();
    const command = {collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, source: 'idle', frame_seq: 0, latency_ms: 0};
    let greatestGaze = 0;
    for (let step = 0; step < 20; step++) {
      const robot = controller.step(1 / 30, command).robots.find(entry => entry.id === id)!;
      cad.sync([robot], id, null, false);
      const rig = cad.visuals.get(id)!, link = rig.posed.find(p => p.link.name === mount.linkName)!;
      const lenses = link.link.parts.filter(p => p.m === 'lens' && !p.coarse);
      expect(lenses).toHaveLength(2);
      const left = lenses.find(p => p.p[2] < 0)!, right = lenses.find(p => p.p[2] > 0)!;
      const leftWorld = link.node.localToWorld(new Vector3(...left.p));
      const rightWorld = link.node.localToWorld(new Vector3(...right.p));
      expect(cad.readEyeCamera(id, eye, orientation)).toBe(true);
      expect(eye.distanceTo(leftWorld)).toBeLessThan(1e-8);
      expect(eye.distanceTo(rightWorld)).toBeCloseTo(right.p[2] - left.p[2], 8);
      const forward = new Vector3(0, 0, -1).applyQuaternion(orientation);
      const opticalAxis = new Vector3(Math.cos(mount.pitchRad), Math.sin(mount.pitchRad), 0).transformDirection(link.node.matrixWorld);
      expect(forward.distanceTo(opticalAxis)).toBeLessThan(1e-8);
      greatestGaze = Math.max(greatestGaze, Math.abs(robot.joints.mast_yaw_rad));
      if (step === 0 || step === 19) {
        const nearLens = new Raycaster(eye, forward, 0.04, 0.16);
        expect(nearLens.intersectObject(rig.modelRoot, true)).toHaveLength(0);
      }
    }
    expect(greatestGaze).toBeGreaterThan(0.01);
  });
}

test('all robot guide overlays including twistArrow children stay off layer 0 so onboard FPV cameras stay clean', () => {
  const controller = new CommissaryFleetController(undefined, 'service');
  const focalId = controller.robots[0]!.id;
  const pose = controller.robots[0]!.pose.t;
  controller.setTaskPath(focalId, [[pose[0] + 1.5, pose[1], 0]], 'drive forward for twistArrow');
  const idle = {collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, source: 'idle', frame_seq: 0, latency_ms: 0};
  let packet = controller.snapshot();
  for (let i = 0; i < 15; i++) packet = controller.step(1 / 30, idle);
  const focal = packet.robots.find(r => r.id === focalId)!;
  expect(Math.hypot(focal.velocity.linear_mps[0]!, focal.velocity.linear_mps[1]!)).toBeGreaterThan(0.03);

  const cad = new KitchenCadFleet();
  cad.sync(packet.robots, focalId, {
    frame_seq: 1,
    collision_risk: 0.2,
    risk_logit: -1.4,
    window_fill: 1,
    window_capacity: 16,
    steering_rad: 0,
    accel_mps2: 0,
    speed_mps: 0.5,
    latency_ms: 10,
    latent_norm: 1,
    latent_delta: 0.1,
    latent_summary: [0.5],
    latent_history: [1],
    patch_risk_16x16: [],
    model_source: 'test',
    candidate_trajectories: [
      {id: '0', accel_mps2: 0, kappa_inv_m: 0, steer_rad: 0, risk: 0.1, prob: 1, chosen: true, points: [[0.5, 0], [1.0, 0]]},
    ],
  }, true);

  const rig = cad.visuals.get(focalId)!;
  expect(rig.twistArrow.visible).toBe(true);
  expect(rig.twistArrow.children.length).toBeGreaterThanOrEqual(2);

  const onboardLayer = new Layers();
  onboardLayer.set(0);
  const guideLayer = new Layers();
  guideLayer.set(GUIDE_LAYER);

  const guides: Object3D[] = [
    rig.twistArrow,
    rig.frustumMesh,
    rig.selectionRing,
    rig.tractionRing,
    rig.desiredTriad,
    rig.goalBeacon,
    rig.routeRibbon,
    rig.lidarSweep,
    ...rig.wmArcRibbons.map(entry => entry.mesh),
  ];
  let checkedNodes = 0;
  for (const root of guides) {
    root.traverse((obj) => {
      checkedNodes++;
      expect(obj.layers.test(onboardLayer)).toBe(false);
      expect(obj.layers.test(guideLayer)).toBe(true);
    });
  }
  expect(checkedNodes).toBeGreaterThan(guides.length);

  // Confirm the physical robot meshes themselves remain visible to Layer-0 onboard cameras.
  let layer0RobotMeshes = 0;
  rig.modelRoot.traverse((obj) => {
    if (obj instanceof Mesh && obj.layers.test(onboardLayer)) layer0RobotMeshes++;
  });
  expect(layer0RobotMeshes).toBeGreaterThan(0);
});
