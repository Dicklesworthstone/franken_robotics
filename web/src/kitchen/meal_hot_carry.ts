import { Matrix4, Mesh, type Object3D, Quaternion, Vector3 } from "three";
import type { StaffFrame } from "./kitchen_staff";
import { kitchenLocalPoseFromThreeMatrix, type LinkMotion } from "./spatial_contacts";

const up = new Vector3(0, 1, 0), unit = new Vector3(1, 1, 1);
const gripToleranceM = 0.015;
type Hands = Pick<StaffFrame["sockets"], "pinch_grip_R" | "grip_L">;
const worldPoint = (v: readonly [number, number, number]) => new Vector3(v[0], v[2], -v[1]);

/** The FrankenSim NSF-HOTEL-PAN-HALF-4IN equipment manifest places grip_L
 * and grip_R at [8,132.5,98] and [317,132.5,98] mm in its Blender frame.
 * They are the original folded steel rim on opposite ends of the GN pan. */
export class HotPanCarry {
  private readonly left: Vector3;
  private readonly right: Vector3;
  private readonly centre: Vector3;
  private readonly basis: Quaternion;
  constructor(private readonly pan: Object3D, placement: "carry" | "serve" = "carry") {
    const steel = pan.getObjectByName("asset_nsf_hotel_pan_half_4in");
    if (!(steel instanceof Mesh)) throw new Error("Missing FrankenSim half hotel-pan steel shell");
    // The folded flange continues around the 325 by 265 mm opening. At the pass
    // the right hand takes the near end while the left supports the far half
    // of the outside wall. Both grips sit 8 mm inboard on straight steel.
    const socket = (x: number, z: number) => pan.worldToLocal(steel.localToWorld(new Vector3(x, 0.098, -z)));
    this.left = placement === "serve" ? socket(0.235, 0.257) : socket(0.008, 0.1325);
    this.right = placement === "serve" ? socket(0.008, 0.116) : socket(0.317, 0.1325);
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
  private error(s: Hands) {
    const g = this.grips();
    return Math.max(g.right.distanceTo(worldPoint(s.pinch_grip_R)), g.left.distanceTo(worldPoint(s.grip_L)));
  }
  atGrip(f: { sockets: Hands }) {
    return this.error(f.sockets) <= gripToleranceM;
  }
  /** Align the rigid pan to both successive accepted hands. Gravity fixes the
   * remaining roll about the rim line with the food below the grips. A lone
   * hand or incompatible hand spacing cannot raise or yaw the pan. */
  motion(p: { sockets_from: Hands; sockets_to: Hands }, tipping = false): LinkMotion {
    this.pan.updateWorldMatrix(true, false);
    const from = kitchenLocalPoseFromThreeMatrix(this.pan.matrixWorld);
    if (this.error(p.sockets_from) > gripToleranceM) return { from, to: from };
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
