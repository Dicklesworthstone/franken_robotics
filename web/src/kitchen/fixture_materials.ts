import {Material, Mesh, MeshStandardMaterial, Object3D} from 'three';

interface MaterialLibrary {
  fromMaterial(source: Material): Material | null;
}

/** Prepare the pinned WebGPU library's node materials once for the kitchen's authored fixtures. */
export function fixtureMaterialSetup(roots: readonly Object3D[]) {
  return (library: MaterialLibrary) => {
    const converted = new Map<Material, Material>();
    const bindings: Array<{mesh: Mesh; original: Mesh['material']; installed: Mesh['material']}> = [];

    function convert(source: Material) {
      if (!(source instanceof MeshStandardMaterial) || 'isNodeMaterial' in source) return source;
      const cached = converted.get(source);
      if (cached) return cached;
      const next = library.fromMaterial(source);
      if (!next || next === source) return source;
      converted.set(source, next);
      return next;
    }

    function restore() {
      for (const {mesh, original, installed} of bindings) {
        if (mesh.material === installed) mesh.material = original;
      }
      // A shared fixture material has one node owner for this renderer.
      for (const node of converted.values()) node.dispose();
      converted.clear();
      bindings.length = 0;
    }

    try {
      for (const root of roots) root.traverse(object => {
        if (!(object instanceof Mesh)) return;
        const original = object.material;
        const installed = Array.isArray(original) ? original.map(convert) : convert(original);
        if (installed === original || Array.isArray(original) && Array.isArray(installed) &&
            installed.every((material, i) => material === original[i])) return;
        bindings.push({mesh: object, original, installed});
        object.material = installed;
      });
    } catch (error) {
      restore();
      throw error;
    }
    return restore;
  };
}
