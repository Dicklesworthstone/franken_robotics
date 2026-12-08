import {expect, test} from 'bun:test';
import {
  Box3, BoxGeometry, BufferAttribute, BufferGeometry, DynamicDrawUsage, Group, InstancedMesh,
  IntType, Mesh, MeshPhysicalMaterial, MeshStandardMaterial, Raycaster, SkinnedMesh, Vector3, type Object3D,
} from 'three';
import {GLTFLoader} from 'three/examples/jsm/loaders/GLTFLoader.js';
import {batchStaticMeshes, shareEquipmentChassisBuffers} from './kitchen/static_meshes';

function chassisTriangle() {
  const geometry = new BufferGeometry();
  const positions = new Float32Array([99, 0,0,0, 1,0,0, 0,1,0, 99]);
  geometry.setAttribute('position', new BufferAttribute(positions.subarray(1, 10), 3));
  geometry.setAttribute('color', new BufferAttribute(new Uint8Array([3, 7, 13]), 1, true));
  geometry.setIndex([0, 1, 2]);
  return geometry;
}

function appliance(group: Group, family = 'range') {
  return {family, built: {group}};
}

test('identical rigid appliance doors share native geometry allocations while turning on independent pivots', () => {
  const a = new Mesh(chassisTriangle()), b = new Mesh(chassisTriangle());
  const hingeA = new Group().add(a), hingeB = new Group().add(b);
  for (const mesh of [a, b]) { mesh.geometry.computeBoundingSphere(); mesh.geometry.computeBoundingBox(); }
  const installed = [hingeA, hingeB].map(hinge => ({family: 'combi', built: {
    group: new Group().add(hinge), joints: new Map([['cavity_door', hinge]]),
  }}));
  expect(a.geometry).not.toBe(b.geometry);
  shareEquipmentChassisBuffers(installed);
  expect(a.geometry).toBe(b.geometry);
  hingeB.rotation.y = Math.PI / 2;
  const tip = new Vector3(1, 0, 0);
  expect(a.localToWorld(tip.clone()).distanceTo(new Vector3(1, 0, 0))).toBeCloseTo(0);
  expect(b.localToWorld(tip.clone()).distanceTo(new Vector3(0, 0, -1))).toBeCloseTo(0);
});

test('fixed appliance installs share immutable vertex and index bytes while retaining their own poses, bounds and picking', () => {
  const a = new Mesh(chassisTriangle(), new MeshStandardMaterial());
  const b = new Mesh(chassisTriangle(), new MeshStandardMaterial());
  const geometry = b.geometry, material = b.material;
  a.geometry.computeBoundingSphere();
  geometry.computeBoundingSphere();
  geometry.boundingSphere!.radius += 0.1;
  const bounds = geometry.boundingSphere;
  b.position.set(3, 4, 5);
  const fixtures = [appliance(new Group().add(a)), appliance(new Group().add(b))];
  const ray = new Raycaster(new Vector3(3.2, 4.2, 7), new Vector3(0, 0, -1));
  b.updateWorldMatrix(true, false);
  const distance = ray.intersectObject(b)[0]!.distance;
  expect(geometry.getAttribute('position')).not.toBe(a.geometry.getAttribute('position'));
  shareEquipmentChassisBuffers(fixtures);
  shareEquipmentChassisBuffers(fixtures);
  expect(b.geometry).toBe(geometry);
  expect(b.geometry).not.toBe(a.geometry);
  expect(b.material).toBe(material);
  expect(b.geometry.boundingSphere).toBe(bounds);
  expect(bounds!.radius).toBeCloseTo(a.geometry.boundingSphere!.radius + 0.1);
  expect(b.geometry.getAttribute('position')).toBe(a.geometry.getAttribute('position'));
  expect(b.geometry.getAttribute('color')).toBe(a.geometry.getAttribute('color'));
  expect(b.geometry.index).toBe(a.geometry.index);
  const after = ray.intersectObject(b)[0]!;
  expect(after.object).toBe(b);
  expect(after.distance).toBe(distance);
});

test('a matching byte count cannot alias differing positions, custom attributes, index order, type or normalization', () => {
  const mutations: Array<(g: BufferGeometry) => void> = [
    g => { g.getAttribute('position').setX(1, 2); },
    g => { g.getAttribute('color').setX(2, 0); },
    g => { g.setIndex([0, 2, 1]); },
    g => { g.setAttribute('color', new BufferAttribute(new Int8Array([3, 7, 13]), 1, true)); },
    g => { g.getAttribute('color').normalized = false; },
    g => { (g.getAttribute('color') as BufferAttribute).gpuType = IntType; },
    g => { g.setAttribute('paint', g.getAttribute('color')); g.deleteAttribute('color'); },
  ];
  for (const mutate of mutations) {
    const source = chassisTriangle(), different = chassisTriangle(), equal = new Mesh(chassisTriangle());
    mutate(different);
    const original = different.getAttribute('position'), index = different.index;
    const edited = new Mesh(different);
    shareEquipmentChassisBuffers([appliance(new Group().add(new Mesh(source), edited, equal))]);
    expect(edited.geometry).toBe(different);
    expect(different.getAttribute('position')).toBe(original);
    expect(different.index).toBe(index);
    expect(equal.geometry).toBe(source);
  }
});

test('grouped, ranged, morphing, mutable and malformed appliance buffers keep independent storage', () => {
  const excluded: Array<(g: BufferGeometry) => void> = [
    g => { g.addGroup(0, 3, 0); },
    g => { g.setDrawRange(1, 2); },
    g => { g.morphAttributes.position = [g.getAttribute('position') as BufferAttribute]; },
    g => { (g.getAttribute('color') as BufferAttribute).setUsage(DynamicDrawUsage); },
    g => { (g.getAttribute('color') as BufferAttribute).addUpdateRange(0, 1); },
    g => { g.getAttribute('position').needsUpdate = true; },
    g => { (g.getAttribute('color') as BufferAttribute).onUpload(() => {}); },
    g => { g.setAttribute('color', new BufferAttribute(new Float32Array(5), 2)); },
    g => { g.setAttribute('color', new BufferAttribute(new Float32Array(6), 1)); },
    g => { g.setIndex([0, 1, 3]); },
  ];
  for (const change of excluded) {
    const source = chassisTriangle(), copy = chassisTriangle();
    change(source);
    change(copy);
    const vertex = copy.getAttribute('position'), index = copy.index;
    shareEquipmentChassisBuffers([appliance(new Group().add(new Mesh(source), new Mesh(copy)))]);
    expect(copy.getAttribute('position')).toBe(vertex);
    expect(copy.index).toBe(index);
  }
});

test('unregistered moving groups, instanced and skinned meshes, screens and other equipment families keep their storage', () => {
  const source = new Mesh(chassisTriangle());
  const joint = new Mesh(chassisTriangle()), other = new Mesh(chassisTriangle());
  const instanced = new InstancedMesh(chassisTriangle(), source.material, 1);
  const skinned = new SkinnedMesh(chassisTriangle());
  const wet = new Mesh(chassisTriangle(), new MeshStandardMaterial({transparent: true}));
  const display = new Mesh(chassisTriangle());
  display.name = 'screen';
  const retained = [joint, other, instanced, skinned, wet, display].map(m => m.geometry.index);
  shareEquipmentChassisBuffers([
    appliance(new Group().add(source, new Group().add(joint), instanced, skinned, wet, display)),
    appliance(new Group().add(other), 'worktable'),
  ]);
  for (const [i, mesh] of [joint, other, instanced, skinned, wet, display].entries()) {
    expect(mesh.geometry.index).toBe(retained[i]!);
    expect(mesh.geometry.index).not.toBe(source.geometry.index);
  }
});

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
