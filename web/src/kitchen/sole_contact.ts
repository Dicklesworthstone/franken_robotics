import { Mesh, type Material, type Object3D } from 'three';

// The surveyed kitchen floor is horizontal at world y = 0. Report the signed gap too:
// a sole embedded in the floor and one resting on it have very different geometry.
export const SOLE_FLOOR_MARGIN_M = 0.003;
const COPLANAR_TOLERANCE_M = 1e-6;
export const hasCadSoles = (archetype: string) => archetype === 'optimus' || archetype === 'g1';

export interface FootContact {
  floorGapM: number;
  nearFloor: boolean;
  /** Tangential travel during this stance, or the last stance during swing. */
  stanceTravelM: number | null;
  /** Sampling began after touchdown or missed a support interval. */
  partialStance: boolean;
}

class Sole {
  private previous: Float64Array;
  private current: Float64Array;
  reading: FootContact | null = null;

  constructor(private readonly meshes: Mesh[]) {
    const n = meshes.reduce((sum, mesh) => sum + mesh.geometry.getAttribute('position').count, 0);
    this.previous = new Float64Array(3 * n);
    this.current = new Float64Array(3 * n);
  }

  sample(consecutive: boolean, atStart: boolean): FootContact {
    let gap = Infinity;
    let offset = 0;
    for (const mesh of this.meshes) {
      // Instancing/skinning retains each original rigid CAD source under its real motor link.
      mesh.updateWorldMatrix(true, false);
      const e = mesh.matrixWorld.elements;
      const vertices = mesh.geometry.getAttribute('position');
      for (let i = 0; i < vertices.count; i++) {
        const x = vertices.getX(i), y = vertices.getY(i), z = vertices.getZ(i);
        this.current[offset++] = e[0] * x + e[4] * y + e[8] * z + e[12];
        const height = e[1] * x + e[5] * y + e[9] * z + e[13];
        this.current[offset++] = height;
        this.current[offset++] = e[2] * x + e[6] * y + e[10] * z + e[14];
        gap = Math.min(gap, height);
      }
    }
    const nearFloor = gap <= SOLE_FLOOR_MARGIN_M;
    const prior = consecutive ? this.reading : null;
    let travel = prior?.stanceTravelM ?? null, partial = prior?.partialStance ?? false;
    if (nearFloor && !prior?.nearFloor) {
      travel = 0;
      partial = !prior && !atStart;
    } else if (nearFloor && prior?.nearFloor) {
      // Find the lowest material on the interpolated interval that is near the slab at
      // *both* ends. A heel-to-toe roll changes which material is supporting the foot.
      // Subtracting two independently chosen world-space contacts would count that roll as slip.
      const a = this.previous, b = this.current;
      let midHeight = Infinity;
      for (let i = 1; i < b.length; i += 3) {
        if (Math.max(a[i]!, b[i]!) <= SOLE_FLOOR_MARGIN_M) midHeight = Math.min(midHeight, (a[i]! + b[i]!) / 2);
      }
      if (Number.isFinite(midHeight)) {
        let longestSq = 0;
        for (let i = 1; i < b.length; i += 3) {
          if (Math.max(a[i]!, b[i]!) > SOLE_FLOOR_MARGIN_M || (a[i]! + b[i]!) / 2 > midHeight + COPLANAR_TOLERANCE_M) continue;
          // On a flat patch that twists, the outer material can slide around a stationary centre.
          const dx = b[i - 1]! - a[i - 1]!, dz = b[i + 1]! - a[i + 1]!;
          longestSq = Math.max(longestSq, dx * dx + dz * dz);
        }
        travel = (travel ?? 0) + Math.sqrt(longestSq);
      } else {
        partial = true;
      }
    }
    const swap = this.previous;
    this.previous = this.current;
    this.current = swap;
    return this.reading = { floorGapM: gap, nearFloor, stanceTravelM: travel, partialStance: partial };
  }
}

/** Bind only the actual drawn shoe surfaces. A G1 still loading its packed STL has no measurement. */
export function bindSoleContacts(archetype: string, root: Object3D, rubber: Material) {
  if (!hasCadSoles(archetype)) return;
  function forSide(side: string) {
    const names = archetype === 'optimus' ? ['ankle.roll', 'toe'] : ['ankle.roll'];
    const meshes: Mesh[] = [];
    for (const name of names) {
      const node = root.getObjectByName(side + '.' + name);
      const surfaces = node?.children.filter((child): child is Mesh =>
        child instanceof Mesh && (archetype === 'g1' || child.material === rubber));
      if (!surfaces?.length) return;
      meshes.push(...surfaces);
    }
    return new Sole(meshes);
  }
  const left = forSide('left'), right = forSide('right');
  if (!left || !right) return;
  let lastTick: number | null = null;
  let reading: {tick: number; left: FootContact; right: FootContact} | null = null;
  return {
    sample(tick: number) {
      if (tick !== lastTick) {
        const consecutive = lastTick !== null && tick === lastTick + 1;
        reading = {tick, left: left.sample(consecutive, tick === 0), right: right.sample(consecutive, tick === 0)};
        lastTick = tick;
      }
      return reading;
    },
    get reading() { return reading; },
  };
}
