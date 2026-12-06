/**
 * Exact landing-page robot CAD builder & kinematic/dynamic Three.js driver for the
 * Commissary Kitchen demo (`web/src/figures/bodies.ts` + `three-kit.ts` + `envelope.ts`),
 * plus 3D closed-loop BADAS rollout & SE(3) Lie control visualizers.
 */

import * as THREE from 'three';
import { makers, type Body, type Link, type Mat, type Part } from '../figures/bodies';
import { ownPlace, placed, treads } from '../figures/envelope';
import { materials, merged, solid } from '../figures/three-kit';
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
  frustumLines: THREE.LineSegments;
  frustumMat: THREE.LineBasicMaterial;
  selectionRing: THREE.Mesh;
  selectionMat: THREE.MeshBasicMaterial;
  goalBeacon: THREE.Mesh;
  goalLine: THREE.Line;
  routeLine: THREE.Line;
  desiredTriad: THREE.AxesHelper;
  twistArrow: THREE.ArrowHelper;
  wmArcLines: Array<{ line: THREE.Line; mat: THREE.LineBasicMaterial }>;
}

function makeFrustumGeometry(fovDeg = 76, near = 0.08, far = 2.8, aspect = 1): THREE.BufferGeometry {
  const halfH = Math.tan(((fovDeg * 0.5) * Math.PI) / 180);
  const halfW = halfH * aspect;
  const nH = halfH * near;
  const nW = halfW * near;
  const fH = halfH * far;
  const fW = halfW * far;

  // Optical camera frame looks along -Z in Three.js
  const pts = [
    // Near plane to far plane edges
    [-nW, -nH, -near, -fW, -fH, -far],
    [nW, -nH, -near, fW, -fH, -far],
    [nW, nH, -near, fW, fH, -far],
    [-nW, nH, -near, -fW, fH, -far],
    // Far rectangle
    [-fW, -fH, -far, fW, -fH, -far],
    [fW, -fH, -far, fW, fH, -far],
    [fW, fH, -far, -fW, fH, -far],
    [-fW, fH, -far, -fW, -fH, -far],
  ];
  const flat: number[] = [];
  for (const seg of pts) flat.push(...seg);
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.Float32BufferAttribute(flat, 3));
  return geo;
}

export class KitchenCadFleet {
  readonly group = new THREE.Group();
  readonly visuals = new Map<string, BuiltRobotVisual>();
  private readonly sharedRingGeo = new THREE.RingGeometry(0.4, 0.46, 36);
  private readonly sharedBeaconGeo = new THREE.SphereGeometry(0.08, 12, 10);
  private readonly sharedFrustumGeo = makeFrustumGeometry(76, 0.08, 2.75, 1);

  private readonly _shoe = new THREE.Matrix4();
  private readonly _cell = new THREE.Matrix4();
  private readonly _swing = new THREE.Quaternion();
  private readonly _stretch = new THREE.Vector3(1, 1, 1);
  private readonly _worldVec = new THREE.Vector3();

  private markSelectable(root: THREE.Object3D, robotId: string) {
    root.traverse((obj) => {
      obj.userData.robotId = robotId;
    });
  }

  private buildVisual(id: string, archetypeId: string, accentHex: string): BuiltRobotVisual {
    const body = makers[archetypeId]?.(false) ?? makers.ackermann!(false);
    const mats = materials(accentHex);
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
          const geo = merged(list);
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

    container.add(modelRoot);

    // Mount physical optical eye frame on the body link bearing its landing-page glass lenses
    const spec = ARCHETYPE_CATALOG[archetypeId] ?? ARCHETYPE_CATALOG.ackermann!;
    const eyeHost = posed.find((p) => p.link.name === spec.eyeMount.linkName)?.node ?? modelRoot;
    const eyeAnchor = new THREE.Group();
    eyeAnchor.name = 'eye_mount';
    eyeAnchor.position.set(...spec.eyeMount.localPos);
    eyeAnchor.rotation.z = spec.eyeMount.pitchRad;
    const eyeCamera = new THREE.Group();
    eyeCamera.name = 'eye_optical_frame';
    // Three.js camera looks down -Z; bodies.ts forward is +X -> rotateY(-PI/2)
    eyeCamera.rotation.y = -Math.PI / 2;
    eyeAnchor.add(eyeCamera);
    eyeHost.add(eyeAnchor);

    // 3D FOV Frustum coming from robot eyes
    const frustumMat = new THREE.LineBasicMaterial({ color: 0x47d4a8, transparent: true, opacity: 0.72 });
    const frustumLines = new THREE.LineSegments(this.sharedFrustumGeo, frustumMat);
    frustumLines.layers.set(GUIDE_LAYER);
    eyeCamera.add(frustumLines);

    // Floor selection halo + subtle click target
    const colorNum = Number.parseInt(accentHex.replace('#', ''), 16) || 0x47d4a8;
    const selectionMat = new THREE.MeshBasicMaterial({
      color: colorNum,
      transparent: true,
      opacity: 0.88,
      side: THREE.DoubleSide,
    });
    const selectionRing = new THREE.Mesh(this.sharedRingGeo, selectionMat);
    selectionRing.rotation.x = -Math.PI / 2;
    selectionRing.position.y = 0.014;
    selectionRing.layers.set(GUIDE_LAYER);
    container.add(selectionRing);

    // Body-frame SE(3) Lie twist velocity vector arrow
    const twistArrow = new THREE.ArrowHelper(
      new THREE.Vector3(1, 0, 0),
      new THREE.Vector3(0, 0.25, 0),
      0.55,
      0xffe08a,
      0.16,
      0.09,
    );
    twistArrow.layers.set(GUIDE_LAYER);
    container.add(twistArrow);

    // World-space desired target frame g_des triad
    const desiredTriad = new THREE.AxesHelper(0.35);
    desiredTriad.layers.set(GUIDE_LAYER);
    this.group.add(desiredTriad);

    // Goal beacon & guide line
    const goalBeacon = new THREE.Mesh(
      this.sharedBeaconGeo,
      new THREE.MeshBasicMaterial({ color: colorNum, transparent: true, opacity: 0.9 }),
    );
    goalBeacon.layers.set(GUIDE_LAYER);
    const goalLine = new THREE.Line(
      new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(), new THREE.Vector3()]),
      new THREE.LineBasicMaterial({ color: colorNum, transparent: true, opacity: 0.55 }),
    );
    goalLine.layers.set(GUIDE_LAYER);
    const routeLine = new THREE.Line(
      new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(), new THREE.Vector3()]),
      new THREE.LineBasicMaterial({ color: colorNum, transparent: true, opacity: 0.9 }),
    );
    routeLine.layers.set(GUIDE_LAYER);
    this.group.add(goalBeacon, goalLine, routeLine);

    // 5 BADAS counterfactual rollout arcs projected onto the floor in front of the focal robot
    const wmArcLines: BuiltRobotVisual['wmArcLines'] = [];
    for (let i = 0; i < 5; i++) {
      const mat = new THREE.LineBasicMaterial({ color: 0x47d4a8, transparent: true, opacity: 0.85 });
      const geo = new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(), new THREE.Vector3()]);
      const line = new THREE.Line(geo, mat);
      line.layers.set(GUIDE_LAYER);
      line.frustumCulled = false;
      container.add(line);
      wmArcLines.push({ line, mat });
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
      frustumLines,
      frustumMat,
      selectionRing,
      selectionMat,
      goalBeacon,
      goalLine,
      routeLine,
      desiredTriad,
      twistArrow,
      wmArcLines,
    };
  }

  private disposeVisual(v: BuiltRobotVisual) {
    this.group.remove(v.container, v.desiredTriad, v.goalBeacon, v.goalLine, v.routeLine);
    for (const g of v.disposables) g.dispose();
    v.goalLine.geometry.dispose();
    (v.goalLine.material as THREE.Material).dispose();
    v.routeLine.geometry.dispose();
    (v.routeLine.material as THREE.Material).dispose();
    (v.goalBeacon.material as THREE.Material).dispose();
    v.desiredTriad.dispose();
    v.twistArrow.dispose();
    v.frustumMat.dispose();
    v.selectionMat.dispose();
    for (const arc of v.wmArcLines) {
      arc.line.geometry.dispose();
      arc.mat.dispose();
    }
    for (const mat of Object.values(v.mats)) mat.dispose();
  }

  sync(robots: RobotPacket[], focalId: string, wm: WmPrediction | null, showGuides: boolean) {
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

      // Pose internal CAD joints using arc-length-locked mech_clock_s + real dynamic attitude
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
          // Combine base walking/balance attitude with realized suspension/inverted-pendulum dynamics!
          const roll = (baseOff.roll ?? 0) + p.roll;
          const pitch = (arch === 'balancer-2w' ? 0 : (baseOff.pitch ?? 0)) + p.pitch;
          node.rotation.set(roll, baseOff.yaw ?? 0, pitch);
          continue;
        }

        node.position.set(...link.at);
        node.quaternion.copy(set);

        let angle = link.turn ? link.turn(t) : 0;
        // Bind actual physics wheel rotations & Ackermann/Swerve steering directly when applicable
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
      }

      // Selection ring, frustum, Lie twist & desired pose guides
      const risk = r.wm_fusion?.collision_risk ?? 0;
      const frustumColor = risk > 0.62 ? 0xff5a4f : risk > 0.32 ? 0xffc65c : 0x5df2be;
      vis.frustumMat.color.setHex(frustumColor);
      vis.frustumMat.opacity = isFocal ? 0.82 : 0.2;
      vis.frustumLines.visible = showGuides;

      vis.selectionRing.visible = showGuides;
      vis.selectionMat.opacity = isFocal ? 0.95 : 0.35;
      vis.selectionRing.scale.setScalar(isFocal ? 1.12 : 0.85);

      const vx = r.velocity.linear_mps[0];
      const vy = r.velocity.linear_mps[1];
      const speed = Math.hypot(vx, vy);
      vis.twistArrow.visible = showGuides && isFocal && speed > 0.03;
      if (vis.twistArrow.visible) {
        // Body frame in container: +X forward, -Z left (+vy in Blender -> -Z in Three)
        const dir = new THREE.Vector3(vx, 0, -vy).normalize();
        vis.twistArrow.setDirection(dir);
        vis.twistArrow.setLength(0.28 + speed * 0.75, 0.14, 0.08);
      }

      // World desired pose triad
      const des = r.desired_pose_blender_m ?? r.goal_pose_blender_m;
      vis.desiredTriad.visible = showGuides && isFocal;
      vis.desiredTriad.position.set(des.x, 0.04, -des.y);
      vis.desiredTriad.rotation.set(0, des.yaw, 0);

      // Goal beacon & line
      const gp = blenderPosToThree(r.goal_pos_m);
      vis.goalBeacon.position.set(gp[0], 0.12, gp[2]);
      vis.goalBeacon.visible = showGuides;
      vis.goalLine.visible = showGuides && isFocal;
      if (vis.goalLine.visible) {
        vis.goalLine.geometry.setFromPoints([
          new THREE.Vector3(p.x, 0.05, -p.y),
          new THREE.Vector3(gp[0], 0.05, gp[2]),
        ]);
      }

      const routePts = (r.planned_path_m ?? []).map((pt) => {
        const tp = blenderPosToThree(pt);
        return new THREE.Vector3(tp[0], 0.035, tp[2]);
      });
      vis.routeLine.visible = showGuides && routePts.length >= 1;
      if (vis.routeLine.visible) {
        vis.routeLine.geometry.setFromPoints([new THREE.Vector3(p.x, 0.035, -p.y), ...routePts]);
      }

      // Counterfactual BADAS rollout trajectories in robot frame (focal robot only)
      const arcs = isFocal && showGuides ? wm?.candidate_trajectories ?? [] : [];
      for (let i = 0; i < vis.wmArcLines.length; i++) {
        const entry = vis.wmArcLines[i]!;
        const arc = arcs[i];
        if (!arc || arc.points.length === 0) {
          entry.line.visible = false;
          continue;
        }
        entry.line.visible = true;
        entry.mat.color.setHex(arc.chosen ? 0x67f5c4 : arc.risk > 0.5 ? 0xff5a4f : 0xf2b950);
        entry.mat.opacity = arc.chosen ? 0.96 : 0.42;
        const pts = [new THREE.Vector3(0, 0.032, 0), ...arc.points.map(([fx, ly]) => new THREE.Vector3(fx, 0.032, -ly))];
        entry.line.geometry.setFromPoints(pts);
      }
    }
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
    for (const v of this.visuals.values()) if (v.routeLine.visible) plannedCount++;
    return { plannedCount, hasGuides: plannedCount > 0 };
  }
}
