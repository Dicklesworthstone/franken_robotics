import * as THREE from 'three';
import {blenderPosition, blenderRotation, GUIDE_LAYER} from './kitchen_scene.mjs';

export const ROBOTS = {
  'ackermann-tug-01': {label: 'Catering Tug', drive: 'Ackermann', short: 'TUG', color: 0xf2a33f},
  'omni-courier-01': {label: 'Omni Courier', drive: 'Mecanum', short: 'OMNI', color: 0x42d4ca},
  'quadruped-spot-01': {label: 'Quadruped Scout', drive: 'Trot gait', short: 'SCOUT', color: 0xfa785c},
  'mobile-manip-01': {label: 'Mobile Manipulator', drive: '6-axis arm', short: 'MANIP', color: 0x96a9ff},
};

const unitBox = new THREE.BoxGeometry(1, 1, 1);
const unitCylinder = new THREE.CylinderGeometry(1, 1, 1, 16);
const unitCone = new THREE.ConeGeometry(1, 1, 12);
const unitRoller = new THREE.CapsuleGeometry(1, 1.45, 3, 8);
const X = new THREE.Vector3(1, 0, 0);
const Y = new THREE.Vector3(0, 1, 0);
const Z = new THREE.Vector3(0, 0, 1);
const paint = (color, metalness = 0.12, roughness = 0.57) =>
  new THREE.MeshStandardMaterial({color, metalness, roughness});
const signal = color => new THREE.MeshBasicMaterial({color});
const rubber = paint(0x141b22, 0, 0.89);
const chassis = paint(0x35444b, 0.35);
const alloy = paint(0xa7b6c0, 0.48, 0.36);
const lens = paint(0x123241, 0.3, 0.22);
const cyan = signal(0xc4fbff);
const red = signal(0xff6b4f);

function part(parent, geometry, material, size, position, casts = false) {
  const mesh = new THREE.Mesh(geometry, material);
  mesh.scale.fromArray(size);
  mesh.position.fromArray(position);
  mesh.castShadow = casts;
  mesh.receiveShadow = casts;
  parent.add(mesh);
  return mesh;
}

const box = (parent, mat, size, pos, casts = false) => part(parent, unitBox, mat, size, pos, casts);

function cylinder(parent, mat, [radius, length], pos, axis = Y, casts = false) {
  const mesh = part(parent, unitCylinder, mat, [radius, length, radius], pos, casts);
  mesh.quaternion.setFromUnitVectors(Y, axis);
  return mesh;
}

function pivot(parent, name, x, y, z) {
  const joint = new THREE.Group();
  joint.name = name;
  joint.position.set(x, y, z);
  parent.add(joint);
  return joint;
}

function lamps(root, front, rear, y, track) {
  for (const side of [-1, 1]) {
    box(root, cyan, [0.02, 0.04, 0.14], [front, y, side * track]);
    box(root, red, [0.02, 0.04, 0.105], [rear, y, side * track]);
  }
}

function forwardCamera(parent, name, x, y, z, downward = 0.06) {
  const mount = pivot(parent, name, x, y, z);
  mount.rotation.z = -downward;
  const axis = pivot(mount, 'camera optical frame', 0, 0, 0);
  // Cameras look down local -Z. The rig and the bridge use local +X forward.
  axis.rotation.y = -Math.PI / 2;
  return axis;
}

function roadWheel(parent, name, x, z, radius, width, accent) {
  const steer = pivot(parent, `${name} steering`, x, radius, z);
  const axle = pivot(steer, `${name} axle`, 0, 0, 0);
  cylinder(axle, rubber, [radius, width], [0, 0, 0], Z, true);
  const side = Math.sign(z);
  cylinder(axle, alloy, [radius * 0.64, 0.025], [0, 0, side * width / 2], Z);
  box(axle, accent, [0.072, radius * 0.85, 0.013], [0, radius * 0.24, side * (width / 2 + 0.016)]);
  for (let i = 0; i < 8; i++) {
    const tread = pivot(axle, 'tire lug', 0, 0, 0);
    tread.rotation.z = i * Math.PI / 4;
    box(tread, chassis, [0.035, 0.012, width * 0.8], [0, radius, 0]);
  }
  return {steer, axle, side};
}

function tug(root, accent) {
  const wheelbase = 0.8;
  const halfTrack = 0.355;
  const wheels = [-1, 1].flatMap(side => [
    roadWheel(root, 'front', wheelbase / 2, side * halfTrack, 0.159, 0.14, accent),
    roadWheel(root, 'rear', -wheelbase / 2, side * halfTrack, 0.159, 0.14, accent),
  ]);
  box(root, chassis, [1.13, 0.16, 0.64], [0, 0.27, 0], true);
  box(root, accent, [0.74, 0.285, 0.65], [0.19, 0.43, 0], true);
  box(root, chassis, [0.44, 0.08, 0.57], [0.25, 0.611, 0]);
  box(root, rubber, [0.12, 0.12, 0.81], [0.61, 0.225, 0]);
  box(root, alloy, [0.53, 0.073, 0.66], [-0.403, 0.39, 0], true);
  for (const side of [-1, 1]) {
    box(root, alloy, [0.48, 0.08, 0.056], [-0.41, 0.471, side * 0.285]);
    for (let i = 0; i < 4; i++) {
      box(root, chassis, [0.023, 0.094, 0.012], [0.13 + i * 0.066, 0.43, side * 0.327]);
    }
  }
  cylinder(root, chassis, [0.062, 0.16], [-0.644, 0.29, 0]);
  cylinder(root, signal(0xffc85e), [0.044, 0.088], [-0.17, 0.631, 0]);
  cylinder(root, lens, [0.051, 0.047], [0.568, 0.496, 0], X);
  lamps(root, 0.569, -0.673, 0.29, 0.28);
  return {
    camera: forwardCamera(root, 'tug bumper camera', 0.607, 0.496, 0),
    articulate(joints) {
      const angle = joints.steer_rad ?? 0;
      for (const [index, {steer, axle, side}] of wheels.entries()) {
        if (index % 2 === 0) {
          steer.rotation.y = Math.atan2(wheelbase * Math.sin(angle),
            wheelbase * Math.cos(angle) + side * halfTrack * Math.sin(angle));
        }
        axle.rotation.z = -(joints.wheel_spin_rad ?? 0);
      }
    },
  };
}

function mecanumWheel(root, x, z, radius) {
  const wheel = pivot(root, 'mecanum axle', x, radius, z);
  const side = Math.sign(z);
  const hand = side * Math.sign(x);
  cylinder(wheel, chassis, [radius * 0.74, 0.185], [0, 0, 0], Z, true);
  cylinder(wheel, alloy, [radius * 0.43, 0.02], [0, 0, side * 0.11], Z);
  const rollers = [];
  for (let i = 0; i < 6; i++) {
    const angle = i * Math.PI / 3;
    const roller = pivot(wheel, '45° roller axle', 0, 0, 0);
    roller.position.set(Math.cos(angle) * radius * 0.77, Math.sin(angle) * radius * 0.77, 0);
    const direction = new THREE.Vector3(-Math.sin(angle), Math.cos(angle), hand).normalize();
    roller.quaternion.setFromUnitVectors(Y, direction);
    const tread = part(roller, unitRoller, rubber, [0.037, 0.065, 0.037], [0, 0, 0]);
    box(tread, alloy, [0.13, 0.53, 0.21], [0.92, 0, 0]);
    rollers.push(tread);
  }
  return {wheel, rollers, hand};
}

function courier(root, accent) {
  const wheels = [-1, 1].flatMap(side => [-0.29, 0.29].map(x => mecanumWheel(root, x, side * 0.304, 0.146)));
  box(root, chassis, [0.83, 0.13, 0.545], [0, 0.184, 0], true);
  box(root, accent, [0.811, 0.10, 0.61], [0, 0.273, 0], true);
  box(root, alloy, [0.72, 0.05, 0.54], [-0.028, 0.35, 0]);
  box(root, rubber, [0.55, 0.032, 0.44], [-0.048, 0.39, 0]);
  for (const side of [-1, 1]) {
    box(root, chassis, [0.59, 0.055, 0.048], [-0.041, 0.404, side * 0.231]);
    box(root, cyan, [0.33, 0.018, 0.011], [0.06, 0.278, side * 0.308]);
  }
  cylinder(root, alloy, [0.044, 0.35], [0.265, 0.526, 0]);
  const yaw = pivot(root, 'mast pan', 0.265, 0.71, 0);
  cylinder(yaw, chassis, [0.087, 0.046], [0, 0, 0]);
  const pitch = pivot(yaw, 'mast tilt', 0, 0.061, 0);
  box(pitch, chassis, [0.16, 0.113, 0.22], [0.03, 0, 0], true);
  cylinder(pitch, lens, [0.039, 0.028], [0.122, 0, 0], X);
  box(pitch, cyan, [0.006, 0.024, 0.041], [0.112, 0, 0.068]);
  lamps(root, 0.416, -0.42, 0.266, 0.19);
  return {
    camera: forwardCamera(pitch, 'mast camera', 0.148, 0, 0),
    articulate(joints) {
      const spin = joints.wheel_spin_rad ?? 0;
      wheels.forEach(({wheel, rollers, hand}, index) => {
        wheel.rotation.z = -(joints.wheel_spins_rad?.[index] ?? spin);
        for (const roller of rollers) roller.rotation.y = spin * hand;
      });
      yaw.rotation.y = joints.mast_yaw_rad ?? 0;
      pitch.rotation.z = -(joints.mast_pitch_rad ?? 0);
    },
  };
}

function scout(root, accent) {
  const upperLength = 0.268;
  const lowerLength = 0.273;
  const shoulderHeight = 0.48;
  box(root, chassis, [0.83, 0.17, 0.32], [0, 0.515, 0], true);
  box(root, accent, [0.77, 0.105, 0.377], [0, 0.606, 0], true);
  box(root, alloy, [0.54, 0.029, 0.27], [0, 0.672, 0]);
  box(root, chassis, [0.178, 0.16, 0.243], [0.46, 0.535, 0], true);
  for (const z of [-0.067, 0.067]) cylinder(root, lens, [0.045, 0.021], [0.558, 0.555, z], X);
  lamps(root, 0.548, -0.422, 0.597, 0.132);
  const legs = [];
  for (const end of [-1, 1]) {
    for (const side of [-1, 1]) {
      const hip = pivot(root, 'hip abduction', end * 0.306, shoulderHeight, side * 0.146);
      cylinder(hip, chassis, [0.078, 0.126], [0, 0, side * 0.036], X, true);
      box(hip, accent, [0.107, 0.10, 0.14], [0, 0, side * 0.089], true);
      const upper = pivot(hip, 'femur pitch', 0, 0, side * 0.143);
      cylinder(upper, alloy, [0.063, 0.081], [0, 0, 0], Z, true);
      box(upper, accent, [0.074, upperLength, 0.075], [0, -upperLength / 2, 0], true);
      const lower = pivot(upper, 'tibia pitch', 0, -upperLength, 0);
      cylinder(lower, chassis, [0.049, 0.092], [0, 0, 0], Z, true);
      box(lower, alloy, [0.047, lowerLength, 0.047], [0, -lowerLength / 2, 0], true);
      box(lower, rubber, [0.103, 0.049, 0.075], [0, -lowerLength, 0], true);
      legs.push({hip, upper, lower, end, side});
    }
  }
  return {
    camera: forwardCamera(root, 'scout stereo camera midpoint', 0.582, 0.555, 0),
    articulate(joints, speed) {
      const stride = THREE.MathUtils.clamp(Math.abs(speed) * 1.35, 0, 1);
      for (const {hip, upper, lower, end, side} of legs) {
        // Diagonally opposite feet share a phase. The foot follows a swing arc
        // above a flat stance, then the two sagittal joints solve its position.
        const phase = (joints.gait_phase ?? 0) + (end === side ? 0 : Math.PI);
        const x = Math.cos(phase) * 0.133 * stride;
        const down = shoulderHeight - 0.026 - Math.max(0, Math.sin(phase)) * 0.107 * stride;
        const cosine = THREE.MathUtils.clamp((x * x + down * down - upperLength ** 2 - lowerLength ** 2) /
          (2 * upperLength * lowerLength), -1, 1);
        const knee = end * Math.acos(cosine);
        hip.rotation.x = side * (0.055 + 0.025 * Math.sin(phase) * stride);
        upper.rotation.z = Math.atan2(x, down) - Math.atan2(lowerLength * Math.sin(knee), upperLength + lowerLength * cosine);
        lower.rotation.z = knee;
      }
    },
  };
}

function manipulator(root, accent) {
  const wheels = [-1, 1].flatMap(side =>
    [-0.281, 0.281].map(x => roadWheel(root, 'drive', x, side * 0.311, 0.141, 0.126, accent)));
  box(root, chassis, [0.9, 0.155, 0.615], [0, 0.235, 0], true);
  box(root, accent, [0.83, 0.085, 0.64], [0.006, 0.337, 0], true);
  box(root, rubber, [0.25, 0.088, 0.40], [0.277, 0.42, 0], true);
  cylinder(root, lens, [0.05, 0.036], [0.42, 0.438, 0], X);
  lamps(root, 0.445, -0.454, 0.282, 0.22);
  cylinder(root, alloy, [0.168, 0.10], [-0.153, 0.421, 0], Y, true);
  const base = pivot(root, 'J1 base yaw', -0.153, 0.475, 0);
  cylinder(base, chassis, [0.148, 0.14], [0, 0.052, 0], Y, true);
  const shoulder = pivot(base, 'J2 shoulder pitch', 0, 0.172, 0);
  const elbow = pivot(shoulder, 'J3 elbow pitch', 0.34, 0, 0);
  const roll = pivot(elbow, 'J4 forearm roll', 0.28, 0, 0);
  const pitch = pivot(roll, 'J5 wrist pitch', 0.092, 0, 0);
  const tool = pivot(pitch, 'J6 tool roll', 0.087, 0, 0);
  for (const [joint, length, radius, axis] of [
    [shoulder, 0.34, 0.095, Z], [elbow, 0.28, 0.078, Z],
    [roll, 0.092, 0.06, X], [pitch, 0.087, 0.055, Z],
  ]) {
    cylinder(joint, chassis, [radius, radius * 1.55], [0, 0, 0], axis, true);
    cylinder(joint, alloy, [radius * 0.61, radius * 1.67], [0, 0, 0], axis);
    box(joint, accent, [length, radius * 1.08, radius * 1.34], [length / 2, 0, 0], true);
    box(joint, chassis, [length * 0.68, 0.015, radius * 0.8], [length * 0.52, radius * 0.57, 0]);
  }
  cylinder(tool, alloy, [0.052, 0.071], [0.013, 0, 0], X, true);
  box(tool, chassis, [0.09, 0.067, 0.157], [0.071, 0, 0], true);
  const claws = [-1, 1].map(side => {
    const claw = pivot(tool, 'parallel gripper finger', 0.093, 0, side * 0.035);
    box(claw, alloy, [0.122, 0.039, 0.027], [0.045, 0, 0], true);
    box(claw, rubber, [0.043, 0.041, 0.022], [0.091, 0, -side * 0.014]);
    return {claw, side};
  });
  return {
    camera: forwardCamera(root, 'manipulator navigation camera', 0.461, 0.438, 0),
    articulate(joints) {
      const arm = joints.arm_joints_rad ?? [];
      base.rotation.y = arm[0] ?? 0;
      shoulder.rotation.z = arm[1] ?? 0.9;
      elbow.rotation.z = arm[2] ?? -1.48;
      roll.rotation.x = arm[3] ?? 0;
      pitch.rotation.z = arm[4] ?? 0.56;
      tool.rotation.x = arm[5] ?? 0;
      const opening = THREE.MathUtils.clamp(joints.gripper_open ?? 0, 0, 1);
      for (const {claw, side} of claws) claw.position.z = side * (0.022 + 0.061 * opening);
      for (const {axle} of wheels) axle.rotation.z = -(joints.wheel_spin_rad ?? 0);
    },
  };
}

const buildRig = [tug, courier, scout, manipulator];

function makeTarget(color) {
  const target = new THREE.Group();
  for (const [axis, axisColor] of [[X, 0xff645b], [Y, 0x83ea91], [Z, 0x6ba9ff]]) {
    const material = signal(axisColor);
    cylinder(target, material, [0.023, 0.44], axis.clone().multiplyScalar(0.22).toArray(), axis);
    part(target, unitCone, material, [0.055, 0.16, 0.055], axis.clone().multiplyScalar(0.49).toArray())
      .quaternion.setFromUnitVectors(Y, axis);
  }
  const ring = new THREE.Mesh(new THREE.RingGeometry(0.27, 0.306, 32), signal(color));
  ring.rotation.x = -Math.PI / 2;
  target.add(ring);
  return target;
}

function plannedPoints(robot) {
  const plan = robot.planned_path_m ?? robot.planned_path ?? robot.plan?.waypoints_m;
  const points = Array.isArray(plan) ? plan.map(point => point.pos_m ?? point) : [];
  return points.filter(point => Array.isArray(point) && point.length >= 3 && point.every(Number.isFinite));
}

function paintRoute(ribbon, route, points, color, planned) {
  let count = 0;
  const start = new THREE.Vector3();
  const end = new THREE.Vector3();
  const add = (a, b, from, to) => {
    const strip = route[count] ?? box(ribbon, color, [1, 1, 1], [0, 0, 0]);
    route[count++] = strip;
    strip.layers.set(GUIDE_LAYER);
    strip.visible = true;
    start.lerpVectors(a, b, from);
    end.lerpVectors(a, b, to);
    strip.position.copy(start).lerp(end, 0.5);
    strip.rotation.y = Math.atan2(start.z - end.z, end.x - start.x);
    strip.scale.set(start.distanceTo(end), 0.012, planned ? 0.08 : 0.033);
  };
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1];
    const b = points[i];
    const length = a.distanceTo(b);
    if (length < 0.02) continue;
    if (planned) add(a, b, 0, 1);
    else for (let dash = 0; dash < length; dash += 0.45) add(a, b, dash / length, Math.min((dash + 0.22) / length, 1));
  }
  for (let i = count; i < route.length; i++) route[i].visible = false;
}

export function createFleet(scene) {
  const rigs = new Map();
  const guideGroup = new THREE.Group();
  scene.add(guideGroup);
  for (const [index, [id, info]] of Object.entries(ROBOTS).entries()) {
    const root = new THREE.Group();
    root.name = id;
    root.visible = false;
    scene.add(root);
    const rig = buildRig[index](root, paint(info.color));
    const mark = signal(info.color);
    const target = makeTarget(info.color);
    const ribbon = new THREE.Group();
    const route = [];
    const ring = new THREE.Mesh(new THREE.RingGeometry(0.72, 0.754, 40), mark);
    ring.rotation.x = -Math.PI / 2;
    guideGroup.add(target, ribbon, ring);
    target.traverse(object => object.layers.set(GUIDE_LAYER));
    ring.layers.set(GUIDE_LAYER);
    rigs.set(id, {...rig, root, target, ribbon, route, ring, mark, position: new THREE.Vector3(),
      attitude: new THREE.Quaternion(), wasVisible: false});
  }
  const endpoint = new THREE.Vector3();
  let plannedCount = 0;
  let hasGuides = false;
  function update(robots, focal, dt) {
    const incoming = new Map(robots.map(robot => [robot.id, robot]));
    const alpha = 1 - Math.exp(-16 * dt);
    plannedCount = 0;
    hasGuides = false;
    for (const [id, rig] of rigs) {
      const robot = incoming.get(id);
      const pose = robot?.pose_blender_m;
      rig.root.visible = Boolean(pose);
      rig.target.visible = false;
      rig.ribbon.visible = false;
      rig.ring.visible = false;
      if (!pose) {
        rig.wasVisible = false;
        continue;
      }
      blenderPosition([pose.x, pose.y, pose.z], rig.position);
      blenderRotation(pose, rig.attitude);
      const mix = rig.wasVisible && rig.root.position.distanceToSquared(rig.position) < 2.25 ? alpha : 1;
      rig.root.position.lerp(rig.position, mix);
      rig.root.quaternion.slerp(rig.attitude, mix);
      rig.wasVisible = true;
      rig.articulate(robot.joints ?? {}, robot.velocity?.speed_mps ?? 0);
      rig.ring.visible = id === focal;
      rig.ring.position.copy(rig.root.position).y += 0.023;

      const plan = plannedPoints(robot);
      const goal = robot.goal_pos_m ?? plan.at(-1);
      if (!goal) continue;
      rig.target.visible = true;
      rig.ribbon.visible = true;
      const goalHeight = 0.031;
      const destination = blenderPosition(goal);
      destination.y += goalHeight;
      rig.target.position.copy(destination);
      const start = rig.root.position.clone();
      start.y += goalHeight;
      const points = [start, ...plan.map(point => {
        const position = blenderPosition(point);
        position.y += goalHeight;
        return position;
      })];
      if (points.at(-1).distanceToSquared(destination) > 0.0004) points.push(destination);
      const from = points.at(-2) ?? start;
      endpoint.subVectors(destination, from);
      if (robot.goal_pose_blender_m) blenderRotation(robot.goal_pose_blender_m, rig.target.quaternion);
      else if (endpoint.lengthSq() > 0.0004) rig.target.rotation.y = Math.atan2(-endpoint.z, endpoint.x);
      paintRoute(rig.ribbon, rig.route, points, rig.mark, plan.length > 0);
      if (plan.length) plannedCount++;
      else hasGuides = true;
    }
  }
  update([], null, 0);
  return {rigs, guideGroup, update, routes: () => ({plannedCount, hasGuides})};
}
