import {BufferGeometry, Matrix4, Mesh, Object3D, Vector3} from 'three';
import {mergeGeometries} from 'three/examples/jsm/utils/BufferGeometryUtils.js';

/** Bake stationary opaque kitchen primitives into material batches, keeping moving subtrees and sightline culling. */
export function batchStaticMeshes(root: Object3D, movingRoots: Object3D[] = []) {
  root.updateWorldMatrix(true, true);
  const inverse = root.matrixWorld.clone().invert();
  const moving = new Set<Object3D>();
  for (const joint of movingRoots) joint.traverse(node => moving.add(node));
  const groups = new Map<string, Mesh[]>();
  const transform = new Matrix4();
  const centre = new Vector3();
  root.traverseVisible(node => {
    if (!(node instanceof Mesh) || moving.has(node) || node.children.length ||
        'isSkinnedMesh' in node || 'isInstancedMesh' in node || !node.geometry || Array.isArray(node.material)) return;
    const material = node.material;
    const geometry: BufferGeometry = node.geometry;
    // With no authored tangents the renderer derives the brush direction from each original mesh.
    if (material.transparent || material.transmission > 0 || (material.anisotropy > 0 && !geometry.hasAttribute('tangent')) ||
        Object.keys(geometry.morphAttributes).length || geometry.drawRange.start !== 0 ||
        geometry.drawRange.count !== Infinity) return;
    transform.multiplyMatrices(inverse, node.matrixWorld);
    if (transform.determinant() <= 0) return;
    if (!geometry.boundingSphere) geometry.computeBoundingSphere();
    centre.copy(geometry.boundingSphere!.center).applyMatrix4(transform);
    // Neighbouring fixtures share draws. A whole-room batch would submit hidden aisles to each eye camera.
    const cell = [Math.floor(centre.x / 5), Math.floor(centre.y / 5), Math.floor(centre.z / 5)];
    const layout = Object.entries(geometry.attributes).map(([key, a]) =>
      [key, a.itemSize, a.normalized, a.array.constructor.name].join('/')).sort().join(',');
    const key = [material.uuid, node.layers.mask, node.renderOrder, node.castShadow, node.receiveShadow,
      node.frustumCulled, Boolean(geometry.index), layout, ...cell].join(':');
    const group = groups.get(key);
    if (group) group.push(node);
    else groups.set(key, [node]);
  });
  let savedDraws = 0;
  for (const members of groups.values()) {
    if (members.length < 2) continue;
    const first = members[0]!;
    const toBatch = first.matrixWorld.clone().invert();
    const meshes = members.map(node => node.geometry.clone().applyMatrix4(transform.multiplyMatrices(toBatch, node.matrixWorld)));
    const merged = mergeGeometries(meshes);
    for (const geometry of meshes) geometry.dispose();
    if (!merged) continue;
    const batch = new Mesh(merged, first.material);
    batch.name = 'Static kitchen surfaces';
    batch.matrixAutoUpdate = false;
    batch.matrix.multiplyMatrices(inverse, first.matrixWorld);
    batch.layers.mask = first.layers.mask;
    batch.renderOrder = first.renderOrder;
    batch.castShadow = first.castShadow;
    batch.receiveShadow = first.receiveShadow;
    batch.frustumCulled = first.frustumCulled;
    root.add(batch);
    for (const member of members) member.visible = false;
    savedDraws += members.length - 1;
  }
  return savedDraws;
}
