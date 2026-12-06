import {expect, test} from 'bun:test';
import {Box3, BoxGeometry, Group, Mesh, MeshPhysicalMaterial, MeshStandardMaterial, Raycaster, Vector3, type Object3D} from 'three';
import {GLTFLoader} from 'three/examples/jsm/loaders/GLTFLoader.js';
import {batchStaticMeshes} from './kitchen/static_meshes';

function drawn(root: Object3D) {
  const meshes: Mesh[] = [];
  root.traverseVisible(node => { if (node instanceof Mesh) meshes.push(node); });
  return meshes;
}

test('static batches preserve posed surfaces and leave articulated, reflected and translucent parts separate', () => {
  const model = new Group();
  model.position.set(4, 1, -6);
  model.rotation.y = 0.3;
  const material = new MeshStandardMaterial();
  const box = new BoxGeometry(0.5, 1, 0.25);
  const a = new Mesh(box, material);
  const b = new Mesh(box, material);
  b.position.x = 1.5;
  b.rotation.y = 0.23;
  const hinge = new Group();
  const leaf = new Mesh(box, material);
  hinge.add(leaf);
  const glass = new Mesh(box, new MeshStandardMaterial({transparent: true, opacity: 0.5}));
  const reflected = new Mesh(box, material);
  reflected.scale.x = -1;
  model.add(a, b, hinge, glass, reflected);
  model.updateMatrixWorld(true);
  const before = new Box3().setFromObject(a).union(new Box3().setFromObject(b));
  expect(batchStaticMeshes(model, [hinge])).toBe(1);
  const baked = drawn(model).find(mesh => mesh !== leaf && mesh !== glass && mesh !== reflected)!;
  // Exact vertex bounds handle a rotated child under the transformed parent.
  const expected = new Box3().setFromObject(a, true).union(new Box3().setFromObject(b, true));
  const bounds = new Box3().setFromObject(baked, true);
  expect(bounds.min.distanceTo(expected.min)).toBeLessThan(1e-6);
  expect(bounds.max.distanceTo(expected.max)).toBeLessThan(1e-6);
  expect(before.containsPoint(bounds.getCenter(new Vector3()))).toBe(true);
  expect(drawn(model)).toContain(leaf);
  expect(drawn(model)).toContain(glass);
  expect(drawn(model)).toContain(reflected);
});

test('brushed fixtures keep the original per-object tangent frame used by the renderer', () => {
  const hall = new Group();
  const sheet = new BoxGeometry(1, 1, 0.03);
  const brushed = new MeshPhysicalMaterial({anisotropy: 0.65});
  const side = new Mesh(sheet, brushed);
  const door = new Mesh(sheet, brushed);
  door.position.z = 0.3;
  hall.add(side, door);
  expect(batchStaticMeshes(hall)).toBe(0);
  expect(drawn(hall)).toEqual([side, door]);
});

test('shipped commissary geometry reduces draw calls with identical triangle counts and sightlines', async () => {
  const bytes = await Bun.file(new URL('../static/kitchen/assets/commissary_catering_3200.glb', import.meta.url)).arrayBuffer();
  const {scene} = await new GLTFLoader().parseAsync(bytes, '');
  scene.updateMatrixWorld(true);
  const doors = ['fx_combi_rollin_1_cavity_door', 'fx_walkin_cooler_14x16_cam_door'].map(name => scene.getObjectByName(name)!);
  expect(doors.every(Boolean)).toBe(true);
  const bounds = new Box3().setFromObject(scene);
  const paths: Raycaster[] = [];
  for (let z = 1; z < 9; z++) {
    for (let x = 1; x < 9; x++) {
      const origin = bounds.min.clone().lerp(bounds.max, 0.5);
      origin.x = bounds.min.x + (bounds.max.x - bounds.min.x) * (x / 9);
      origin.z = bounds.min.z + (bounds.max.z - bounds.min.z) * (z / 9);
      paths.push(new Raycaster(origin, new Vector3(1, -0.13, 0.31).normalize()));
    }
  }
  const before = drawn(scene);
  const triangles = (meshes: Mesh[]) => meshes.reduce((count, mesh) =>
    count + (mesh.geometry.index?.count ?? mesh.geometry.getAttribute('position').count) / 3, 0);
  const hit = (ray: Raycaster, meshes: Mesh[]) => ray.intersectObjects(meshes, false)[0];
  const reference = paths.map(ray => hit(ray, before));
  expect(reference.filter(Boolean).length).toBeGreaterThan(24);
  const saved = batchStaticMeshes(scene, doors);
  scene.updateMatrixWorld(true);
  const after = drawn(scene);
  expect(saved).toBeGreaterThan(80);
  expect(after.length).toBe(before.length - saved);
  expect(triangles(after)).toBe(triangles(before));
  for (const [i, ray] of paths.entries()) {
    const expected = reference[i];
    const actual = hit(ray, after);
    expect(Boolean(actual)).toBe(Boolean(expected));
    if (actual && expected) {
      expect(actual.distance).toBeCloseTo(expected.distance, 4);
      expect((actual.object as Mesh).material).toBe((expected.object as Mesh).material);
    }
  }
});
