import {
  Bone, BufferAttribute, BufferGeometry, DetachedBindMode, DynamicDrawUsage, Group, InstancedMesh,
  Matrix4, Mesh, Skeleton, SkinnedMesh, Sphere,
} from 'three';
import {mergeGeometries} from 'three/examples/jsm/utils/BufferGeometryUtils.js';

export function geometryLayout(geometry: BufferGeometry): string | undefined {
  if (geometry.groups.length || Object.keys(geometry.morphAttributes).length ||
      geometry.drawRange.start !== 0 || geometry.drawRange.count !== Infinity) return;
  const attributes = Object.entries(geometry.attributes).sort(([a], [b]) => a.localeCompare(b));
  const layout: Array<string | number | boolean> = [Boolean(geometry.index)];
  if (geometry.index) attributes.push(['index', geometry.index]);
  for (const [name, attribute] of attributes) {
    if (!(attribute instanceof BufferAttribute)) return;
    layout.push(name, attribute.itemSize, attribute.count, attribute.normalized, attribute.gpuType, attribute.array.constructor.name);
  }
  return layout.join('/');
}

function sameBytes(left: BufferAttribute, right: BufferAttribute): boolean {
  if (left.array === right.array) return true;
  const a = new Uint8Array(left.array.buffer, left.array.byteOffset, left.array.byteLength);
  const b = new Uint8Array(right.array.buffer, right.array.byteOffset, right.array.byteLength);
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

function sameAttribute(left: BufferAttribute, right: BufferAttribute): boolean {
  return left.constructor === right.constructor && left.array.constructor === right.array.constructor &&
    left.name === right.name && left.itemSize === right.itemSize && left.count === right.count &&
    left.normalized === right.normalized && left.gpuType === right.gpuType && sameBytes(left, right);
}

// A layout is only a bucket key. Confirm every vertex and index bit before sharing buffers.
export function sameGeometry(a: BufferGeometry, b: BufferGeometry): boolean {
  if (a === b) return true;
  if (Boolean(a.index) !== Boolean(b.index) || (a.index && b.index && !sameAttribute(a.index, b.index))) return false;
  const attributes = Object.entries(a.attributes);
  return attributes.length === Object.keys(b.attributes).length && attributes.every(([name, left]) => {
    const right = b.getAttribute(name);
    return left instanceof BufferAttribute && right instanceof BufferAttribute && sameAttribute(left, right);
  });
}

/** Each rigid part keeps one joint with weight one. The scene still owns the original CAD and collision shapes. */
function batchArticulatedParts(root: Group) {
  root.updateWorldMatrix(true, true);
  const inverseRoot = root.matrixWorld.clone().invert();
  const buckets = new Map<string, Mesh[]>();
  root.traverseVisible(part => {
    if (!(part instanceof Mesh) || part.constructor !== Mesh || part.children.length ||
        Array.isArray(part.material) || part.material.transparent) return;
    const g: BufferGeometry = part.geometry;
    if (!g.hasAttribute('normal') || g.hasAttribute('skinIndex') || Object.keys(g.morphAttributes).length ||
        g.drawRange.start !== 0 || g.drawRange.count !== Infinity || part.matrixWorld.determinant() <= 0) return;
    const layout = Object.entries(g.attributes).sort(([a], [b]) => a.localeCompare(b));
    if (!layout.every(([, attr]) => attr instanceof BufferAttribute)) return;
    const key = [part.material.uuid, part.layers.mask, part.renderOrder, part.castShadow, part.receiveShadow,
      Boolean(g.index), ...layout.map(([name, a]) => [name, a.itemSize, a.normalized, a.array.constructor.name].join('/'))].join(':');
    const bucket = buckets.get(key);
    if (bucket) bucket.push(part);
    else buckets.set(key, [part]);
  });
  const batches: Array<{mesh: SkinnedMesh; members: Mesh[]}> = [];
  for (const members of buckets.values()) {
    if (members.length < 4 || members.length > 256) continue;
    const bones: Bone[] = [], inverses: Matrix4[] = [], parts: BufferGeometry[] = [];
    for (const [slot, source] of members.entries()) {
      const bind = new Matrix4().multiplyMatrices(inverseRoot, source.matrixWorld);
      const bone = new Bone();
      bone.matrixWorld.copy(bind);
      bones.push(bone);
      inverses.push(bind.clone().invert());
      const part = source.geometry.clone().applyMatrix4(bind);
      const n = part.getAttribute('position').count;
      const joints = new Uint16Array(4 * n), weights = new Float32Array(4 * n);
      for (let i = 0; i < n; i++) {
        joints[i * 4] = slot;
        weights[i * 4] = 1;
      }
      part.setAttribute('skinIndex', new BufferAttribute(joints, 4));
      part.setAttribute('skinWeight', new BufferAttribute(weights, 4));
      parts.push(part);
    }
    const geometry = mergeGeometries(parts, false);
    for (const part of parts) part.dispose();
    if (!geometry) continue;
    const first = members[0]!, mesh = new SkinnedMesh(geometry, first.material);
    mesh.name = 'Articulated CAD surfaces';
    mesh.bindMode = DetachedBindMode;
    mesh.bind(new Skeleton(bones, inverses), new Matrix4());
    mesh.layers.mask = first.layers.mask;
    mesh.renderOrder = first.renderOrder;
    mesh.receiveShadow = first.receiveShadow;
    mesh.castShadow = first.castShadow;
    mesh.boundingSphere = new Sphere();
    mesh.raycast = () => {};
    root.add(mesh);
    for (const part of members) part.visible = false;
    batches.push({mesh, members});
  }
  return batches;
}

/** Batch repeated opaque CAD parts. Their original rigid links keep driving the pose and picking. */
export function instanceRobotMeshes(root: Group) {
  const candidates = new Map<string, Mesh[][]>();
  const layouts = new WeakMap<BufferGeometry, string | undefined>();
  root.traverseVisible(node => {
    if (!(node instanceof Mesh) || node.constructor !== Mesh || !node.parent || node.children.length ||
        Array.isArray(node.material) || node.material.transparent) return;
    if (!layouts.has(node.geometry)) layouts.set(node.geometry, geometryLayout(node.geometry));
    const layout = layouts.get(node.geometry);
    if (!layout) return;
    const signature = [node.material.uuid, node.layers.mask, node.renderOrder, node.castShadow, node.receiveShadow, layout].join(':');
    const matches = candidates.get(signature);
    if (!matches) {
      candidates.set(signature, [[node]]);
      return;
    }
    const group = matches.find(members => sameGeometry(members[0]!.geometry, node.geometry));
    if (group) group.push(node);
    else matches.push([node]);
  });

  const groups: Array<{mesh: InstancedMesh; members: Mesh[]}> = [];
  for (const matches of candidates.values()) {
    for (const members of matches) {
      if (members.length < 2) continue;
      const source = members[0]!;
      const mesh = new InstancedMesh(source.geometry, source.material, members.length);
      mesh.name = 'Repeated rigid CAD parts';
      mesh.castShadow = source.castShadow;
      mesh.receiveShadow = source.receiveShadow;
      mesh.layers.mask = source.layers.mask;
      mesh.renderOrder = source.renderOrder;
      mesh.instanceMatrix.setUsage(DynamicDrawUsage);
      // Three's raycaster can still select each hidden original under its live joint.
      mesh.raycast = () => {};
      for (const member of members) member.visible = false;
      root.add(mesh);
      groups.push({mesh, members});
    }
  }

  const articulated = batchArticulatedParts(root);
  const inverseRoot = new Matrix4(), sphere = new Sphere();
  const local = new Matrix4();
  function update() {
    if (!groups.length && !articulated.length) return;
    root.updateWorldMatrix(true, true);
    inverseRoot.copy(root.matrixWorld).invert();
    for (const {mesh, members} of articulated) {
      const bound = mesh.boundingSphere!.makeEmpty();
      for (const [slot, source] of members.entries()) {
        const pose = mesh.skeleton.bones[slot]!.matrixWorld;
        pose.multiplyMatrices(inverseRoot, source.matrixWorld);
        if (!source.geometry.boundingSphere) source.geometry.computeBoundingSphere();
        bound.union(sphere.copy(source.geometry.boundingSphere!).applyMatrix4(pose));
      }
    }
    for (const {mesh, members} of groups) {
      const resident = mesh.instanceMatrix.array;
      let changed = mesh.boundingSphere === null;
      for (const [slot, member] of members.entries()) {
        local.multiplyMatrices(inverseRoot, member.matrixWorld);
        for (let i = 0; i < 16; i++) {
          const offset = slot * 16 + i;
          const value = Math.fround(local.elements[i]!);
          if (resident[offset] !== value) {
            resident[offset] = value;
            changed = true;
          }
        }
      }
      if (changed) {
        mesh.instanceMatrix.needsUpdate = true;
        mesh.computeBoundingSphere();
      }
    }
  }

  return {
    groups, articulated, update,
    dispose() {
      for (const {mesh} of groups) mesh.dispose();
      for (const {mesh} of articulated) {
        mesh.geometry.dispose();
        mesh.skeleton.dispose();
      }
    },
  };
}
