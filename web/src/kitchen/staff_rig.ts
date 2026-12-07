/**
 * Three.js view of the FrankenSim kitchen staff: the exact chef GLBs from
 * `frankensim/assets/kitchens/staff` (checked byte for byte against `staff_rig_manifest.json`), skinned and posed
 * every frame from `KitchenStaffCrew` frames. The GLBs carry no animation clips and none are made here: every bone
 * transform comes from the solved skeleton, and the mesh is the GLB's own skin on those bones.
 *
 * Frames. The crew works in the kitchen frame (x, y on the floor, z up, metres). Three.js is y-up, and a kitchen
 * point (x, y, z) is the three.js point (x, z, -y): the manifest's `blender_to_gltf_matrix`, the same mapping as
 * `body_mesh.ts` and `spatial_contacts.threeFromKitchen`. `KitchenStaffView.group` must therefore sit at the kitchen
 * scene's origin with no transform of its own.
 *
 * Posing. A crew bone pose is a rigid map M_b of the kitchen frame: rest head h_b goes to the posed head, rotated by
 * q_b. In three.js that map is C M_b C^-1, with C the axis change above, and the bone's world matrix becomes
 * C M_b C^-1 W_b, where W_b is the bone's rest world matrix in the GLB. Since the GLB's bind pose is its rest pose,
 * every vertex then moves rigidly with the bones it is weighted to, which `kitchen_staff_rig.test.ts` checks against
 * the crew's own bone and capsule poses.
 */
import {Bone, Group, Matrix4, Quaternion, SkinnedMesh, Vector3, type Object3D} from 'three';
import {GLTFLoader} from 'three/addons/loaders/GLTFLoader.js';
import {clone as cloneSkinned} from 'three/addons/utils/SkeletonUtils.js';
import {verifyStaffGlb, type StaffFrame, type StaffPreset, type StaffRigManifest, type Vec3} from './kitchen_staff';

/** Where the page serves the staff GLBs and manifest (`web/static/kitchen/staff`). */
export const STAFF_ASSET_BASE = '/kitchen/staff/';

interface Template {
  preset: StaffPreset;
  scene: Object3D;
}

interface Person {
  staffId: string;
  preset: StaffPreset;
  root: Object3D;
  /** The body's material primitives, all skinned to one skeleton. */
  meshes: SkinnedMesh[];
  /** Skeleton bones by manifest name, with their rest world matrices (instance-root space). */
  bones: Map<string, {bone: Bone; rest: Matrix4; parentRest: Matrix4 | null}>;
  restHead: Map<string, Vec3>;
}

const tmpM = new Matrix4();
const tmpQ = new Quaternion();
const tmpV = new Vector3();
const tmpS = new Vector3();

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

  /** Fetch, verify (byte count and SHA-256 from the manifest) and parse the GLBs of these presets. */
  static async load(manifest: StaffRigManifest, presets: readonly StaffPreset[], base = STAFF_ASSET_BASE): Promise<KitchenStaffView> {
    const unique = [...new Set(presets)];
    const glbs = await Promise.all(
      unique.map(async preset => {
        const url = base + manifest.rigs[preset].glb_filename;
        const res = await fetch(url);
        if (!res.ok) throw new Error(`kitchen staff: ${url} answered ${res.status}`);
        return [preset, await res.arrayBuffer()] as const;
      }),
    );
    return KitchenStaffView.fromGlbBytes(manifest, Object.fromEntries(glbs) as Partial<Record<StaffPreset, ArrayBuffer>>);
  }

  /** Same as `load`, from GLB bytes already in hand (tests, workers). */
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
        node.castShadow = true;
        node.receiveShadow = true;
      }
    });
    if (!meshes.length) throw new Error(`kitchen staff: ${preset} clone has no skinned mesh`);
    const bones = new Map<string, {bone: Bone; rest: Matrix4; parentRest: Matrix4 | null}>();
    for (const bone of meshes[0]!.skeleton.bones) {
      const parent = bone.parent;
      bones.set(bone.name, {
        bone,
        rest: bone.matrixWorld.clone(),
        parentRest: parent && !(parent instanceof Bone) ? parent.matrixWorld.clone() : null,
      });
    }
    const restHead = new Map(this.manifest.rigs[preset].bones.map(b => [b.name, b.head_blender_m]));
    const person: Person = {staffId, preset, root, meshes, bones, restHead};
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
    const world = new Map<string, Matrix4>();
    for (const [name, entry] of person.bones) {
      const pose = f.bones[name];
      const restHead = person.restHead.get(name);
      if (!pose || !restHead) throw new Error(`kitchen staff: frame for ${f.staff_id} lacks bone ${name}`);
      world.set(name, posedBoneMatrix(restHead, pose.head, pose.q, entry.rest));
    }
    for (const [name, entry] of person.bones) {
      const parent = entry.bone.parent;
      const parentWorld = parent instanceof Bone ? world.get(parent.name) : entry.parentRest;
      tmpM.copy(parentWorld ?? new Matrix4()).invert().multiply(world.get(name)!);
      tmpM.decompose(entry.bone.position, entry.bone.quaternion, entry.bone.scale);
    }
    person.root.updateMatrixWorld(true);
  }

  private remove(staffId: string) {
    const person = this.people.get(staffId);
    if (!person) return;
    this.group.remove(person.root);
    this.people.delete(staffId);
  }

  /** Remove everyone. Geometry and materials are shared with the parsed templates and stay alive. */
  clear(): void {
    for (const id of [...this.people.keys()]) this.remove(id);
  }
}
