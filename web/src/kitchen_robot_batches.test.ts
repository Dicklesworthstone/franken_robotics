import {expect, test} from 'bun:test';
import {
  BoxGeometry, BufferGeometry, Group, InstancedMesh, Matrix3, Matrix4, Mesh, MeshStandardMaterial,
  Quaternion, Raycaster, Vector3,
} from 'three';
import {KitchenCadFleet} from './kitchen/body_mesh';
import {ARCHETYPE_LIST} from './kitchen/frankensim_physics';
import {CommissaryFleetController} from './kitchen/lie_fleet';
import {instanceRobotMeshes} from './kitchen/robot_batches';
import {makers} from './figures/bodies';
import * as drawingKit from './figures/three-kit';

const command = {
  collision_risk: 0.12, steering_rad: 0.09, accel_mps2: 0.2, speed_mps: 0.83,
  source: 'idle', frame_seq: 0, latency_ms: 0,
};

function compareGeometry(a: BufferGeometry, b: BufferGeometry) {
  expect(Boolean(a.index)).toBe(Boolean(b.index));
  const names = Object.keys(a.attributes).sort();
  expect(names).toEqual(Object.keys(b.attributes).sort());
  for (const name of [...names, '$index']) {
    const left = name === '$index' ? a.index : a.getAttribute(name);
    const right = name === '$index' ? b.index : b.getAttribute(name);
    if (!left || !right) continue;
    expect([left.count, left.normalized, left.itemSize, left.array.constructor.name]).toEqual(
      [right.count, right.normalized, right.itemSize, right.array.constructor.name]);
    const original = Buffer.from(right.array.buffer, right.array.byteOffset, right.array.byteLength);
    const instanced = Buffer.from(left.array.buffer, left.array.byteOffset, left.array.byteLength);
    expect(instanced.equals(original)).toBe(true);
  }
}

function triangleCount(root: Group) {
  let result = 0;
  root.traverseVisible(mesh => {
    if (mesh instanceof Mesh) {
      const vertices = mesh.geometry.index?.count ?? mesh.geometry.getAttribute('position').count;
      result += vertices / 3 * (mesh instanceof InstancedMesh ? mesh.count : 1);
    }
  });
  return result;
}

function pickRay(mesh: Mesh) {
  const geometry = mesh.geometry;
  const vertices = geometry.index?.count ?? geometry.getAttribute('position').count;
  for (let i = 0; i < vertices; i += 3) {
    const point = (j: number) => mesh.localToWorld(mesh.getVertexPosition(geometry.index?.getX(j) ?? j, new Vector3()));
    const a = point(i), b = point(i + 1), c = point(i + 2);
    const normal = b.clone().sub(a).cross(c.clone().sub(a));
    if (normal.lengthSq() < 1e-14) continue;
    normal.normalize();
    const center = a.clone().add(b).add(c).multiplyScalar(1 / 3);
    return new Raycaster(center.addScaledVector(normal, 0.02), normal.negate());
  }
  throw new Error('Expected at least one non-degenerate CAD triangle');
}

test('different UVs, indices, materials and draw states keep their original mesh', () => {
  const root = new Group();
  const base = new BoxGeometry(1, 1, 1);
  base.clearGroups();
  const material = new MeshStandardMaterial();
  const source = new Mesh(base, material);
  const duplicate = new Mesh(base.clone(), material);
  const uv = new Mesh(base.clone(), material);
  const attributes = uv.geometry.getAttribute('uv');
  attributes.setX(0, attributes.getX(0) + 0.125);
  const indices = new Mesh(base.clone(), material);
  const index = indices.geometry.index;
  if (!index) throw new Error('The box must have an index for the changed-index control');
  index.setX(0, index.getX(1));
  const otherMaterial = new Mesh(base.clone(), material.clone());
  const otherState = new Mesh(base.clone(), material);
  otherState.castShadow = true;
  root.add(source, duplicate, uv, indices, otherMaterial, otherState);
  const batch = instanceRobotMeshes(root);
  expect(batch.groups).toHaveLength(1);
  const group = batch.groups[0];
  if (!group) throw new Error('No group for the two identical boxes');
  expect(group.members).toEqual([source, duplicate]);
  expect([uv, indices, otherMaterial, otherState].every(mesh => mesh.visible)).toBe(true);
  // A new pose must update only the moving member, even with identical CAD.
  const instances = group.mesh;
  batch.update();
  const first = new Matrix4(), second = new Matrix4();
  instances.getMatrixAt(0, first);
  duplicate.position.set(0.25, -0.5, 1);
  batch.update();
  instances.getMatrixAt(0, second);
  expect(second.elements).toEqual(first.elements);
  instances.getMatrixAt(1, second);
  expect(second.elements).toEqual(duplicate.matrix.elements);
  batch.dispose();
  for (const mesh of [source, duplicate, uv, indices, otherMaterial, otherState]) mesh.geometry.dispose();
  otherMaterial.material.dispose();
  material.dispose();
});

for (const spec of ARCHETYPE_LIST) test(`instanced ${spec.id} retains its animated CAD, camera and picking`, async () => {
  if (spec.id === 'g1') {
    const {MeshoptDecoder} = await import('three/examples/jsm/libs/meshopt_decoder.module.js');
    await MeshoptDecoder.ready;
    const bytes = await Bun.file(new URL('../static/figures/g1.bin', import.meta.url)).arrayBuffer();
    // Exercise the actual packed link meshes rather than the temporary loading geometry.
    if (!('addPack' in drawingKit) || typeof drawingKit.addPack !== 'function' ||
        !('meshesReady' in drawingKit) || typeof drawingKit.meshesReady !== 'function') {
      throw new Error('The registered G1 requires the mesh-pack drawing kit');
    }
    drawingKit.addPack('g1', new Uint8Array(bytes), MeshoptDecoder);
    expect(drawingKit.meshesReady(makers[spec.id]!(false))).toBe(true);
  }
  const physics = new CommissaryFleetController();
  const id = physics.robots[0]?.id;
  if (!id) throw new Error(`No robot to pose for ${spec.id}`);
  physics.setRobotArchetype(id, spec.id);
  let packet = physics.snapshot().robots.find(robot => robot.id === id)!;
  const raw = new KitchenCadFleet();
  const fleet = new KitchenCadFleet();
  raw.sync([packet], id, null, false);
  fleet.sync([packet], id, null, false);
  const original = raw.visuals.get(id)!;
  const rig = fleet.visuals.get(id)!;
  expect(rig.modelRoot).not.toBe(original.modelRoot);
  expect(rig.rigidInstances).not.toBe(original.rigidInstances);
  // Restore every original on an independent rig. Both rigs receive the same live physics packets.
  for (const {mesh, members} of original.rigidInstances.groups) {
    original.modelRoot.remove(mesh);
    for (const member of members) member.visible = true;
  }
  for (const {mesh, members} of original.rigidInstances.articulated) {
    original.modelRoot.remove(mesh);
    for (const member of members) member.visible = true;
  }
  const groups = rig.rigidInstances.groups;
  if (['ackermann', 'mecanum', 'quad-mammal', 'optimus'].includes(spec.id)) {
    expect(groups.reduce((saved, group) => saved + group.members.length - 1, 0)).toBeGreaterThan(10);
  }
  expect(triangleCount(rig.modelRoot)).toBe(triangleCount(original.modelRoot));
  const pickTarget = groups[0]?.members[0] ?? rig.modelRoot.getObjectByProperty('isMesh', true) as Mesh | undefined;
  expect(pickTarget).toBeDefined();
  for (const {mesh, members} of groups) {
    expect(mesh.count).toBe(members.length);
    for (const member of members) {
      compareGeometry(mesh.geometry, member.geometry);
      expect(mesh.material).toBe(member.material);
      expect([mesh.castShadow, mesh.receiveShadow, mesh.layers.mask, mesh.renderOrder]).toEqual(
        [member.castShadow, member.receiveShadow, member.layers.mask, member.renderOrder]);
    }
  }

  for (let pose = 0; pose < 3; pose++) {
    if (pose) packet = physics.step(0.14, command).robots.find(robot => robot.id === id)!;
    raw.sync([packet], id, null, false);
    fleet.sync([packet], id, null, false);
    raw.group.updateMatrixWorld(true);
    fleet.group.updateMatrixWorld(true);
    const eye = new Vector3(), originalEye = new Vector3();
    const gaze = new Quaternion(), originalGaze = new Quaternion();
    expect(raw.readEyeCamera(id, originalEye, originalGaze)).toBe(true);
    expect(fleet.readEyeCamera(id, eye, gaze)).toBe(true);
    expect(eye.distanceTo(originalEye)).toBeLessThan(1e-9);
    expect(1 - Math.abs(gaze.dot(originalGaze))).toBeLessThan(1e-9);
    const ray = pickRay(pickTarget!);
    const reference = ray.intersectObject(original.modelRoot, true)[0];
    const actual = ray.intersectObject(rig.modelRoot, true)[0];
    expect(reference).toBeDefined();
    expect(actual).toBeDefined();
    if (!reference || !actual) throw new Error(`No picking hit for ${spec.id} pose ${pose}`);
    expect(actual.distance).toBeCloseTo(reference.distance, 7);
    expect(actual.object.userData.robotId).toBe(id);

    for (const {mesh, members} of rig.rigidInstances.articulated) {
      let offset = 0;
      const bound = mesh.boundingSphere;
      if (!bound) throw new Error(`Missing articulated bound for ${spec.id} pose ${pose}`);
      for (const [slot, source] of members.entries()) {
        expect(mesh.material).toBe(source.material);
        const positions = source.geometry.getAttribute('position'), normals = source.geometry.getAttribute('normal');
        const bone = mesh.skeleton.bones[slot], inverse = mesh.skeleton.boneInverses[slot];
        if (!bone || !inverse) throw new Error(`Missing ${spec.id} bone or inverse at slot ${slot}`);
        const boneMatrix = bone.matrixWorld.clone().multiply(inverse);
        for (const vertex of [0, Math.floor(positions.count / 2), positions.count - 1]) {
          const dst = mesh.getVertexPosition(offset + vertex, new Vector3());
          const original = source.localToWorld(source.getVertexPosition(vertex, new Vector3()));
          expect(bound.distanceToPoint(dst)).toBeLessThan(1e-5);
          expect(mesh.localToWorld(dst).distanceTo(original)).toBeLessThan(3e-6);
          const srcNormal = new Vector3().fromBufferAttribute(normals, vertex)
            .applyNormalMatrix(new Matrix3().getNormalMatrix(source.matrixWorld));
          const renderedNormal = new Vector3().fromBufferAttribute(mesh.geometry.getAttribute('normal'), offset + vertex)
            .transformDirection(boneMatrix).applyNormalMatrix(new Matrix3().getNormalMatrix(mesh.matrixWorld));
          expect(renderedNormal.distanceTo(srcNormal)).toBeLessThan(3e-6);
        }
        offset += positions.count;
      }
      expect(offset).toBe(mesh.geometry.getAttribute('position').count);
    }
    for (const {mesh, members} of groups) {
      for (const [slot, member] of members.entries()) {
        const instance = new Matrix4();
        mesh.getMatrixAt(slot, instance);
        instance.premultiply(mesh.matrixWorld);
        let maxError = 0;
        for (let i = 0; i < 16; i++) maxError = Math.max(maxError, Math.abs(instance.elements[i]! - member.matrixWorld.elements[i]!));
        expect(maxError).toBeLessThan(3e-6);
        const normal = new Vector3().fromBufferAttribute(member.geometry.getAttribute('normal'), 0);
        const transformed = normal.clone().applyNormalMatrix(new Matrix3().getNormalMatrix(instance));
        const baseline = normal.applyNormalMatrix(new Matrix3().getNormalMatrix(member.matrixWorld));
        expect(transformed.distanceTo(baseline)).toBeLessThan(1e-6);
      }
    }
    const versions = groups.map(({mesh}) => mesh.instanceMatrix.version);
    rig.rigidInstances.update();
    expect(groups.map(({mesh}) => mesh.instanceMatrix.version)).toEqual(versions);
  }
  raw.sync([], id, null, false);
  fleet.sync([], id, null, false);
  expect(raw.visuals.size).toBe(0);
  expect(fleet.visuals.size).toBe(0);
});
