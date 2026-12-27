/**
 * Exact landing-page robot CAD builder & kinematic/dynamic Three.js driver for the
 * Commissary Kitchen demo (`web/src/figures/bodies.ts` + `three-kit.ts` + `envelope.ts`),
 * plus volumetric 3D closed-loop BADAS rollout ribbons, eye camera frustum beams,
 * contact-traction floor pads, and SE(3) Lie control visualizers.
 */

import * as THREE from 'three';
import type { Body, Link, Mat, Part } from '../figures/bodies';
import { kitchenRobotBody } from './contact_footprints';
import { mobileArmLinkAngle, mobileJawAngle } from '../figures/mobile-arm';
import { quadArmLinkAngle } from '../figures/quad-arm';
import { ownPlace, placed, treads } from '../figures/envelope';
import * as threeKit from '../figures/three-kit';
const { materials, merged, solid } = threeKit;

type ThreeKitMeshLoader = {
  meshesReady?: (body: Body) => boolean;
  meshesFor?: (body: Body) => Promise<void>;
};
import { indexCadGeometry } from './indexed_cad';
import { instanceRobotMeshes } from './robot_batches';
import { bindSoleContacts } from './sole_contact';
import { waistTurn } from './contact_footprints';
import { buildWorkGrip, type WorkGripOptions, type WorkGripSnapshot } from './work_grip';
import { ARCHETYPE_CATALOG } from './frankensim_physics';
import type { WmPrediction } from './badas_edge';
import type { RobotPacket } from './lie_fleet';
import type { ContactPoint } from './spatial_contacts';

export const GUIDE_LAYER = 1;
const AXIS = {
  x: new THREE.Vector3(1, 0, 0),
  y: new THREE.Vector3(0, 1, 0),
  z: new THREE.Vector3(0, 0, 1),
};
const ONE = new THREE.Vector3(1, 1, 1);

function blenderPosToThree(v: [number, number, number]): [number, number, number] {
  return [v[0], v[2], -v[1]];
}

const MAX_RIBBON_PTS = 72;

/** Pre-allocate fixed-size ribbon buffers once so FrankenThreeD WebGPU never hits dynamic reallocation artifacts. */
function initRibbonGeometry(geo: THREE.BufferGeometry, maxPts = MAX_RIBBON_PTS) {
  const maxVerts = maxPts * 2;
  const maxIndices = (maxPts - 1) * 6;
  const pos = new Float32Array(maxVerts * 3);
  const norm = new Float32Array(maxVerts * 3);
  const uv = new Float32Array(maxVerts * 2);
  const indices = new Uint16Array(maxIndices);
  for (let i = 0; i < maxVerts; i++) {
    norm[i * 3 + 1] = 1;
    uv[i * 2] = Math.min(1, Math.floor(i / 2) / Math.max(1, maxPts - 1));
    uv[i * 2 + 1] = i % 2;
  }
  for (let i = 1; i < maxPts; i++) {
    const base = (i - 1) * 6;
    const a = (i - 1) * 2;
    const b = a + 1;
    const c = i * 2;
    const d = c + 1;
    indices[base] = a;
    indices[base + 1] = b;
    indices[base + 2] = c;
    indices[base + 3] = b;
    indices[base + 4] = d;
    indices[base + 5] = c;
  }
  geo.setAttribute('position', new THREE.BufferAttribute(pos, 3));
  geo.setAttribute('normal', new THREE.BufferAttribute(norm, 3));
  geo.setAttribute('uv', new THREE.BufferAttribute(uv, 2));
  geo.setIndex(new THREE.BufferAttribute(indices, 1));
  geo.setDrawRange(0, 0);
}

/** Mutate fixed-size ribbon vertex positions in-place cleanly. */
function updateRibbonGeometry(geo: THREE.BufferGeometry, pts: Array<[number, number]>, y: number, halfWidth: number) {
  const posAttr = geo.getAttribute('position') as THREE.BufferAttribute | undefined;
  const uvAttr = geo.getAttribute('uv') as THREE.BufferAttribute | undefined;
  if (!posAttr || !uvAttr) return;
  const maxPts = Math.floor(posAttr.count / 2);
  const count = Math.min(pts.length, maxPts);
  if (count < 2) {
    geo.setDrawRange(0, 0);
    return;
  }
  const posArr = posAttr.array as Float32Array;
  const uvArr = uvAttr.array as Float32Array;
  // Write and re-upload only values that changed: an unchanged route or prediction costs the renderer nothing.
  let posChanged = false;
  let uvChanged = false;
  const putPos = (i: number, v: number) => {
    const f = Math.fround(v);
    if (posArr[i] !== f) {
      posArr[i] = f;
      posChanged = true;
    }
  };
  const putUv = (i: number, v: number) => {
    const f = Math.fround(v);
    if (uvArr[i] !== f) {
      uvArr[i] = f;
      uvChanged = true;
    }
  };
  let lastLx = pts[0]![0];
  let lastLz = pts[0]![1];
  for (let i = 0; i < count; i++) {
    const prev = pts[Math.max(0, i - 1)]!;
    const next = pts[Math.min(count - 1, i + 1)]!;
    let dx = next[0] - prev[0];
    let dz = next[1] - prev[1];
    const len = Math.hypot(dx, dz) || 1;
    dx /= len;
    dz /= len;
    const nx = -dz;
    const nz = dx;
    const v0 = i * 2;
    const v1 = v0 + 1;
    const lx0 = pts[i]![0] + nx * halfWidth;
    const lz0 = pts[i]![1] + nz * halfWidth;
    const lx1 = pts[i]![0] - nx * halfWidth;
    const lz1 = pts[i]![1] - nz * halfWidth;
    lastLx = pts[i]![0];
    lastLz = pts[i]![1];
    putPos(v0 * 3, lx0);
    putPos(v0 * 3 + 1, y);
    putPos(v0 * 3 + 2, lz0);
    putPos(v1 * 3, lx1);
    putPos(v1 * 3 + 1, y);
    putPos(v1 * 3 + 2, lz1);
    const u = i / (count - 1);
    putUv(v0 * 2, u);
    putUv(v0 * 2 + 1, 0);
    putUv(v1 * 2, u);
    putUv(v1 * 2 + 1, 1);
  }
  // Collapse unused trailing vertices safely onto the final endpoint to prevent stray triangles.
  for (let i = count; i < maxPts; i++) {
    const v0 = i * 2;
    const v1 = v0 + 1;
    putPos(v0 * 3, lastLx);
    putPos(v0 * 3 + 1, y);
    putPos(v0 * 3 + 2, lastLz);
    putPos(v1 * 3, lastLx);
    putPos(v1 * 3 + 1, y);
    putPos(v1 * 3 + 2, lastLz);
  }
  if (posChanged) posAttr.needsUpdate = true;
  if (uvChanged) uvAttr.needsUpdate = true;
  geo.setDrawRange(0, (count - 1) * 6);
}

/** Sleek volumetric frustum sightline rays in Three.js camera (-Z) optical coordinates. */
function makeVolumetricFrustumMesh(mat: THREE.Material, fovDeg = 46, near = 0.05, far = 1.05): THREE.Mesh {
  const halfH = Math.tan(((fovDeg * 0.5) * Math.PI) / 180);
  const n = halfH * near;
  const f = halfH * far;
  const cornersN: [number, number, number][] = [
    [-n, -n * 0.72, -near],
    [n, -n * 0.72, -near],
    [n, n * 0.72, -near],
    [-n, n * 0.72, -near],
  ];
  const cornersF: [number, number, number][] = [
    [-f, -f * 0.72, -far],
    [f, -f * 0.72, -far],
    [f, f * 0.72, -far],
    [-f, f * 0.72, -far],
  ];
  const segs: Array<[[number, number, number], [number, number, number]]> = [];
  for (let i = 0; i < 4; i++) {
    segs.push([cornersN[i]!, cornersF[i]!]);
    segs.push([cornersF[i]!, cornersF[(i + 1) % 4]!]);
  }
  const unit = new THREE.CylinderGeometry(0.0042, 0.0042, 1, 6);
  const parts: THREE.BufferGeometry[] = [];
  const pA = new THREE.Vector3();
  const pB = new THREE.Vector3();
  const dir = new THREE.Vector3();
  const mid = new THREE.Vector3();
  const q = new THREE.Quaternion();
  const s = new THREE.Vector3(1, 1, 1);
  const m = new THREE.Matrix4();
  const up = new THREE.Vector3(0, 1, 0);
  for (const [a, b] of segs) {
    pA.set(...a);
    pB.set(...b);
    dir.subVectors(pB, pA);
    const len = dir.length();
    q.setFromUnitVectors(up, dir.normalize());
    mid.addVectors(pA, pB).multiplyScalar(0.5);
    s.set(1, len, 1);
    m.compose(mid, q, s);
    parts.push(unit.clone().applyMatrix4(m));
  }
  unit.dispose();
  const combined = merged(parts);
  for (const p of parts) p.dispose();
  const mesh = new THREE.Mesh(combined, mat);
  mesh.layers.set(GUIDE_LAYER);
  return mesh;
}

interface PosedLink {
  link: Link;
  node: THREE.Group;
  set: THREE.Quaternion;
  belt?: { meshes: THREE.InstancedMesh[]; locals: THREE.Matrix4[]; tread: ReturnType<typeof treads> };
  moving: Array<{ part: Part; mesh: THREE.Mesh; own: THREE.Matrix4 }>;
}

interface BuiltRobotVisual {
  id: string;
  archetypeId: string;
  colorHex: number;
  container: THREE.Group;
  modelRoot: THREE.Group;
  body: Body;
  posed: PosedLink[];
  workGrip: ReturnType<typeof buildWorkGrip>;
  /** Standing in FrankenSim's world at the last sync (its work grip then holds Optimus's chest). */
  inWorld?: boolean;
  selfContacts?: ContactPoint[];
  fixtureContacts?: ContactPoint[];
  soles: ReturnType<typeof bindSoleContacts>;
  disposables: THREE.BufferGeometry[];
  meshReadySnapshot: boolean;
  mats: Record<Mat, THREE.MeshStandardMaterial>;
  eyeAnchor: THREE.Group;
  eyeCamera: THREE.Object3D;
  frustumMesh: THREE.Mesh;
  frustumMat: THREE.MeshBasicMaterial;
  selectionRing: THREE.Mesh;
  selectionMat: THREE.MeshBasicMaterial;
  tractionRing: THREE.Mesh;
  tractionMat: THREE.MeshBasicMaterial;
  goalBeacon: THREE.Mesh;
  routeRibbon: THREE.Mesh;
  desiredTriad: THREE.AxesHelper;
  twistArrow: THREE.ArrowHelper;
  lidarSweep: THREE.Mesh;
  lidarMat: THREE.MeshBasicMaterial;
  rigidInstances: ReturnType<typeof instanceRobotMeshes>;
  wmArcRibbons: Array<{ mesh: THREE.Mesh; mat: THREE.MeshBasicMaterial }>;
}

const SKID_POOL_CAP = 96;
/** A wet streak's length fades at this rate [1/s of simulated time], gone after 3.6 s. */
const SKID_FADE_PER_S = 0.27;
const IMPACT_POOL_CAP = 24;

interface SkidMark {
  x: number;
  z: number;
  yaw: number;
  /** When it was laid [simulated s]; -Infinity for an unused slot. */
  bornS: number;
}

interface ImpactPulse {
  x: number;
  y: number;
  z: number;
  life: number;
}

export class KitchenCadFleet {
  readonly group = new THREE.Group();
  readonly visuals = new Map<string, BuiltRobotVisual>();
  private readonly sharedRingGeo = new THREE.RingGeometry(0.42, 0.5, 36);
  private readonly sharedTractionGeo = new THREE.RingGeometry(0.28, 0.34, 32);
  private readonly sharedBeaconGeo = new THREE.CylinderGeometry(0.11, 0.14, 0.06, 20);
  private readonly bodyMaterials = materials();

  private readonly skidMesh: THREE.InstancedMesh;
  private readonly impactMesh: THREE.InstancedMesh;
  private readonly skids: SkidMark[] = [];
  private readonly impacts: ImpactPulse[] = [];
  private skidCursor = 0;
  private skidClockS = -Infinity;
  private impactCursor = 0;
  private lastSkidPos = new Map<string, [number, number]>();
  private lastImpactAt = new Map<string, number>();

  private readonly _shoe = new THREE.Matrix4();
  private readonly _cell = new THREE.Matrix4();
  private readonly _swing = new THREE.Quaternion();
  private readonly _stretch = new THREE.Vector3(1, 1, 1);
  private readonly _worldVec = new THREE.Vector3();
  private readonly _fxPos = new THREE.Vector3();
  private readonly _fxQuat = new THREE.Quaternion();
  private readonly _fxScale = new THREE.Vector3();
  private readonly _fxMat = new THREE.Matrix4();

  constructor(private readonly options?: { armDogBody?: 'authored' | 'spot' }) {
    const skidGeo = new THREE.BoxGeometry(0.18, 0.004, 0.07);
    const skidMat = new THREE.MeshBasicMaterial({ color: 0x0b1620, transparent: true, opacity: 0.48, depthWrite: false });
    this.skidMesh = new THREE.InstancedMesh(skidGeo, skidMat, SKID_POOL_CAP);
    this.skidMesh.frustumCulled = false;

    const impGeo = new THREE.TorusGeometry(0.24, 0.024, 8, 24);
    impGeo.rotateX(Math.PI / 2);
    const impMat = new THREE.MeshBasicMaterial({ color: 0xff6b57, transparent: true, opacity: 0.88, depthWrite: false });
    this.impactMesh = new THREE.InstancedMesh(impGeo, impMat, IMPACT_POOL_CAP);
    this.impactMesh.layers.set(GUIDE_LAYER);
    this.impactMesh.frustumCulled = false;

    const hidden = new THREE.Matrix4().makeScale(0.0001, 0.0001, 0.0001);
    hidden.setPosition(0, -10, 0);
    for (let i = 0; i < SKID_POOL_CAP; i++) {
      this.skids.push({ x: 0, z: -10, yaw: 0, bornS: -Infinity });
      this.skidMesh.setMatrixAt(i, hidden);
    }
    for (let i = 0; i < IMPACT_POOL_CAP; i++) {
      this.impacts.push({ x: 0, y: -10, z: 0, life: 0 });
      this.impactMesh.setMatrixAt(i, hidden);
    }
    this.skidMesh.instanceMatrix.needsUpdate = true;
    this.impactMesh.instanceMatrix.needsUpdate = true;
    this.group.add(this.skidMesh, this.impactMesh);
  }

  /** Configured arm-dog body variant (`authored` default, or `spot`). */
  get armDogBody(): 'authored' | 'spot' {
    return this.options?.armDogBody ?? 'authored';
  }

  private markSelectable(root: THREE.Object3D, robotId: string) {
    root.traverse((obj) => {
      obj.userData.robotId = robotId;
    });
  }

  private buildVisual(id: string, archetypeId: string, accentHex: string): BuiltRobotVisual {
    const body = kitchenRobotBody(archetypeId, this.options);
    const loader = threeKit as unknown as ThreeKitMeshLoader;
    const meshReadySnapshot = typeof loader.meshesReady === 'function' ? loader.meshesReady(body) : true;
    if (!meshReadySnapshot && typeof loader.meshesFor === 'function') {
      void loader.meshesFor(body).catch(() => {});
    }
    const mats = this.bodyMaterials;
    const container = new THREE.Group();
    container.name = `robot_${id}`;

    const posed: PosedLink[] = [];
    const disposables: THREE.BufferGeometry[] = [];
    let modelRoot = new THREE.Group();

    for (const link of body.links) {
      const node = new THREE.Group();
      node.name = link.name;
      const set = new THREE.Quaternion();
      if (link.set) set.setFromEuler(new THREE.Euler(...link.set));
      let belt: PosedLink['belt'];
      const moving: PosedLink['moving'] = [];

      const matLookup = mats as unknown as Record<string, THREE.MeshStandardMaterial>;
      const getMat = (name: string) => matLookup[name] ?? mats.dark;
      if (link.belt) {
        const tread = treads(link);
        belt = { tread, meshes: [], locals: [] };
        for (const part of link.parts) {
          const mesh = new THREE.InstancedMesh(solid(part.s, part.d), getMat(part.m), tread.count);
          mesh.castShadow = mesh.receiveShadow = true;
          mesh.frustumCulled = false;
          const turn = new THREE.Quaternion().setFromEuler(new THREE.Euler(...(part.r ?? [0, 0, 0])));
          belt.locals.push(new THREE.Matrix4().compose(new THREE.Vector3(...part.p), turn, ONE));
          node.add(mesh);
          belt.meshes.push(mesh);
        }
      } else {
        const still = new Map<string, THREE.BufferGeometry[]>();
        for (const part of link.parts) {
          if (part.coarse) continue;
          if (part.spin || part.span) {
            const mesh = new THREE.Mesh(solid(part.s, part.d), getMat(part.m));
            mesh.matrixAutoUpdate = false;
            mesh.castShadow = !part.fine;
            mesh.receiveShadow = part.m !== 'glow';
            node.add(mesh);
            moving.push({ part, mesh, own: ownPlace(part) });
            continue;
          }
          const key = `${part.m}${part.fine ? ' fine' : ''}`;
          const list = still.get(key) ?? [];
          list.push(solid(part.s, part.d).clone().applyMatrix4(ownPlace(part)));
          still.set(key, list);
        }
        for (const [key, list] of still) {
          const geo = indexCadGeometry(merged(list));
          for (const g of list) g.dispose();
          disposables.push(geo);
          const [m, fine] = key.split(' ') as [Mat, string?];
          const mesh = new THREE.Mesh(geo, getMat(m));
          mesh.castShadow = !fine;
          mesh.receiveShadow = m !== 'glow';
          node.add(mesh);
        }
      }

      posed.push({ link, node, set, belt, moving });
      if (link.parent < 0) modelRoot = node;
      else posed[link.parent]!.node.add(node);
    }

    const rigidInstances = instanceRobotMeshes(modelRoot);
    container.add(modelRoot);

    // The optical frame inherits the pose of the link carrying its lens.
    const spec = ARCHETYPE_CATALOG[archetypeId] ?? ARCHETYPE_CATALOG.ackermann!;
    const eyeHost = posed.find((p) => p.link.name === spec.eyeMount.linkName)?.node ?? modelRoot;
    const eyeAnchor = new THREE.Group();
    eyeAnchor.name = 'eye_mount';
    eyeAnchor.position.set(spec.eyeMount.localPos[0], spec.eyeMount.localPos[1], spec.eyeMount.localPos[2]);
    eyeAnchor.rotation.z = spec.eyeMount.pitchRad;
    const eyeCamera = new THREE.Group();
    eyeCamera.name = 'eye_optical_frame';
    eyeCamera.rotation.y = -Math.PI / 2;
    eyeAnchor.add(eyeCamera);
    eyeHost.add(eyeAnchor);

    // Volumetric 3D Camera Eye Frustum extending forward into kitchen
    // Translucent guides write no depth: they blend over each other in draw order instead of speckling.
    const frustumMat = new THREE.MeshBasicMaterial({ color: 0x5df2be, transparent: true, opacity: 0.72, depthWrite: false });
    const frustumMesh = makeVolumetricFrustumMesh(frustumMat);
    disposables.push(frustumMesh.geometry);
    eyeCamera.add(frustumMesh);

    const colorNum = Number.parseInt(accentHex.replace('#', ''), 16) || 0x47d4a8;
    // The floor rings float 26-32 mm above the floor, which every camera's depth resolves, so they need no polygon
    // offset; an offset of a whole pixel's slope drew them over the robot's own feet. They write no depth, so two
    // robots' rings at one height blend rather than fight.
    const selectionMat = new THREE.MeshBasicMaterial({
      color: colorNum,
      transparent: true,
      opacity: 0.9,
      side: THREE.DoubleSide,
      depthWrite: false,
    });
    const selectionRing = new THREE.Mesh(this.sharedRingGeo, selectionMat);
    selectionRing.rotation.x = -Math.PI / 2;
    selectionRing.position.y = 0.032;
    selectionRing.layers.set(GUIDE_LAYER);
    container.add(selectionRing);

    // Coulomb traction & normal-load indicator ring directly under contact footprint
    const tractionMat = new THREE.MeshBasicMaterial({
      color: 0x5df2be,
      transparent: true,
      opacity: 0.68,
      side: THREE.DoubleSide,
      depthWrite: false,
    });
    const tractionRing = new THREE.Mesh(this.sharedTractionGeo, tractionMat);
    tractionRing.rotation.x = -Math.PI / 2;
    tractionRing.position.y = 0.026;
    tractionRing.layers.set(GUIDE_LAYER);
    container.add(tractionRing);

    const twistArrow = new THREE.ArrowHelper(
      new THREE.Vector3(1, 0, 0),
      new THREE.Vector3(0, 0.28, 0),
      0.65,
      0xffe08a,
      0.18,
      0.1,
    );
    twistArrow.traverse((obj) => obj.layers.set(GUIDE_LAYER));
    container.add(twistArrow);

    const desiredTriad = new THREE.AxesHelper(0.38);
    desiredTriad.layers.set(GUIDE_LAYER);
    this.group.add(desiredTriad);

    const goalBeacon = new THREE.Mesh(
      this.sharedBeaconGeo,
      // Robots sharing a goal draw their beacons in one place: without depth writes they blend.
      new THREE.MeshBasicMaterial({ color: colorNum, transparent: true, opacity: 0.9, depthWrite: false }),
    );
    goalBeacon.layers.set(GUIDE_LAYER);

    const routeGeo = new THREE.BufferGeometry();
    initRibbonGeometry(routeGeo, MAX_RIBBON_PTS);
    const routeRibbon = new THREE.Mesh(
      routeGeo,
      new THREE.MeshBasicMaterial({
        color: colorNum,
        transparent: true,
        opacity: 0.48,
        side: THREE.DoubleSide,
        // Translucent guides blend in draw order; writing depth would let overlapping ones speckle.
        depthWrite: false,
      }),
    );
    routeRibbon.layers.set(GUIDE_LAYER);
    routeRibbon.frustumCulled = false;
    this.group.add(goalBeacon, routeRibbon);

    const lidarMat = new THREE.MeshBasicMaterial({
      color: 0x38bdf8,
      transparent: true,
      opacity: 0.22,
      side: THREE.DoubleSide,
      depthWrite: false,
    });
    const lidarGeo = new THREE.RingGeometry(0.24, 1.45, 28, 1, -0.58 * Math.PI, 1.16 * Math.PI);
    disposables.push(lidarGeo);
    const lidarSweep = new THREE.Mesh(lidarGeo, lidarMat);
    lidarSweep.rotation.x = -Math.PI / 2;
    lidarSweep.position.y = Math.max(0.18, body.height * 0.72);
    lidarSweep.layers.set(GUIDE_LAYER);
    container.add(lidarSweep);

    // 6 Volumetric floor ribbons for all 6 BADAS (a, kappa) counterfactual rollout modes
    const wmArcRibbons: BuiltRobotVisual['wmArcRibbons'] = [];
    for (let i = 0; i < 6; i++) {
      const mat = new THREE.MeshBasicMaterial({
        color: 0x5df2be,
        transparent: true,
        opacity: 0.85,
        side: THREE.DoubleSide,
        depthWrite: false,
      });
      const arcGeo = new THREE.BufferGeometry();
      initRibbonGeometry(arcGeo, MAX_RIBBON_PTS);
      const mesh = new THREE.Mesh(arcGeo, mat);
      mesh.layers.set(GUIDE_LAYER);
      mesh.frustumCulled = false;
      container.add(mesh);
      wmArcRibbons.push({ mesh, mat });
    }

    this.markSelectable(container, id);
    this.group.add(container);

    return {
      id,
      archetypeId,
      colorHex: colorNum,
      container,
      modelRoot,
      body,
      posed,
      workGrip: buildWorkGrip(archetypeId, body, posed, modelRoot),
      soles: meshReadySnapshot ? bindSoleContacts(archetypeId, modelRoot, mats.rubber) : undefined,
      disposables,
      meshReadySnapshot,
      mats,
      eyeAnchor,
      eyeCamera,
      frustumMesh,
      frustumMat,
      selectionRing,
      selectionMat,
      tractionRing,
      tractionMat,
      goalBeacon,
      routeRibbon,
      desiredTriad,
      twistArrow,
      lidarSweep,
      lidarMat,
      rigidInstances,
      wmArcRibbons,
    };
  }

  private disposeVisual(v: BuiltRobotVisual) {
    v.rigidInstances.dispose();
    for (const { belt } of v.posed) {
      if (belt) for (const mesh of belt.meshes) mesh.dispose();
    }
    this.group.remove(v.container, v.desiredTriad, v.goalBeacon, v.routeRibbon);
    for (const g of v.disposables) g.dispose();
    v.routeRibbon.geometry.dispose();
    (v.routeRibbon.material as THREE.Material).dispose();
    (v.goalBeacon.material as THREE.Material).dispose();
    v.desiredTriad.dispose();
    v.twistArrow.dispose();
    v.frustumMat.dispose();
    v.selectionMat.dispose();
    v.tractionMat.dispose();
    v.lidarMat.dispose();
    for (const arc of v.wmArcRibbons) {
      arc.mesh.geometry.dispose();
      arc.mat.dispose();
    }
  }

  /** Pose every robot as the packet has it. `simTimeS` is the accepted packet's clock: wet streaks are laid and faded on
   * it, never by how often the page draws, because the robots' cameras see them. Without it (a collision trial at a
   * proposed pose) the streaks stay as they are. */
  sync(robots: RobotPacket[], focalId: string, wm: WmPrediction | null, showGuides: boolean, suppressFocalFrustum = false,
    simTimeS?: number) {
    if (simTimeS !== undefined) {
      // A reset takes the clock back: the old shift's streaks go with it.
      if (simTimeS < this.skidClockS) {
        for (const s of this.skids) s.bornS = -Infinity;
        this.lastSkidPos.clear();
      }
      this.skidClockS = simTimeS;
    }
    const activeIds = new Set(robots.map((r) => r.id));
    for (const [id, vis] of this.visuals.entries()) {
      if (!activeIds.has(id)) {
        this.disposeVisual(vis);
        this.visuals.delete(id);
        this.lastSkidPos.delete(id);
        this.lastImpactAt.delete(id);
      }
    }

    for (const r of robots) {
      const arch = r.archetype_id ?? r.kind ?? 'ackermann';
      let vis = this.visuals.get(r.id);
      const loader = threeKit as unknown as ThreeKitMeshLoader;
      const readyNow = vis ? (typeof loader.meshesReady === 'function' ? loader.meshesReady(vis.body) : true) : true;
      if (!vis || vis.archetypeId !== arch || vis.meshReadySnapshot !== readyNow) {
        if (vis) this.disposeVisual(vis);
        vis = this.buildVisual(r.id, arch, r.color ?? '#47d4a8');
        this.visuals.set(r.id, vis);
      }

      const isFocal = r.id === focalId;
      const p = r.pose_blender_m;
      vis.container.position.set(p.x, p.z, -p.y);
      vis.container.rotation.set(0, p.yaw, 0);
      // The floor rings keep their height above the floor (32 and 26 mm), not above the robot's base frame: a
      // base pose a few millimetres down would otherwise lay them onto the floor's wayfinding marks (21 mm).
      vis.selectionRing.position.y = 0.032 - p.z;
      vis.tractionRing.position.y = 0.026 - p.z;

      const t = r.joints.mech_clock_s ?? 0;
      // A robot standing in FrankenSim's world is drawn exactly as the world has it: its base pose and every joint
      // angle. Nothing (bob, brace, arm clearance) is animated on top.
      const inWorld = r.joints.physics === 'frankensim-world';
      vis.inWorld = inWorld;
      const baseOff = inWorld ? {} : vis.body.base?.(t) ?? {};
      const baseRest = inWorld ? {} : vis.body.base?.(0) ?? {};
      const steer = r.joints.steer_rad ?? 0;
      const wheelRot = r.joints.wheel_spin_rad ?? 0;
      const leftRot = r.joints.left_wheel_rad ?? wheelRot;
      const rightRot = r.joints.right_wheel_rad ?? wheelRot;
      const linVx = r.velocity.linear_mps[0] ?? 0;
      const linVy = r.velocity.linear_mps[1] ?? 0;
      const speedPlanar = Math.hypot(linVx, linVy);
      const motionBlend = r.motion_class === 'legged' ? (r.joints.gait_blend ?? Math.min(1, speedPlanar / 0.14)) : 1;
      const gazeYaw = r.joints.mast_yaw_rad ?? 0;
      const gazePitch = r.joints.mast_pitch_rad ?? 0;
      const contactImpact = r.mechanics?.contact?.bumper_force_n ?? 0;
      const impactBrace = inWorld ? 0 : r.joints.impact_brace ?? Math.min(0.28, contactImpact / 650);
      const hasNeckJoints = vis.posed.some((pl) => pl.link.name === 'neck.yaw' || pl.link.name === 'neck.pitch');

      // Exact inner/outer Ackermann steering trapezoid when steering is active
      const spec = ARCHETYPE_CATALOG[arch] ?? ARCHETYPE_CATALOG.ackermann!;
      const ackWheelbase = Math.max(0.25, spec.wheelbase_m);
      const ackTrack = Math.max(0.2, spec.track_width_m);
      const tanD = Math.tan(steer);
      const innerSteer = Math.abs(tanD) > 1e-4 ? Math.atan2(ackWheelbase * tanD, Math.max(0.18, ackWheelbase - 0.5 * ackTrack * Math.abs(tanD))) : steer;
      const outerSteer = Math.abs(tanD) > 1e-4 ? Math.atan2(ackWheelbase * tanD, ackWheelbase + 0.5 * ackTrack * Math.abs(tanD)) : steer;
      const leftSteer = steer >= 0 ? innerSteer : outerSteer;
      const rightSteer = steer >= 0 ? outerSteer : innerSteer;

      // Mecanum wheel angles from the admitted longitudinal, lateral and yaw travel.
      const sideways = r.joints.mecanum_side_rad ?? 0;
      const mecanumTurn = (rightRot - leftRot) * (spec.track_width_m + spec.wheelbase_m) / (2 * spec.track_width_m);

      for (const linkPose of vis.posed) {
        const { link, node, set, belt, moving } = linkPose;
        for (const { part, mesh, own } of moving) {
          const len = placed(part, own, t, mesh.matrix, r.joints.leg_angles_rad);
          if (part.span) mesh.matrix.scale(this._stretch.set(1, len / part.d[1], 1));
          mesh.matrixWorldNeedsUpdate = true;
        }
        if (belt) {
          for (let k = 0; k < belt.tread.count; k++) {
            belt.tread.place(t, k, this._shoe);
            for (const [j, mesh] of belt.meshes.entries()) {
              mesh.setMatrixAt(k, this._cell.multiplyMatrices(this._shoe, belt.locals[j]!));
            }
          }
          for (const mesh of belt.meshes) mesh.instanceMatrix.needsUpdate = true;
        }

        if (link.parent < 0 && inWorld && r.joints.world_root) {
          // The world's base link, hung from the robot's station (the container) by its offset in the kitchen frame,
          // turned into the container's heading; its roll and pitch as the world has them.
          const [ox, oy, oz] = r.joints.world_root, c = Math.cos(p.yaw), s = Math.sin(p.yaw);
          node.position.set(c * ox + s * oy, oz - p.z, -(-s * ox + c * oy));
          node.rotation.set(p.roll, 0, p.pitch);
          continue;
        }
        if (link.parent < 0) {
          const bx = THREE.MathUtils.lerp(baseRest.x ?? 0, baseOff.x ?? 0, motionBlend);
          const by = THREE.MathUtils.lerp(baseRest.y ?? 0, baseOff.y ?? 0, motionBlend);
          const bz = THREE.MathUtils.lerp(baseRest.z ?? 0, baseOff.z ?? 0, motionBlend);
          const br = THREE.MathUtils.lerp(baseRest.roll ?? 0, baseOff.roll ?? 0, motionBlend);
          const byaw = THREE.MathUtils.lerp(baseRest.yaw ?? 0, baseOff.yaw ?? 0, motionBlend);
          const bpitch = THREE.MathUtils.lerp(baseRest.pitch ?? 0, baseOff.pitch ?? 0, motionBlend);
          node.position.set(bx, vis.body.height + by, bz);
          const roll = br + p.roll;
          const pitch = (arch === 'balancer-2w' ? 0 : bpitch) + p.pitch + impactBrace * 0.22;
          node.rotation.set(roll, byaw, pitch);
          continue;
        }

        node.position.set(...link.at);
        node.quaternion.copy(set);

        let angle = r.joints.leg_angles_rad?.[link.name] ??
          (link.turn ? (inWorld ? link.turn(0) : THREE.MathUtils.lerp(link.turn(0), link.turn(t), motionBlend)) : 0);
        if (inWorld) {
          // The world's angle stands as it is.
        } else if (arch === 'optimus' && link.name.endsWith('.shoulder.roll') && r.joints.leg_angles_rad) {
          // Follow a side step with the free arm. In the registered hip's yaw-roll-pitch chain
          // the unit thigh vector below gives its lateral excursion, including turning steps.
          // The hanging fingers can reach 160 mm below the hip on a 640 mm shoulder lever.
          const side = link.name.startsWith('left.') ? 'left' : 'right', sign = side === 'left' ? -1 : 1;
          const leg = r.joints.leg_angles_rad;
          const yaw = leg[side + '.hip.yaw'] ?? 0, roll = leg[side + '.hip.roll'] ?? 0, pitch = leg[side + '.hip.pitch'] ?? 0;
          const lateral = -Math.sin(yaw) * Math.sin(pitch) - Math.cos(yaw) * Math.sin(roll) * Math.cos(pitch);
          angle -= sign * Math.asin(.16 / .64 * Math.max(0, sign * lateral));
        }
        if (!inWorld && arch === 'g1' && link.name.endsWith('.shoulder.roll') && r.joints.leg_angles_rad) {
          // The Unitree palm reaches the thigh about 100 mm below its roll
          // bearing, on a 510 mm shoulder lever. Clear an abducted thigh
          // with the hanging arm before work IK takes control of the hand.
          const left = link.name.startsWith('left.'), side = left ? -1 : 1;
          const roll = r.joints.leg_angles_rad[(left ? 'left' : 'right') + '.hip.roll'] ?? 0;
          angle -= side * Math.asin(.10 / .51 * Math.max(0, -side * Math.sin(roll)));
        }
        if (inWorld) {
          // The arm-dog's arm and jaw are the world's too.
        } else if (arch === 'quad-arm' && r.joints.arm_joints_rad?.length === 6) {
          angle = quadArmLinkAngle(link.name, r.joints.arm_joints_rad, r.joints.gripper_open) ?? angle;
        } else if (arch === 'ackermann') {
          if (link.name === 'front.left.knuckle') {
            angle = leftSteer;
          } else if (link.name === 'front.right.knuckle') {
            angle = rightSteer;
          } else if (link.name === 'tie.rod') {
            angle = steer * 0.25;
          } else if (link.name.includes('wheel')) {
            angle = -wheelRot;
          }
        } else if (arch === 'mecanum') {
          if (link.name === 'front.left.wheel') angle = -wheelRot + sideways + mecanumTurn;
          else if (link.name === 'front.right.wheel') angle = -wheelRot - sideways - mecanumTurn;
          else if (link.name === 'rear.left.wheel') angle = -wheelRot - sideways + mecanumTurn;
          else if (link.name === 'rear.right.wheel') angle = -wheelRot + sideways - mecanumTurn;
        } else if (arch === 'diff-drive' || arch === 'mobile-manipulator' || arch === 'balancer-2w') {
          if (link.name.includes('left.wheel')) angle = -leftRot - (arch === 'balancer-2w' ? p.pitch : 0);
          else if (link.name.includes('right.wheel')) angle = -rightRot - (arch === 'balancer-2w' ? p.pitch : 0);
          else if (arch === 'mobile-manipulator') {
            angle = mobileArmLinkAngle(link.name, r.joints.arm_joints_rad) ?? mobileJawAngle(link.name, r.joints.gripper_open, t) ?? angle;
          }
        } else if (arch === 'swerve-4' && link.name.endsWith('.steer')) {
          angle = steer;
        } else if (arch === 'tracked-flipper' && (link.name === 'left.sprocket' || link.name === 'right.sprocket')) {
          angle = link.name.startsWith('left') ? -leftRot : -rightRot;
        }

        if (link.joint !== 'fixed' && (link.turn || Math.abs(angle) > 1e-6)) {
          this._swing.setFromAxisAngle(AXIS[link.joint as 'x' | 'y' | 'z'], angle);
          node.quaternion.multiply(this._swing);
        }

        // Dynamic articulated gaze: models with explicit neck.{yaw,pitch} apply gaze strictly on neck axes while fixed head & eyeAnchor remain rigid.
        if (inWorld) {
          // The world's neck, waist and arm angles already stand; no gaze or swing is laid over them.
        } else if (hasNeckJoints) {
          if (link.name === 'neck.yaw') {
            this._swing.setFromAxisAngle(AXIS.y, gazeYaw * 0.65);
            node.quaternion.multiply(this._swing);
          } else if (link.name === 'neck.pitch') {
            this._swing.setFromAxisAngle(AXIS.z, gazePitch * 0.65);
            node.quaternion.multiply(this._swing);
          } else if (link.name === 'waist.yaw') {
            this._swing.setFromAxisAngle(AXIS.y, r.joints.waist_yaw_rad ?? waistTurn(r.velocity.angular_rps[2]));
            node.quaternion.multiply(this._swing);
          } else if (link.name === 'waist.pitch') {
            this._swing.setFromAxisAngle(AXIS.z, -p.pitch * 0.35 + impactBrace * 0.35);
            node.quaternion.multiply(this._swing);
          }
        } else if (link.name === 'head' || link.name === 'neck' || link.name === 'mast') {
          this._swing.setFromAxisAngle(AXIS.y, gazeYaw * 0.45);
          node.quaternion.multiply(this._swing);
        }
        if (inWorld) {
          // As above.
        } else if ((arch === 'optimus' || arch === 'humanoid') && (link.name.endsWith('.shoulder.pitch') || link.name.endsWith('.elbow'))) {
          // Subtle counter-swing + brace on contact impact
          const sideSign = link.name.startsWith('left') ? 1 : -1;
          const phase = r.joints.gait_phase ?? t * 3.5;
          const swing = (link.name.endsWith('.elbow') ? -0.22 - 0.18 * motionBlend : 0.24 * sideSign * motionBlend * Math.sin(phase)) + impactBrace * 0.45;
          this._swing.setFromAxisAngle(AXIS.z, swing);
          node.quaternion.multiply(this._swing);
        }
      }

      vis.workGrip?.captureGait();
      vis.rigidInstances.update();

      const risk = r.wm_fusion?.collision_risk ?? 0;
      const hasLidarSensor = r.motion_class !== 'legged' && arch !== 'optimus' && arch !== 'g1';
      vis.lidarSweep.visible = showGuides && isFocal && hasLidarSensor;
      if (vis.lidarSweep.visible) {
        vis.lidarSweep.rotation.z = -(t * 4.2 + r.joints.wheel_spin_rad * 0.25);
        vis.lidarMat.color.setHex(risk > 0.6 ? 0xff5a4f : risk > 0.3 ? 0xf2c37f : 0x38bdf8);
        vis.lidarMat.opacity = 0.16 + 0.14 * Math.min(1, risk * 1.4);
      }

      // Record tire/foot slip skid streaks & PGS collision impact sparks
      const slipRatio = r.mechanics?.contact?.slip_ratio ?? 0;
      const bumperForce = r.mechanics?.contact?.bumper_force_n ?? 0;
      const latSlip = Math.abs(r.velocity.linear_mps[1] ?? 0);
      const speedNow = r.velocity.speed_mps ?? 0;
      if (simTimeS !== undefined && speedNow > 0.08 &&
        (slipRatio > 0.03 || (r.mechanics?.contact?.mu_floor < 0.3 && latSlip > 0.14))) {
        const last = this.lastSkidPos.get(r.id);
        if (!last || Math.hypot(p.x - last[0], p.y - last[1]) > 0.14) {
          const trackOffset = arch === 'snake-crawler' ? 0 : 0.14;
          const nx = -Math.sin(p.yaw) * trackOffset;
          const ny = Math.cos(p.yaw) * trackOffset;
          for (const side of trackOffset > 0 ? [-1, 1] : [0]) {
            const slot = this.skids[this.skidCursor % SKID_POOL_CAP]!;
            this.skidCursor++;
            slot.x = p.x + side * nx;
            slot.z = -(p.y + side * ny);
            slot.yaw = p.yaw;
            slot.bornS = simTimeS;
          }
          this.lastSkidPos.set(r.id, [p.x, p.y]);
        }
      }
      const nowMs = typeof performance !== 'undefined' ? performance.now() : Date.now();
      if (bumperForce > 8 && nowMs - (this.lastImpactAt.get(r.id) ?? 0) > 160) {
        const cp = r.contact_point_world_m ?? [p.x, p.y];
        const imp = this.impacts[this.impactCursor % IMPACT_POOL_CAP]!;
        this.impactCursor++;
        imp.x = cp[0];
        imp.y = Math.max(0.1, vis.body.height * 0.45);
        imp.z = -cp[1];
        imp.life = 1.0;
        this.lastImpactAt.set(r.id, nowMs);
      }

      // 3D Camera eye frustum beam color + selection ring + Coulomb traction pad
      const frustumColor = risk > 0.6 ? 0xff5a4f : risk > 0.3 ? 0xf2c37f : 0x5df2be;
      vis.frustumMat.color.setHex(frustumColor);
      vis.frustumMat.opacity = isFocal ? 0.56 : 0.14;
      vis.frustumMesh.visible = showGuides && !(suppressFocalFrustum && isFocal);

      vis.selectionRing.visible = showGuides;
      vis.selectionMat.color.setHex(bumperForce > 8 ? 0xff6b57 : vis.colorHex);
      vis.selectionMat.opacity = bumperForce > 8 ? 1.0 : isFocal ? 0.95 : 0.45;
      vis.selectionRing.scale.setScalar(bumperForce > 8 ? 1.32 : isFocal ? 1.16 : 0.86);

      const muUtil = r.mechanics?.contact?.friction_utilization ?? 0;
      const slipping = slipRatio > 0.02;
      vis.tractionMat.color.setHex(bumperForce > 8 || slipping ? 0xff5a4f : muUtil > 0.72 ? 0xf2c37f : 0x5df2be);
      vis.tractionMat.opacity = isFocal ? 0.82 : 0.32;
      vis.tractionRing.visible = showGuides;

      const vx = r.velocity.linear_mps[0];
      const vy = r.velocity.linear_mps[1];
      const speed = Math.hypot(vx, vy);
      vis.twistArrow.visible = showGuides && isFocal && speed > 0.03;
      if (vis.twistArrow.visible) {
        const dir = new THREE.Vector3(vx, 0, -vy).normalize();
        vis.twistArrow.setDirection(dir);
        vis.twistArrow.setLength(0.32 + speed * 0.85, 0.16, 0.09);
      }

      const des = r.desired_pose_blender_m ?? r.goal_pose_blender_m;
      vis.desiredTriad.visible = showGuides && isFocal;
      vis.desiredTriad.position.set(des.x, 0.045, -des.y);
      vis.desiredTriad.rotation.set(0, des.yaw, 0);

      const gp = blenderPosToThree(r.goal_pos_m);
      vis.goalBeacon.position.set(gp[0], 0.072, gp[2]);
      vis.goalBeacon.visible = showGuides;

      const routePts: Array<[number, number]> = [[p.x, -p.y]];
      for (const pt of r.planned_path_m ?? []) routePts.push([pt[0], -pt[1]]);
      vis.routeRibbon.visible = showGuides && routePts.length >= 2;
      if (vis.routeRibbon.visible) {
        updateRibbonGeometry(vis.routeRibbon.geometry, routePts, 0.04, isFocal ? 0.032 : 0.018);
      }

      // Volumetric 3D ribbons for all 6 BADAS (a, kappa) counterfactual trajectories
      const arcs = isFocal && showGuides ? wm?.candidate_trajectories ?? [] : [];
      for (let i = 0; i < vis.wmArcRibbons.length; i++) {
        const entry = vis.wmArcRibbons[i]!;
        const arc = arcs[i];
        if (!arc || arc.points.length === 0) {
          entry.mesh.visible = false;
          continue;
        }
        entry.mesh.visible = true;
        const isLawful = (arc as { ka266_lawful?: boolean }).ka266_lawful !== false;
        entry.mat.color.setHex(
          arc.chosen ? 0x67f5c4 : !isLawful ? 0xef4444 : arc.risk > 0.48 ? 0xf97316 : 0xf2c37f,
        );
        entry.mat.opacity = arc.chosen ? 0.94 : isLawful ? 0.44 : 0.24;
        const arcPts: Array<[number, number]> = [[0, 0], ...arc.points.map(([fx, ly]) => [fx, -ly] as [number, number])];
        // Each arc has its own height (1.5 mm apart, the chosen one on top), so no two ever share a plane.
        updateRibbonGeometry(entry.mesh.geometry, arcPts, arc.chosen ? 0.058 : 0.044 + 0.0015 * i, arc.chosen ? 0.026 : 0.012);
      }
    }

    // Update instanced wet skid streaks and PGS contact shock rings
    for (let i = 0; i < SKID_POOL_CAP; i++) {
      const s = this.skids[i]!, life = 1 - SKID_FADE_PER_S * (this.skidClockS - s.bornS);
      if (life > 0.02) {
        this._fxPos.set(s.x, 0.017, s.z);
        this._fxQuat.setFromAxisAngle(AXIS.y, s.yaw);
        this._fxScale.set(1, 1, life);
      } else {
        this._fxPos.set(0, -10, 0);
        this._fxQuat.identity();
        this._fxScale.set(0.0001, 0.0001, 0.0001);
      }
      this._fxMat.compose(this._fxPos, this._fxQuat, this._fxScale);
      this.skidMesh.setMatrixAt(i, this._fxMat);
    }
    this.skidMesh.instanceMatrix.needsUpdate = true;

    for (let i = 0; i < IMPACT_POOL_CAP; i++) {
      const p = this.impacts[i]!;
      if (p.life > 0.02 && showGuides) {
        p.life = Math.max(0, p.life - 0.04);
        const expand = 0.55 + (1 - p.life) * 1.9;
        this._fxPos.set(p.x, p.y, p.z);
        this._fxQuat.identity();
        this._fxScale.set(expand, Math.max(0.2, p.life), expand);
      } else {
        this._fxPos.set(0, -10, 0);
        this._fxQuat.identity();
        this._fxScale.set(0.0001, 0.0001, 0.0001);
      }
      this._fxMat.compose(this._fxPos, this._fxQuat, this._fxScale);
      this.impactMesh.setMatrixAt(i, this._fxMat);
    }
    this.impactMesh.instanceMatrix.needsUpdate = true;
  }

  readEyeCamera(focalId: string, outPos: THREE.Vector3, outQuat: THREE.Quaternion): boolean {
    const vis = this.visuals.get(focalId);
    if (!vis) return false;
    vis.eyeCamera.getWorldPosition(outPos);
    vis.eyeCamera.getWorldQuaternion(outQuat);
    return true;
  }

  /** Call after posing an accepted physics tick. Collision trials and repeated renders do not advance stance travel. */
  sampleAcceptedSoles(tick: number) {
    for (const rig of this.visuals.values()) rig.soles?.sample(tick);
  }

  /** Actual contact between pads, or on the fixed rubber palm. Local +x points along the working hand. */
  readToolFrame(robotId: string, outPos: THREE.Vector3, outQuat: THREE.Quaternion): boolean {
    const grip = this.visuals.get(robotId)?.workGrip;
    if (!grip) return false;
    grip.frame(outPos, outQuat);
    return true;
  }

  /** Command a handle in world metres after sync. A true result measures at most 12 mm of position error. */
  setWorkTarget(robotId: string, target: THREE.Vector3 | null, openingM = 0.024, dtSeconds = 1/60,
                waistPitch?: number, options?: WorkGripOptions): boolean {
    const vis = this.visuals.get(robotId);
    const hasFixture = Boolean(vis?.fixtureContacts?.length);
    if (!vis?.workGrip || (!target && !vis.workGrip.active() && !(hasFixture && options?.returnToGait))) return false;
    // In the world, the arm's posture includes Optimus's chest turn: left to the controller's soft posture row, the chest
    // turned as the robot stopped and swung what the hand held (`WorkGripOptions.holdChest`).
    const given = vis.inWorld ? {...options, holdChest: true} : options;
    const withContacts = vis.selfContacts?.length || hasFixture
      ? {...given, ...(vis.selfContacts?.length ? {selfContacts: vis.selfContacts} : {}),
        ...(hasFixture ? {fixtureContacts: vis.fixtureContacts} : {})}
      : given;
    const reached = vis.workGrip.set(target, openingM, dtSeconds, waistPitch, withContacts);
    vis.rigidInstances.update();
    return reached;
  }

  /** The next motor command can withdraw from the link contacts measured on this rig. */
  observeWorkContacts(robotId: string, contacts: ContactPoint[], fraction = 1) {
    const vis = this.visuals.get(robotId);
    if (!vis) return;
    const fresh = contacts.filter(c => c.a.agent === robotId && c.b.agent === robotId);
    if (fresh.length && fraction < 0.05 && vis.selfContacts?.length) {
      // Retain recently measured self-contacts across consecutive stalled ticks so two
      // simultaneous joint stops cannot ping-pong when CCD reports only the earliest TOI.
      const merged = [...fresh];
      const samePair = (x: ContactPoint, y: ContactPoint) =>
        (x.a.link === y.a.link && x.b.link === y.b.link) || (x.a.link === y.b.link && x.b.link === y.a.link);
      for (const prior of vis.selfContacts) {
        if (!merged.some(c => samePair(c, prior))) merged.push(prior);
      }
      vis.selfContacts = merged;
    } else {
      vis.selfContacts = fresh;
    }
    vis.fixtureContacts = contacts.filter(c => !c.compliant && c.a.agent === robotId && Boolean(c.b.fixture?.startsWith("fx_")));
  }

  workToolKind(robotId: string) {
    return this.visuals.get(robotId)?.workGrip?.kind;
  }

  /** Post-contact measurement on the accepted pose; it never proposes another motor step. */
  workContactReached(robotId: string, target: THREE.Vector3, openingM = 0.024, attitude?: THREE.Quaternion, barAxis?: THREE.Vector3): boolean {
    return this.visuals.get(robotId)?.workGrip?.meets(target, openingM, attitude, barAxis) ?? false;
  }

  saveWorkGrip(robotId: string) {
    return this.visuals.get(robotId)?.workGrip?.save();
  }

  /** Pull any non-working hand off an external contact without moving a carried load. */
  clearFreeHandContacts(robotId: string, contacts: readonly ContactPoint[] | undefined, dtSeconds: number) {
    const vis = this.visuals.get(robotId);
    if (!vis?.workGrip) return;
    vis.workGrip.clearFreeHandContacts(contacts, dtSeconds);
    vis.rigidInstances.update();
  }

  /** Active-arm joint angles and margins to their physical limits [rad]. */
  workJointMargins(robotId: string) {
    return this.visuals.get(robotId)?.workGrip?.jointMargins() ?? null;
  }

  /**
   * The angles a task's work grip holds on a robot's arms (shoulder to fingertips, and Optimus's waist), read from the
   * posed figure, by link name; null when no task holds an arm. A robot standing in FrankenSim's world takes these as
   * its arm posture, which its own torques then track.
   */
  workArmAngles(robotId: string): Record<string, number> | null {
    const vis = this.visuals.get(robotId);
    const snap = vis?.workGrip?.save();
    if (!vis || !snap?.activeMask) return null;
    const sides = vis.archetypeId === 'quad-arm' ? ['arm'] : ['right', 'left'];
    const held = sides.filter((_, i) => (snap.activeMask & (1 << i)) !== 0);
    const out: Record<string, number> = {};
    const local = new THREE.Quaternion();
    for (const { link, node, set } of vis.posed) {
      if (link.joint !== 'x' && link.joint !== 'y' && link.joint !== 'z') continue;
      const name = link.name;
      const arm = held.some(s => name.startsWith(s + '.')) && /shoulder|elbow|forearm|wrist|hand|jaw/.test(name);
      const waist = name === 'waist.pitch' ? snap.waistPitch : name === 'waist.yaw' ? snap.waistYaw : undefined;
      if (!arm && waist === undefined) continue;
      // The turn about the joint axis that takes the link's set rotation to its posed one.
      local.copy(set).invert().multiply(node.quaternion);
      const axis = AXIS[link.joint];
      out[name] = 2 * Math.atan2(local.x * axis.x + local.y * axis.y + local.z * axis.z, local.w);
    }
    return out;
  }

  levelWorkLoad(robotId: string, upInWrist: THREE.Vector3, dt: number, liftM = 0, leftM = 0) {
    const vis = this.visuals.get(robotId);
    if (!vis?.workGrip) return;
    vis.workGrip.levelLoad(upInWrist, dt, liftM, leftM);
    vis.rigidInstances.update();
  }

  /** Commit a swept fraction of a proposed joint motion. A checkpoint is valid only for its original robot. */
  restoreWorkGrip(robotId: string, prior: WorkGripSnapshot | undefined, acceptedFraction = 0, proposed?: WorkGripSnapshot): boolean {
    const vis = this.visuals.get(robotId);
    if (!vis?.workGrip || !prior || !vis.workGrip.restore(prior, acceptedFraction, proposed)) return false;
    vis.rigidInstances.update();
    return true;
  }

  /** Reapply the accepted work pose without running IK or advancing the actuator clocks. */
  applyWorkPose(robotId: string) {
    const vis = this.visuals.get(robotId);
    if (!vis?.workGrip?.active()) return;
    vis.workGrip.redraw();
    vis.rigidInstances.update();
  }

  /** Current arm dog command for dynamic collision extents and telemetry, including any swept-motion clipping. */
  readWorkArmCommand(robotId: string) {
    return this.visuals.get(robotId)?.workGrip?.armCommand();
  }

  labelAnchor(focalId: string, outPos: THREE.Vector3): boolean {
    const vis = this.visuals.get(focalId);
    if (!vis) return false;
    this._worldVec.copy(vis.container.position);
    this._worldVec.y += vis.body.height + 0.55;
    outPos.copy(this._worldVec);
    return true;
  }

  routes() {
    let plannedCount = 0;
    for (const v of this.visuals.values()) if (v.routeRibbon.visible) plannedCount++;
    return { plannedCount, hasGuides: plannedCount > 0 };
  }
}
