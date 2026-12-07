import { type BufferGeometry, Matrix4, Mesh, Object3D, Quaternion, Vector3 } from "three";
import type { StaffFrame } from "./kitchen_staff";
import { kitchenFromThree, kitchenLocalPoseFromThreeMatrix, type LinkMotion, type SolidShape, type Vec3 } from "./spatial_contacts";

const up = new Vector3(0, 1, 0), unit = new Vector3(1, 1, 1);
const gripToleranceM = 0.015;
type Hands = Pick<StaffFrame["sockets"], "pinch_grip_R" | "grip_L">;
const worldPoint = (v: readonly [number, number, number]) => new Vector3(v[0], v[2], -v[1]);
const flangeSites = {
  gn_carry_left: [0.008, 0.1325],
  gn_carry_right: [0.317, 0.1325],
  gn_range_left: [0.2575, 0.257],
  gn_range_right: [0.0675, 0.008],
  gn_serve_left: [0.235, 0.257],
  gn_serve_right: [0.008, 0.116],
} as const;
export const hotPanFlangeNames = Object.keys(flangeSites);

type Slab = { x0: number; x1: number; z0: number; z1: number; y0: number; y1: number };
const catalogSteel = new WeakMap<BufferGeometry, Slab[]>();

/** FrankenSim builds this GN shell from nine closed slabs. Adjacent slabs
 * share mesh vertices. Recover their distinct top/bottom rectangles from the
 * original GLB before a convex decomposition can turn the steel into sheets. */
export function hotelPanSteelSolids(mesh: Mesh, transform: Matrix4): SolidShape[] | undefined {
  if (mesh.name !== "asset_nsf_hotel_pan_half_4in") return;
  const geometry = mesh.geometry;
  let slabs = catalogSteel.get(geometry);
  if (!slabs) {
    const position = geometry.getAttribute("position"), index = geometry.getIndex();
    if (!index) return;
    const footprints = new Map<
      string,
      { x0: number; x1: number; z0: number; z1: number; levels: Map<number, number> }
    >();
    for (let i = 0; i < index.count; i += 3) {
      const a = index.getX(i), b = index.getX(i + 1), c = index.getX(i + 2), y = position.getY(a);
      if (y !== position.getY(b) || y !== position.getY(c)) continue;
      const x0 = Math.min(position.getX(a), position.getX(b), position.getX(c)),
        x1 = Math.max(position.getX(a), position.getX(b), position.getX(c));
      const z0 = Math.min(position.getZ(a), position.getZ(b), position.getZ(c)),
        z1 = Math.max(position.getZ(a), position.getZ(b), position.getZ(c));
      const key = [x0, x1, z0, z1].join(","),
        face = footprints.get(key) ?? { x0, x1, z0, z1, levels: new Map<number, number>() };
      face.levels.set(y, (face.levels.get(y) ?? 0) + 1);
      footprints.set(key, face);
    }
    slabs = [];
    for (const { x0, x1, z0, z1, levels } of footprints.values()) {
      const heights = [...levels.keys()].sort((a, b) => a - b);
      if (heights.length !== 2 || [...levels.values()].some((n) => n !== 2)) return;
      slabs.push({ x0, x1, z0, z1, y0: heights[0]!, y1: heights[1]! });
    }
    if (slabs.length !== 9) return;
    catalogSteel.set(geometry, slabs);
  }
  const p = new Vector3();
  return slabs.map((s) => {
    const points: Vec3[] = [];
    for (const x of [s.x0, s.x1]) {
      for (const y of [s.y0, s.y1]) {
        for (const z of [s.z0, s.z1]) {
          p.set(x, y, z).applyMatrix4(transform);
          points.push(kitchenFromThree(p.x, p.y, p.z));
        }
      }
    }
    return { kind: "hull", points };
  });
}

/** The FrankenSim NSF-HOTEL-PAN-HALF-4IN equipment manifest places grip_L
 * and grip_R at [8,132.5,98] and [317,132.5,98] mm in its Blender frame.
 * They are the original folded steel rim on opposite ends of the GN pan. */
export class HotPanCarry {
  private readonly left: Vector3;
  private readonly right: Vector3;
  private readonly centre: Vector3;
  private readonly basis: Quaternion;
  constructor(private readonly pan: Object3D, placement: "carry" | "range" | "serve" = "carry") {
    const steel = pan.getObjectByName("asset_nsf_hotel_pan_half_4in");
    if (!(steel instanceof Mesh)) throw new Error("Missing FrankenSim half hotel-pan steel shell");
    // The folded flange continues around the 325 by 265 mm opening. At the pass
    // the right hand takes the near end while the left supports the far half
    // of the outside wall. Both grips sit 8 mm inboard on straight steel.
    // At the range the cook faces a long edge. The diagonal pair on the two
    // long flanges straddles the centre of mass and clears the water-valve post.
    // Install every pair before the vessel is first registered. The solver
    // measures the flange segments under these sites separately from the added
    // transport bar and from the rest of the pan's base and walls.
    for (const [name, [x, z]] of Object.entries(flangeSites)) {
      if (steel.getObjectByName(name)) continue;
      const mark = new Object3D();
      mark.name = name;
      mark.position.set(x, 0.098, -z);
      steel.add(mark);
    }
    const socket = (side: string) =>
      pan.worldToLocal(steel.getObjectByName("gn_" + placement + "_" + side)!.getWorldPosition(new Vector3()));
    this.left = socket("left");
    this.right = socket("right");
    this.centre = this.left.clone().add(this.right).multiplyScalar(0.5);
    this.basis = this.orientation(this.right.clone().sub(this.left)).invert();
  }
  private orientation(axis: Vector3) {
    axis.normalize();
    const cross = axis.clone().cross(up).normalize();
    return new Quaternion().setFromRotationMatrix(
      new Matrix4().makeBasis(axis, cross.clone().cross(axis), cross),
    );
  }
  grips() {
    return {
      right: this.pan.localToWorld(this.right.clone()),
      left: this.pan.localToWorld(this.left.clone()),
    };
  }
  gripsAt(origin: Vector3, q: Quaternion) {
    return { right: this.right.clone().applyQuaternion(q).add(origin), left: this.left.clone().applyQuaternion(q).add(origin) };
  }
  gripErrorM(s: Hands) {
    const g = this.grips();
    return Math.max(g.right.distanceTo(worldPoint(s.pinch_grip_R)), g.left.distanceTo(worldPoint(s.grip_L)));
  }
  atGrip(f: { sockets: Hands }) {
    return this.gripErrorM(f.sockets) <= gripToleranceM;
  }
  /** Align the rigid pan to both successive accepted hands. Gravity fixes the
   * remaining roll about the rim line with the food below the grips. A lone
   * hand or incompatible hand spacing cannot raise or yaw the pan. */
  motion(p: { sockets_from: Hands; sockets_to: Hands }, tipping = false): LinkMotion {
    this.pan.updateWorldMatrix(true, false);
    const from = kitchenLocalPoseFromThreeMatrix(this.pan.matrixWorld);
    if (this.gripErrorM(p.sockets_from) > gripToleranceM) return { from, to: from };
    const near = worldPoint(p.sockets_to.grip_L), far = worldPoint(p.sockets_to.pinch_grip_R);
    const axis = far.clone().sub(near);
    if (
      Math.abs(axis.length() - this.right.distanceTo(this.left)) > 2 * gripToleranceM ||
      !tipping && Math.hypot(axis.x, axis.z) < 0.05
    ) return { from, to: from };
    const prior = this.pan.getWorldQuaternion(new Quaternion());
    const oldAxis = this.right.clone().sub(this.left).applyQuaternion(prior).normalize();
    const q = tipping
      ? new Quaternion().setFromUnitVectors(oldAxis, axis.clone().normalize()).multiply(prior)
      : this.orientation(axis).multiply(this.basis);
    const origin = near.add(far).multiplyScalar(0.5).sub(this.centre.clone().applyQuaternion(q));
    return { from, to: kitchenLocalPoseFromThreeMatrix(new Matrix4().compose(origin, q, unit)) };
  }
}
