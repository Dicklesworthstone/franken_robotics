import {expect, test} from 'bun:test';
import {BufferAttribute, BufferGeometry} from 'three';
import {ownPlace} from './figures/envelope';
import {optimus} from './figures/optimus';
import {merged, solid} from './figures/three-kit';
import {indexCadGeometry} from './kitchen/indexed_cad';

test('all rigid Optimus link triangles reconstruct the exact CAD coordinates, normals and UV seams', () => {
  let before = 0, after = 0, triangles = 0;
  for (const link of optimus(false).links) {
    const parts = link.parts.filter(p => !p.coarse && !p.span && !p.spin);
    if (!parts.length) continue;
    const mesh = merged(parts.map(p => solid(p.s, p.d).clone().applyMatrix4(ownPlace(p))));
    const original = Object.entries(mesh.attributes).map(([name, attr]) =>
      [name, Buffer.from(attr.array.buffer, attr.array.byteOffset, attr.array.byteLength)] as const);
    const count = mesh.getAttribute('position').count;
    indexCadGeometry(mesh);
    const expanded = mesh.index ? mesh.toNonIndexed() : mesh;
    expect(expanded.getAttribute('position').count).toBe(count);
    for (const [name, bytes] of original) {
      const attr = expanded.getAttribute(name);
      expect(Buffer.from(attr.array.buffer, attr.array.byteOffset, attr.array.byteLength).equals(bytes)).toBe(true);
      before += bytes.byteLength;
      after += mesh.getAttribute(name).array.byteLength;
    }
    after += mesh.index?.array.byteLength ?? 0;
    triangles += count / 3;
  }
  expect(triangles).toBeGreaterThan(200_000);
  expect(after).toBeLessThan(0.65 * before);
});

test('large CAD meshes index coincident vertices beyond the unsigned-short limit without wrapping', () => {
  const unique = 65_537;
  const coords = new Float32Array(3 * 3 * unique);
  for (let i = 0; i < 3 * unique; i++) coords[3 * i] = i % unique;
  const mesh = new BufferGeometry().setAttribute('position', new BufferAttribute(coords, 3));
  indexCadGeometry(mesh);
  expect(mesh.getAttribute('position').count).toBe(unique);
  expect(mesh.index?.array).toBeInstanceOf(Uint32Array);
  expect(mesh.index?.getX(3 * unique - 1)).toBe(unique - 1);
});
