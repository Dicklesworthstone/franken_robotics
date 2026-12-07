import { Bone, Group, Matrix4, Quaternion, Skeleton, SkinnedMesh, Triangle, Vector3 } from "three";
import type { ConvexHull } from "three/addons/math/ConvexHull.js";
import type { Quat, StaffFrame, StaffManifestRig, StaffPreset, Vec3 } from "./kitchen_staff";
import type { StaffHandModel } from "./staff_hand_contacts";

/** Only the public surface used from FrankenSim's generated kitchen-web module. */
interface DetailedStaff {
  ready: Promise<void>;
  body: "procedural" | "detailed";
  group: Group;
  meshes: SkinnedMesh[];
  skeleton: Skeleton;
  current: { arms: { shape: HandShape; close: number }[] };
  pose(p: DetailedStaff["current"]): void;
  dispose(): void;
}
interface KitchenWebPeople {
  setStaffAssetBase(base: string): void;
  makeStaff(preset: StaffPreset, detail: number, options: { body: "detailed"; cap: "skull" }): DetailedStaff;
}
const shapes = ["relax", "flat", "tool", "claw", "bar"] as const;
type HandShape = typeof shapes[number];
export interface StaffSkin {
  scene: Group;
  rest: Map<string, Matrix4>;
  fingers: Map<string, Record<HandShape, Quaternion>>;
}

const toThree = (p: Vec3) => new Vector3(p[0], p[2], -p[1]);
// kitchen-web faces +Z with the left hand at +X. The commissary bind pose faces -Z.
const forward = new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), Math.PI);

/** A hand's long axis and its index side determine roll as well as pointing direction. */
function axes(long: Vector3, indexSide: Vector3) {
  const y = long.normalize();
  const z = y.clone().cross(indexSide).normalize();
  return new Matrix4().makeBasis(z.clone().cross(y), y, z);
}

function fitRest(rig: StaffManifestRig, source: Map<string, Vector3>, pads: Map<string, Vector3>) {
  const result = new Map<string, Matrix4>();
  const target = new Map(rig.bones.map((b) => [b.name, toThree(b.head_blender_m)]));
  for (const b of rig.bones) {
    const name = b.name, h = target.get(name)!, from = source.get(name);
    if (!from) throw new Error(`Kitchen-web skin lacks the ${rig.preset_key} joint ${name}`);
    const axis = toThree(b.tail_blender_m).sub(h);
    const rot = forward.clone();
    const [part, side] = name.split(/_(?=[LR]$)/);
    const tip =
      ({ upper_arm: "forearm", forearm: "hand", thigh: "shin", shin: "foot" } as Record<string, string>)[
        part!
      ];
    if (side && tip) {
      const fromAxis = source.get(`${tip}_${side}`)!.clone().sub(from).applyQuaternion(forward).normalize();
      rot.premultiply(new Quaternion().setFromUnitVectors(fromAxis, axis.normalize()));
    } else if (part === "hand" && side) {
      const long = source.get(`middle_01_${side}`)!.clone().lerp(source.get(`ring_01_${side}`)!, 0.5).sub(
        from,
      );
      const src = axes(long, source.get(`index_01_${side}`)!.clone().sub(source.get(`pinky_01_${side}`)!));
      const pinch = side === "R" ? "pinch_grip_R" : "claw_grip_L";
      const dst = axes(axis, target.get(pinch)!.clone().sub(target.get(`grip_${side}`)!));
      rot.setFromRotationMatrix(dst.multiply(src.transpose()));
      // The kitchen-web hand closes around a shaft at its own grip frame. Orient that actual pair
      // of skin pads about the wrist onto the commissary's named working socket.
      const pad = pads.get(side)!.clone().applyQuaternion(rot).normalize();
      rot.premultiply(
        new Quaternion().setFromUnitVectors(pad, target.get(pinch)!.clone().sub(h).normalize()),
      );
    }
    result.set(name, new Matrix4().makeRotationFromQuaternion(rot).setPosition(h));
  }
  return result;
}

/** Find the opposing distal pads on the textured hand in the source grip, in wrist coordinates. */
function pinchPads(staff: DetailedStaff, side: string, reach: number) {
  const skin = staff.meshes.find((m) => m.name.endsWith("-skin"))!;
  const joints = skin.geometry.getAttribute("skinIndex"), weights = skin.geometry.getAttribute("skinWeight");
  const hand = staff.group.getObjectByName(`hand_${side}`)!;
  staff.group.updateMatrixWorld(true);
  const intoHand = hand.matrixWorld.clone().invert().multiply(skin.matrixWorld);
  const tips: Vector3[] = [], thumbs: Vector3[] = [];
  for (let i = 0; i < joints.count; i++) {
    if (weights.getX(i) < 0.5) continue;
    const n = skin.skeleton.bones[joints.getX(i)]!.name;
    const dst = n === `thumb_03_${side}` ? thumbs : n === `index_03_${side}` ? tips : null;
    if (dst) dst.push(skin.getVertexPosition(i, new Vector3()).applyMatrix4(intoHand));
  }
  const mid = new Vector3(), best = new Vector3();
  let min = Infinity;
  for (const index of tips) {
    for (const thumb of thumbs) {
      mid.addVectors(index, thumb).multiplyScalar(0.5);
      const cost = index.distanceToSquared(thumb) + 4 * (mid.length() - reach) ** 2;
      if (cost < min) {
        min = cost;
        best.copy(mid);
      }
    }
  }
  if (!Number.isFinite(min)) throw new Error(`Kitchen-web cook lacks distal ${side} finger pads`);
  return best;
}

/** kitchen-web includes shoe lift in its ankle and toe joints. Preserve its actual outsole on the
 * floor when those joints are driven by the commissary's lower barefoot anthropometric landmarks. */
function fitShoes(shoes: SkinnedMesh, rest: Map<string, Matrix4>, source: Map<string, Vector3>) {
  const g = shoes.geometry.clone();
  const pos = g.getAttribute("position"), normals = g.getAttribute("normal");
  const idx = g.getAttribute("skinIndex"), w = g.getAttribute("skinWeight");
  const joints = shoes.skeleton.bones.map((b) => {
    const h = source.get(b.name)!.y;
    const shod = /^(foot|toe)_[LR]$/.test(b.name);
    return { h, scale: shod ? rest.get(b.name)!.elements[13]! / h : 1 };
  });
  const normal = new Vector3();
  for (let i = 0; i < pos.count; i++) {
    const y = pos.getY(i);
    let delta = 0, scale = 1;
    for (let k = 0; k < 4; k++) {
      const j = joints[idx.getComponent(i, k)]!;
      const factor = w.getComponent(i, k) * (j.scale - 1);
      delta += factor * (y - j.h);
      scale += factor;
    }
    pos.setY(i, y + delta);
    normal.fromBufferAttribute(normals, i);
    normal.y /= scale;
    normal.normalize();
    normals.setXYZ(i, normal.x, normal.y, normal.z);
  }
  g.computeBoundingBox();
  g.computeBoundingSphere();
  shoes.geometry = g;
}

/** The solver represents the spine on its centreline. kitchen-web places its deform bones along a curved
 * back and raises them by the shoe sole. Use the solver pivots without straightening the neutral face,
 * shoulder girdle, double-breasted coat or bib around those differently placed pivots. */
function fitTrunkBinds(skeleton: Skeleton, rest: Map<string, Matrix4>, source: Map<string, Vector3>) {
  const lift = source.get("pelvis")!.y - rest.get("pelvis")!.elements[13]!;
  const src = new Vector3();
  for (const [i, b] of skeleton.bones.entries()) {
    if (!/^(pelvis|spine_0[123]|neck|head|clavicle_[LR])$/.test(b.name)) continue;
    src.setFromMatrixPosition(rest.get(b.name)!);
    src.y += lift;
    src.applyQuaternion(forward);
    skeleton.boneInverses[i] = new Matrix4().makeTranslation(-src.x, -src.y, -src.z);
  }
}

/** The narrow bib straps lie against the jacket. Bind their upper corners to the jacket surface below
 * them so a shrug or reach cannot pull differently weighted coat fabric through the straps. */
function fitApronStraps(apron: SkinnedMesh, jacket: SkinnedMesh, chestY: number) {
  const g = apron.geometry.clone(), cover = jacket.geometry;
  const pos = g.getAttribute("position"),
    skin = g.getAttribute("skinIndex"),
    weight = g.getAttribute("skinWeight");
  const cp = cover.getAttribute("position"), cn = cover.getAttribute("normal");
  const ci = cover.getAttribute("skinIndex"), cw = cover.getAttribute("skinWeight");
  const index = cover.getIndex()!;
  const faces: { tri: Triangle; vertices: number[]; lo: Vector3; hi: Vector3 }[] = [];
  for (let i = 0; i < index.count; i += 3) {
    const vertices = [index.getX(i), index.getX(i + 1), index.getX(i + 2)];
    const tri = new Triangle(...vertices.map((v) => new Vector3().fromBufferAttribute(cp, v)));
    const hi = tri.a.clone().max(tri.b).max(tri.c);
    if (hi.y < chestY - 0.035) continue;
    faces.push({
      tri,
      vertices,
      hi: hi.addScalar(0.035),
      lo: tri.a.clone().min(tri.b).min(tri.c).subScalar(0.035),
    });
  }
  const p = new Vector3(),
    nearest = new Vector3(),
    q = new Vector3(),
    bary = new Vector3(),
    n = new Vector3(),
    v = new Vector3();
  for (let i = 0; i < pos.count; i++) {
    p.fromBufferAttribute(pos, i);
    if (p.y < chestY) continue;
    let best: typeof faces[number] | undefined, distance = 0.035 ** 2;
    for (const face of faces) {
      if (
        p.x < face.lo.x || p.x > face.hi.x || p.y < face.lo.y || p.y > face.hi.y || p.z < face.lo.z ||
        p.z > face.hi.z
      ) continue;
      face.tri.closestPointToPoint(p, q);
      const d = p.distanceToSquared(q);
      if (d < distance) {
        best = face;
        nearest.copy(q);
        distance = d;
      }
    }
    if (!best || !best.tri.getBarycoord(nearest, bary)) continue;
    n.set(0, 0, 0);
    // Blend over the top of the bib, where the straps merge into its freely hanging panel.
    const ramp = Math.min(1, (p.y - chestY) / 0.055);
    const mix = ramp * ramp * (3 - 2 * ramp);
    const weights = new Map<number, number>();
    for (let k = 0; k < 4; k++) {
      const b = skin.getComponent(i, k), w = (1 - mix) * weight.getComponent(i, k);
      if (w > 0) weights.set(b, (weights.get(b) ?? 0) + w);
    }
    best.vertices.forEach((j, corner) => {
      const part = bary.getComponent(corner);
      n.addScaledVector(v.fromBufferAttribute(cn, j), part);
      for (let k = 0; k < 4; k++) {
        const b = ci.getComponent(j, k), w = cw.getComponent(j, k) * part * mix;
        if (w > 0) weights.set(b, (weights.get(b) ?? 0) + w);
      }
    });
    const influences = [...weights].sort((a, b) => b[1] - a[1]).slice(0, 4);
    const total = influences.reduce((sum, [, w]) => sum + w, 0);
    if (!total) continue;
    // The donor stores normalized bytes. Preserve their exact sum after rounding, or
    // world translation scales a corner's position by 254/255 or 256/255.
    let primary = 1;
    for (let k = 1; k < 4; k++) {
      skin.setComponent(i, k, influences[k]?.[0] ?? 0);
      weight.setComponent(i, k, (influences[k]?.[1] ?? 0) / total);
      primary -= weight.getComponent(i, k);
    }
    skin.setComponent(i, 0, influences[0]![0]);
    weight.setComponent(i, 0, primary);
    n.normalize();
    const gap = v.subVectors(p, nearest).dot(n);
    if (gap < 0.003) p.addScaledVector(n, mix * Math.min(0.004, 0.003 - gap));
    pos.setXYZ(i, p.x, p.y, p.z);
  }
  g.computeBoundingBox();
  g.computeBoundingSphere();
  apron.geometry = g;
}

/** Keep the exact MakeHuman mesh, fitted jacket, textures and physical materials from kitchen-web.
 * Its alignments are constant. Every moving arm, wrist, leg and socket gets its world pose from the crew. */
export async function loadStaffSkins(base: string, rigs: StaffManifestRig[]) {
  const path = base + "frankensim_people.mjs";
  const donor: KitchenWebPeople = await import(path);
  donor.setStaffAssetBase(base);
  return Promise.all(rigs.map(async (rig) => {
    const staff = donor.makeStaff(rig.preset_key, 0, { body: "detailed", cap: "skull" });
    await staff.ready;
    if (staff.body !== "detailed") {
      staff.dispose();
      throw new Error(`Failed to load the detailed FrankenSim kitchen-web cook (${rig.preset_key})`);
    }
    const fingers: StaffSkin["fingers"] = new Map();
    const pads = new Map<string, Vector3>();
    for (const b of staff.skeleton.bones) {
      if (/^(thumb|index|middle|ring|pinky)_/.test(b.name)) {
        fingers.set(b.name, {} as Record<HandShape, Quaternion>);
      }
    }
    // Sample the donor's own joint-by-joint cylindrical grip, chef's claw, flat and relaxed shapes.
    // Only digit angles are retained. The kitchen's accepted hand sockets place the actual tool.
    for (const shape of shapes) {
      for (const arm of staff.current.arms) {
        arm.shape = shape;
        arm.close = 1;
      }
      staff.pose(staff.current);
      if (shape === "tool" || shape === "claw") {
        const side = shape === "tool" ? "R" : "L";
        const h = rig.bones.find((b) => b.name === `hand_${side}`)!;
        const p = rig.bones.find((b) => b.name === (side === "R" ? "pinch_grip_R" : "claw_grip_L"))!;
        pads.set(
          side,
          pinchPads(staff, side, toThree(h.head_blender_m).distanceTo(toThree(p.head_blender_m))),
        );
      }
      for (const b of staff.skeleton.bones) {
        const finger = fingers.get(b.name);
        if (finger) finger[shape] = b.quaternion.clone();
      }
    }
    staff.skeleton.pose();
    staff.group.updateMatrixWorld(true);
    const source = new Map(staff.skeleton.bones.map((b) => [b.name, b.getWorldPosition(new Vector3())]));
    const rest = fitRest(rig, source, pads);
    const shoes = staff.meshes.find((m) => m.name.endsWith("-shoes"));
    if (!shoes) throw new Error(`Kitchen-web cook ${rig.preset_key} lacks work shoes`);
    fitShoes(shoes, rest, source);
    fitTrunkBinds(staff.skeleton, rest, source);
    const apron = staff.meshes.find((m) => m.name.endsWith("-apron"))!;
    const jacket = staff.meshes.find((m) => m.name.endsWith("-whites"))!;
    fitApronStraps(apron, jacket, source.get("spine_03")!.y - 0.04);
    staff.group.userData.appearance = "frankensim-kitchen-web-makehuman";
    return [rig.preset_key, { scene: staff.group, fingers, rest }] as const;
  }));
}

const fingerName = /^(?:thumb|index|middle|ring|pinky)_0[123]_[LR]$/;
const handName = /^hand_[LR]$/;
const handPoint = (p: Vector3): Vec3 => [p.x, -p.z, p.y];
const handRotation = (q: Quaternion): Quat => [q.x, -q.z, q.y, q.w];

/** Partition the published skin's triangles at the dominant deform bone. Each phalanx
 * owns the convex envelope of its own faces, leaving the opening between the fingers.
 * Points are measured in that segment's frame under all five rendered grip poses. */
export function measureStaffHands(skin: StaffSkin, Hull: new () => ConvexHull): StaffHandModel {
  let body: SkinnedMesh | undefined;
  skin.scene.traverse((n) => {
    if (n instanceof SkinnedMesh && n.name.endsWith("-skin")) body = n;
  });
  if (!body) throw new Error("Missing detailed kitchen-web skin");
  const mesh = body,
    g = mesh.geometry,
    joints = g.getAttribute("skinIndex"),
    weights = g.getAttribute("skinWeight");
  const skeleton = mesh.skeleton, index = g.getIndex();
  if (!index) throw new Error("The detailed kitchen-web body is not indexed");
  const rows = new Map<string, { bone: Bone; vertices: Set<number>; samples: Vector3[] }>();
  for (const bone of skeleton.bones) {
    if (handName.test(bone.name) || fingerName.test(bone.name)) {
      rows.set(bone.name, { bone, vertices: new Set(), samples: [] });
    }
  }
  for (let t = 0; t < index.count; t += 3) {
    const ids = [index.getX(t), index.getX(t + 1), index.getX(t + 2)];
    const sum = new Map<number, number>();
    for (const v of ids) {
      for (let k = 0; k < 4; k++) {
        const weight = weights.getComponent(v, k);
        if (!weight) continue;
        const j = joints.getComponent(v, k);
        sum.set(j, (sum.get(j) ?? 0) + weight);
      }
    }
    const [strongest] = [...sum].sort((a, b) => b[1] - a[1]);
    const row = strongest && rows.get(skeleton.bones[strongest[0]]!.name);
    if (row) { for (const v of ids) row.vertices.add(v); }
  }
  const angles = ["relax", "flat", "tool", "claw", "bar"] as const;
  for (const shape of angles) {
    for (const { bone } of rows.values()) {
      const pose = skin.fingers.get(bone.name);
      if (pose) bone.quaternion.copy(pose[shape]);
    }
    skin.scene.updateMatrixWorld(true);
    for (const { bone, vertices, samples } of rows.values()) {
      const into = bone.matrixWorld.clone().invert().multiply(mesh.matrixWorld);
      for (const v of vertices) samples.push(mesh.getVertexPosition(v, new Vector3()).applyMatrix4(into));
    }
  }
  skeleton.pose();
  skin.scene.updateMatrixWorld(true);
  const basis = (side: string) =>
    handRotation(new Quaternion().setFromRotationMatrix(skin.rest.get("hand_" + side)!));
  const bones: StaffHandModel["bones"] = [];
  // Skinning order in a glTF is arbitrary. Traverse the actual joint hierarchy.
  skin.scene.traverse((bone) => {
    if (!(bone instanceof Bone)) return;
    const row = rows.get(bone.name);
    if (!row) return;
    const vertices = new Set<Vector3>();
    const hull = new Hull().setFromPoints(row.samples);
    for (const face of hull.faces) {
      let edge = face.edge;
      do {
        vertices.add(edge.head().point);
        edge = edge.next;
      } while (edge !== face.edge);
    }
    if (vertices.size < 4) throw new Error("Detailed skin has no solid " + bone.name);
    const pose = skin.fingers.get(bone.name);
    bones.push({
      name: bone.name,
      parent: bone.parent!.name,
      origin: handPoint(bone.position),
      angles: pose ? Object.fromEntries(angles.map((a) => [a, handRotation(pose[a])])) : {},
      vertices: [...vertices].map(handPoint),
    });
  });
  return { basis: { L: basis("L"), R: basis("R") }, bones };
}

export function poseFingers(
  bones: readonly Bone[],
  poses: StaffSkin["fingers"],
  frame: StaffFrame,
  dt: number,
) {
  for (const b of bones) {
    const accepted = frame.digit_angles?.[b.name];
    if (accepted) {
      b.quaternion.set(accepted[0],accepted[2],-accepted[1],accepted[3]);
      continue;
    }
    const socket = b.name.endsWith("_L") ? frame.hand_sockets.left : frame.hand_sockets.right;
    let shape: HandShape = "relax";
    if (socket) {
      if (frame.gesture === "wash") shape = "flat";
      else if (socket === "claw_grip_L") shape = "claw";
      else if (socket === "pinch_grip_R") shape = "tool";
      else shape = "bar";
    }
    b.quaternion.rotateTowards(poses.get(b.name)![shape], 8 * dt);
  }
}
