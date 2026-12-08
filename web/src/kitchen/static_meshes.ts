import {BufferAttribute, BufferGeometry, Matrix4, Mesh, Object3D, StaticDrawUsage, Vector3} from 'three';
import {mergeGeometries} from 'three/examples/jsm/utils/BufferGeometryUtils.js';
import {geometryLayout, sameGeometry} from './robot_batches';

function fixedAttribute(attribute: unknown): attribute is BufferAttribute {
  if (!(attribute instanceof BufferAttribute) || attribute.usage !== StaticDrawUsage || attribute.version !== 0 ||
      !Array.isArray(attribute.updateRanges) || attribute.updateRanges.length || attribute.onUploadCallback !== BufferAttribute.prototype.onUploadCallback ||
      'isInstancedBufferAttribute' in attribute || 'isStorageBufferAttribute' in attribute ||
      'isStorageInstancedBufferAttribute' in attribute) return false;
  const array = attribute.array;
  return ArrayBuffer.isView(array) && array.buffer instanceof ArrayBuffer && !array.buffer.resizable &&
    Number.isSafeInteger(attribute.itemSize) && attribute.itemSize > 0 && attribute.itemSize <= 16 && Number.isSafeInteger(attribute.count) &&
    attribute.count > 0 && array.length === attribute.count * attribute.itemSize;
}

function sameGeometryObject(a: BufferGeometry, b: BufferGeometry) {
  return a.constructor === BufferGeometry && b.constructor === BufferGeometry && a.name === b.name &&
    !Reflect.ownKeys(a.userData).length && !Reflect.ownKeys(b.userData).length &&
    !('_listeners' in a || '_listeners' in b || 'boundsTree' in a || 'boundsTree' in b) &&
    (a.boundingBox === b.boundingBox || (a.boundingBox && b.boundingBox && a.boundingBox.equals(b.boundingBox))) &&
    (a.boundingSphere === b.boundingSphere || (a.boundingSphere && b.boundingSphere && a.boundingSphere.equals(b.boundingSphere)));
}

/** Pool the finished rigid material bins of the chassis and pivots published by FrankenSim's Shop.build. */
export function shareEquipmentChassisBuffers(fixtures: Iterable<{family: string; built?: {group: Object3D; joints?: ReadonlyMap<string, Object3D>}}>) {
  const candidates = new Map<string, BufferGeometry[]>();
  for (const {family, built} of fixtures) {
    if (!built || (family !== 'range' && family !== 'combi' && family !== 'holding')) continue;
    // A registered hinge moves its whole drawing. Its solid vertices never animate; extras have their own nested groups.
    const rigidParts = [built.group, ...(built.joints?.values() ?? [])];
    for (const mesh of rigidParts.flatMap(part => part.children)) {
      if (!(mesh instanceof Mesh) || mesh.constructor !== Mesh || mesh.children.length || mesh.name ||
          Array.isArray(mesh.material) || mesh.material.transparent) continue;
      const geometry: BufferGeometry = mesh.geometry;
      const position = geometry.getAttribute('position');
      if (!fixedAttribute(position) || position.itemSize !== 3 || 'isInstancedBufferGeometry' in geometry || geometry.indirect ||
          geometry.morphTargetsRelative || !Object.values(geometry.attributes).every(a => fixedAttribute(a) && a.count === position.count)) continue;
      const index = geometry.index;
      if (index && (!fixedAttribute(index) || index.itemSize !== 1 || index.normalized ||
          !(index.array instanceof Uint16Array || index.array instanceof Uint32Array) || index.array.some(i => i >= position.count))) continue;
      const layout = geometryLayout(geometry);
      if (!layout) continue;
      const matches = candidates.get(layout);
      if (!matches) {
        candidates.set(layout, [geometry]);
        continue;
      }
      const donor = matches.find(source => sameGeometry(source, geometry));
      if (!donor) {
        matches.push(geometry);
      } else if (donor !== geometry && sameGeometryObject(donor, geometry)) {
        // The native GPU caches its immutable draw allocations by geometry as well as by shader.
        mesh.geometry = donor;
      } else if (donor !== geometry) {
        // Preserve distinct bounds, geometry metadata and callbacks while sharing only the upload histories.
        for (const name of Object.keys(geometry.attributes)) geometry.setAttribute(name, donor.getAttribute(name));
        geometry.setIndex(donor.index);
      }
    }
  }
}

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
