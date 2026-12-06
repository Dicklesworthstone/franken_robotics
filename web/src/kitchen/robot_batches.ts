import {
  BufferAttribute, BufferGeometry, DynamicDrawUsage, Group, InstancedMesh, Matrix4, Mesh,
} from 'three';

function geometryLayout(geometry: BufferGeometry): string | undefined {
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

// Candidates already share the layout. Confirm every vertex and index bit before sharing geometry.
function sameGeometry(a: BufferGeometry, b: BufferGeometry): boolean {
  if (a === b) return true;
  if (a.index && b.index && !sameBytes(a.index, b.index)) return false;
  return Object.keys(a.attributes).every(name => sameBytes(
    a.getAttribute(name) as BufferAttribute, b.getAttribute(name) as BufferAttribute));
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

  const inverseRoot = new Matrix4();
  const local = new Matrix4();
  function update() {
    if (!groups.length) return;
    root.updateWorldMatrix(true, true);
    inverseRoot.copy(root.matrixWorld).invert();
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
    groups, update,
    dispose() { for (const {mesh} of groups) mesh.dispose(); },
  };
}
