import * as THREE from 'three';
import {buildFixture} from './fixtures/kitchen_web_models.mjs';

// This layer is never enabled on a rendering camera. The robotics model still queries its solids.
const CONTACT_LAYER = 31;
const families = new Map([
  ['NSF-RANGE-GAS-6B', 'range'],
  ['NSF-GRIDDLE-48', 'griddle'],
  ['NSF-COMBI-20PAN-ROLLIN', 'combi'],
  ['NSF-WALKIN-COOLER-14X16', 'cooler'],
  ['NSF-WALKIN-FREEZER-10X14', 'freezer'],
  ['NSF-HOLDING-CABINET', 'holding'],
  ['NSF-PREPTABLE-48', 'worktable'],
  ['NSF-PREPTABLE-96', 'worktable'],
  ['NSF-VEG-PREP-SINK-48IN', 'prep-sink'],
  ['NSF-SPEEDRACK-20PAN', 'speed-rack'],
  ['NSF-WIRE-SHELVING-48IN', 'wire-shelf'],
  ['NSF-HOOD-TYPE1-CANOPY-144IN', 'canopy'],
  ['NSF-HOOD-TYPE1-CANOPY-288IN', 'canopy'],
  ['NSF-HOOD-TYPE2-CONDENSATE', 'canopy'],
  ['NSF-BLAST-CHILLER-15PAN', 'blastChiller'],
  ['NSF-ICEMACHINE-AIRCOOLED', 'ice'],
  ['NSF-KETTLE-40GAL', 'kettle'],
  ['NSF-TILT-SKILLET-40GAL', 'tilt-skillet'],
  ['NSF-SLICER-ROTARY', 'slicer'],
  ['NSF-PROCESSOR-SBLADE', 'processor'],
  ['NSF-GRATER-BOX', 'grater'],
  ['NSF-PORTION-SCALE-DIGI', 'scale'],
  ['NSF-DISHWASHER-CONVEYOR', 'dishwasher'],
  ['NSF-BOOSTER-HEATER-36KW', 'booster'],
]);

/**
 * Families whose FrankenSim kitchen-web drawing replaces the assembly's surveyed GLB solid on screen while that
 * solid, unchanged, stays the fixture's contact body (on CONTACT_LAYER, as every fitted fixture's original meshes
 * are). Their drawings carry no fitted contact hardware, so the baked contact pack is unchanged. Doors still drive
 * the drawing through the accepted GLB hinge. The fryer is not here: the donor builds a 2.65 m fryer bank, not the
 * installed 0.39 m twin-vat unit. Nor are the sinks: the wall handwash sink's dark trim lies 0.25 mm proud of its steel
 * on the front and 0.25 mm inside it on the basin wall, and the three-compartment sink's steel, drainboard and trim
 * each lie just over another (a cycle), ties no per-part bias settles; they need a geometric fix in the donor.
 */
export const drawnOverSurvey = new Set(['blastChiller', 'ice', 'kettle', 'tilt-skillet', 'slicer', 'processor', 'grater',
  'scale', 'dishwasher', 'booster']);

/**
 * Parts of the drawn-over donors that lie a fraction of a millimetre to two millimetres behind another face of the same
 * drawing (a cabinet face under its label, a gauge needle under its bezel, a pan under its jacket, rubber feet a
 * printed hair above the worktop seen from a robot's eye below it), closer than the cameras' depth precision at their
 * distance. As the coplanar audit's tie-break plan does, an inner face is pushed back one step below the deepest face
 * that must beat it. A part is its joint ('root' for the body), its colour, and where a joint has two parts of one
 * colour, its triangle count.
 */
const drawnTieBreaks = new Map([
  ['NSF-BLAST-CHILLER-15PAN', [{joint: 'root', color: '111213', step: 1}, {joint: 'root', color: '34363a', step: 2},
    {joint: 'root', color: 'c8ccd0', step: 1}]],
  ['NSF-ICEMACHINE-AIRCOOLED', [{joint: 'root', color: 'a9adb2', step: 1}, {joint: 'root', color: '111213', step: 1},
    {joint: 'root', color: 'd2d5d9', step: 2}, {joint: 'root', color: 'c8ccd0', step: 3}]],
  ['NSF-KETTLE-40GAL', [{joint: 'root', color: 'dfe2e6', step: 1}, {joint: 'root', color: 'd2d5d9', step: 1},
    {joint: 'root', color: '141518', step: 1}, {joint: 'root', color: 'dfe8ee', step: 2},
    {joint: 'knob_temp', color: '111213', step: 1}]],
  ['NSF-TILT-SKILLET-40GAL', [{joint: 'tilt_pan', color: 'd2d5d9', tris: 2862, step: 1}]],
  ['NSF-SLICER-ROTARY', [{joint: 'rotary_blade_spin', color: 'dfe2e6', step: 1}, {joint: 'root', color: '18191b', step: 1}]],
  ['NSF-PROCESSOR-SBLADE', [{joint: 'root', color: '18191b', step: 1}]],
  ['NSF-PORTION-SCALE-DIGI', [{joint: 'root', color: '18191b', step: 1}]],
  ['NSF-BOOSTER-HEATER-36KW', [{joint: 'pressure_needle', color: '141518', step: 1}, {joint: 'temp_needle', color: '141518', step: 1}]],
]);

/** Bias the listed parts of a drawn-over donor (its own material copy, so other parts keep theirs). */
function settleDrawnTies(built, archetype) {
  const ties = drawnTieBreaks.get(archetype);
  if (!ties) return;
  built.group.traverse(node => {
    if (!node.isMesh || Array.isArray(node.material)) return;
    const joint = node.parent === built.group ? 'root' : node.parent.name;
    const hex = node.material.color?.getHexString();
    const geometry = node.geometry, tris = (geometry.index ? geometry.index.count : geometry.attributes.position.count) / 3;
    const tie = ties.find(t => t.joint === joint && t.color === hex && (t.tris === undefined || t.tris === tris));
    if (!tie) return;
    const material = node.material.clone();
    // The kitchen's tie-break step (kitchen_scene.mjs settleTies): four constant units and a twentieth of a pixel of slope.
    material.polygonOffset = true;
    material.polygonOffsetFactor = 0.05 * tie.step;
    material.polygonOffsetUnits = 4 * tie.step;
    node.material = material;
  });
}

// The donor's gas ports are instanced custom GLSL. Use the same port bases, directions and jet
// mesh with a standard vertex-colour material so the same flame is visible to both graphics APIs.
function gasJets(fixture, jetSize = .024) {
  const flames = fixture.hooks.flames;
  const donor = flames.mesh;
  const flow = donor.geometry.getAttribute('aFlow');
  const geometry = donor.geometry.clone();
  const layers = geometry.getAttribute('aLayer'), p = geometry.getAttribute('position');
  const colors = new Float32Array(3 * p.count), color = new THREE.Color();
  for (let i = 0; i < p.count; i++) {
    const outer = layers.getX(i) > 0;
    color.setRGB(outer ? 0.10 : 0.22, outer ? 0.16 : 0.62, outer ? 0.72 : 1);
    color.multiplyScalar(1 - 0.75 * THREE.MathUtils.clamp(p.getY(i), 0, 1)).toArray(colors, 3 * i);
  }
  geometry.setAttribute('color', new THREE.BufferAttribute(colors, 3));
  const jets = new THREE.InstancedMesh(geometry, new THREE.MeshBasicMaterial({
    vertexColors: true, transparent: true, opacity: 0.82, blending: THREE.AdditiveBlending,
    depthWrite: false, toneMapped: false,
  }), donor.count);
  jets.name = 'Gas jets at the burner ports';
  jets.frustumCulled = false;
  jets.renderOrder = donor.renderOrder;
  donor.parent.add(jets);
  donor.removeFromParent();
  const pose = new THREE.Matrix4(), size = new THREE.Matrix4();
  let last;
  flames.setAll(0);
  function set(fraction) {
    if (fraction === last) return;
    last = fraction;
    flames.setFlow(1, fraction); // front row, centre valve
    let visible = 0;
    for (let i = 0; i < flow.count; i++) {
      const f = flow.getX(i);
      if (f <= 0) continue;
      const width = jetSize * 0.32 * (0.75 + 0.25 * f), length = jetSize * (0.35 + 0.65 * f);
      donor.getMatrixAt(i, pose);
      jets.setMatrixAt(visible++, pose.multiply(size.makeScale(width, length, width)));
    }
    jets.count = visible;
    jets.visible = visible > 0;
    jets.instanceMatrix.needsUpdate = true;
  }
  set(0);
  return set;
}

// Select complete facets in the instrument's fitted contact region. The donor has moving closers,
// seal lips and striker plates in permanent mating contact. These must not become fixed barriers
// across the original tested hinge or substitute for the original cabinet walls and sliding rails.
export function fitContactHardware(physical, drawings, region) {
  const points = [], inverse = physical.matrixWorld.clone().invert(), transform = new THREE.Matrix4();
  const a = new THREE.Vector3(), b = new THREE.Vector3(), c = new THREE.Vector3();
  function visit(node) {
    if (!node.visible) return;
    if (node.isMesh && !node.isInstancedMesh && node.material.depthWrite !== false) {
      transform.multiplyMatrices(inverse, node.matrixWorld);
      const pos = node.geometry.getAttribute('position'), index = node.geometry.index;
      const count = index?.count ?? pos.count;
      const read = (target, i) => target.fromBufferAttribute(pos, index ? index.getX(i) : i).applyMatrix4(transform);
      for (let i = 0; i < count; i += 3) {
        read(a, i); read(b, i + 1); read(c, i + 2);
        if (region && !(region.containsPoint(a) && region.containsPoint(b) && region.containsPoint(c))) continue;
        points.push(a.x, a.y, a.z, b.x, b.y, b.z, c.x, c.y, c.z);
      }
    }
    for (const child of node.children) visit(child);
  }
  for (const drawing of drawings) visit(drawing);
  if (points.length) {
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.Float32BufferAttribute(points, 3));
    // Preserve the named GLB solid, replacing its coarse rectangle with the source grip and
    // its brackets. Keeping both would fill the clearance behind the new handle.
    physical.geometry = geometry;
    physical.layers.set(CONTACT_LAYER);
  }
  return points.length / 9;
}

function doorPull(joint, spec, family) {
  const physical = joint.physical;
  const socket = spec.sockets.find(s => s.socket_id === 'handle_pull');
  if (!socket) throw new Error('Missing handle socket on ' + spec.fixture_id);
  const [x, depth, height] = socket.local_pos_m;
  const centre = new THREE.Vector3(x, height, -depth);
  const half = family === 'range' ? new THREE.Vector3(0.36, 0.055, 0.044) :
    new THREE.Vector3(0.12, family === 'combi' ? 0.38 : 0.19, 0.041);
  // The handle is outside the door. Do not turn the virtual striker at its free edge, the
  // compressible seal, or the bonded bezel inside the glass into an extra steel collision body.
  const region = new THREE.Box3().setFromCenterAndSize(centre, half.multiplyScalar(2));
  physical.parent.updateWorldMatrix(true, false);
  physical.traverse(n => { if (n.isMesh && n.material?.name === 'polymer_handle_dark') joint.handle = n; });
  if (!joint.handle) throw new Error('Missing GLB contact handle on ' + spec.fixture_id);
  joint.handle.updateWorldMatrix(true, false);
  region.applyMatrix4(joint.handle.matrixWorld.clone().invert().multiply(physical.parent.matrixWorld));
  const facets = fitContactHardware(joint.handle, [joint.drawing], region);
  if (!facets) throw new Error('No detailed grip at ' + spec.fixture_id);
  return facets;
}

// The rack's original mesh and four swivel pivots are also cloned for the
// moving obstacle. Put the workshop steel directly on those physical nodes.
function rackParts(fixture, spec) {
  const parts = new Map([['frame', fixture]]);
  for (const joint of spec.joints) {
    const swivel = fixture.getObjectByName(joint.node_name);
    for (const mesh of swivel?.children ?? []) {
      const surface = mesh.userData.rackSurface ?? mesh.material?.name;
      if (surface !== 'brushed_ss304' && surface !== 'polymer_handle_dark') continue;
      const key = joint.joint_id + '/' + surface;
      if (parts.has(key)) throw new Error('Duplicate caster surface on ' + spec.fixture_id + '/' + key);
      parts.set(key, mesh);
    }
  }
  if (parts.size !== 9) throw new Error('Incomplete speed rack frame or caster on ' + spec.fixture_id);
  return parts;
}

function rackGeometry(target, meshes) {
  const geometry = new THREE.BufferGeometry(), materials = [];
  const arrays = {position: [], normal: [], uv: []};
  const inverse = target.matrixWorld.clone().invert(), local = new THREE.Matrix4();
  const p = new THREE.Vector3(), normal = new THREE.Vector3(), uv = new THREE.Vector2(), normalMatrix = new THREE.Matrix3();
  for (const mesh of meshes) {
    local.multiplyMatrices(inverse, mesh.matrixWorld);
    normalMatrix.getNormalMatrix(local);
    const g = mesh.geometry, index = g.index, attributes = g.attributes;
    const count = index?.count ?? attributes.position.count;
    geometry.addGroup(arrays.position.length / 3, count, materials.length);
    materials.push(mesh.material);
    for (let i = 0; i < count; i++) {
      const j = index ? index.getX(i) : i;
      p.fromBufferAttribute(attributes.position, j).applyMatrix4(local);
      normal.fromBufferAttribute(attributes.normal, j).applyNormalMatrix(normalMatrix);
      uv.fromBufferAttribute(attributes.uv, j);
      arrays.position.push(p.x, p.y, p.z);
      arrays.normal.push(normal.x, normal.y, normal.z);
      arrays.uv.push(uv.x, uv.y);
    }
  }
  if (!materials.length) throw new Error('Missing speed rack surface on ' + target.name);
  for (const [name, array] of Object.entries(arrays)) {
    geometry.setAttribute(name, new THREE.Float32BufferAttribute(array, name === 'uv' ? 2 : 3));
  }
  return {geometry, materials};
}

function fitSpeedRack(fixture, spec, dimensions, cache) {
  const parts = rackParts(fixture, spec), key = spec.local_extents_m.join('/');
  let fitted = cache.get(key);
  if (!fitted) {
    const donor = buildFixture(spec.archetype_id, dimensions, 2);
    donor.group.matrixAutoUpdate = false;
    donor.group.matrix.copy(fixture.matrixWorld);
    donor.group.updateMatrixWorld(true);
    fitted = new Map();
    // A service rack starts empty. The twenty pairs of slides belong to its
    // frame. Removable trays enter the kitchen through the meal inventory.
    fitted.set('frame', rackGeometry(fixture, donor.group.children.filter(n => n.isMesh && n.visible)));
    for (const joint of spec.joints) {
      const meshes = donor.joints.get(joint.joint_id).children.filter(n => n.isMesh && n.visible);
      for (const surface of ['brushed_ss304', 'polymer_handle_dark']) {
        const id = joint.joint_id + '/' + surface;
        fitted.set(id, rackGeometry(parts.get(id), meshes.filter(n =>
          (n.material.metalness >= .5) === (surface === 'brushed_ss304'))));
      }
    }
    cache.set(key, fitted);
  }
  let triangles = 0;
  for (const [id, mesh] of parts) {
    const {geometry, materials} = fitted.get(id);
    if (id !== 'frame') mesh.userData.rackSurface = id.split('/')[1];
    mesh.geometry = geometry;
    mesh.material = materials;
    triangles += geometry.attributes.position.count / 3;
  }
  return {family: 'speed-rack', physical: fixture, built: {group: fixture, tris: triangles},
    moving: [], contactTriangles: triangles};
}

function surveyedSteel(fixture) {
  const steel = fixture.isMesh ? fixture : fixture.children.find(n => n.material?.name === 'brushed_ss304');
  if (!steel?.isMesh) throw new Error('Missing surveyed steel shell on ' + fixture.name);
  return steel;
}

// A type I survey has separate primitives for its backsplash and pilot light. Their fitted sheet,
// vapour-proof glass and lamp are now part of the same rigid steel assembly as the filter bank.
function retireHousingProxies(fixture, family) {
  const steel = surveyedSteel(fixture);
  const replaced = family === 'griddle' ? ['carbon_steel_dark', 'polymer_handle_dark'] : ['stainless_backsplash', 'digital_led_green'];
  for (const node of fixture.children) {
    if (node.isMesh && node !== steel && replaced.includes(node.material?.name)) {
      node.geometry = new THREE.BufferGeometry();
    }
  }
}

/** Named GLB hardware shared by the drawing and the mechanics-only kitchen, in each part's own frame. */
export function equipmentHardware(model, manifest) {
  const parts = new Map();
  function add(key, mesh) {
    if (!mesh?.isMesh || parts.has(key)) throw new Error('Missing or duplicate hardware on ' + key);
    parts.set(key, mesh);
  }
  for (const spec of manifest.fixtures) {
    const family = families.get(spec.archetype_id);
    if (!family) continue;
    const fixture = model.getObjectByName(spec.gltf_node);
    if (!fixture) throw new Error('Missing fixture for ' + spec.fixture_id);
    if (drawnOverSurvey.has(family)) continue;
    if (family === 'speed-rack') {
      for (const [id, part] of rackParts(fixture, spec)) add(spec.fixture_id + '__' + id.replace('/', '__'), part);
      continue;
    }
    if (family === 'worktable') add(spec.fixture_id + '__table', fixture);
    if (family === 'wire-shelf') add(spec.fixture_id + '__shelves', fixture);
    if (family === 'prep-sink') add(spec.fixture_id + '__sink', fixture);
    if (family === 'canopy') add(spec.fixture_id + '__canopy', surveyedSteel(fixture));
    if (family === 'griddle') {
      add(spec.fixture_id + '__chassis', surveyedSteel(fixture));
      add(spec.fixture_id + '__drawer', fixture.getObjectByName(spec.gltf_node + '_grease_drawer'));
    }
    for (const joint of spec.joints.filter(j => j.joint_id.includes('door'))) {
      const leaf = fixture.getObjectByName(joint.node_name);
      const handles = [];
      leaf?.traverse(n => { if (n.isMesh && n.material?.name === 'polymer_handle_dark') handles.push(n); });
      if (handles.length !== 1) throw new Error('Expected one physical pull on ' + joint.node_name);
      add(spec.fixture_id + '__' + joint.joint_id, handles[0]);
    }
    if (family === 'range') add(spec.fixture_id + '__knobs', fixture.getObjectByName(spec.gltf_node + '_burner_knobs'));
  }
  return parts;
}

/** Attach the donor's fitted contact triangles before the headless world registers its fixtures. */
export function installEquipmentContacts(model, manifest, pack) {
  const targets = equipmentHardware(model, manifest), fitted = new Map();
  const identity = new THREE.Matrix4();
  for (const node of pack.children) {
    const positions = node.geometry?.getAttribute('position');
    if (!targets.has(node.name) || fitted.has(node.name) || !node.isMesh || node.geometry.index ||
        positions?.itemSize !== 3 || !(positions.count > 0) || positions.count % 3 !== 0 ||
        !node.matrix.equals(identity)) throw new Error('Invalid fitted contact mesh: ' + node.name);
    fitted.set(node.name, node.geometry);
  }
  if (fitted.size !== targets.size || targets.size === 0) throw new Error('Incomplete fitted kitchen hardware');
  for (const [name, target] of targets) {
    target.geometry = fitted.get(name);
    target.layers.set(CONTACT_LAYER);
  }
  for (const spec of manifest.fixtures) {
    const family = families.get(spec.archetype_id);
    if (family === 'canopy' || family === 'griddle') retireHousingProxies(model.getObjectByName(spec.gltf_node), family);
  }
  return targets;
}

/** Make the detailed skin follow each accepted rigid pose, including a partial sweep stopped by contact.
 * The two upstream representations describe different hinge origins. Transporting the closed
 * reference matrix uses the same axis as the robot's contact model for every point on the leaf. */
export function followPhysicalJoint(physical, drawing) {
  const bind = physical.matrixWorld.clone().invert().multiply(drawing.matrixWorld);
  const local = new THREE.Matrix4();
  return () => {
    physical.updateWorldMatrix(true, false);
    drawing.parent.updateWorldMatrix(true, false);
    local.copy(drawing.parent.matrixWorld).invert().multiply(physical.matrixWorld).multiply(bind);
    local.decompose(drawing.position, drawing.quaternion, drawing.scale);
    drawing.updateMatrix();
  };
}

// The donor closer has a clevis 350 mm from its frame pin when shut (480 mm frame offset
// less 130 mm leaf bracket offset). Keep the clevis on that same point of the lifting leaf.
function bindDoorCloser(built) {
  const leaf = built.joints.get('cam_lift_door');
  if (!leaf) return;
  const body = built.joints.get('closer_body'), rod = built.joints.get('closer_rod');
  const reach = 0.35, axis = new THREE.Vector3(-1, 0, 0);
  const bracket = leaf.worldToLocal(rod.localToWorld(axis.clone().multiplyScalar(reach)));
  const direction = new THREE.Vector3();
  return () => {
    leaf.localToWorld(direction.copy(bracket));
    body.parent.worldToLocal(direction).sub(body.position);
    const length = direction.length();
    if (length > 0) body.quaternion.setFromUnitVectors(axis, direction.multiplyScalar(1 / length));
    rod.position.x = reach - length;
  };
}

function fitWorktable(built, w, d) {
  // The donor sweeps 16-gauge sheet about its perimeter centreline. The room survey
  // measures the finished outside faces. Preserve the upright seat and the lip's rise.
  const drawing = built.group, bounds = new THREE.Box3().setFromObject(drawing, true);
  const scaleX = w / (bounds.max.x - bounds.min.x), scaleZ = d / (bounds.max.z - bounds.min.z);
  drawing.scale.set(scaleX, 1, scaleZ);
  drawing.position.set(-bounds.min.x * scaleX, 0, -bounds.max.z * scaleZ);
  const fixture = new THREE.Group();
  fixture.name = built.id;
  fixture.add(drawing);
  built.group = fixture;
}

// Subtract a rectangular service opening from a fixed skin. A broad panel can cross the entire
// aperture without a single vertex inside it; split its faces and interpolate their UVs and normals.
function cutOpening(mesh, owner, aperture) {
  const input = mesh.geometry, pos = input.getAttribute('position');
  if (!pos) return;
  const toCabinet = owner.matrixWorld.clone().invert().multiply(mesh.matrixWorld);
  if (!input.boundingBox) input.computeBoundingBox();
  if (!aperture.intersectsBox(input.boundingBox.clone().applyMatrix4(toCabinet))) return;
  const planes = ['x', 'y', 'z'].flatMap(k => [
    point => point[k] - aperture.min[k], point => aperture.max[k] - point[k],
  ]);
  const attributes = Object.entries(input.attributes);
  const coords = Array.from({length: pos.count}, (_, i) => new THREE.Vector3().fromBufferAttribute(pos, i).applyMatrix4(toCabinet));
  const extra = Object.fromEntries(attributes.map(([name]) => [name, []]));
  const indices = [];
  function component(name, attr, vertex, k) {
    return vertex < pos.count ? attr.getComponent(vertex, k) : extra[name][(vertex - pos.count) * attr.itemSize + k];
  }
  function split(a, b, t) {
    const index = coords.length;
    coords.push(coords[a].clone().lerp(coords[b], t));
    for (const [name, attr] of attributes) for (let k = 0; k < attr.itemSize; k++) {
      extra[name].push(THREE.MathUtils.lerp(component(name, attr, a, k), component(name, attr, b, k), t));
    }
    return index;
  }
  const index = input.index, count = index?.count ?? pos.count;
  let changed = false;
  for (let i = 0; i < count; i += 3) {
    let poly = [0, 1, 2].map(j => index ? index.getX(i + j) : i + j);
    if (planes.some(distance => poly.every(j => distance(coords[j]) <= 0))) {
      indices.push(...poly);
      continue;
    }
    changed = true;
    for (const distance of planes) {
      if (!poly.length) break;
      const inside = [], outside = [];
      let previous = poly[poly.length - 1], a = distance(coords[previous]);
      for (const curr of poly) {
        const b = distance(coords[curr]);
        if (a * b < 0) {
          const edge = split(previous, curr, a / (a - b));
          inside.push(edge);
          outside.push(edge);
        }
        if (b >= 0) inside.push(curr);
        if (b <= 0) outside.push(curr);
        previous = curr;
        a = b;
      }
      for (let j = 2; j < outside.length; j++) indices.push(outside[0], outside[j - 1], outside[j]);
      poly = inside;
    }
  }
  if (!changed) return;
  const out = new THREE.BufferGeometry();
  for (const [name, attr] of attributes) {
    const data = new Float32Array(attr.count * attr.itemSize + extra[name].length);
    for (let j = 0; j < attr.count; j++) for (let k = 0; k < attr.itemSize; k++) {
      data[j * attr.itemSize + k] = attr.getComponent(j, k);
    }
    data.set(extra[name], attr.count * attr.itemSize);
    out.setAttribute(name, new THREE.BufferAttribute(data, attr.itemSize));
  }
  out.setIndex(indices);
  mesh.geometry = out;
}

function fitServiceOpening(item) {
  const oven = item.physical, shelf = oven.getObjectByName('combi dressing landing shelf');
  if (!shelf || item.aperture) return;
  const ceiling = oven.getObjectByName('combi dressing bay ceiling');
  oven.updateWorldMatrix(true, true);
  function bounds(node) {
    node.geometry.computeBoundingBox();
    return node.geometry.boundingBox.clone().applyMatrix4(oven.matrixWorld.clone().invert().multiply(node.matrixWorld));
  }
  const opening = bounds(shelf);
  opening.min.y = opening.max.y;
  opening.max.y = bounds(ceiling).min.y;
  opening.max.z = 0.16; // Includes the controller face and its projecting bezel in front of the jamb.
  const leaf = item.built.joints.get('cavity_door'), trolley = item.built.joints.get('rack_trolley');
  function cut(node) {
    if (node === leaf || node === trolley) return;
    if (node.isMesh) cutOpening(node, oven, opening);
    for (const child of node.children) cut(child);
  }
  item.built.group.updateWorldMatrix(true, true);
  cut(item.built.group);
  item.aperture = opening;
}

const clamp = (v) => Number.isFinite(v) ? Math.max(0, Math.min(1, v)) : 0;
const powerFraction = (power, capacity) => capacity > 0 ? clamp(power / capacity) : 0;

// Start each appliance display dark. The upstream gallery contains a painted demonstration program
// on the same panel; here only readings from this particular cavity may illuminate it.
function instrumentScreen(built, family) {
  const cold = family === 'freezer' || family === 'cooler';
  let screen;
  built.group.traverse(node => {
    const m = node.material;
    if (!m?.isMeshBasicMaterial || !m.map?.image) return;
    const {width, height} = m.map.image;
    if ((family === 'combi' && m.name === 'combi-ui') ||
        (family === 'holding' && width === 320 && height === 96) ||
        (cold && width === 256 && height === 96)) screen = node;
  });
  if (!screen) throw new Error('Missing upstream instrument screen on ' + built.id);
  const m = screen.material.clone();
  screen.material = m;
  if (cold) {
    return state => {
      screen.visible = Number.isFinite(state?.airC);
      if (screen.visible) built.hooks.set('temp', state.airC);
    };
  }
  const original = m.map.image, canvas = document.createElement('canvas');
  canvas.width = original.width;
  canvas.height = original.height;
  const x = canvas.getContext('2d'), texture = new THREE.CanvasTexture(canvas);
  texture.colorSpace = THREE.SRGBColorSpace;
  m.map = texture;
  let last;
  return state => {
    const air = state && Number.isFinite(state.airC) ? Math.round(state.airC) : null;
    const setpoint = state && Number.isFinite(state.setpointC) ? Math.round(state.setpointC) : null;
    const firing = state?.electricW > 0;
    const key = [air, setpoint, firing].join('/');
    if (last === key) return;
    last = key;
    screen.visible = air !== null;
    if (air === null) return;
    const w = canvas.width, h = canvas.height;
    x.fillStyle = '#091118';
    x.fillRect(0, 0, w, h);
    x.textAlign = 'center';
    x.textBaseline = 'middle';
    if (family === 'combi') {
      // Retain the source appliance's steam/convection mode keys, independently of its temperatures.
      x.drawImage(original, 0, 384, w, 176, 0, h * 0.67, w, h * 0.27);
      x.fillStyle = '#bad0d9';
      x.font = '32px sans-serif';
      x.fillText('CAVITY', w / 2, h * 0.12);
      x.fillStyle = '#ffb34d';
      x.font = 'bold 82px sans-serif';
      x.fillText(air + '°C', w / 2, h * 0.29);
      x.fillStyle = '#b4e2f8';
      x.font = '38px sans-serif';
      if (setpoint !== null) x.fillText('SET ' + setpoint + '°C', w / 2, h * 0.46);
      x.fillStyle = firing ? '#f3a152' : '#899ba5';
      x.font = '26px sans-serif';
      x.fillText(firing ? 'HEATING' : 'IDLE', w / 2, h * 0.58);
    } else {
      x.fillStyle = '#ff7947';
      x.font = 'bold 58px monospace';
      x.fillText(air + '°C', w / 2, h / 2);
    }
    texture.needsUpdate = true;
  };
}

/** Install the same dimensioned workshop models and moving parts used by FrankenSim's cooking chapters. */
export function createEquipmentTwin(scene, physicalModel, manifest, doors) {
  const layer = new THREE.Group(), fixtures = new Map(), originalMeshes = new Set();
  const fixedSupports = new Map(), speedRacks = new Map(), drawnTwins = new Map();
  layer.name = 'FrankenSim kitchen-web equipment';
  scene.add(layer);
  physicalModel.updateWorldMatrix(true, true);
  for (const spec of manifest.fixtures) {
    const family = families.get(spec.archetype_id);
    if (!family) continue;
    const physical = physicalModel.getObjectByName(spec.gltf_node);
    if (!physical) throw new Error('Missing fixture for ' + spec.fixture_id);
    const [w, d, h] = spec.local_extents_m;
    const dimensions = {w, d, h};
    if (family === 'wire-shelf') {
      // Four wire mats at 500 mm centres; the storage socket is on the second tier.
      const mid = spec.sockets.find(s => s.socket_id === 'pan_seat_mid').local_pos_m[2];
      dimensions.shelfTiersM = [mid - .5, mid, mid + .5, mid + 1];
    }
    if (family === 'griddle') dimensions.platenHeightM = spec.sockets.find(s => s.socket_id === 'pan_seat_platen').local_pos_m[2];
    if (family === 'speed-rack') {
      fixtures.set(spec.fixture_id, fitSpeedRack(physical, spec, dimensions, speedRacks));
      continue;
    }
    if (spec.fixture_id === 'combi-rollin-1') {
      const pan = spec.sockets.find(s => s.socket_id === 'pan_seat_mid_rail');
      // The retrofit's encoder is 150 mm above the pan's seat and 88 mm below the dressing shelf.
      dimensions.dialHeightM = pan.local_pos_m[2] + 0.15;
    }
    // This upstream variant leaves the working pan slides empty for the real broccoli load.
    const archetype = family === 'holding' ? 'NSF-HOLDING-CABINET-EMPTY' : spec.archetype_id;
    // Identical fixed furniture shares its drawing and collision geometry at each installed pose.
    const supportKey = family === 'worktable' || family === 'wire-shelf'
      ? [archetype, w, d, h, ...(dimensions.shelfTiersM ?? [])].join('/') : null;
    const support = supportKey && fixedSupports.get(supportKey);
    // Identical drawn-over machines without moving parts share their drawing's geometry and materials.
    const drawnKey = drawnOverSurvey.has(family) && !spec.joints.length ? [archetype, w, d, h].join('/') : null;
    const drawn = drawnKey && drawnTwins.get(drawnKey);
    const built = support ? {...support.built, group: support.built.group.clone()}
      : drawn ? {...drawn, group: drawn.group.clone()} : buildFixture(archetype, dimensions, 2);
    if (drawnKey && !drawn) drawnTwins.set(drawnKey, built);
    if (drawnOverSurvey.has(family) && !drawn) settleDrawnTies(built, archetype);
    if (family === 'worktable' && !support) fitWorktable(built, w, d);
    physical.traverse(node => { if (node.isMesh) originalMeshes.add(node); });
    // The manifest glTF and the workshop express the same fixture frame (+Y up, +Z out).
    layer.add(built.group);
    layer.updateWorldMatrix(true, false);
    new THREE.Matrix4().copy(layer.matrixWorld).invert().multiply(physical.matrixWorld)
      .decompose(built.group.position, built.group.quaternion, built.group.scale);
    const setJets = family === 'range' || family === 'griddle' ? gasJets(built, family === 'griddle' ? .020 : .024) : null;
    const display = ['combi', 'holding', 'freezer', 'cooler'].includes(family) ? instrumentScreen(built, family) : null;
    const emitters = [];
    const glowing = new Set(built.hooks.glows);
    built.group.traverse(node => {
      if (node.isMesh && glowing.has(node.material)) emitters.push({mesh: node, source: node.material});
      if (node.isMesh && node.material.transparent) {
        node.castShadow = false;
        node.material.forceSinglePass = true;
      }
    });
    built.group.updateWorldMatrix(true, true);
    const moving = [], active = doors.find((h) => h.door.parent === physical || physical.getObjectById(h.door.id));
    for (const joint of spec.joints) {
      const drawing = built.joints.get(joint.joint_id);
      const mechanical = physical.getObjectByName(joint.node_name);
      if (!drawing || !mechanical || !(joint.joint_id.includes('door') || joint.joint_id === 'grease_drawer')) continue;
      moving.push({physical: mechanical, drawing, follow: followPhysicalJoint(mechanical, drawing)});
    }
    let contactTriangles = 0;
    if (family === 'canopy') {
      // All structural parts share the surveyed overhead frame. The donor's light pools
      // have depthWrite disabled; the bulbs, glass globes and their cages are solid.
      contactTriangles = fitContactHardware(surveyedSteel(physical), [built.group], null);
      if (!contactTriangles) throw new Error('Missing canopy steel on ' + spec.fixture_id);
      retireHousingProxies(physical, family);
    }
    if (family === 'griddle') {
      const [drawer] = moving;
      if (!drawer || moving.length !== 1) throw new Error('Missing grease drawer on ' + spec.fixture_id);
      const chassis = built.group.children.filter(part => part !== drawer.drawing);
      const bodyFacets = fitContactHardware(surveyedSteel(physical), chassis, null);
      const drawerFacets = fitContactHardware(drawer.physical, [drawer.drawing], null);
      if (!bodyFacets || !drawerFacets) throw new Error('Incomplete griddle on ' + spec.fixture_id);
      contactTriangles = bodyFacets + drawerFacets;
      retireHousingProxies(physical, family);
    }
    if (family === 'prep-sink') {
      // The service branch tees into the fixed mixer. The swing spout and lever waste
      // stay in their installed position while the separate spray paddle operates.
      contactTriangles = fitContactHardware(physical, [built.group], null);
      if (!contactTriangles) throw new Error('Missing drainboard, basin or faucet on ' + spec.fixture_id);
    }
    if (supportKey) {
      if (support) {
        physical.geometry = support.geometry;
        contactTriangles = support.contactTriangles;
      } else {
        // The GLB has one owner for the entire fixture. Wire spacing and the
        // clearances under a shelf or tabletop remain the open space in the drawing.
        contactTriangles = fitContactHardware(physical, [built.group], null);
        if (!contactTriangles) throw new Error('No support surfaces on ' + spec.fixture_id);
        fixedSupports.set(supportKey, {built, geometry: physical.geometry, contactTriangles});
      }
    }
    if (family !== 'griddle' && !drawnOverSurvey.has(family)) for (const joint of moving) contactTriangles += doorPull(joint, spec, family);
    if (family === 'range') {
      const knobs = [...built.joints].filter(([name]) => /^knob_\d+$/.test(name)).map(([, knob]) => knob);
      const bank = physical.getObjectByName(spec.gltf_node + '_burner_knobs');
      if (!bank?.isMesh || !knobs.length) throw new Error('Missing gas controls on ' + spec.fixture_id);
      contactTriangles += fitContactHardware(bank, knobs, null);
    }
    const followCloser = bindDoorCloser(built);
    fixtures.set(spec.fixture_id, {family, physical, built, moving, active, setJets, display, followCloser, emitters, contactTriangles});
  }

  function prepareContacts() {
    // Keep the original topology available to hand IK, the cold-stock withdrawal query and the contact solver.
    // New receiving shelves/rails installed by the meal workcell stay visible inside their appliances.
    for (const node of originalMeshes) {
      node.layers.set(CONTACT_LAYER);
      node.castShadow = false;
    }
    for (const item of fixtures.values()) {
      const {physical} = item;
      physical.traverse(node => {
        if (node.isMesh && /combi (?:insulated|outer bay|lower control|upper control|controller bezel)|holding cabinet (?:crown|left|right|insulated)/.test(node.name)) {
          node.layers.set(CONTACT_LAYER);
          node.castShadow = false;
        }
      });
      if (item.family === 'combi') fitServiceOpening(item);
    }
  }

  let time = 0;
  function update(thermal, dt) {
    const step = Number.isFinite(dt) && dt > 0 ? dt : 0;
    time += step;
    for (const [id, item] of fixtures) {
      const {family, built, active} = item;
      if (family === 'worktable' || family === 'wire-shelf' || family === 'prep-sink' || family === 'speed-rack' || family === 'canopy') continue;
      const reading = thermal?.[family];
      const state = reading?.fixture === id ? reading : undefined;
      item.display?.(state);
      if (active) built.hooks.open?.(clamp(active.angle / active.joint.angle_max_rad));
      let load = 0;
      if (family === 'range') {
        item.setJets(clamp(thermal?.range?.[id]?.firing));
      } else if (family === 'cooler' || family === 'freezer') {
        load = powerFraction(state?.coolingW, state?.capacityW);
      } else if (family === 'blastChiller') {
        // The evaporator fans run while the chiller is on, faster as the coil's share of its card rises; the panel
        // shows the twin's cabinet air.
        load = state ? Math.max(powerFraction(state.coilW, state.capacityW), 0.35) : 0;
        if (state) built.hooks.set?.('temp', state.airC);
      } else if (family === 'ice') {
        // The condenser fan runs while the cuber makes ice.
        load = state?.running ? 1 : 0;
      } else {
        load = powerFraction(state?.electricW, state?.capacityW);
        built.hooks.set?.('heat', load);
        built.hooks.set?.('fan', load);
        if (family === 'combi') {
          // The thermal reading covers the preceding step. A door that just opened already broke its seal.
          const sealed = active && Math.abs(active.angle - active.joint.angle_min_rad) <= 0.005;
          built.hooks.set?.('steam', sealed ? powerFraction(state?.steamCondensationW, state?.capacityW) : 0);
        }
        // FrankenThreeD's node conversion shares Color/Texture objects but copies scalar intensities.
        for (const {mesh, source} of item.emitters) if (mesh.material !== source) {
          mesh.material.emissiveIntensity = source.emissiveIntensity;
          mesh.material.envMapIntensity = source.envMapIntensity;
        }
      }
      built.hooks.tick?.(time, step, load);
      for (const joint of item.moving) joint.follow();
      item.followCloser?.();
    }
  }
  prepareContacts();
  update(null, 0);
  return {fixtures, prepareContacts, update};
}
