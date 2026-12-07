import {describe, expect, test} from 'bun:test';
import {Matrix4, SkinnedMesh, Vector3, type Object3D} from 'three';
import {GLTFLoader} from 'three/examples/jsm/loaders/GLTFLoader.js';
import {KitchenStaffCrew, STAFF_PRESETS, parseStaffManifest, qRotate, type StaffFrame, type StaffPreset, type Vec3} from './kitchen/kitchen_staff';
import {KitchenStaffView} from './kitchen/staff_rig';

const STAFF_DIR = new URL('../static/kitchen/staff/', import.meta.url);
const manifest = parseStaffManifest(await Bun.file(new URL('staff_rig_manifest.json', STAFF_DIR)).json());
const glbs = Object.fromEntries(
  await Promise.all(STAFF_PRESETS.map(async p => [p, await Bun.file(new URL(manifest.rigs[p].glb_filename, STAFF_DIR)).arrayBuffer()] as const)),
) as Record<StaffPreset, ArrayBuffer>;

const toThree = (v: Vec3) => new Vector3(v[0], v[2], -v[1]);
const toKitchen = (v: Vector3): Vec3 => [v.x, -v.z, v.y];
const dist = (a: Vec3, b: Vec3) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
const sub = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const add = (a: Vec3, b: Vec3): Vec3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];

function skinnedOf(root: Object3D) {
  const meshes: SkinnedMesh[] = [];
  root.traverse(n => {
    if (n instanceof SkinnedMesh) meshes.push(n);
  });
  return meshes;
}

function segmentDistance(p: Vec3, a: Vec3, b: Vec3) {
  const ab = sub(b, a);
  const t = Math.max(0, Math.min(1, (sub(p, a)[0] * ab[0] + sub(p, a)[1] * ab[1] + sub(p, a)[2] * ab[2]) / (ab[0] ** 2 + ab[1] ** 2 + ab[2] ** 2)));
  return dist(p, add(a, [ab[0] * t, ab[1] * t, ab[2] * t]));
}

/** Vertices weighted entirely to one bone, with their rest positions in the kitchen frame. */
function rigidVertices(mesh: SkinnedMesh) {
  const pos = mesh.geometry.getAttribute('position');
  const idx = mesh.geometry.getAttribute('skinIndex');
  const w = mesh.geometry.getAttribute('skinWeight');
  const out: {i: number; bone: string; rest: Vec3}[] = [];
  for (let i = 0; i < pos.count; i++) {
    if (w.getX(i) < 0.999) continue;
    const bone = mesh.skeleton.bones[idx.getX(i)]!.name;
    const rest = new Vector3().fromBufferAttribute(pos, i).applyMatrix4(mesh.bindMatrix);
    out.push({i, bone, rest: toKitchen(rest)});
  }
  return out;
}

function midWalkFrames(): StaffFrame[] {
  const crew = new KitchenStaffCrew(manifest);
  crew.dispatch({staff_id: 'chef-line', seq: 1, preset: 'p95', at: {x: 13.28, y: 6.68, yaw: Math.PI / 2}, goal: {x: 11, y: 9}, activity: 'carry', load: {id: 'tray', mass_kg: 6, size_m: [0.5, 0.35, 0.06]}});
  crew.dispatch({staff_id: 'chef-prep', seq: 1, preset: 'p50', at: {x: 3.88, y: 13.05, yaw: 0}, goal: {x: 4.4, y: 13.05}, activity: 'prep', work_point: {x: 4.9, y: 13.2, z: 0.92}});
  crew.dispatch({staff_id: 'runner', seq: 1, preset: 'p05', at: {x: 6, y: 4, yaw: 0}, goal: {x: 9, y: 4.5}, activity: 'walk'});
  let frames: StaffFrame[] = [];
  for (let k = 0; k < 75; k++) frames = crew.step(1 / 60);
  return frames;
}

describe('chef GLBs', () => {
  test('the detailed visual bodies are the published kitchen-web cohorts with their texture atlases', async () => {
    const hashes = {
      p05: '7c60cd792fc7ba7483e08521d9e1afcdee1cc62ef21ab1fac86cc3576e8e520f',
      p50: '2c20e84099f983afd6a4f7b00a80fb1e5cd4d2e27caeaf42479640d6a2900513',
      p95: '5cfb94bbbce60fef95af1ce298a4a225f9608443be16ed368440be70221a7d3f',
    };
    for (const preset of STAFF_PRESETS) {
      const bytes = await Bun.file(new URL(`${preset}.glb`, STAFF_DIR)).arrayBuffer();
      expect(new Bun.CryptoHasher('sha256').update(bytes).digest('hex')).toBe(hashes[preset]);
      const n = new DataView(bytes).getUint32(12, true);
      const gltf = JSON.parse(new TextDecoder().decode(new Uint8Array(bytes, 20, n)));
      expect(gltf.skins[0].joints).toHaveLength(61);
      expect(gltf.meshes.map((m: {name: string}) => m.name)).toContain('eyes');
      expect(gltf.meshes).toHaveLength(11);
      expect(gltf.images.filter((im: {mimeType: string}) => im.mimeType === 'image/webp')).toHaveLength(9);
    }
  });

  test('bind pose is the manifest rest pose: every skin joint sits on its manifest head', async () => {
    for (const preset of STAFF_PRESETS) {
      const gltf = await new GLTFLoader().parseAsync(glbs[preset].slice(0), '');
      expect(gltf.animations).toHaveLength(0);
      gltf.scene.updateMatrixWorld(true);
      const meshes = skinnedOf(gltf.scene);
      expect(meshes.length).toBeGreaterThan(0);
      // One body: every primitive shares the skeleton's joints and the bind matrix.
      for (const m of meshes) {
        expect(m.skeleton.bones.map(b => b.uuid)).toEqual(meshes[0]!.skeleton.bones.map(b => b.uuid));
        expect(m.bindMatrix.equals(meshes[0]!.bindMatrix)).toBe(true);
      }
      const mesh = meshes[0]!;
      expect(mesh.skeleton.bones).toHaveLength(29);
      const heads = new Map(manifest.rigs[preset].bones.map(b => [b.name, b.head_blender_m]));
      for (const [j, bone] of mesh.skeleton.bones.entries()) {
        const world = bone.getWorldPosition(new Vector3());
        expect(dist(toKitchen(world), heads.get(bone.name)!)).toBeLessThan(1e-5);
        // Bind matrices are the rest matrices: skinning at rest is the identity.
        const skin = new Matrix4().multiplyMatrices(bone.matrixWorld, mesh.skeleton.boneInverses[j]!).multiply(mesh.bindMatrix);
        const identity = new Matrix4();
        for (let e = 0; e < 16; e++) expect(Math.abs(skin.elements[e]! - identity.elements[e]!)).toBeLessThan(1e-5);
      }
    }
  });

  test('the view refuses GLB bytes that are not the manifest\'s', async () => {
    const tampered = glbs.p50.slice(0);
    const bytes = new Uint8Array(tampered);
    bytes[2048] = bytes[2048]! ^ 0x01;
    await expect(KitchenStaffView.fromGlbBytes(manifest, {p50: tampered})).rejects.toThrow('sha256');
  });
});

describe('posed people in the scene', () => {
  test('three bones, skin and capsules follow the crew frames', async () => {
    const view = await KitchenStaffView.fromGlbBytes(manifest, {p05: glbs.p05.slice(0), p50: glbs.p50.slice(0), p95: glbs.p95.slice(0)});
    const frames = midWalkFrames();
    expect(frames.map(f => f.phase)).toContain('walking');
    view.sync(frames);
    expect(view.group.children).toHaveLength(3);
    for (const f of frames) {
      const meshes = view.meshes(f.staff_id);
      expect(meshes.length).toBeGreaterThan(0);
      for (const m of meshes) {
        expect(m.frustumCulled).toBe(false);
        expect(m.castShadow).toBe(true);
      }
      const mesh = meshes[0]!;
      expect(view.object(f.staff_id)!.userData.staff_id).toBe(f.staff_id);
      const rest = new Map(manifest.rigs[f.preset].bones.map(b => [b.name, b]));
      // Bones: posed head and tail of every bone match the frame.
      for (const bone of mesh.skeleton.bones) {
        const pose = f.bones[bone.name]!;
        const mb = rest.get(bone.name)!;
        expect(dist(toKitchen(bone.getWorldPosition(new Vector3())), pose.head)).toBeLessThan(1e-6);
        // A point one bone-length along the rest bone lands on the posed tail.
        const restWorldInv = new Matrix4();
        const gltfRest = toThree(mb.tail_blender_m);
        const posedTail = toKitchen(gltfRest.clone().applyMatrix4(restWorldInv.copy(view.restMatrix(f.staff_id, bone.name)!).invert()).applyMatrix4(bone.matrixWorld));
        expect(dist(posedTail, pose.tail)).toBeLessThan(1e-6);
      }
      // Skin: a vertex weighted to one bone moves rigidly with it, in every body primitive.
      const verts = meshes.flatMap(m => rigidVertices(m).map(v => ({...v, m})));
      expect(verts.length).toBeGreaterThan(200);
      for (const v of verts) {
        const pose = f.bones[v.bone]!;
        const expected = add(pose.head, qRotate(pose.q, sub(v.rest, rest.get(v.bone)!.head_blender_m)));
        const skinned = toKitchen(v.m.applyBoneTransform(v.i, new Vector3().fromBufferAttribute(v.m.geometry.getAttribute('position'), v.i)).applyMatrix4(v.m.matrixWorld));
        expect(dist(skinned, expected)).toBeLessThan(1e-5);
      }
      // Capsules: limb skin keeps its rest distance to the posed capsule of its bone, so the published volumes
      // are where the drawn body is.
      const capsules = manifest.rigs[f.preset].collision_capsules;
      for (const id of ['thigh_L', 'shin_R', 'upper_arm_L', 'forearm_R'] as const) {
        const c = capsules.find(c => c.capsule_id === id)!;
        const posed = f.volumes.find(v => v.capsule_id === id)!;
        const onBone = verts.filter(v => v.bone === c.bone_name);
        expect(onBone.length).toBeGreaterThan(10);
        for (const v of onBone) {
          const pose = f.bones[v.bone]!;
          const now = add(pose.head, qRotate(pose.q, sub(v.rest, rest.get(v.bone)!.head_blender_m)));
          expect(Math.abs(segmentDistance(now, posed.p0, posed.p1) - segmentDistance(v.rest, c.p0_m, c.p1_m))).toBeLessThan(1e-6);
        }
      }
    }
    // People not in the frame list leave the scene; a preset change re-spawns the person on the new rig.
    view.sync(frames.filter(f => f.staff_id !== 'runner'));
    expect(view.group.children).toHaveLength(2);
    expect(view.object('runner')).toBeUndefined();
    const line = frames.find(f => f.staff_id === 'chef-line')!;
    const crew = new KitchenStaffCrew(manifest);
    crew.dispatch({staff_id: 'chef-line', seq: 1, preset: 'p05', at: line.root, goal: line.root, activity: 'walk'});
    view.sync(crew.frames());
    expect(view.object('chef-line')!.userData.preset).toBe('p05');
    expect(view.group.children).toHaveLength(1);
    view.clear();
    expect(view.group.children).toHaveLength(0);
  });

  test('drawn hands follow the gestures: the pinch bone sits on the work point and a bent wrist carries its skin', async () => {
    const view = await KitchenStaffView.fromGlbBytes(manifest, {p50: glbs.p50.slice(0)});
    const work = {x: 4.9, y: 13.2, z: 0.92};
    for (const gesture of ['touch', 'ladle'] as const) {
      const crew = new KitchenStaffCrew(manifest);
      crew.dispatch({staff_id: 'chef-prep', seq: 1, preset: 'p50', at: {x: 3.88, y: 13.05, yaw: 0}, goal: {x: 4.4, y: 13.05}, activity: 'prep', work_point: work, gesture});
      let f = crew.frames()[0]!;
      // Into the gesture, past its hand-over, at the top of a ladle scoop (1.25 s period).
      for (let k = 0; k < 600 && !(f.gesture === gesture && Math.abs(f.audit.joint_angles_deg.wrist_flex_r - (gesture === 'ladle' ? 25 : 0)) < 0.5 && f.time_s > 4); k++) f = crew.step(1 / 60)[0]!;
      expect(f.gesture).toBe(gesture);
      view.sync([f]);
      const meshes = view.meshes('chef-prep');
      const pinch = meshes[0]!.skeleton.bones.find(b => b.name === 'pinch_grip_R')!;
      expect(dist(toKitchen(pinch.getWorldPosition(new Vector3())), f.sockets.pinch_grip_R)).toBeLessThan(1e-6);
      if (gesture === 'touch') expect(dist(f.sockets.pinch_grip_R, [work.x, work.y, work.z])).toBeLessThan(1e-6);
      else expect(f.audit.joint_angles_deg.wrist_flex_r).toBeGreaterThan(24.5);
      const rest = new Map(manifest.rigs.p50.bones.map(b => [b.name, b]));
      const hand = meshes.flatMap(m => rigidVertices(m).map(v => ({...v, m}))).filter(v => v.bone === 'hand_R');
      expect(hand.length).toBeGreaterThan(10);
      for (const v of hand) {
        const pose = f.bones.hand_R!;
        const expected = add(pose.head, qRotate(pose.q, sub(v.rest, rest.get('hand_R')!.head_blender_m)));
        const skinned = toKitchen(v.m.applyBoneTransform(v.i, new Vector3().fromBufferAttribute(v.m.geometry.getAttribute('position'), v.i)).applyMatrix4(v.m.matrixWorld));
        expect(dist(skinned, expected)).toBeLessThan(1e-5);
      }
    }
  });

  test('a frame for a preset the view did not load is an error, not a stand-in', async () => {
    const view = await KitchenStaffView.fromGlbBytes(manifest, {p50: glbs.p50.slice(0)});
    const crew = new KitchenStaffCrew(manifest);
    crew.dispatch({staff_id: 'x', seq: 1, preset: 'p95', goal: {x: 0, y: 0}, activity: 'walk'});
    expect(() => view.sync(crew.frames())).toThrow('p95');
    expect(view.object('x')).toBeUndefined();
    expect(view.group.children).toHaveLength(0);
  });
});
