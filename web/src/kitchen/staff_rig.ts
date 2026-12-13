/**
 * FrankenSim's detailed kitchen-web cooks drawn from `KitchenStaffCrew`'s accepted poses. The source rig
 * and its collision capsules are described by `staff_rig_manifest.json`. The detailed skin is fitted to
 * those joints once per cohort. The original manifest GLBs remain readable for offline rig checks.
 *
 * Frames. The crew works in the kitchen frame (x, y on the floor, z up, metres). Three.js is y-up, and a kitchen
 * point (x, y, z) is the three.js point (x, z, -y): the manifest's `blender_to_gltf_matrix`, the same mapping as
 * `body_mesh.ts` and `spatial_contacts.threeFromKitchen`. `KitchenStaffView.group` must therefore sit at the kitchen
 * scene's origin with no transform of its own.
 *
 * Posing. A crew bone pose is a rigid map M_b of the kitchen frame: rest head h_b goes to the posed head, rotated by
 * q_b. In three.js that map is C M_b C^-1, with C the axis change above, and the bone's world matrix becomes
 * C M_b C^-1 W_b, where W_b is the bind frame fitted to the cohort. Vertices blend the transforms of
 * their influencing bones. The detailed fingers and apron tails inherit the accepted wrist and thigh motion.
 */
import {AttachedBindMode, Bone, Box3, Group, Matrix4, Quaternion, SkinnedMesh, Sphere, Vector3, type Object3D} from 'three';
import {GLTFLoader} from 'three/addons/loaders/GLTFLoader.js';
import {clone as cloneSkinned} from 'three/addons/utils/SkeletonUtils.js';
import {verifyStaffGlb, type StaffFrame, type StaffPreset, type StaffRigManifest, type Vec3} from './kitchen_staff';
import {loadStaffSkins, poseFingers, type StaffSkin} from './staff_skin';

/** Where the page serves the staff GLBs and manifest (`web/static/kitchen/staff`). */
export const STAFF_ASSET_BASE = '/kitchen/staff/';

interface Template {
  preset: StaffPreset;
  scene: Object3D;
  skin?: StaffSkin;
}

interface BoundBone {
  bone: Bone;
  rest: Matrix4;
  posed: Matrix4;
  parentRest: Matrix4 | null;
}

interface Person {
  staffId: string;
  preset: StaffPreset;
  root: Object3D;
  /** The body's material primitives, all skinned to one skeleton. */
  meshes: SkinnedMesh[];
  /** Skeleton bones by manifest name, with their rest world matrices (instance-root space). */
  bones: Map<string, BoundBone>;
  restHead: Map<string, Vec3>;
  fingers: Bone[];
  bounds?: {joint: Bone; box: Box3}[];
  lastTime?: number;
}

const tmpM = new Matrix4();
const tmpQ = new Quaternion();
const tmpV = new Vector3();
const tmpS = new Vector3();
const identity = new Matrix4();
const boneBox = new Box3(), posedBox = new Box3();

/** Bind-space boxes for each joint's positive-weight influences. A skinned
 * vertex stays in the convex hull of these boxes after its joints move. */
function skinBounds(meshes: SkinnedMesh[]) {
  const {bones, boneInverses} = meshes[0]!.skeleton;
  const boxes = bones.map(() => new Box3());
  for (const mesh of meshes) {
    if (mesh.bindMode !== AttachedBindMode || mesh.geometry.morphAttributes.position?.length) return;
    const positions = mesh.geometry.getAttribute('position');
    const joints = mesh.geometry.getAttribute('skinIndex'), weights = mesh.geometry.getAttribute('skinWeight');
    for (let i = 0; i < positions.count; i++) {
      const bind = tmpV.fromBufferAttribute(positions, i).applyMatrix4(mesh.bindMatrix);
      let total = 0;
      for (let k = 0; k < 4; k++) {
        const weight = weights.getComponent(i, k);
        if (weight === 0) continue;
        if (weight < 0) return;
        total += weight;
        const index = joints.getComponent(i, k);
        boxes[index]!.expandByPoint(tmpS.copy(bind).applyMatrix4(boneInverses[index]!));
      }
      if (!Number.isFinite(total) || Math.abs(total - 1) > 1e-6) return;
    }
  }
  return boxes.flatMap((box, i) => box.isEmpty() ? [] : [{joint: bones[i]!, box}]);
}

/** Kitchen point to three.js point. */
const toThree = (v: Vec3, out = new Vector3()) => out.set(v[0], v[2], -v[1]);

/** The three.js world matrix of a bone posed by the crew: C M_b C^-1 W_rest. */
export function posedBoneMatrix(restHead: Vec3, head: Vec3, q: readonly [number, number, number, number], rest: Matrix4, out = new Matrix4()) {
  // C q C^-1 is the same rotation about the mapped axis: (x, y, z) -> (x, z, -y).
  tmpQ.set(q[0], q[2], -q[1], q[3]);
  const rotated = toThree(restHead, tmpV).applyQuaternion(tmpQ);
  const translation = toThree(head, tmpS).sub(rotated);
  out.makeRotationFromQuaternion(tmpQ).setPosition(translation);
  return out.multiply(rest);
}

export class KitchenStaffView {
  /** Add to the kitchen scene at its origin; one child per staff member. */
  readonly group = new Group();
  private readonly people = new Map<string, Person>();

  private constructor(
    private readonly manifest: StaffRigManifest,
    private readonly templates: Map<StaffPreset, Template>,
  ) {
    this.group.name = 'kitchen-staff';
  }

  /** Prepare the exact detailed bodies and clothing used in FrankenSim kitchen-web. */
  static async load(manifest: StaffRigManifest, presets: readonly StaffPreset[], base = STAFF_ASSET_BASE): Promise<KitchenStaffView> {
    const skins = await loadStaffSkins(base, [...new Set(presets)].map(p => manifest.rigs[p]));
    return new KitchenStaffView(manifest, new Map(skins.map(([preset, skin]) => [preset, {preset, scene: skin.scene, skin}])));
  }

  /** Load the lightweight hash-verified manifest chef rigs (79 KB each, no 2K skin textures) for memory-bounded mobile devices. */
  static async loadLight(manifest: StaffRigManifest, presets: readonly StaffPreset[], base = STAFF_ASSET_BASE): Promise<KitchenStaffView> {
    const unique = [...new Set(presets)];
    const entries = await Promise.all(unique.map(async preset => {
      const url = base + manifest.rigs[preset].glb_filename;
      const response = await fetch(url);
      if (!response.ok) throw new Error(`kitchen staff: failed to fetch ${url} (HTTP ${response.status})`);
      return [preset, await response.arrayBuffer()] as const;
    }));
    const glbs: Partial<Record<StaffPreset, ArrayBuffer>> = {};
    for (const [preset, bytes] of entries) glbs[preset] = bytes;
    return KitchenStaffView.fromGlbBytes(manifest, glbs);
  }

  /** Draw the manifest's original skinned collider rigs, from hash-verified bytes in hand. */
  static async fromGlbBytes(manifest: StaffRigManifest, glbs: Partial<Record<StaffPreset, ArrayBuffer>>): Promise<KitchenStaffView> {
    const templates = new Map<StaffPreset, Template>();
    const loader = new GLTFLoader();
    for (const [preset, bytes] of Object.entries(glbs) as [StaffPreset, ArrayBuffer][]) {
      await verifyStaffGlb(manifest, preset, bytes);
      const gltf = await loader.parseAsync(bytes, '');
      if (gltf.animations.length) throw new Error(`kitchen staff: ${preset} GLB carries animation clips`);
      const skinned: SkinnedMesh[] = [];
      gltf.scene.traverse(node => {
        if (node instanceof SkinnedMesh) skinned.push(node);
      });
      if (!skinned.length) throw new Error(`kitchen staff: ${preset} GLB has no skinned mesh`);
      // One body mesh, split by three.js into one SkinnedMesh per material primitive, all on one skeleton.
      const joints = skinned[0]!.skeleton.bones;
      if (skinned.some(m => m.skeleton.bones.length !== joints.length || m.skeleton.bones.some((b, i) => b !== joints[i]))) {
        throw new Error(`kitchen staff: ${preset} GLB skins its primitives to different skeletons`);
      }
      const names = new Set(joints.map(b => b.name));
      for (const b of manifest.rigs[preset].bones) {
        if (!names.has(b.name)) throw new Error(`kitchen staff: ${preset} GLB skeleton lacks bone ${b.name}`);
      }
      templates.set(preset, {preset, scene: gltf.scene});
    }
    return new KitchenStaffView(manifest, templates);
  }

  /** Presets this view can draw. */
  presets(): StaffPreset[] {
    return [...this.templates.keys()];
  }

  /** The drawn person for a staff id (for picking and tests). */
  object(staffId: string): Object3D | undefined {
    return this.people.get(staffId)?.root;
  }

  /** The skinned body primitives of a staff member (for tests and render-layer setup). */
  meshes(staffId: string): SkinnedMesh[] {
    return this.people.get(staffId)?.meshes ?? [];
  }

  /** A bone's rest world matrix in the GLB (relative to `group`), for tests. */
  restMatrix(staffId: string, boneName: string): Matrix4 | undefined {
    return this.people.get(staffId)?.bones.get(boneName)?.rest.clone();
  }

  private spawn(staffId: string, preset: StaffPreset): Person {
    const template = this.templates.get(preset);
    if (!template) throw new Error(`kitchen staff: preset ${preset} for ${staffId} was not loaded`);
    const root = cloneSkinned(template.scene);
    root.name = `staff:${staffId}`;
    root.userData.staff_id = staffId;
    root.userData.preset = preset;
    root.position.set(0, 0, 0);
    root.quaternion.identity();
    root.scale.set(1, 1, 1);
    root.updateMatrixWorld(true);
    const meshes: SkinnedMesh[] = [];
    root.traverse(node => {
      if (node instanceof SkinnedMesh) {
        meshes.push(node);
        // The bind-pose bounds do not follow the bones: never cull a walking person by them.
        node.frustumCulled = false;
        if (!template.skin) {
          node.castShadow = true;
          node.receiveShadow = true;
        }
      }
    });
    if (!meshes.length) throw new Error(`kitchen staff: ${preset} clone has no skinned mesh`);
    // SkeletonUtils clones a skeleton for each material primitive. Their joint palettes are
    // identical. Give all eleven parts of this person one per-frame upload.
    const skeleton = meshes[0]!.skeleton;
    for (const mesh of meshes.slice(1)) mesh.bind(skeleton, mesh.bindMatrix);
    const bones = new Map<string, BoundBone>();
    const fingers: Bone[] = [];
    for (const bone of meshes[0]!.skeleton.bones) {
      if (template.skin?.fingers.has(bone.name)) fingers.push(bone);
      // Finger phalanges and the two apron tails inherit their driven ancestors in the detailed body.
      if (template.skin && !template.skin.rest.has(bone.name)) continue;
      const parent = bone.parent;
      bones.set(bone.name, {
        bone,
        rest: template.skin?.rest.get(bone.name) ?? bone.matrixWorld.clone(),
        posed: new Matrix4(),
        parentRest: parent && !(parent instanceof Bone) ? parent.matrixWorld.clone() : null,
      });
    }
    const restHead = new Map(this.manifest.rigs[preset].bones.map(b => [b.name, b.head_blender_m]));
    const person: Person = {staffId, preset, root, meshes, bones, restHead, fingers, bounds: skinBounds(meshes)};
    this.people.set(staffId, person);
    this.group.add(root);
    return person;
  }

  /** Draw exactly these people in these poses; anyone not listed is removed. */
  sync(frames: readonly StaffFrame[]): void {
    const seen = new Set<string>();
    for (const f of frames) {
      seen.add(f.staff_id);
      let person = this.people.get(f.staff_id);
      if (person && person.preset !== f.preset) {
        this.remove(f.staff_id);
        person = undefined;
      }
      person ??= this.spawn(f.staff_id, f.preset);
      this.pose(person, f);
    }
    for (const id of [...this.people.keys()]) if (!seen.has(id)) this.remove(id);
  }

  private pose(person: Person, f: StaffFrame) {
    for (const [name, entry] of person.bones) {
      const pose = f.bones[name];
      const restHead = person.restHead.get(name);
      if (!pose || !restHead) throw new Error(`kitchen staff: frame for ${f.staff_id} lacks bone ${name}`);
      posedBoneMatrix(restHead, pose.head, pose.q, entry.rest, entry.posed);
    }
    for (const entry of person.bones.values()) {
      const parent = entry.bone.parent;
      const parentWorld = parent instanceof Bone ? person.bones.get(parent.name)?.posed : entry.parentRest;
      tmpM.copy(parentWorld ?? identity).invert().multiply(entry.posed);
      tmpM.decompose(entry.bone.position, entry.bone.quaternion, entry.bone.scale);
    }
    const skin = this.templates.get(person.preset)?.skin;
    if (skin) {
      const dt = person.lastTime === undefined || f.time_s < person.lastTime ? Infinity : f.time_s - person.lastTime;
      poseFingers(person.fingers, skin.fingers, f, dt);
      person.lastTime = f.time_s;
    }
    person.root.updateMatrixWorld(true);
    if (person.bounds) {
      posedBox.makeEmpty();
      for (const {joint, box} of person.bounds) posedBox.union(boneBox.copy(box).applyMatrix4(joint.matrixWorld));
      const sphere = person.root.userData.posedStaffSphere ??= new Sphere();
      posedBox.getBoundingSphere(sphere);
      sphere.radius += 0.0001; // Allow for float skinning in the kitchen's metre coordinates.
    }
  }

  private remove(staffId: string) {
    const person = this.people.get(staffId);
    if (!person) return;
    this.group.remove(person.root);
    person.meshes[0]!.skeleton.dispose();
    this.people.delete(staffId);
  }

  /** Remove everyone. Geometry and materials are shared with the parsed templates and stay alive. */
  clear(): void {
    for (const id of [...this.people.keys()]) this.remove(id);
  }
}
