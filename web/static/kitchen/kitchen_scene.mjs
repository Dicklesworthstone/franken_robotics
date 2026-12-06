import * as THREE from 'three';
import {GLTFLoader} from 'three/addons/loaders/GLTFLoader.js';

const ASSET = '/kitchen/assets/commissary_catering_3200';
export const GUIDE_LAYER = 1;
export const INTERIOR_LAYER = 2;
const Y = new THREE.Vector3(0, 1, 0);
const BELT = new THREE.BoxGeometry(1, 1, 1);
const BASIS = new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(1, 0, 0), -Math.PI / 2);
const INVERSE_BASIS = BASIS.clone().invert();

export function blenderPosition([x, y, z], out = new THREE.Vector3()) {
  return out.set(x, z, -y);
}

export function blenderRotation(pose, out = new THREE.Quaternion()) {
  if (pose.quat_xyzw?.length === 4) out.fromArray(pose.quat_xyzw).normalize();
  else out.setFromEuler(new THREE.Euler(pose.roll ?? 0, pose.pitch ?? 0, pose.yaw ?? 0, 'ZYX'));
  return out.premultiply(BASIS).multiply(INVERSE_BASIS);
}

// A positive Blender yaw turns +X toward +Y, which exports as Three.js -Z.
const north = new THREE.Vector3(0, 0, -1);
for (const pose of [{yaw: Math.PI / 2}, {quat_xyzw: [0, 0, Math.SQRT1_2, Math.SQRT1_2]}]) {
  const heading = new THREE.Vector3(1, 0, 0).applyQuaternion(blenderRotation(pose));
  if (heading.distanceTo(north) > 1e-9) throw new Error('Kitchen coordinate frame mismatch');
}

const matte = color => new THREE.MeshStandardMaterial({color, roughness: 0.83});
const flat = color => new THREE.MeshBasicMaterial({color});

function box(parent, material, size, position) {
  const mesh = new THREE.Mesh(BELT, material);
  mesh.scale.fromArray(size);
  mesh.position.fromArray(position);
  parent.add(mesh);
  return mesh;
}

async function loadJson(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url} · HTTP ${response.status}`);
  return response.json();
}

function addLighting(scene, width, depth, ceiling) {
  scene.add(new THREE.HemisphereLight(0xe7efff, 0x746459, 1.05));
  const key = new THREE.DirectionalLight(0xffe6c7, 1.55);
  key.target.position.set(width / 2, 0, -depth / 2);
  key.position.copy(key.target.position).add(new THREE.Vector3(-6, 16, 5));
  key.castShadow = true;
  const radius = Math.hypot(width, depth) * 0.53;
  Object.assign(key.shadow.camera, {left: -radius, right: radius, top: radius, bottom: -radius, near: 0.4, far: 38});
  key.shadow.camera.updateProjectionMatrix();
  key.shadow.mapSize.set(2048, 2048);
  key.shadow.normalBias = 0.022;
  key.shadow.bias = -0.0002;
  scene.add(key, key.target);

  const casing = matte(0x625b50);
  const diffuser = flat(0xffe7bd);
  for (const x of [width * 0.25, width * 0.73]) {
    for (const z of [-depth * 0.25, -depth * 0.72]) {
      const bay = new THREE.PointLight(0xffdfaa, 14, 8, 2);
      bay.position.set(x, ceiling - 0.37, z);
      scene.add(bay);
      box(scene, casing, [2.15, 0.1, 0.32], [x, ceiling - 0.1, z]).layers.set(INTERIOR_LAYER);
      box(scene, diffuser, [2.07, 0.03, 0.25], [x, ceiling - 0.157, z]).layers.set(INTERIOR_LAYER);
    }
  }
}

function finishFloor(model) {
  model.getObjectByName('arch_floor_quarry_tile')?.traverse(mesh => {
    if (mesh.material?.name !== 'quarry_tile_floor' || mesh.material.map) return;
    // The exemplar slab has no UVs. A meter-aligned repeat keeps the quarry
    // tile joint scale consistent in both the overview and the low FPV camera.
    const position = mesh.geometry.attributes.position;
    const uv = new Float32Array(position.count * 2);
    for (let i = 0; i < position.count; i++) {
      uv[i * 2] = position.getX(i) * 2.5;
      uv[i * 2 + 1] = -position.getZ(i) * 2.5;
    }
    mesh.geometry.setAttribute('uv', new THREE.BufferAttribute(uv, 2));
    const size = 32;
    const pixels = new Uint8Array(size * size * 4);
    for (let y = 0; y < size; y++) {
      for (let x = 0; x < size; x++) {
        const i = (y * size + x) * 4;
        const tone = x === 0 || y === 0 ? 136 : 172 + ((x * 19 + y * 7 + x * y) % 9);
        pixels.set([tone, tone - 2, tone - 6, 255], i);
      }
    }
    const tile = new THREE.DataTexture(pixels, size, size);
    tile.colorSpace = THREE.SRGBColorSpace;
    tile.wrapS = tile.wrapT = THREE.RepeatWrapping;
    tile.generateMipmaps = true;
    tile.minFilter = THREE.LinearMipmapLinearFilter;
    tile.magFilter = THREE.LinearFilter;
    tile.anisotropy = 4;
    tile.needsUpdate = true;
    mesh.material.map = tile;
    mesh.material.needsUpdate = true;
  });
}

function finishGlazing(model) {
  const seen = new Set();
  model.traverse(mesh => {
    for (const material of [mesh.material].flat()) {
      if (seen.has(material)) { mesh.castShadow = false; continue; }
      if (!material?.transmission) continue;
      seen.add(material);
      // In this dual-camera viewer, alpha glazing keeps the glass and PVC
      // silhouettes without redrawing the entire room for refraction per eye.
      material.opacity = THREE.MathUtils.lerp(0.74, 0.28, material.transmission);
      material.transmission = 0;
      material.transparent = true;
      material.depthWrite = false;
      material.forceSinglePass = true;
      material.needsUpdate = true;
      mesh.castShadow = false;
    }
  });
}

function makeWayfinding(stateMetadata) {
  const group = new THREE.Group();
  const waypoints = stateMetadata.speed_rack_corridor_proof.waypoints_m;
  const edge = flat(0x769598);
  const pin = flat(0xf3c279);
  const geometry = new THREE.RingGeometry(0.115, 0.15, 24);
  const points = new Map();
  for (const {node, pos_m} of waypoints) {
    const marker = new THREE.Mesh(geometry, pin);
    marker.name = node;
    marker.rotation.x = -Math.PI / 2;
    blenderPosition(pos_m, marker.position).y += 0.019;
    group.add(marker);
    points.set(node, marker.position);
  }
  for (const {min_m, max_m} of stateMetadata.walk_mesh_corridors) {
    const a = blenderPosition(min_m);
    const b = blenderPosition(max_m);
    const height = a.y + 0.012;
    for (const x of [a.x, b.x]) box(group, edge, [0.018, 0.006, a.z - b.z], [x, height, (a.z + b.z) / 2]);
    for (const z of [a.z, b.z]) box(group, edge, [b.x - a.x, 0.006, 0.018], [(a.x + b.x) / 2, height, z]);
  }
  group.traverse(object => object.layers.set(GUIDE_LAYER));
  return {group, waypoints, points};
}

function findDoors(model, manifest) {
  const names = {
    combi_door: 'fx_combi_rollin_1_cavity_door',
    walkin_door: 'fx_walkin_cooler_14x16_cam_door',
  };
  const joints = manifest.fixtures.flatMap(fixture => fixture.joints ?? []);
  return Object.entries(names).map(([hazard, name]) => {
    const door = model.getObjectByName(name);
    const joint = joints.find(entry => entry.node_name === name);
    if (!door || !joint) throw new Error(`Missing door articulation · ${name}`);
    const axis = blenderPosition({x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1]}[joint.hinge_axis]);
    // Blender exported these mesh origins at the joint pivots.
    return {hazard, door, axis, angle: joint.angle_min_rad, rest: door.quaternion.clone(), joint};
  });
}

function makeRollingRack(model) {
  const template = model.getObjectByName('fx_speedrack_1');
  if (!template) throw new Error('Missing speed rack geometry');
  const rack = template.clone(true);
  rack.position.set(0, 0, 0);
  rack.quaternion.identity();
  const bounds = new THREE.Box3().setFromObject(rack);
  const center = bounds.getCenter(new THREE.Vector3());
  rack.position.set(-center.x, -bounds.min.y, -center.z);
  const pivot = new THREE.Group();
  pivot.name = 'hazard-speedrack';
  pivot.visible = false;
  pivot.add(rack);
  const casters = rack.children.filter(object => object.name.includes('_caster_'));
  return {pivot, casters, size: bounds.getSize(new THREE.Vector3())};
}

export async function loadKitchen() {
  const [gltf, manifest, metadata] = await Promise.all([
    new GLTFLoader().loadAsync(`${ASSET}.glb`),
    loadJson(`${ASSET}.scene3d.v1.json`),
    loadJson(`${ASSET}.site_metadata.json`),
  ]);
  const {width_m: width, depth_m: depth, ceiling_height_m: ceiling} = manifest.room_shell;
  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0x19242c);
  const model = gltf.scene;
  scene.add(model);
  // The GLB already uses the manifest's glTF frame. Convert only incoming Z-up data.
  model.traverse(object => {
    if (!object.isMesh) return;
    object.castShadow = object.name !== 'arch_floor_quarry_tile' && object.name !== 'arch_ceiling_slab';
    object.receiveShadow = true;
  });
  model.getObjectByName('arch_ceiling_slab')?.traverse(object => { object.layers.set(INTERIOR_LAYER); });
  finishFloor(model);
  finishGlazing(model);
  box(scene, matte(0x29333b), [width + 0.72, 0.28, depth + 0.72], [width / 2, -0.27, -depth / 2]).receiveShadow = true;
  box(scene, matte(0x1e2931), [140, 0.1, 140], [width / 2, -0.46, -depth / 2]).receiveShadow = true;
  addLighting(scene, width, depth, ceiling);
  const wayfinding = makeWayfinding(metadata);
  scene.add(wayfinding.group);

  const doors = findDoors(model, manifest);
  const rack = makeRollingRack(model);
  scene.add(rack.pivot);

  const wetSpill = new THREE.Mesh(
    new THREE.CircleGeometry(1.15, 28),
    new THREE.MeshStandardMaterial({
      color: 0x3988b8,
      roughness: 0.08,
      metalness: 0.2,
      transparent: true,
      opacity: 0.56,
    }),
  );
  wetSpill.rotation.x = -Math.PI / 2;
  wetSpill.scale.set(0.8, 1.85, 1);
  wetSpill.position.set(7.362, 0.012, -8.8);
  wetSpill.visible = false;
  scene.add(wetSpill);

  const turn = new THREE.Quaternion();
  const a = new THREE.Vector3();
  const b = new THREE.Vector3();
  let deployment = 0;
  function updateHazards(state, dt) {
    wetSpill.visible = Boolean(state?.hazards?.wet_floor);
    for (const hinge of doors) {
      const {hazard, door, rest, joint, axis} = hinge;
      const goal = state?.hazards?.[hazard] ? joint.angle_max_rad : joint.angle_min_rad;
      hinge.angle = THREE.MathUtils.damp(hinge.angle, goal, 5, dt);
      // Both leaves extend along local +X. A clockwise swing moves them
      // outward into the fixture's registered world-space door sweep.
      door.quaternion.copy(rest).premultiply(turn.setFromAxisAngle(axis, -hinge.angle));
    }
    const obstacle = state?.dynamic_obstacles?.find(entry => entry.id === 'hazard-speedrack');
    const active = obstacle?.active ?? Boolean(state?.hazards?.speedrack_aisle);
    deployment = THREE.MathUtils.damp(deployment, active ? 1 : 0, 4.5, dt);
    rack.pivot.visible = active || deployment > 0.025;
    if (!rack.pivot.visible) return;
    blenderPosition(obstacle?.min_m ?? [6.95, 7.2, 0], a);
    blenderPosition(obstacle?.max_m ?? [7.65, 7.9, 1.8], b);
    const travel = (1 - deployment) * 0.85;
    rack.pivot.position.set((a.x + b.x) / 2 + travel, a.y, (a.z + b.z) / 2);
    rack.pivot.scale.set((b.x - a.x) / rack.size.x, (b.y - a.y) / rack.size.y, (a.z - b.z) / rack.size.z);
    for (const caster of rack.casters) caster.rotation.z = travel / 0.075;
  }

  return {scene, model, manifest, metadata, ...wayfinding, updateHazards, rack: rack.pivot, doors, wetSpill};
}
