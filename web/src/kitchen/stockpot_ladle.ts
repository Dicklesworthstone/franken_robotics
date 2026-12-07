import {
  BoxGeometry,
  BufferGeometry,
  CylinderGeometry,
  Float32BufferAttribute,
  Group,
  Matrix4,
  Mesh,
  MeshStandardMaterial,
  Object3D,
  Quaternion,
  Vector3,
} from "three";
import type { MealUtensil } from "./meal_utensils";
import { convexHull } from "./meal_traffic";
import { type RigidPose, shapesFromObject } from "./spatial_contacts";

const up = new Vector3(0, 1, 0);
const steel = new MeshStandardMaterial({ color: 0xa2adb1, roughness: 0.31, metalness: 0.77 });
const rubber = new MeshStandardMaterial({ color: 0x394044, roughness: 0.82 });
const rot = (p: RigidPose) => new Quaternion(p.q[0], p.q[2], -p.q[1], p.q[3]);
const asPose = (p: Vector3, q: Quaternion): RigidPose => ({ p: [p.x, -p.z, p.y], q: [q.x, -q.z, q.y, q.w] });
function rod(root: Object3D, a: Vector3, b: Vector3, r: number) {
  const delta = b.clone().sub(a), mesh = new Mesh(new CylinderGeometry(r, r, delta.length(), 10), steel);
  mesh.position.copy(a).lerp(b, 0.5);
  mesh.quaternion.setFromUnitVectors(up, delta.normalize());
  root.add(mesh);
}

/** Fixed-angle soup ladle made from the kitchen-lab eight-ounce cup and its original shank.
 * The source's shallow one-piece spoon remains on the stirring rack. This second utensil
 * has a fixed 78-degree neck with a 51.4 mm stainless extension. The 406.4 mm
 * developed length keeps the cook's hand above the rim of the 20-quart kettle. */
export class StockpotLadle {
  readonly mesh = new Group();
  readonly rest = new Group();
  readonly cup = new Object3D();
  readonly steelCentre = new Vector3();
  readonly park: RigidPose;
  readonly supportMarginM: number;
  readonly bendRad = 1.36;
  private readonly points: Vector3[] = [];

  constructor(readonly source: MealUtensil, support: Vector3, yaw: number) {
    this.mesh.name = "deep-stockpot-ladle";
    this.rest.name = "deep-stockpot-ladle-rest";
    const donor = source.mesh.getObjectByName("asset_nsf_ladle_8oz"),
      liner = source.mesh.getObjectByName("pressed eight-ounce interior");
    if (!(donor instanceof Mesh) || !(liner instanceof Mesh)) {
      throw new Error("Missing kitchen-lab eight-ounce ladle");
    }
    source.mesh.updateWorldMatrix(true, true);
    const inv = source.mesh.matrixWorld.clone().invert();
    const frame = inv.clone().multiply(donor.matrixWorld);
    // Source _build_ladle places the shank's two faces at 42 and 72 mm above
    // the datum, welded 10 mm inside the 102 mm cup's outer edge.
    const pivot = new Vector3(0.051, 0.045, -0.092).applyMatrix4(frame);
    const bend = this.cup.quaternion.setFromAxisAngle(new Vector3(1, 0, 0), -this.bendRad);
    const stockNeck = new Vector3(0, 0, 0.0514);
    const weld = new Matrix4().makeTranslation(
      pivot.x + stockNeck.x,
      pivot.y + stockNeck.y,
      pivot.z + stockNeck.z,
    )
      .multiply(new Matrix4().makeRotationFromQuaternion(bend))
      .multiply(new Matrix4().makeTranslation(-pivot.x, -pivot.y, -pivot.z));
    const handle: number[] = [],
      shell: number[] = [],
      g = donor.geometry,
      p = g.getAttribute("position"),
      ix = g.getIndex()!;
    for (let i = 0; i < ix.count; i += 3) {
      const vertices = [ix.getX(i), ix.getX(i + 1), ix.getX(i + 2)].map((j) =>
        new Vector3().fromBufferAttribute(p, j)
      );
      const shank = vertices.every((v) => Math.abs(v.y - 0.042) < 1e-6 || Math.abs(v.y - 0.072) < 1e-6);
      for (const v of vertices) {
        v.applyMatrix4(frame);
        if (!shank) v.applyMatrix4(weld);
        (shank ? handle : shell).push(v.x, v.y, v.z);
        this.points.push(v);
      }
    }
    if (handle.length !== 12 * 9 || shell.length === 0) {
      throw new Error("Unexpected catalog stock-ladle neck");
    }
    for (
      const [name, coords] of [["original stainless shank", handle], [
        "original eight-ounce cup",
        shell,
      ]] as const
    ) {
      const geometry = new BufferGeometry();
      geometry.setAttribute("position", new Float32BufferAttribute(coords, 3));
      geometry.computeVertexNormals();
      const mesh = new Mesh(geometry, donor.material);
      mesh.name = name;
      mesh.castShadow = mesh.receiveShadow = true;
      this.mesh.add(mesh);
    }
    rod(this.mesh, pivot, pivot.clone().add(stockNeck), 0.006);
    const neck = this.mesh.children.at(-1) as Mesh;
    neck.name = "stainless stockpot neck";
    neck.updateMatrix();
    neck.geometry.applyMatrix4(neck.matrix);
    neck.position.set(0, 0, 0);
    neck.quaternion.identity();
    this.mesh.userData.contactShapes = shapesFromObject(this.mesh);
    const lining = new Mesh(
      liner.geometry.clone().applyMatrix4(weld.clone().multiply(inv).multiply(liner.matrixWorld)),
      liner.material,
    );
    lining.name = "original pressed ladle interior";
    this.mesh.add(lining);
    let area = 0;
    for (const part of this.mesh.children) {
      if (!(part instanceof Mesh)) continue;
      const positions = part.geometry.getAttribute("position"), index = part.geometry.getIndex();
      const vertex = (i: number) => new Vector3().fromBufferAttribute(positions, index ? index.getX(i) : i);
      for (let i = 0; i < (index?.count ?? positions.count); i += 3) {
        const a = vertex(i), b = vertex(i + 1), c = vertex(i + 2);
        const weight = b.clone().sub(a).cross(c.clone().sub(a)).length() / 2;
        this.steelCentre.addScaledVector(a.add(b).add(c), weight / 3);
        area += weight;
      }
    }
    this.steelCentre.divideScalar(area);
    this.cup.name = "pour_target";
    this.cup.position.copy(source.mesh.getObjectByName("pour_target")!.position).applyMatrix4(weld);
    this.mesh.add(this.cup);

    // The geometric centre of mass projects inside the flat twelve-sided foot.
    // A level silicone shoe supports the empty utensil from below.
    this.rest.position.copy(support);
    const base = new Mesh(new BoxGeometry(0.15, 0.008, 0.17), steel);
    base.name = "griddle ladle footing";
    base.position.y = 0.004;
    const pad = new Mesh(new CylinderGeometry(0.052, 0.055, 0.004, 12), rubber);
    pad.position.y = 0.010;
    this.rest.add(base, pad);
    const sockets = { pinch_grip_R: [0, 0, 0], grip_R: [0, 0, 0] } as Parameters<
      MealUtensil["heldPose"]
    >[0]["sockets"];
    const q = rot(source.heldPose({ root: { yaw }, sockets }, "stir"))
      .multiply(new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), this.bendRad - 1.08));
    const lowest = this.lowestPointFromRim(asPose(new Vector3(), q), new Vector3());
    const rim = support.clone().addScaledVector(up, 0.012 - lowest.y);
    const pinch = rim.clone().sub(this.cup.position.clone().applyQuaternion(q));
    this.park = asPose(pinch, q);
    const seated = this.points.map((v) => v.clone().applyQuaternion(q).add(pinch));
    const baseY = support.y + .012;
    const hull = convexHull(seated.filter((v) => v.y < baseY + .0001).map((v) => [v.x, v.z]));
    const centre = this.steelCentre.clone().applyQuaternion(q).add(pinch);
    this.supportMarginM = Math.min(...hull.map(([x, z], i) => {
      const next = hull[(i + 1) % hull.length]!, dx = next[0] - x, dz = next[1] - z;
      return (dx * (centre.z - z) - dz * (centre.x - x)) / Math.hypot(dx, dz);
    }));
    if (hull.length < 3 || this.supportMarginM <= 0) {
      throw new Error("The stockpot ladle overturns on its shoe");
    }
    this.applyPose(this.park);
  }
  socketWorld(_name: "pour_target", out: Vector3) {
    return this.cup.getWorldPosition(out);
  }
  heldPose(...args: Parameters<MealUtensil["heldPose"]>) {
    return this.source.heldPose(...args);
  }
  lowestPointFromRim(pose: RigidPose, out: Vector3) {
    const q = rot(pose), axis = up.clone().applyQuaternion(q.clone().invert());
    let least = Infinity;
    for (const p of this.points) {
      const height = p.dot(axis);
      if (height < least) {
        least = height;
        out.copy(p);
      }
    }
    return out.sub(this.cup.position).applyQuaternion(q);
  }
  pinchForWorkPoint(target: Vector3, pose: RigidPose, out: Vector3) {
    return out.copy(this.cup.position).applyQuaternion(rot(pose)).negate().add(target);
  }
  applyPose(p: RigidPose) {
    const world = new Matrix4().compose(new Vector3(p.p[0], p.p[2], -p.p[1]), rot(p), new Vector3(1, 1, 1));
    if (this.mesh.parent) {
      this.mesh.parent.updateWorldMatrix(true, false);
      world.premultiply(this.mesh.parent.matrixWorld.clone().invert());
    }
    world.decompose(this.mesh.position, this.mesh.quaternion, this.mesh.scale);
    this.mesh.updateWorldMatrix(false, true);
  }
}
