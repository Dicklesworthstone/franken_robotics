/**
 * Exact landing-page robot CAD builder & kinematic/dynamic Three.js driver for the
 * Commissary Kitchen demo (`web/src/figures/bodies.ts` + `three-kit.ts` + `envelope.ts`),
 * plus volumetric 3D closed-loop BADAS rollout ribbons, eye camera frustum beams,
 * contact-traction floor pads, and SE(3) Lie control visualizers.
 */

import * as THREE from 'three';
import { makers, type Body, type Link, type Mat, type Part } from '../figures/bodies';
import { ownPlace, placed, treads } from '../figures/envelope';
import { materials, merged, solid } from '../figures/three-kit';
import { indexCadGeometry } from './indexed_cad';
import { instanceRobotMeshes } from './robot_batches';
import { ARCHETYPE_CATALOG } from './frankensim_physics';
import type { WmPrediction } from './badas_edge';
import type { RobotPacket } from './lie_fleet';

const GUIDE_LAYER = 1;
const AXIS = {
  x: new THREE.Vector3(1, 0, 0),
  y: new THREE.Vector3(0, 1, 0),
  z: new THREE.Vector3(0, 0, 1),
};
const ONE = new THREE.Vector3(1, 1, 1);

function blenderPosToThree(v: [number, number, number]): [number, number, number] {
  return [v[0], v[2], -v[1]];
}

const MAX_RIBBON_PTS = 64;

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
    posArr[v0 * 3] = lx0;
    posArr[v0 * 3 + 1] = y;
    posArr[v0 * 3 + 2] = lz0;
    posArr[v1 * 3] = lx1;
    posArr[v1 * 3 + 1] = y;
    posArr[v1 * 3 + 2] = lz1;
    const u = i / (count - 1);
    uvArr[v0 * 2] = u;
    uvArr[v0 * 2 + 1] = 0;
    uvArr[v1 * 2] = u;
    uvArr[v1 * 2 + 1] = 1;
  }
  // Collapse unused trailing vertices safely onto the final endpoint to prevent stray triangles.
  for (let i = count; i < maxPts; i++) {
    const v0 = i * 2;
    const v1 = v0 + 1;
    posArr[v0 * 3] = lastLx;
    posArr[v0 * 3 + 1] = y;
    posArr[v0 * 3 + 2] = lastLz;
    posArr[v1 * 3] = lastLx;
    posArr[v1 * 3 + 1] = y;
    posArr[v1 * 3 + 2] = lastLz;
  }
  posAttr.needsUpdate = true;
  uvAttr.needsUpdate = true;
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
  disposables: THREE.BufferGeometry[];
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
  rigidInstances: ReturnType<typeof instanceRobotMeshes>;
  wmArcRibbons: Array<{ mesh: THREE.Mesh; mat: THREE.MeshBasicMaterial }>;
}

const SKID_POOL_CAP = 96;
const IMPACT_POOL_CAP = 24;

interface SkidMark {
  x: number;
  z: number;
  yaw: number;
  life: number;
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
  private readonly sharedMatCache = new Map<string, Record<Mat, THREE.MeshStandardMaterial>>();

  private readonly skidMesh: THREE.InstancedMesh;
  private readonly impactMesh: THREE.InstancedMesh;
  private readonly skids: SkidMark[] = [];
  private readonly impacts: ImpactPulse[] = [];
  private skidCursor = 0;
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

  constructor() {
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
      this.skids.push({ x: 0, z: -10, yaw: 0, life: 0 });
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

  private materialsForAccent(accentHex: string): Record<Mat, THREE.MeshStandardMaterial> {
    let mats = this.sharedMatCache.get(accentHex);
    if (!mats) {
      mats = materials(accentHex);
      // Match bright landing-page ceramic shell + polished steel + bright LED trim backed by scene IBL
      mats.shell.color.set('#eef4f0').lerp(new THREE.Color(accentHex), 0.24);
      mats.shell.roughness = 0.34;
      mats.steel.color.set('#b7c4be');
      mats.steel.roughness = 0.24;
      mats.steel.metalness = 0.9;
      mats.dark.color.set('#283530');
      mats.glow.emissiveIntensity = 1.65;
      this.sharedMatCache.set(accentHex, mats);
    }
    return mats;
  }

  private markSelectable(root: THREE.Object3D, robotId: string) {
    root.traverse((obj) => {
      obj.userData.robotId = robotId;
    });
  }

  private buildVisual(id: string, archetypeId: string, accentHex: string): BuiltRobotVisual {
    const body = makers[archetypeId]?.(false) ?? makers.ackermann!(false);
    const mats = this.materialsForAccent(accentHex);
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

      if (link.belt) {
        const tread = treads(link);
        belt = { tread, meshes: [], locals: [] };
        for (const part of link.parts) {
          const mesh = new THREE.InstancedMesh(solid(part.s, part.d), mats[part.m], tread.count);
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
            const mesh = new THREE.Mesh(solid(part.s, part.d), mats[part.m]);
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
          const mesh = new THREE.Mesh(geo, mats[m]);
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

    // Physical optical eye mount cleanly outside glass lens so zero self-clip occurs
    const spec = ARCHETYPE_CATALOG[archetypeId] ?? ARCHETYPE_CATALOG.ackermann!;
    const eyeHost = posed.find((p) => p.link.name === spec.eyeMount.linkName)?.node ?? modelRoot;
    const eyeAnchor = new THREE.Group();
    eyeAnchor.name = 'eye_mount';
    eyeAnchor.position.set(spec.eyeMount.localPos[0] + 0.035, spec.eyeMount.localPos[1], spec.eyeMount.localPos[2]);
    eyeAnchor.rotation.z = spec.eyeMount.pitchRad;
    const eyeCamera = new THREE.Group();
    eyeCamera.name = 'eye_optical_frame';
    eyeCamera.rotation.y = -Math.PI / 2;
    eyeAnchor.add(eyeCamera);
    eyeHost.add(eyeAnchor);

    // Volumetric 3D Camera Eye Frustum extending forward into kitchen
    const frustumMat = new THREE.MeshBasicMaterial({ color: 0x5df2be, transparent: true, opacity: 0.72 });
    const frustumMesh = makeVolumetricFrustumMesh(frustumMat);
    disposables.push(frustumMesh.geometry);
    eyeCamera.add(frustumMesh);

    const colorNum = Number.parseInt(accentHex.replace('#', ''), 16) || 0x47d4a8;
    const selectionMat = new THREE.MeshBasicMaterial({
      color: colorNum,
      transparent: true,
      opacity: 0.9,
      side: THREE.DoubleSide,
      polygonOffset: true,
      polygonOffsetFactor: -1,
      polygonOffsetUnits: -2,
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
      polygonOffset: true,
      polygonOffsetFactor: -1,
      polygonOffsetUnits: -2,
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
    twistArrow.layers.set(GUIDE_LAYER);
    container.add(twistArrow);

    const desiredTriad = new THREE.AxesHelper(0.38);
    desiredTriad.layers.set(GUIDE_LAYER);
    this.group.add(desiredTriad);

    const goalBeacon = new THREE.Mesh(
      this.sharedBeaconGeo,
      new THREE.MeshBasicMaterial({ color: colorNum, transparent: true, opacity: 0.9 }),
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
        polygonOffset: true,
        polygonOffsetFactor: -2,
        polygonOffsetUnits: -3,
      }),
    );
    routeRibbon.layers.set(GUIDE_LAYER);
    routeRibbon.frustumCulled = false;
    this.group.add(goalBeacon, routeRibbon);

    // 5 Volumetric floor ribbons for BADAS counterfactual rollout trajectories
    const wmArcRibbons: BuiltRobotVisual['wmArcRibbons'] = [];
    for (let i = 0; i < 5; i++) {
      const mat = new THREE.MeshBasicMaterial({
        color: 0x5df2be,
        transparent: true,
        opacity: 0.85,
        side: THREE.DoubleSide,
        polygonOffset: true,
        polygonOffsetFactor: -2,
        polygonOffsetUnits: -3,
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
      disposables,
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
      rigidInstances,
      wmArcRibbons,
    };
  }

  private disposeVisual(v: BuiltRobotVisual) {
    v.rigidInstances.dispose();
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
    for (const arc of v.wmArcRibbons) {
      arc.mesh.geometry.dispose();
      arc.mat.dispose();
    }
  }

  sync(robots: RobotPacket[], focalId: string, wm: WmPrediction | null, showGuides: boolean, suppressFocalFrustum = false) {
    const activeIds = new Set(robots.map((r) => r.id));
    for (const [id, vis] of this.visuals.entries()) {
      if (!activeIds.has(id)) {
        this.disposeVisual(vis);
        this.visuals.delete(id);
      }
    }

    for (const r of robots) {
      const arch = r.archetype_id ?? r.kind ?? 'ackermann';
      let vis = this.visuals.get(r.id);
      if (!vis || vis.archetypeId !== arch) {
        if (vis) this.disposeVisual(vis);
        vis = this.buildVisual(r.id, arch, r.color ?? '#47d4a8');
        this.visuals.set(r.id, vis);
      }

      const isFocal = r.id === focalId;
      const p = r.pose_blender_m;
      vis.container.position.set(p.x, p.z, -p.y);
      vis.container.rotation.set(0, p.yaw, 0);

      const t = r.joints.mech_clock_s ?? 0;
      const baseOff = vis.body.base?.(t) ?? {};
      const steer = r.joints.steer_rad ?? 0;
      const wheelRot = r.joints.wheel_spin_rad ?? 0;
      const leftRot = r.joints.left_wheel_rad ?? wheelRot;
      const rightRot = r.joints.right_wheel_rad ?? wheelRot;

      for (const linkPose of vis.posed) {
        const { link, node, set, belt, moving } = linkPose;
        for (const { part, mesh, own } of moving) {
          const len = placed(part, own, t, mesh.matrix);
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

        if (link.parent < 0) {
          node.position.set(baseOff.x ?? 0, vis.body.height + (baseOff.y ?? 0), baseOff.z ?? 0);
          const roll = (baseOff.roll ?? 0) + p.roll;
          const pitch = (arch === 'balancer-2w' ? 0 : (baseOff.pitch ?? 0)) + p.pitch;
          node.rotation.set(roll, baseOff.yaw ?? 0, pitch);
          continue;
        }

        node.position.set(...link.at);
        node.quaternion.copy(set);

        let angle = link.turn ? link.turn(t) : 0;
        if (arch === 'ackermann') {
          if (link.name === 'front.left.knuckle' || link.name === 'front.right.knuckle' || link.name === 'tie.rod') {
            angle = link.name === 'tie.rod' ? steer * 0.25 : steer;
          } else if (link.name.includes('wheel')) {
            angle = -wheelRot;
          }
        } else if (arch === 'diff-drive' || arch === 'mobile-manipulator' || arch === 'balancer-2w') {
          if (link.name.includes('left.wheel')) angle = -leftRot - (arch === 'balancer-2w' ? p.pitch : 0);
          else if (link.name.includes('right.wheel')) angle = -rightRot - (arch === 'balancer-2w' ? p.pitch : 0);
        } else if (arch === 'swerve-4' && link.name.endsWith('.steer')) {
          angle = Math.atan2(r.velocity.linear_mps[1], Math.max(0.15, Math.abs(r.velocity.linear_mps[0])));
        } else if (arch === 'tracked-flipper' && (link.name === 'left.sprocket' || link.name === 'right.sprocket')) {
          angle = link.name.startsWith('left') ? -leftRot : -rightRot;
        }

        if (link.joint !== 'fixed' && (link.turn || Math.abs(angle) > 1e-6)) {
          this._swing.setFromAxisAngle(AXIS[link.joint as 'x' | 'y' | 'z'], angle);
          node.quaternion.multiply(this._swing);
        }

        // Dynamic gaze pan on head/mast joints and live arm joints on mobile manipulators
        if (link.name === 'head' || link.name === 'neck' || link.name === 'mast') {
          this._swing.setFromAxisAngle(AXIS.y, (r.joints.mast_yaw_rad ?? 0) * 0.45);
          node.quaternion.multiply(this._swing);
        } else if (arch === 'mobile-manipulator' && r.joints.arm_joints_rad?.length >= 4) {
          if (link.name.includes('shoulder')) {
            this._swing.setFromAxisAngle(AXIS.z, (r.joints.arm_joints_rad[1]! + 0.5) * 0.45);
            node.quaternion.multiply(this._swing);
          } else if (link.name.includes('elbow')) {
            this._swing.setFromAxisAngle(AXIS.z, (r.joints.arm_joints_rad[2]! - 0.9) * 0.45);
            node.quaternion.multiply(this._swing);
          }
        }
      }

      vis.rigidInstances.update();

      // Smooth optical head/eye scan into turn & BADAS avoidance direction
      vis.eyeAnchor.rotation.y = (r.joints.mast_yaw_rad ?? 0) * 0.42;

      // Record tire/foot slip skid streaks & PGS collision impact sparks
      const slipRatio = r.mechanics?.contact?.slip_ratio ?? 0;
      const bumperForce = r.mechanics?.contact?.bumper_force_n ?? 0;
      const latSlip = Math.abs(r.velocity.linear_mps[1] ?? 0);
      const speedNow = r.velocity.speed_mps ?? 0;
      if ((slipRatio > 0.03 || (r.mechanics?.contact?.mu_floor < 0.3 && latSlip > 0.14)) && speedNow > 0.08) {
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
            slot.life = 1.0;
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
      const risk = r.wm_fusion?.collision_risk ?? 0;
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

      // Volumetric 3D ribbons for the 5 BADAS counterfactual trajectories
      const arcs = isFocal && showGuides ? wm?.candidate_trajectories ?? [] : [];
      for (let i = 0; i < vis.wmArcRibbons.length; i++) {
        const entry = vis.wmArcRibbons[i]!;
        const arc = arcs[i];
        if (!arc || arc.points.length === 0) {
          entry.mesh.visible = false;
          continue;
        }
        entry.mesh.visible = true;
        entry.mat.color.setHex(arc.chosen ? 0x67f5c4 : arc.risk > 0.48 ? 0xff5a4f : 0xf2c37f);
        entry.mat.opacity = arc.chosen ? 0.94 : 0.44;
        const arcPts: Array<[number, number]> = [[0, 0], ...arc.points.map(([fx, ly]) => [fx, -ly] as [number, number])];
        updateRibbonGeometry(entry.mesh.geometry, arcPts, arc.chosen ? 0.056 : 0.048, arc.chosen ? 0.026 : 0.012);
      }
    }

    // Update instanced wet skid streaks and PGS contact shock rings
    for (let i = 0; i < SKID_POOL_CAP; i++) {
      const s = this.skids[i]!;
      if (s.life > 0.02) {
        s.life = Math.max(0, s.life - 0.0045);
        this._fxPos.set(s.x, 0.017, s.z);
        this._fxQuat.setFromAxisAngle(AXIS.y, s.yaw);
        this._fxScale.set(1, 1, s.life);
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
