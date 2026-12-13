import * as THREE from 'three';
import {GLTFLoader} from 'three/addons/loaders/GLTFLoader.js';

const ASSET = '/kitchen/assets/commissary_catering_3200';
export const GUIDE_LAYER = 1;
export const INTERIOR_LAYER = 2;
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

function addLighting(scene, width, depth, ceiling, shadowMapSize = 2048) {
  scene.add(new THREE.HemisphereLight(0xdaf0ff, 0x26333d, 0.58));
  const key = new THREE.DirectionalLight(0xfff1dc, 1.32);
  key.target.position.set(width / 2, 0, -depth / 2);
  key.position.copy(key.target.position).add(new THREE.Vector3(-10, 14, 9));
  key.castShadow = true;
  const radius = Math.hypot(width, depth) * 0.56;
  Object.assign(key.shadow.camera, {left: -radius, right: radius, top: radius, bottom: -radius, near: 0.4, far: 44});
  key.shadow.camera.updateProjectionMatrix();
  key.shadow.mapSize.set(shadowMapSize, shadowMapSize);
  key.shadow.normalBias = 0.018;
  key.shadow.bias = -0.0002;
  scene.add(key, key.target);

  // Cool sky fill / rim light from opposite diagonal so stainless bevels & CAD robots gleam
  const fill = new THREE.DirectionalLight(0x7cc8ff, 0.52);
  fill.target.position.set(width / 2, 0, -depth / 2);
  fill.position.copy(fill.target.position).add(new THREE.Vector3(11, 9, -9));
  scene.add(fill, fill.target);

  const casing = matte(0x52616b);
  const diffuser = new THREE.MeshStandardMaterial({
    color: 0xffefd2,
    emissive: 0xffdfad,
    emissiveIntensity: 1.25,
    roughness: 0.25,
  });
  for (const x of [width * 0.25, width * 0.73]) {
    for (const z of [-depth * 0.25, -depth * 0.72]) {
      const bay = new THREE.PointLight(0xffe6c2, 1.25, 11.5, 1.6);
      bay.position.set(x, ceiling - 0.37, z);
      scene.add(bay);
      box(scene, casing, [2.25, 0.09, 0.34], [x, ceiling - 0.1, z]).layers.set(INTERIOR_LAYER);
      box(scene, diffuser, [2.14, 0.032, 0.26], [x, ceiling - 0.155, z]).layers.set(INTERIOR_LAYER);
    }
  }
}

/** Procedural 128x64 studio equirectangular IBL so metals and clearcoat shells reflect bright architectural bays. */
function makeStudioEnvironmentTexture() {
  const w = 128;
  const h = 64;
  const data = new Uint8Array(w * h * 4);
  for (let y = 0; y < h; y++) {
    const v = 1 - y / (h - 1); // 1 = zenith (+Y), 0 = nadir (-Y)
    for (let x = 0; x < w; x++) {
      const u = x / (w - 1);
      const phi = u * Math.PI * 2;
      let r = 0.08;
      let g = 0.11;
      let b = 0.14;
      if (v > 0.52) {
        // Upper studio dome + 2 bright overhead warm luminaire strips
        const sky = (v - 0.52) / 0.48;
        r = 0.28 + 0.32 * sky;
        g = 0.36 + 0.36 * sky;
        b = 0.46 + 0.34 * sky;
        const stripA = Math.exp(-Math.pow((v - 0.78) * 10, 2)) * (0.55 + 0.45 * Math.cos(phi * 2));
        const stripB = Math.exp(-Math.pow((v - 0.92) * 14, 2));
        const softbox = Math.max(0, stripA) * 0.55 + stripB * 0.65;
        r += softbox * 0.85;
        g += softbox * 0.78;
        b += softbox * 0.62;
      } else if (v > 0.45) {
        // Cool metallic horizon rim band
        const band = 1 - Math.abs(v - 0.485) / 0.035;
        r = 0.22 + 0.26 * band;
        g = 0.32 + 0.32 * band;
        b = 0.42 + 0.38 * band;
      } else {
        // Ground bounce (warm quarry tile tint)
        const f = v / 0.45;
        r = 0.09 + 0.10 * f;
        g = 0.11 + 0.11 * f;
        b = 0.13 + 0.12 * f;
      }
      const idx = (y * w + x) * 4;
      data[idx] = Math.min(255, Math.max(0, Math.round(r * 255)));
      data[idx + 1] = Math.min(255, Math.max(0, Math.round(g * 255)));
      data[idx + 2] = Math.min(255, Math.max(0, Math.round(b * 255)));
      data[idx + 3] = 255;
    }
  }
  const tex = new THREE.DataTexture(data, w, h, THREE.RGBAFormat);
  tex.mapping = THREE.EquirectangularReflectionMapping;
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.magFilter = THREE.LinearFilter;
  tex.minFilter = THREE.LinearFilter;
  tex.generateMipmaps = false;
  tex.needsUpdate = true;
  return tex;
}

/** Generate directional brushed stainless steel color + roughness textures. */
function makeStainlessTextures(maxAnisotropy = 8) {
  const size = 128;
  const col = new Uint8Array(size * size * 4);
  const rgh = new Uint8Array(size * size * 4);
  for (let y = 0; y < size; y++) {
    const streak = ((Math.sin(y * 1.9) * 7 + Math.cos(y * 0.63) * 5) | 0);
    for (let x = 0; x < size; x++) {
      const grain = (((x * 13 + y * 53) % 15) - 7) + streak;
      const base = Math.min(228, Math.max(176, 202 + grain));
      const rv = Math.min(130, Math.max(66, 92 - grain * 2));
      const i = (y * size + x) * 4;
      col.set([base - 4, base, base + 5, 255], i);
      rgh.set([rv, rv, rv, 255], i);
    }
  }
  const map = new THREE.DataTexture(col, size, size);
  map.colorSpace = THREE.SRGBColorSpace;
  map.wrapS = map.wrapT = THREE.RepeatWrapping;
  map.generateMipmaps = true;
  map.minFilter = THREE.LinearMipmapLinearFilter;
  map.magFilter = THREE.LinearFilter;
  map.anisotropy = maxAnisotropy;
  map.needsUpdate = true;

  const roughnessMap = new THREE.DataTexture(rgh, size, size);
  roughnessMap.wrapS = roughnessMap.wrapT = THREE.RepeatWrapping;
  roughnessMap.generateMipmaps = true;
  roughnessMap.minFilter = THREE.LinearMipmapLinearFilter;
  roughnessMap.magFilter = THREE.LinearFilter;
  roughnessMap.anisotropy = maxAnisotropy;
  roughnessMap.needsUpdate = true;
  return {map, roughnessMap};
}

/** Architectural insulated cooler & wall panel texture with vertical seams. */
function makePanelTextures(maxAnisotropy = 8) {
  const size = 128;
  const col = new Uint8Array(size * size * 4);
  const rgh = new Uint8Array(size * size * 4);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const seam = x % 64 <= 1 || y <= 1;
      const speck = ((x * 29 + y * 17) % 7) - 3;
      const base = seam ? 114 : 158 + speck;
      const rv = seam ? 205 : 158 + speck * 2;
      const i = (y * size + x) * 4;
      col.set([base - 3, base + 1, base + 5, 255], i);
      rgh.set([rv, rv, rv, 255], i);
    }
  }
  const map = new THREE.DataTexture(col, size, size);
  map.colorSpace = THREE.SRGBColorSpace;
  map.wrapS = map.wrapT = THREE.RepeatWrapping;
  map.generateMipmaps = true;
  map.minFilter = THREE.LinearMipmapLinearFilter;
  map.magFilter = THREE.LinearFilter;
  map.anisotropy = maxAnisotropy;
  map.needsUpdate = true;

  const roughnessMap = new THREE.DataTexture(rgh, size, size);
  roughnessMap.wrapS = roughnessMap.wrapT = THREE.RepeatWrapping;
  roughnessMap.generateMipmaps = true;
  roughnessMap.minFilter = THREE.LinearMipmapLinearFilter;
  roughnessMap.magFilter = THREE.LinearFilter;
  roughnessMap.anisotropy = maxAnisotropy;
  roughnessMap.needsUpdate = true;
  return {map, roughnessMap};
}

/** Assign world-scaled box UVs cleanly to untextured GLB meshes so procedural maps tile evenly without warnings. */
function ensureBoxUvs(mesh, scale = 1.6) {
  const geo = mesh.geometry;
  const pos = geo?.attributes?.position;
  if (!pos) return;
  const norm = geo.attributes.normal;
  const uv = new Float32Array(pos.count * 2);
  for (let i = 0; i < pos.count; i++) {
    const px = pos.getX(i);
    const py = pos.getY(i);
    const pz = pos.getZ(i);
    const nx = norm ? Math.abs(norm.getX(i)) : 0;
    const ny = norm ? Math.abs(norm.getY(i)) : 1;
    const nz = norm ? Math.abs(norm.getZ(i)) : 0;
    if (ny >= nx && ny >= nz) {
      uv[i * 2] = px * scale;
      uv[i * 2 + 1] = -pz * scale;
    } else if (nx >= nz) {
      uv[i * 2] = -pz * scale;
      uv[i * 2 + 1] = py * scale;
    } else {
      uv[i * 2] = px * scale;
      uv[i * 2 + 1] = py * scale;
    }
  }
  geo.setAttribute('uv', new THREE.BufferAttribute(uv, 2));
}

export function finishPbrMaterials(model, maxAnisotropy = 8) {
  const stainless = makeStainlessTextures(maxAnisotropy);
  const panel = makePanelTextures(maxAnisotropy);
  const seen = new Set();
  model.traverse(obj => {
    if (obj.isMesh && obj.geometry && obj.name !== 'arch_floor_quarry_tile') {
      ensureBoxUvs(obj, 1.45);
    }
    for (const mat of [obj.material].flat()) {
      if (!mat || seen.has(mat)) continue;
      seen.add(mat);
      const name = (mat.name || '').toLowerCase();
      if (name === 'quarry_tile_floor' || mat.transmission > 0) continue;
      const isMetal = typeof mat.metalness === 'number' && mat.metalness > 0.35;
      if (isMetal) {
        // Real brushed stainless steel backed by scene.environment IBL
        mat.metalness = 0.78;
        mat.roughness = 0.42;
        mat.map = stainless.map;
        mat.roughnessMap = stainless.roughnessMap;
        if (mat.color) mat.color.setHex(0xdce5ec);
      } else {
        if (!mat.map && !mat.transparent) {
          mat.map = panel.map;
          mat.roughnessMap = panel.roughnessMap;
        }
        if (mat.color) {
          const lum = 0.299 * mat.color.r + 0.587 * mat.color.g + 0.114 * mat.color.b;
          if (lum > 0.42) mat.color.multiplyScalar(0.42 / lum);
          else if (lum < 0.12) mat.color.lerp(new THREE.Color(0x52606c), 0.55);
        }
        if (typeof mat.roughness === 'number') mat.roughness = Math.max(0.54, mat.roughness);
      }
      if (typeof mat.emissiveIntensity === 'number' && mat.emissiveIntensity > 0.25) {
        mat.emissiveIntensity = 0.25;
      }
      mat.needsUpdate = true;
    }
  });
}

function finishFloor(model, maxAnisotropy = 8) {
  model.getObjectByName('arch_floor_quarry_tile')?.traverse(mesh => {
    if (mesh.material?.name !== 'quarry_tile_floor' || mesh.material.map) return;
    const position = mesh.geometry.attributes.position;
    const uv = new Float32Array(position.count * 2);
    for (let i = 0; i < position.count; i++) {
      uv[i * 2] = position.getX(i) * 2.5;
      uv[i * 2 + 1] = -position.getZ(i) * 2.5;
    }
    mesh.geometry.setAttribute('uv', new THREE.BufferAttribute(uv, 2));
    const size = 128;
    const pixels = new Uint8Array(size * size * 4);
    const rough = new Uint8Array(size * size * 4);
    const norm = new Uint8Array(size * size * 4);
    for (let y = 0; y < size; y++) {
      for (let x = 0; x < size; x++) {
        const i = (y * size + x) * 4;
        const grout = x <= 3 || y <= 3;
        const bevelX = x === 4 ? -32 : x === size - 1 ? 32 : 0;
        const bevelY = y === 4 ? -32 : y === size - 1 ? 32 : 0;
        if (grout) {
          pixels.set([30, 38, 46, 255], i);
          rough.set([228, 228, 228, 255], i);
          norm.set([128, 128, 255, 255], i);
        } else {
          const grain = ((x * 23 + y * 13 + x * y) % 15) - 7;
          const base = 76 + grain;
          pixels.set([base, base + 8, base + 15, 255], i);
          const rv = 112 + (grain * 2);
          rough.set([rv, rv, rv, 255], i);
          norm.set([128 + bevelX, 128 + bevelY, 255, 255], i);
        }
      }
    }
    const tile = new THREE.DataTexture(pixels, size, size);
    tile.colorSpace = THREE.SRGBColorSpace;
    tile.wrapS = tile.wrapT = THREE.RepeatWrapping;
    tile.generateMipmaps = true;
    tile.minFilter = THREE.LinearMipmapLinearFilter;
    tile.magFilter = THREE.LinearFilter;
    tile.anisotropy = maxAnisotropy;
    tile.needsUpdate = true;

    const roughMap = new THREE.DataTexture(rough, size, size);
    roughMap.wrapS = roughMap.wrapT = THREE.RepeatWrapping;
    roughMap.generateMipmaps = true;
    roughMap.minFilter = THREE.LinearMipmapLinearFilter;
    roughMap.magFilter = THREE.LinearFilter;
    roughMap.anisotropy = maxAnisotropy;
    roughMap.needsUpdate = true;

    const normalMap = new THREE.DataTexture(norm, size, size);
    normalMap.wrapS = normalMap.wrapT = THREE.RepeatWrapping;
    normalMap.generateMipmaps = true;
    normalMap.minFilter = THREE.LinearMipmapLinearFilter;
    normalMap.magFilter = THREE.LinearFilter;
    normalMap.anisotropy = maxAnisotropy;
    normalMap.needsUpdate = true;

    mesh.material.map = tile;
    mesh.material.roughnessMap = roughMap;
    mesh.material.normalMap = normalMap;
    mesh.material.normalScale.set(0.35, 0.35);
    mesh.material.roughness = 0.58;
    mesh.material.metalness = 0.14;
    mesh.material.polygonOffset = true;
    mesh.material.polygonOffsetFactor = 0.05;
    mesh.material.polygonOffsetUnits = 2;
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

// True when every shell of the geometry is closed, consistently wound and encloses positive volume. Corners are
// welded by position (0.01 mm), since the export splits vertices along hard edges.
function isClosedOutwardSolid(geometry) {
  const position = geometry.attributes.position;
  const index = geometry.index;
  if (!position || position.count < 4) return false;
  const ids = new Int32Array(position.count);
  const welded = new Map();
  const corners = [];
  for (let i = 0; i < position.count; i++) {
    const x = position.getX(i), y = position.getY(i), z = position.getZ(i);
    const key = `${Math.round(x * 1e5)},${Math.round(y * 1e5)},${Math.round(z * 1e5)}`;
    let id = welded.get(key);
    if (id === undefined) {
      id = welded.size;
      welded.set(key, id);
      corners.push(x, y, z);
    }
    ids[i] = id;
  }
  const count = welded.size;
  const shell = new Int32Array(count).map((_, i) => i);
  const root = i => {
    while (shell[i] !== i) i = shell[i] = shell[shell[i]];
    return i;
  };
  const edges = new Map();
  const volume = new Map();
  const corner = index ? i => ids[index.getX(i)] : i => ids[i];
  const end = index ? index.count : position.count;
  const triangles = [];
  for (let t = 0; t + 2 < end; t += 3) {
    const a = corner(t), b = corner(t + 1), c = corner(t + 2);
    if (a === b || b === c || c === a) continue;
    triangles.push(a, b, c);
    for (const key of [a * count + b, b * count + c, c * count + a]) edges.set(key, (edges.get(key) ?? 0) + 1);
    shell[root(a)] = root(b);
    shell[root(b)] = root(c);
  }
  if (!triangles.length) return false;
  // Closed and consistently wound: each directed edge is matched by as many reverse edges.
  for (const [key, uses] of edges) {
    const from = Math.floor(key / count);
    if ((edges.get((key - from * count) * count + from) ?? 0) !== uses) return false;
  }
  for (let t = 0; t < triangles.length; t += 3) {
    const [a, b, c] = [triangles[t] * 3, triangles[t + 1] * 3, triangles[t + 2] * 3];
    const [ax, ay, az, bx, by, bz, cx, cy, cz] =
      [corners[a], corners[a + 1], corners[a + 2], corners[b], corners[b + 1], corners[b + 2], corners[c], corners[c + 1], corners[c + 2]];
    const signed = ax * (by * cz - bz * cy) - ay * (bx * cz - bz * cx) + az * (bx * cy - by * cx);
    const key = root(triangles[t]);
    volume.set(key, (volume.get(key) ?? 0) + signed / 6);
  }
  for (const v of volume.values()) if (v < -1e-9) return false;
  return true;
}

// A twentieth of a pixel of slope covers raster snapping at a grazing angle while preserving the edge of a thin blade.
// Four constant units settle a face-on tie. Flush details beat closed solids, then open skins and finally glazing.
const TIE_UNITS = 4;
// Small parts set flush into a housing's face (handles, display windows) win exact ties with that face.
const FLUSH_DETAIL_MATERIALS = new Set(['polymer_handle_dark', 'digital_led_green']);

function settleTies(material, units) {
  material.polygonOffset = true;
  material.polygonOffsetFactor = 0.05 * units / TIE_UNITS;
  material.polygonOffsetUnits = units;
  material.needsUpdate = true;
}

// The fixture GLB's materials arrive double-sided. Where two closed solids touch (a handle on a door, a rack against
// a wall), the touching faces sit at one depth facing opposite ways, and drawn double-sided the hidden face's back
// fights the visible face. A closed, outward-wound solid never shows a back face from outside, so it is drawn
// front-sided, and its shadow still casts from both sides as before. Open meshes (a door skin, a knife) keep a
// double-sided copy of their material that loses exact ties to the solids it touches. Transparent pieces keep both
// sides, since a glass slab shows two surfaces, and lose exact ties to the opaque faces they are set into.
function finishSidedness(model) {
  model.updateWorldMatrix(true, true);
  const closedGeometry = new Map();
  const users = new Map();
  model.traverse(mesh => {
    if (!mesh.isMesh || Array.isArray(mesh.material) || mesh.material.side !== THREE.DoubleSide) return;
    let closed = closedGeometry.get(mesh.geometry);
    if (closed === undefined) closedGeometry.set(mesh.geometry, closed = isClosedOutwardSolid(mesh.geometry));
    const entry = users.get(mesh.material) ?? {closed: [], open: []};
    entry[closed && mesh.matrixWorld.determinant() > 0 ? 'closed' : 'open'].push(mesh);
    users.set(mesh.material, entry);
  });
  for (const [material, {closed, open}] of users) {
    if (material.transparent) {
      settleTies(material, 2 * TIE_UNITS);
      continue;
    }
    let doubleSided = material;
    if (closed.length) {
      if (open.length) {
        doubleSided = material.clone();
        for (const mesh of open) mesh.material = doubleSided;
      }
      material.side = THREE.FrontSide;
      material.shadowSide = THREE.DoubleSide;
      material.needsUpdate = true;
      if (FLUSH_DETAIL_MATERIALS.has(material.name)) settleTies(material, -TIE_UNITS);
    }
    if (open.length) settleTies(doubleSided, TIE_UNITS);
  }
}

function makeSafetyLaneTexture(chevron = false) {
  const w = 128;
  const h = 32;
  const data = new Uint8Array(w * h * 4);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const idx = (y * w + x) * 4;
      let yellow = true;
      if (chevron) {
        yellow = ((x + y) % 32) < 16;
      } else {
        yellow = (x % 32) < 22;
      }
      data[idx] = yellow ? 245 : 30;
      data[idx + 1] = yellow ? 182 : 36;
      data[idx + 2] = yellow ? 36 : 42;
      data[idx + 3] = chevron ? 210 : yellow ? 195 : 0;
    }
  }
  const tex = new THREE.DataTexture(data, w, h);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.wrapS = tex.wrapT = THREE.RepeatWrapping;
  tex.magFilter = THREE.LinearFilter;
  tex.minFilter = THREE.LinearMipmapLinearFilter;
  tex.generateMipmaps = true;
  tex.needsUpdate = true;
  return tex;
}

export function addRichKitchenProps(scene, _width, _depth, ceiling) {
  const props = new THREE.Group();
  props.name = 'commissary_rich_props';

  const stainless = new THREE.MeshStandardMaterial({
    color: 0xd0dae2,
    metalness: 0.84,
    roughness: 0.24,
  });
  const ductSteel = new THREE.MeshStandardMaterial({
    color: 0x9aa8b4,
    metalness: 0.72,
    roughness: 0.36,
  });
  const hangerIron = new THREE.MeshStandardMaterial({color: 0x3b454e, metalness: 0.55, roughness: 0.45});
  const chrome = new THREE.MeshStandardMaterial({color: 0xf1f5f9, metalness: 0.94, roughness: 0.12});
  const cuttingWhite = new THREE.MeshStandardMaterial({color: 0xf4f6f8, roughness: 0.55, metalness: 0.02});
  const cuttingGreen = new THREE.MeshStandardMaterial({color: 0x22c55e, roughness: 0.48, metalness: 0.04});
  const cambroBlue = new THREE.MeshStandardMaterial({color: 0x1d4ed8, roughness: 0.36, metalness: 0.08});
  const cambroSlate = new THREE.MeshStandardMaterial({color: 0x334155, roughness: 0.42, metalness: 0.12});
  const copperRim = new THREE.MeshStandardMaterial({color: 0xd97706, metalness: 0.82, roughness: 0.28});

  // 1. Floor central AGV safety highway striping & receiving-dock caution chevron apron (y = 0.011, non-coplanar)
  const laneTex = makeSafetyLaneTexture(false);
  laneTex.repeat.set(9, 1);
  const laneMat = new THREE.MeshStandardMaterial({
    map: laneTex,
    roughness: 0.52,
    metalness: 0.04,
    transparent: true,
    depthWrite: false,
    polygonOffset: true,
    polygonOffsetFactor: -1,
    polygonOffsetUnits: -2,
  });
  const laneGeo = new THREE.PlaneGeometry(16.6, 0.09);
  for (const xPos of [6.32, 8.40]) {
    const line = new THREE.Mesh(laneGeo, laneMat);
    line.rotation.x = -Math.PI / 2;
    line.rotation.z = Math.PI / 2;
    line.position.set(xPos, 0.011, -9.8);
    props.add(line);
  }
  const chevTex = makeSafetyLaneTexture(true);
  chevTex.repeat.set(4, 1);
  const chevMat = new THREE.MeshStandardMaterial({
    map: chevTex,
    roughness: 0.55,
    transparent: true,
    depthWrite: false,
    polygonOffset: true,
    polygonOffsetFactor: -1,
    polygonOffsetUnits: -2,
  });
  const dockApron = new THREE.Mesh(new THREE.PlaneGeometry(2.6, 0.42), chevMat);
  dockApron.rotation.x = -Math.PI / 2;
  dockApron.position.set(7.36, 0.012, -0.58);
  props.add(dockApron);

  // 2. Overhead Type-I Exhaust Hoods & Brushed Spiral Ductwork (INTERIOR_LAYER so overview stays unobstructed)
  const overhead = new THREE.Group();
  const pipeGeo = new THREE.CylinderGeometry(0.22, 0.22, 1, 14);
  const hotDuct = new THREE.Mesh(pipeGeo, ductSteel);
  hotDuct.rotation.x = Math.PI / 2;
  hotDuct.scale.set(1, 7.6, 1);
  hotDuct.position.set(14.1, ceiling - 0.62, -13.4);
  overhead.add(hotDuct);

  const prepDuct = new THREE.Mesh(pipeGeo, ductSteel);
  prepDuct.rotation.x = Math.PI / 2;
  prepDuct.scale.set(0.82, 6.2, 0.82);
  prepDuct.position.set(3.9, ceiling - 0.56, -14.1);
  overhead.add(prepDuct);

  // Threaded hanger drops
  for (const [hx, hz] of [[14.1, -10.5], [14.1, -15.8], [3.9, -11.6], [3.9, -16.4]]) {
    const rod = box(overhead, hangerIron, [0.03, 0.42, 0.03], [hx, ceiling - 0.22, hz]);
    rod.castShadow = false;
  }

  overhead.traverse(obj => obj.layers.set(INTERIOR_LAYER));
  props.add(overhead);

  // The fixture GLB supplies the appliance controls and the handles on each hinged door.
  // Spare cookware sits on the GLB's 0.250 m lower shelving, below the 0.914 m work surface.
  const panGeo = new THREE.BoxGeometry(0.42, 0.09, 0.28);
  const stockGeo = new THREE.CylinderGeometry(0.135, 0.125, 0.22, 16);
  const lidGeo = new THREE.CylinderGeometry(0.14, 0.14, 0.015, 16);
  const boardGeo = new THREE.BoxGeometry(0.40, 0.020, 0.28);
  const toteGeo = new THREE.BoxGeometry(0.48, 0.30, 0.38);

  const shelfY = 0.250;
  const prepSpots = [
    {x: 3.00, z: -11.98, pot: true},
    {x: 5.97, z: -11.98, pot: false},
    {x: 3.00, z: -14.11, pot: false},
    {x: 5.97, z: -14.11, pot: true},
  ];
  for (const [i, t] of prepSpots.entries()) {
    const board = new THREE.Mesh(boardGeo, t.pot ? cuttingGreen : cuttingWhite);
    board.name = 'spare-board-' + (i + 1);
    board.position.set(t.x - 0.29, shelfY + 0.010, t.z + 0.16);
    board.castShadow = true;
    const pan = new THREE.Mesh(panGeo, stainless);
    pan.name = 'spare-pan-' + (i + 1);
    pan.position.set(t.x + 0.18, shelfY + 0.045, t.z);
    pan.castShadow = true;
    props.add(board, pan);
    if (t.pot) {
      const pot = new THREE.Mesh(stockGeo, stainless);
      pot.name = 'spare-pot-' + (i + 1);
      pot.position.set(t.x - 0.29, shelfY + 0.11, t.z - 0.16);
      pot.castShadow = true;
      const lid = new THREE.Mesh(lidGeo, chrome);
      lid.name = 'spare-pot-lid-' + (i + 1);
      lid.position.set(t.x - 0.29, shelfY + 0.2275, t.z - 0.16);
      const knob = box(props, copperRim, [0.055, 0.024, 0.022], [t.x - 0.29, shelfY + 0.247, t.z - 0.16]);
      knob.name = 'spare-pot-knob-' + (i + 1);
      props.add(pot, lid, knob);
    }
  }

  // Insulated Catering Cambro Carrier Totes resting directly on verified GLB tabletops
  // (`dish-soiled-table` [9.35..10.569, 18.745..19.507, 0.914] & `dish-clean-table` [11.85..13.069, 18.745..19.507, 0.914])
  for (const [name, tx, tz, mat] of [
    // Keep 335 mm of clear receiving steel in front of both soiled catering totes.
    ['soiled-tote-blue', 9.72, -19.27, cambroBlue],
    ['soiled-tote-steel', 10.26, -19.27, stainless],
    ['clean-tote-slate', 12.18, -19.12, cambroSlate],
    ['clean-tote-blue', 12.74, -19.12, cambroBlue],
  ]) {
    const tote = new THREE.Mesh(toteGeo, mat);
    tote.name = name;
    tote.position.set(tx, 0.914 + 0.15, tz);
    tote.castShadow = true;
    props.add(tote);
  }

  scene.add(props);
  return props;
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
    blenderPosition(pos_m, marker.position).y += 0.021;
    group.add(marker);
    points.set(node, marker.position);
  }
  for (const {min_m, max_m} of stateMetadata.walk_mesh_corridors) {
    const a = blenderPosition(min_m);
    const b = blenderPosition(max_m);
    const height = a.y + 0.008;
    for (const x of [a.x, b.x]) box(group, edge, [0.018, 0.005, a.z - b.z], [x, height, (a.z + b.z) / 2]);
    for (const z of [a.z, b.z]) box(group, edge, [b.x - a.x, 0.005, 0.018], [(a.x + b.x) / 2, height, z]);
  }
  group.traverse(object => object.layers.set(GUIDE_LAYER));
  return {group, waypoints, points};
}

function findDoors(model, manifest) {
  const names = {
    combi_door: 'fx_combi_rollin_1_cavity_door',
    walkin_door: 'fx_walkin_cooler_14x16_cam_door',
    freezer_door: 'fx_walkin_freezer_10x14_cam_door',
    warmer_door: 'fx_holding_cab_1_door',
  };
  const joints = manifest.fixtures.flatMap(fixture => fixture.joints ?? []);
  return Object.entries(names).map(([hazard, name]) => {
    const door = model.getObjectByName(name);
    const joint = joints.find(entry => entry.node_name === name);
    if (!door || !joint) throw new Error(`Missing door articulation · ${name}`);
    const axis = blenderPosition({x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1]}[joint.hinge_axis]);
    // Blender exported these mesh origins at the joint pivots.
    return {hazard, door, axis, angle: joint.angle_min_rad, rest: door.quaternion.clone(), restY: door.position.y, joint};
  });
}

function makeRollingRack(model) {
  const template = model.getObjectByName('fx_speedrack_1');
  if (!template) throw new Error('Missing speed rack geometry');
  const rack = template.clone(true);
  rack.position.set(0, 0, 0);
  rack.quaternion.identity();
  // This cart travels along the room's x axis. Its wheel axles stay
  // perpendicular to travel and the swivel forks stay upright above them.
  for (const caster of rack.children.filter(n => n.name.includes('_caster_'))) caster.rotation.y = Math.PI / 2;
  const bounds = new THREE.Box3().setFromObject(rack);
  const center = bounds.getCenter(new THREE.Vector3());
  rack.position.set(-center.x, -bounds.min.y, -center.z);
  const pivot = new THREE.Group();
  pivot.name = 'hazard-speedrack';
  pivot.visible = false;
  pivot.add(rack);
  return pivot;
}

/** The same measured hinges and rack poses drive the browser scene and the mechanics replay. */
export function createKitchenMovers(model, manifest, doors = findDoors(model, manifest)) {
  const rack = makeRollingRack(model);
  const rackBounds = new THREE.Box3().setFromObject(rack, true);
  const turn = new THREE.Quaternion(), a = new THREE.Vector3(), b = new THREE.Vector3();
  rack.userData.deployment = 0;
  function updateHazards(state, dt, openDoors = []) {
    for (const hinge of doors) {
      const {hazard, door, rest, joint, axis} = hinge;
      const goal = state?.hazards?.[hazard] || openDoors.includes(hazard) ? joint.angle_max_rad : joint.angle_min_rad;
      hinge.angle = THREE.MathUtils.damp(hinge.angle, goal, 5, dt);
      door.quaternion.copy(rest).premultiply(turn.setFromAxisAngle(axis, -hinge.angle));
      if (joint.joint_id === 'cam_lift_door') door.position.y = hinge.restY + 0.024 * hinge.angle / Math.PI;
    }
    const obstacle = state?.dynamic_obstacles?.find(entry => entry.id === 'hazard-speedrack');
    const active = obstacle?.active ?? Boolean(state?.hazards?.speedrack_aisle);
    const deployment = THREE.MathUtils.damp(rack.userData.deployment, active ? 1 : 0, 4.5, dt);
    rack.userData.deployment = deployment;
    rack.visible = active || deployment > 0.025;
    if (!rack.visible) return;
    const rackCenter = state?.patrol_world?.rackCenterM;
    blenderPosition(rackCenter ? [rackCenter[0],rackCenter[1],0] : obstacle?.min_m ?? [6.95, 7.2, 0], a);
    blenderPosition(rackCenter ? [rackCenter[0],rackCenter[1],1.8] : obstacle?.max_m ?? [7.65, 7.9, 1.8], b);
    const centreX = (a.x + b.x) / 2, centreY = -(a.z + b.z) / 2;
    // The surveyed insulated carriers border the east end of this aisle.
    // Park on the open side of their near faces before rolling into service.
    let runout = .85;
    for (const {world_aabb_m: box} of manifest.fixtures) {
      if (!box || box.min_m[0] < centreX ||
          box.min_m[1] > centreY - rackBounds.min.z || box.max_m[1] < centreY - rackBounds.max.z ||
          box.min_m[2] > a.y + rackBounds.max.y || box.max_m[2] < a.y + rackBounds.min.y) continue;
      runout = Math.min(runout, box.min_m[0] - centreX - rackBounds.max.x - .015);
    }
    const travel = (1 - deployment) * Math.max(0, runout);
    // The traffic bound locates the obstacle. Its surveyed steel and wheels
    // keep their dimensions as the chassis crosses the aisle.
    rack.position.set(centreX + travel, a.y, -centreY);
  }
  return {doors, rack, updateHazards};
}

export async function loadKitchen(options = {}) {
  const shadowMapSize = options.shadowMapSize ?? 2048;
  const maxAnisotropy = options.maxAnisotropy ?? 8;
  const useEquipmentTwin = options.useEquipmentTwin ?? true;
  const [gltf, manifest, metadata, equipmentMod] = await Promise.all([
    new GLTFLoader().loadAsync(`${ASSET}.glb`),
    loadJson(`${ASSET}.scene3d.v1.json`),
    loadJson(`${ASSET}.site_metadata.json`),
    useEquipmentTwin ? import('./equipment.mjs') : Promise.resolve(null),
  ]);
  const {width_m: width, depth_m: depth, ceiling_height_m: ceiling} = manifest.room_shell;
  const scene = new THREE.Scene();
  scene.background = new THREE.Color(0x162028);
  scene.environment = makeStudioEnvironmentTexture();
  scene.environmentIntensity = 0.85;
  const model = gltf.scene;
  scene.add(model);
  // The GLB already uses the manifest's glTF frame. Convert only incoming Z-up data.
  model.traverse(object => {
    if (!object.isMesh) return;
    object.castShadow = object.name !== 'arch_floor_quarry_tile' && object.name !== 'arch_ceiling_slab';
    object.receiveShadow = true;
  });
  model.getObjectByName('arch_ceiling_slab')?.traverse(object => { object.layers.set(INTERIOR_LAYER); });
  finishPbrMaterials(model, maxAnisotropy);
  finishFloor(model, maxAnisotropy);
  finishGlazing(model);
  finishSidedness(model);
  box(scene, matte(0x2e3942), [width + 0.72, 0.28, depth + 0.72], [width / 2, -0.27, -depth / 2]).receiveShadow = true;
  box(scene, matte(0x1b252d), [140, 0.1, 140], [width / 2, -0.46, -depth / 2]).receiveShadow = true;
  addLighting(scene, width, depth, ceiling, shadowMapSize);
  addRichKitchenProps(scene, width, depth, ceiling);
  const wayfinding = makeWayfinding(metadata);
  scene.add(wayfinding.group);

  const doors = findDoors(model, manifest);
  const equipment = equipmentMod ? equipmentMod.createEquipmentTwin(scene, model, manifest, doors) : null;
  const movers = createKitchenMovers(model, manifest, doors);
  scene.add(movers.rack);

  // Shimmering glossy wet puddle + 3D yellow/black wet-floor warning cones
  const puddleSize = 128;
  const puddleRgba = new Uint8Array(puddleSize * puddleSize * 4);
  for (let y = 0; y < puddleSize; y++) {
    for (let x = 0; x < puddleSize; x++) {
      const nx = (x / (puddleSize - 1)) * 2 - 1;
      const ny = (y / (puddleSize - 1)) * 2 - 1;
      const ang = Math.atan2(ny, nx);
      const wobble = 0.82 + 0.12 * Math.sin(ang * 3 + 0.7) + 0.06 * Math.cos(ang * 5 - 0.4);
      const dist = Math.hypot(nx, ny) / wobble;
      const alpha = dist < 0.7 ? 0.78 : dist < 1.0 ? 0.78 * (1 - (dist - 0.7) / 0.3) : 0;
      const ripple = 0.5 + 0.5 * Math.sin(dist * 18 + Math.cos(ang * 4));
      const idx = (y * puddleSize + x) * 4;
      puddleRgba[idx] = Math.round(74 + 42 * ripple);
      puddleRgba[idx + 1] = Math.round(182 + 48 * ripple);
      puddleRgba[idx + 2] = Math.round(238 + 16 * ripple);
      puddleRgba[idx + 3] = Math.round(alpha * 255);
    }
  }
  const puddleTex = new THREE.DataTexture(puddleRgba, puddleSize, puddleSize);
  puddleTex.colorSpace = THREE.SRGBColorSpace;
  puddleTex.magFilter = THREE.LinearFilter;
  puddleTex.minFilter = THREE.LinearFilter;
  puddleTex.needsUpdate = true;

  const wetSpill = new THREE.Group();
  const wetMesh = new THREE.Mesh(
    new THREE.PlaneGeometry(2.4, 4.1),
    new THREE.MeshStandardMaterial({
      map: puddleTex,
      roughness: 0.05,
      metalness: 0.35,
      transparent: true,
      depthWrite: false,
    }),
  );
  wetMesh.rotation.x = -Math.PI / 2;
  wetMesh.position.set(7.362, 0.015, -8.8);
  wetMesh.userData.liquid = true;
  wetSpill.name = 'wet-floor-warning-cones';
  wetSpill.add(wetMesh);

  // Two compact 3D high-visibility yellow wet-floor hazard cones framing the spill cleanly
  const coneBodyMat = new THREE.MeshStandardMaterial({color: 0xf7b731, roughness: 0.38, metalness: 0.05});
  const coneCollarMat = new THREE.MeshStandardMaterial({color: 0xf0f4f8, roughness: 0.3, emissive: 0x334155, emissiveIntensity: 0.2});
  const coneBaseMat = matte(0x1f272d);
  for (const [cx, cz] of [[6.42, -7.15], [8.28, -10.45]]) {
    const cone = new THREE.Group();
    cone.position.set(cx, 0, cz);
    const base = new THREE.Mesh(new THREE.BoxGeometry(0.26, 0.03, 0.26), coneBaseMat);
    base.position.y = 0.015;
    base.castShadow = true;
    const body = new THREE.Mesh(new THREE.CylinderGeometry(0.032, 0.115, 0.46, 12), coneBodyMat);
    body.position.y = 0.25;
    body.castShadow = true;
    const collar = new THREE.Mesh(new THREE.CylinderGeometry(0.058, 0.082, 0.09, 12), coneCollarMat);
    collar.position.y = 0.29;
    cone.add(base, body, collar);
    wetSpill.add(cone);
  }
  wetSpill.visible = false;
  scene.add(wetSpill);

  let wetTime = 0;
  function updateHazards(state, dt, openDoors) {
    movers.updateHazards(state, dt, openDoors);
    wetSpill.visible = Boolean(state?.hazards?.wet_floor);
    const wetCenter = state?.patrol_world?.wetCenterM ?? [7.35, 8.70];
    wetSpill.position.set(wetCenter[0] - wetMesh.position.x, 0, -wetMesh.position.z - wetCenter[1]);
    if (wetSpill.visible) {
      wetTime += Math.max(0, dt || 0.016);
      wetMesh.material.emissive.setHex(0x164e63);
      wetMesh.material.emissiveIntensity = 0.22 + 0.14 * Math.sin(wetTime * 3.1);
      wetMesh.material.roughness = 0.04 + 0.03 * Math.cos(wetTime * 2.3);
    }
  }

  return {scene, model, manifest, metadata, ...wayfinding, ...movers, updateHazards, wetSpill, equipment};
}
