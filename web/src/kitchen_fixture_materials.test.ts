import {expect, test} from 'bun:test';
import {BoxGeometry, Group, Material, Mesh, MeshBasicMaterial, MeshPhysicalMaterial, MeshStandardMaterial} from 'three';
import {fixtureMaterialSetup} from './kitchen/fixture_materials';

// The browser proof exercises r186 StandardNodeLibrary. This small owner records resource lifetime and exceptions.
function materialLibrary() {
  const releases: Material[] = [];
  const sources: Material[] = [];
  return {
    sources, releases,
    fromMaterial(source: Material) {
      const converted = new Material();
      sources.push(source);
      converted.addEventListener('dispose', () => releases.push(source));
      return converted;
    },
  };
}

test('fixture conversion shares one node per source, with complete restoration before switching renderers', () => {
  const fixture = new Group(), decor = new Group(), robots = new Group();
  const geometry = new BoxGeometry();
  const steel = new MeshPhysicalMaterial({anisotropy: 0.65}), shell = new MeshStandardMaterial();
  const guide = new MeshBasicMaterial();
  const originalArray = [steel, guide, shell];
  const cabinet = new Mesh(geometry, steel), trim = new Mesh(geometry, originalArray), robot = new Mesh(geometry, steel);
  fixture.add(cabinet);
  decor.add(trim);
  robots.add(robot);
  const select = fixtureMaterialSetup([fixture, decor]);
  const first = materialLibrary(), second = materialLibrary();
  const revert = select(first);
  expect(first.sources).toEqual([steel, shell]);
  expect(cabinet.material).not.toBe(steel);
  expect(trim.material[0]).toBe(cabinet.material);
  expect(trim.material[1]).toBe(guide);
  expect(robot.material).toBe(steel);

  // Detached fixtures still own a binding until view disposal. Preserve an externally replaced binding.
  fixture.remove(cabinet);
  const replacement = new MeshPhysicalMaterial();
  cabinet.material = replacement;
  revert();
  revert();
  expect(cabinet.material).toBe(replacement);
  expect(trim.material).toBe(originalArray);
  expect(first.releases).toEqual([steel, shell]);

  const releaseSecond = select(second);
  expect(second.sources).toEqual([steel, shell]);
  releaseSecond();
  expect(second.releases).toEqual([steel, shell]);
  expect(trim.material).toBe(originalArray);
  for (const material of [steel, shell, guide, replacement]) material.dispose();
  geometry.dispose();
});

test('failed setup restores all installed bindings and releases every node it created', () => {
  const root = new Group(), geometry = new BoxGeometry();
  const first = new MeshStandardMaterial(), second = new MeshStandardMaterial();
  const a = new Mesh(geometry, first), b = new Mesh(geometry, second);
  root.add(a, b);
  const library = materialLibrary();
  expect(() => fixtureMaterialSetup([root])({
    fromMaterial(source) {
      if (source === second) throw new Error('could not convert material');
      return library.fromMaterial(source);
    },
  })).toThrow('could not convert material');
  expect(a.material).toBe(first);
  expect(b.material).toBe(second);
  expect(library.releases).toEqual([first]);
  first.dispose();
  second.dispose();
  geometry.dispose();
});
