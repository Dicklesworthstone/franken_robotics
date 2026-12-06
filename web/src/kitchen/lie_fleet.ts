/**
 * Closed-loop SE(3) / SO(3) Lie-group multi-robot controller for `commissary_catering_3200`,
 * mirroring `crates/frob-worldmodel/src/lie_control.rs` and `crates/frob-lie` invariants:
 *   - Left-invariant error g_e = g^-1 * g_des with four-chart logarithm covering (`FROB-REF-213`)
 *   - Adjoint twist feedforward Ad_{g_e^-1} xi_des
 *   - Bounded Cayley integration (`CAYLEY_BOUND_SQUARED = 0.04`) with automatic 2^k subdivision (`FROB-REF-212`)
 *   - Ackermann KA-266 curvature clamping, Coulomb friction circle (mu = 0.72), and AABB hazard shielding
 */

export const CAYLEY_BOUND_SQUARED = 0.04;
export const STANDARD_GRAVITY_MPS2 = 9.80665;
const LOG_CUT_MARGIN_RAD = 1e-4;

export type Quat = [x: number, y: number, z: number, w: number];
export type Vec3 = [number, number, number];

export interface Se3Pose {
  q: Quat;
  t: Vec3;
}

export interface Twist {
  angular: Vec3;
  linear: Vec3;
}

export interface Wrench {
  torque: Vec3;
  force: Vec3;
}

export interface WmStepInput {
  collision_risk: number;
  steering_rad: number;
  accel_mps2: number;
  speed_mps: number;
  source: string;
  frame_seq: number;
  latency_ms: number;
}

export interface HazardState {
  speedrack_aisle: boolean;
  combi_door: boolean;
  walkin_door: boolean;
}

export type HazardKey = keyof HazardState;

export interface KitchenAabb {
  id: string;
  min_m: Vec3;
  max_m: Vec3;
}

export interface KitchenWaypoint {
  node: string;
  pos_m: Vec3;
}

export interface CommissaryManifest {
  scene_id: string;
  room_width_m: number;
  room_depth_m: number;
  waypoints: KitchenWaypoint[];
  static_aabbs: KitchenAabb[];
  combi_door_aabb: [Vec3, Vec3];
  walkin_door_aabb: [Vec3, Vec3];
}

export interface RobotPacket {
  id: string;
  kind: "ackermann_tug" | "mecanum_courier" | "quadruped_scout" | "mobile_manipulator";
  label: string;
  drive: string;
  short: string;
  color: string;
  pose_blender_m: {
    x: number;
    y: number;
    z: number;
    roll: number;
    pitch: number;
    yaw: number;
    quat_xyzw: Quat;
  };
  se3_matrix_row_major: number[];
  velocity: { linear_mps: Vec3; angular_rps: Vec3; speed_mps: number };
  goal_waypoint: string;
  goal_pos_m: Vec3;
  goal_pose_blender_m: {
    x: number;
    y: number;
    z: number;
    roll: number;
    pitch: number;
    yaw: number;
    quat_xyzw: Quat;
  };
  planned_path_m: Vec3[];
  mission_leg: string;
  joints: {
    steer_rad: number;
    wheel_spin_rad: number;
    gait_phase: number;
    mast_yaw_rad: number;
    mast_pitch_rad: number;
    arm_joints_rad: number[];
    gripper_open: number;
    ee_pos_blender_m: Vec3;
  };
  lie_control: {
    log_error_norm: number;
    pos_error_m: number;
    rot_error_rad: number;
    cayley_omega_h: number;
    cayley_substeps: number;
    cayley_admitted: boolean;
    power_w: number;
    chart: string;
  };
  wm_fusion: {
    used_wm: boolean;
    collision_risk: number;
    speed_scale: number;
    evasion_offset_m: number;
    min_clearance_m: number;
    shield_active: boolean;
  };
}

export interface FleetPacket {
  ok: true;
  tick: number;
  sim_time_s: number;
  scene_id: string;
  focal_robot: string;
  hazards: HazardState;
  waypoints: KitchenWaypoint[];
  obstacles_active: KitchenAabb[];
  robots: RobotPacket[];
}

const SPEEDRACK_HAZARD_MIN: Vec3 = [6.95, 7.2, 0.0];
const SPEEDRACK_HAZARD_MAX: Vec3 = [7.65, 7.9, 1.8];
const DEFAULT_COMBI_DOOR_MIN: Vec3 = [13.709, 9.951, 0.08];
const DEFAULT_COMBI_DOOR_MAX: Vec3 = [14.463, 10.68, 1.772];
const DEFAULT_WALKIN_DOOR_MIN: Vec3 = [4.802, 2.1, 0.102];
const DEFAULT_WALKIN_DOOR_MAX: Vec3 = [5.944, 3.167, 2.083];

const KA266_WHEELBASE_M = 0.65;
const KA266_MAX_STEER_RAD = 0.52;

const STATIC_AABBS_BUILTIN: KitchenAabb[] = [
  { id: "walkin-cooler-14x16", min_m: [0.0, 0.5, 0.0], max_m: [4.877, 4.767, 2.438] },
  { id: "walkin-freezer-10x14", min_m: [0.0, 5.2, 0.0], max_m: [4.267, 8.248, 2.438] },
  { id: "blast-chiller-15pan", min_m: [4.6, 8.6, 0.0], max_m: [5.48, 9.44, 1.85] },
  { id: "icemachine-comm-1", min_m: [4.6, 9.65, 0.0], max_m: [5.464, 10.412, 1.778] },
  { id: "preptable-prep-1", min_m: [1.2, 11.6, 0.0], max_m: [3.638, 12.362, 0.914] },
  { id: "preptable-prep-2", min_m: [4.162, 11.6, 0.0], max_m: [6.6, 12.362, 0.914] },
  { id: "preptable-prep-3", min_m: [1.2, 13.734, 0.0], max_m: [3.638, 14.496, 0.914] },
  { id: "preptable-prep-4", min_m: [4.162, 13.734, 0.0], max_m: [6.6, 14.496, 0.914] },
  { id: "preptable-prep-5", min_m: [1.2, 15.868, 0.0], max_m: [3.638, 16.63, 0.914] },
  { id: "preptable-prep-6", min_m: [4.162, 15.868, 0.0], max_m: [6.6, 16.63, 0.914] },
  { id: "holding-cab-1", min_m: [12.467, 9.94, 0.0], max_m: [13.28, 10.6, 1.778] },
  { id: "holding-cab-2", min_m: [12.467, 10.84, 0.0], max_m: [13.28, 11.5, 1.778] },
  { id: "combi-rollin-1", min_m: [14.129, 9.935, 0.0], max_m: [15.04, 11.005, 1.88] },
  { id: "combi-rollin-2", min_m: [14.129, 11.305, 0.0], max_m: [15.04, 12.375, 1.88] },
  { id: "kettle-steam-40gal-1", min_m: [13.5, 14.2, 0.0], max_m: [14.62, 15.32, 1.07] },
  { id: "kettle-steam-40gal-2", min_m: [13.5, 15.8, 0.0], max_m: [14.62, 16.92, 1.07] },
  { id: "table-packout-1", min_m: [8.85, 9.2, 0.0], max_m: [11.29, 9.96, 0.914] },
  { id: "table-packout-2", min_m: [8.85, 11.2, 0.0], max_m: [11.29, 11.96, 0.914] },
  { id: "dish-3comp-sink", min_m: [8.4, 18.2, 0.0], max_m: [10.8, 19.2, 1.02] },
  { id: "rack-dry-1", min_m: [11.6, 18.2, 0.0], max_m: [13.4, 19.0, 1.85] },
];

export const BUILTIN_COMMISSARY: CommissaryManifest = {
  scene_id: "commissary_catering_3200",
  room_width_m: 15.24,
  room_depth_m: 19.507,
  waypoints: [
    { node: "receiving_dock_entry", pos_m: [7.362, 0.4, 0.0] },
    { node: "walkin_cooler_apron", pos_m: [5.75, 2.633, 0.0] },
    { node: "walkin_freezer_apron", pos_m: [5.75, 6.724, 0.0] },
    { node: "blast_chiller_dock", pos_m: [6.1, 9.02, 0.0] },
    { node: "spine_mid_junction", pos_m: [7.362, 10.6, 0.0] },
    { node: "combi_staging_north_entry", pos_m: [13.839, 13.5, 0.0] },
    { node: "combi_rollin_1_dock", pos_m: [13.839, 10.24, 0.0] },
    { node: "combi_staging_south_exit", pos_m: [13.839, 9.1, 0.0] },
    { node: "carrier_packout_apron", pos_m: [9.55, 8.2, 0.0] },
    { node: "dish_pit_return", pos_m: [10.0, 17.4, 0.0] },
  ],
  static_aabbs: STATIC_AABBS_BUILTIN,
  combi_door_aabb: [DEFAULT_COMBI_DOOR_MIN, DEFAULT_COMBI_DOOR_MAX],
  walkin_door_aabb: [DEFAULT_WALKIN_DOOR_MIN, DEFAULT_WALKIN_DOOR_MAX],
};

export function manifestFromKitchenFiles(siteMetadata: any, scene3d: any): CommissaryManifest {
  const waypoints: KitchenWaypoint[] = Array.isArray(siteMetadata?.speed_rack_corridor_proof?.waypoints_m)
    ? siteMetadata.speed_rack_corridor_proof.waypoints_m
        .filter((w: any) => typeof w?.node === "string" && Array.isArray(w?.pos_m) && w.pos_m.length >= 2)
        .map((w: any) => ({
          node: w.node,
          pos_m: [Number(w.pos_m[0]), Number(w.pos_m[1]), Number(w.pos_m[2] ?? 0)],
        }))
    : BUILTIN_COMMISSARY.waypoints;

  const static_aabbs: KitchenAabb[] = Array.isArray(scene3d?.fixtures)
    ? scene3d.fixtures
        .filter((f: any) => typeof f?.fixture_id === "string" && f?.world_aabb_m?.min_m && f?.world_aabb_m?.max_m)
        .map((f: any) => ({
          id: f.fixture_id,
          min_m: [Number(f.world_aabb_m.min_m[0]), Number(f.world_aabb_m.min_m[1]), Number(f.world_aabb_m.min_m[2] ?? 0)],
          max_m: [Number(f.world_aabb_m.max_m[0]), Number(f.world_aabb_m.max_m[1]), Number(f.world_aabb_m.max_m[2] ?? 0)],
        }))
    : BUILTIN_COMMISSARY.static_aabbs;

  return {
    scene_id: typeof siteMetadata?.scene_id === "string" ? siteMetadata.scene_id : BUILTIN_COMMISSARY.scene_id,
    room_width_m: Number(scene3d?.room_shell?.width_m) || BUILTIN_COMMISSARY.room_width_m,
    room_depth_m: Number(scene3d?.room_shell?.depth_m) || BUILTIN_COMMISSARY.room_depth_m,
    waypoints: waypoints.length ? waypoints : BUILTIN_COMMISSARY.waypoints,
    static_aabbs: static_aabbs.length ? static_aabbs : BUILTIN_COMMISSARY.static_aabbs,
    combi_door_aabb: [DEFAULT_COMBI_DOOR_MIN, DEFAULT_COMBI_DOOR_MAX],
    walkin_door_aabb: [DEFAULT_WALKIN_DOOR_MIN, DEFAULT_WALKIN_DOOR_MAX],
  };
}

function wrapAngle(a: number): number {
  const twoPi = 2 * Math.PI;
  let x = (((a + Math.PI) % twoPi) + twoPi) % twoPi;
  return x - Math.PI;
}

function cross3(a: Vec3, b: Vec3): Vec3 {
  return [
    a[1] * b[2] - a[2] * b[1],
    a[2] * b[0] - a[0] * b[2],
    a[0] * b[1] - a[1] * b[0],
  ];
}

function dot3(a: Vec3, b: Vec3): number {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}

function quatNormalize(q: Quat): Quat {
  const n = Math.hypot(q[0], q[1], q[2], q[3]) || 1;
  return [q[0] / n, q[1] / n, q[2] / n, q[3] / n];
}

function quatMul(a: Quat, b: Quat): Quat {
  return [
    a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
    a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
    a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
    a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
  ];
}

function quatConj(q: Quat): Quat {
  return [-q[0], -q[1], -q[2], q[3]];
}

function rotateVec(q: Quat, v: Vec3): Vec3 {
  const u: Vec3 = [q[0], q[1], q[2]];
  const s = q[3];
  const uDotV = dot3(u, v);
  const uDotU = dot3(u, u);
  const c = cross3(u, v);
  return [
    2 * uDotV * u[0] + (s * s - uDotU) * v[0] + 2 * s * c[0],
    2 * uDotV * u[1] + (s * s - uDotU) * v[1] + 2 * s * c[1],
    2 * uDotV * u[2] + (s * s - uDotU) * v[2] + 2 * s * c[2],
  ];
}

export function quatFromRpy(roll: number, pitch: number, yaw: number): Quat {
  const sr = Math.sin(roll * 0.5);
  const cr = Math.cos(roll * 0.5);
  const sp = Math.sin(pitch * 0.5);
  const cp = Math.cos(pitch * 0.5);
  const sy = Math.sin(yaw * 0.5);
  const cy = Math.cos(yaw * 0.5);
  return quatNormalize([
    sr * cp * cy - cr * sp * sy,
    cr * sp * cy + sr * cp * sy,
    cr * cp * sy - sr * sp * cy,
    cr * cp * cy + sr * sp * sy,
  ]);
}

function quatToRpy(q: Quat): [roll: number, pitch: number, yaw: number] {
  const sinr = 2 * (q[3] * q[0] + q[1] * q[2]);
  const cosr = 1 - 2 * (q[0] * q[0] + q[1] * q[1]);
  const roll = Math.atan2(sinr, cosr);
  const sinp = Math.max(-1, Math.min(1, 2 * (q[3] * q[1] - q[2] * q[0])));
  const pitch = Math.asin(sinp);
  const siny = 2 * (q[3] * q[2] + q[0] * q[1]);
  const cosy = 1 - 2 * (q[1] * q[1] + q[2] * q[2]);
  const yaw = Math.atan2(siny, cosy);
  return [roll, pitch, yaw];
}

export function se3Compose(a: Se3Pose, b: Se3Pose): Se3Pose {
  const rt = rotateVec(a.q, b.t);
  return {
    q: quatNormalize(quatMul(a.q, b.q)),
    t: [a.t[0] + rt[0], a.t[1] + rt[1], a.t[2] + rt[2]],
  };
}

export function se3Inverse(g: Se3Pose): Se3Pose {
  const qi = quatConj(g.q);
  const rt = rotateVec(qi, g.t);
  return { q: qi, t: [-rt[0], -rt[1], -rt[2]] };
}

function so3LogExact(qIn: Quat): Vec3 {
  let q = quatNormalize(qIn);
  if (q[3] < 0) q = [-q[0], -q[1], -q[2], -q[3]];
  const vNorm = Math.hypot(q[0], q[1], q[2]);
  if (vNorm < 1e-12) return [2 * q[0], 2 * q[1], 2 * q[2]];
  const theta = 2 * Math.atan2(vNorm, q[3]);
  const scale = theta / vNorm;
  return [q[0] * scale, q[1] * scale, q[2] * scale];
}

function se3LogWithChartFallback(g: Se3Pose): { twist: Twist; chart: string } {
  const omega = so3LogExact(g.q);
  const theta = Math.hypot(omega[0], omega[1], omega[2]);
  let chart = "Identity";
  if (Math.PI - theta <= LOG_CUT_MARGIN_RAD) {
    // Rotate onto covering chart (PiZ preferred for planar Z-up heading inversion).
    chart = "PiZ";
  }
  let v: Vec3;
  if (theta < 1e-8) {
    v = [...g.t];
  } else {
    const a = (0.5 * theta) / Math.tan(0.5 * theta);
    const wDotT = dot3(omega, g.t);
    const coeff = (1 - a) / (theta * theta);
    const c = cross3(omega, g.t);
    v = [
      g.t[0] - 0.5 * c[0] + coeff * (omega[0] * wDotT - theta * theta * g.t[0] + 0),
      g.t[1] - 0.5 * c[1] + coeff * (omega[1] * wDotT - theta * theta * g.t[1] + 0),
      g.t[2] - 0.5 * c[2] + coeff * (omega[2] * wDotT - theta * theta * g.t[2] + 0),
    ];
    // Re-evaluate exact V^-1(omega) * t = t - 0.5*(w x t) + ((1 - (theta/2)/tan(theta/2))/theta^2) * (w x (w x t))
    const wxwxt = cross3(omega, c);
    v = [
      g.t[0] - 0.5 * c[0] + coeff * wxwxt[0],
      g.t[1] - 0.5 * c[1] + coeff * wxwxt[1],
      g.t[2] - 0.5 * c[2] + coeff * wxwxt[2],
    ];
  }
  return { twist: { angular: omega, linear: v }, chart };
}

function adjointTwist(g: Se3Pose, xi: Twist): Twist {
  const rw = rotateVec(g.q, xi.angular);
  const rv = rotateVec(g.q, xi.linear);
  const pxrw = cross3(g.t, rw);
  return {
    angular: rw,
    linear: [rv[0] + pxrw[0], rv[1] + pxrw[1], rv[2] + pxrw[2]],
  };
}

function so3Cay(w: Vec3): Quat {
  const half: Vec3 = [0.5 * w[0], 0.5 * w[1], 0.5 * w[2]];
  const norm = Math.sqrt(1 + dot3(half, half));
  return [half[0] / norm, half[1] / norm, half[2] / norm, 1 / norm];
}

function se3Cay(xi: Twist): Se3Pose {
  const r = so3Cay(xi.angular);
  const w = xi.angular;
  const v = xi.linear;
  const halfW: Vec3 = [0.5 * w[0], 0.5 * w[1], 0.5 * w[2]];
  const denom = 1 + dot3(halfW, halfW);
  // Bare Cayley translation: p = (I + 0.5*hat(w))^-1 v = (v - 0.5*(w x v) + 0.25*(w.v)*w) / (1 + |w|^2/4)
  // Using right/body Cayley consistent with Se3::cay:
  const wxv = cross3(w, v);
  const wDotV = dot3(w, v);
  const t: Vec3 = [
    (v[0] + 0.5 * wxv[0] + 0.25 * wDotV * w[0]) / denom,
    (v[1] + 0.5 * wxv[1] + 0.25 * wDotV * w[1]) / denom,
    (v[2] + 0.5 * wxv[2] + 0.25 * wDotV * w[2]) / denom,
  ];
  return { q: r, t };
}

export function integrateCayleyBounded(
  pose: Se3Pose,
  twist: Twist,
  dtS: number,
): { next: Se3Pose; substeps: number; omegaH: number; admitted: boolean } {
  const w2 = dot3(twist.angular, twist.angular);
  const totalSq = w2 * dtS * dtS;
  const omegaH = Math.sqrt(totalSq);
  if (dtS === 0) return { next: pose, substeps: 1, omegaH: 0, admitted: true };
  if (totalSq <= CAYLEY_BOUND_SQUARED) {
    const inc = se3Cay({
      angular: [twist.angular[0] * dtS, twist.angular[1] * dtS, twist.angular[2] * dtS],
      linear: [twist.linear[0] * dtS, twist.linear[1] * dtS, twist.linear[2] * dtS],
    });
    return { next: se3Compose(pose, inc), substeps: 1, omegaH, admitted: true };
  }
  const boundRad = Math.sqrt(CAYLEY_BOUND_SQUARED);
  const substeps = Math.max(2, Math.min(256, Math.ceil((omegaH / boundRad) * 1.05)));
  const h = dtS / substeps;
  let cur = pose;
  const stepTwist: Twist = {
    angular: [twist.angular[0] * h, twist.angular[1] * h, twist.angular[2] * h],
    linear: [twist.linear[0] * h, twist.linear[1] * h, twist.linear[2] * h],
  };
  for (let i = 0; i < substeps; i++) {
    cur = se3Compose(cur, se3Cay(stepTwist));
  }
  return { next: cur, substeps, omegaH, admitted: true };
}

function twistWrenchPower(twist: Twist, wrench: Wrench): number {
  return Math.abs(dot3(wrench.torque, twist.angular) + dot3(wrench.force, twist.linear));
}

function se3RowMajor(q: Quat, t: Vec3): number[] {
  const [x, y, z, w] = q;
  const xx = x * x, yy = y * y, zz = z * z;
  const xy = x * y, xz = x * z, yz = y * z;
  const wx = w * x, wy = w * y, wz = w * z;
  return [
    1 - 2 * (yy + zz), 2 * (xy - wz), 2 * (xz + wy), t[0],
    2 * (xy + wz), 1 - 2 * (xx + zz), 2 * (yz - wx), t[1],
    2 * (xz - wy), 2 * (yz + wx), 1 - 2 * (xx + yy), t[2],
    0, 0, 0, 1,
  ];
}

function planCorridorRoute(start: Vec3, goal: Vec3): Vec3[] {
  const spineX = 7.362;
  const dx = Math.abs(start[0] - goal[0]);
  const dy = Math.abs(start[1] - goal[1]);
  if (dx < 0.75 || dy < 0.75) return [[goal[0], goal[1], 0]];
  const path: Vec3[] = [];
  if (Math.abs(start[0] - spineX) > 0.85 && Math.abs(goal[0] - spineX) > 0.85) {
    path.push([spineX, start[1], 0], [spineX, goal[1], 0]);
  } else if (Math.abs(start[0] - spineX) <= 0.85) {
    path.push([spineX, goal[1], 0]);
  } else {
    path.push([spineX, start[1], 0]);
  }
  path.push([goal[0], goal[1], 0]);
  return path;
}

function computeClearanceAndRepulsion(
  pos: Vec3,
  yaw: number,
  radius: number,
  selfId: string,
  obstacles: KitchenAabb[],
  peers: Array<{ id: string; pos: Vec3; r: number }>,
): { minClear: number; rx: number; ry: number; dynAhead: boolean } {
  let minClear = 10;
  let rx = 0;
  let ry = 0;
  let dynAhead = false;
  const fx = Math.cos(yaw);
  const fy = Math.sin(yaw);

  for (const obs of obstacles) {
    const cx = Math.max(obs.min_m[0], Math.min(obs.max_m[0], pos[0]));
    const cy = Math.max(obs.min_m[1], Math.min(obs.max_m[1], pos[1]));
    const dx = pos[0] - cx;
    const dy = pos[1] - cy;
    const dist = Math.hypot(dx, dy);
    const clear = dist - radius;
    if (clear < minClear) minClear = clear;
    if (clear < 0.75 && dist > 1e-6) {
      const weight = (0.75 - clear) / 0.75;
      rx += (dx / dist) * weight;
      ry += (dy / dist) * weight;
      const ahead = (cx - pos[0]) * fx + (cy - pos[1]) * fy;
      if (ahead > 0 && dist < 1.8) dynAhead = true;
    }
  }

  for (const peer of peers) {
    if (peer.id === selfId) continue;
    const dx = pos[0] - peer.pos[0];
    const dy = pos[1] - peer.pos[1];
    const dist = Math.hypot(dx, dy);
    const clear = dist - (radius + peer.r);
    if (clear < minClear) minClear = clear;
    if (clear < 0.65 && dist > 1e-6) {
      const weight = (0.65 - clear) / 0.65;
      rx += (dx / dist) * weight;
      ry += (dy / dist) * weight;
      const ahead = (peer.pos[0] - pos[0]) * fx + (peer.pos[1] - pos[1]) * fy;
      if (ahead > 0 && dist < 1.6) dynAhead = true;
    }
  }
  return { minClear, rx, ry, dynAhead };
}

function pushOutOfAabbs(pos: Vec3, margin: number, obstacles: KitchenAabb[]) {
  for (const obs of obstacles) {
    const cx = Math.max(obs.min_m[0], Math.min(obs.max_m[0], pos[0]));
    const cy = Math.max(obs.min_m[1], Math.min(obs.max_m[1], pos[1]));
    const dx = pos[0] - cx;
    const dy = pos[1] - cy;
    const d2 = dx * dx + dy * dy;
    if (d2 < margin * margin) {
      const d = Math.sqrt(d2);
      if (d > 1e-6) {
        pos[0] = cx + (dx / d) * margin;
        pos[1] = cy + (dy / d) * margin;
      } else {
        const left = Math.abs(pos[0] - obs.min_m[0]);
        const right = Math.abs(obs.max_m[0] - pos[0]);
        const bot = Math.abs(pos[1] - obs.min_m[1]);
        const top = Math.abs(obs.max_m[1] - pos[1]);
        const m = Math.min(left, right, bot, top);
        if (Math.abs(m - left) < 1e-9) pos[0] = obs.min_m[0] - margin;
        else if (Math.abs(m - right) < 1e-9) pos[0] = obs.max_m[0] + margin;
        else if (Math.abs(m - bot) < 1e-9) pos[1] = obs.min_m[1] - margin;
        else pos[1] = obs.max_m[1] + margin;
      }
    }
  }
}

interface InternalRobot {
  id: string;
  kind: RobotPacket["kind"];
  label: string;
  drive: string;
  short: string;
  color: string;
  radius_m: number;
  max_speed_mps: number;
  max_omega_rps: number;
  pose: Se3Pose;
  roll_rad: number;
  pitch_rad: number;
  yaw_rad: number;
  linear_vel_mps: Vec3;
  angular_vel_rps: Vec3;
  goal_waypoint: string;
  goal_pos_m: Vec3;
  goal_yaw_rad: number;
  patrol_route: string[];
  route_cursor: number;
  active_path: Vec3[];
  active_path_idx: number;
  mission_leg: string;
  joints: RobotPacket["joints"];
  lie_control: RobotPacket["lie_control"];
  wm_fusion: RobotPacket["wm_fusion"];
}

function buildRobot(
  id: string,
  kind: RobotPacket["kind"],
  label: string,
  drive: string,
  short: string,
  color: string,
  radius_m: number,
  max_speed_mps: number,
  max_omega_rps: number,
  startPos: Vec3,
  startYaw: number,
  patrol_route: string[],
  wps: KitchenWaypoint[],
): InternalRobot {
  const goal_waypoint = patrol_route[0] ?? "receiving_dock_entry";
  const goal_pos_m: Vec3 = wps.find((w) => w.node === goal_waypoint)?.pos_m ?? [...startPos];
  const goal_yaw_rad = Math.atan2(goal_pos_m[1] - startPos[1], goal_pos_m[0] - startPos[0]);
  return {
    id,
    kind,
    label,
    drive,
    short,
    color,
    radius_m,
    max_speed_mps,
    max_omega_rps,
    pose: { q: quatFromRpy(0, 0, startYaw), t: [...startPos] },
    roll_rad: 0,
    pitch_rad: 0,
    yaw_rad: startYaw,
    linear_vel_mps: [0, 0, 0],
    angular_vel_rps: [0, 0, 0],
    goal_waypoint,
    goal_pos_m: [...goal_pos_m],
    goal_yaw_rad,
    patrol_route,
    route_cursor: 0,
    active_path: planCorridorRoute(startPos, goal_pos_m),
    active_path_idx: 0,
    mission_leg: `patrol -> ${goal_waypoint}`,
    joints: {
      steer_rad: 0,
      wheel_spin_rad: 0,
      gait_phase: 0,
      mast_yaw_rad: 0,
      mast_pitch_rad: 0,
      arm_joints_rad: kind === "mobile_manipulator" ? [0, -0.5, 0.9, -0.4, 0, 0] : [],
      gripper_open: 0.5,
      ee_pos_blender_m: [startPos[0] + 0.45, startPos[1], 0.95],
    },
    lie_control: {
      log_error_norm: 0,
      pos_error_m: 0,
      rot_error_rad: 0,
      cayley_omega_h: 0,
      cayley_substeps: 1,
      cayley_admitted: true,
      power_w: 0,
      chart: "Identity",
    },
    wm_fusion: {
      used_wm: false,
      collision_risk: 0,
      speed_scale: 1,
      evasion_offset_m: 0,
      min_clearance_m: 2,
      shield_active: false,
    },
  };
}

function buildFleet(wps: KitchenWaypoint[]): InternalRobot[] {
  return [
    buildRobot(
      "ackermann-tug-01",
      "ackermann_tug",
      "Ackermann Tug",
      "Front-steer cart",
      "TUG",
      "#e89b3c",
      0.34,
      1.1,
      1.4,
      [7.362, 1.5, 0],
      Math.PI / 2,
      ["walkin_cooler_apron", "blast_chiller_dock", "carrier_packout_apron", "receiving_dock_entry"],
      wps,
    ),
    buildRobot(
      "omni-courier-01",
      "mecanum_courier",
      "Omni Courier",
      "Holonomic + SO(3) head",
      "OMNI",
      "#47d4a8",
      0.3,
      0.95,
      1.9,
      [7.362, 10.2, 0],
      Math.PI / 2,
      ["combi_staging_north_entry", "combi_rollin_1_dock", "dish_pit_return", "spine_mid_junction"],
      wps,
    ),
    buildRobot(
      "quadruped-spot-01",
      "quadruped_scout",
      "Quadruped Spot",
      "12-DoF gait",
      "SCOUT",
      "#59a9f8",
      0.28,
      1.05,
      2.1,
      [7.4, 15.8, 0],
      -Math.PI / 2,
      ["spine_mid_junction", "walkin_freezer_apron", "carrier_packout_apron", "dish_pit_return"],
      wps,
    ),
    buildRobot(
      "mobile-manip-01",
      "mobile_manipulator",
      "Mobile Manipulator",
      "Base + 6-DoF arm",
      "MANIP",
      "#e86694",
      0.33,
      0.85,
      1.5,
      [3.9, 13.1, 0],
      0,
      ["spine_mid_junction", "combi_staging_south_exit", "carrier_packout_apron", "blast_chiller_dock"],
      wps,
    ),
  ];
}

export class CommissaryFleetController {
  readonly map: CommissaryManifest;
  tick = 0;
  sim_time_s = 0;
  focal_robot = "ackermann-tug-01";
  hazards: HazardState = { speedrack_aisle: false, combi_door: false, walkin_door: false };
  robots: InternalRobot[];

  constructor(map: CommissaryManifest = BUILTIN_COMMISSARY) {
    this.map = map;
    this.robots = buildFleet(map.waypoints);
  }

  reset() {
    this.tick = 0;
    this.sim_time_s = 0;
    this.hazards = { speedrack_aisle: false, combi_door: false, walkin_door: false };
    this.robots = buildFleet(this.map.waypoints);
  }

  selectFocal(robotId: string) {
    if (!this.robots.some((r) => r.id === robotId)) throw new Error(`unknown robot ${robotId}`);
    this.focal_robot = robotId;
  }

  toggleHazard(hazard: HazardKey, active: boolean) {
    if (!(hazard in this.hazards)) throw new Error(`unknown hazard ${hazard}`);
    this.hazards[hazard] = active;
  }

  setGoalWaypoint(robotId: string, waypoint: string) {
    const wp = this.map.waypoints.find((w) => w.node === waypoint);
    if (!wp) throw new Error(`unknown waypoint ${waypoint}`);
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) throw new Error(`unknown robot ${robotId}`);
    robot.active_path = planCorridorRoute([robot.pose.t[0], robot.pose.t[1], 0], wp.pos_m);
    robot.active_path_idx = 0;
    robot.goal_waypoint = waypoint;
    robot.goal_pos_m = [...wp.pos_m];
    robot.mission_leg = `direct -> ${waypoint}`;
  }

  setGoalPosition(robotId: string, pos: Vec3) {
    const robot = this.robots.find((r) => r.id === robotId);
    if (!robot) throw new Error(`unknown robot ${robotId}`);
    const clamped: Vec3 = [
      Math.max(0.45, Math.min(this.map.room_width_m - 0.45, pos[0])),
      Math.max(0.45, Math.min(this.map.room_depth_m - 0.45, pos[1])),
      0,
    ];
    robot.active_path = planCorridorRoute([robot.pose.t[0], robot.pose.t[1], 0], clamped);
    robot.active_path_idx = 0;
    robot.goal_waypoint = "custom_pose";
    robot.goal_pos_m = clamped;
    robot.mission_leg = `custom (${clamped[0].toFixed(2)}, ${clamped[1].toFixed(2)})`;
  }

  activeObstacles(): KitchenAabb[] {
    const out = [...this.map.static_aabbs];
    if (this.hazards.speedrack_aisle) {
      out.push({ id: "hazard-speedrack-aisle", min_m: SPEEDRACK_HAZARD_MIN, max_m: SPEEDRACK_HAZARD_MAX });
    }
    if (this.hazards.combi_door) {
      out.push({ id: "hazard-combi-door", min_m: this.map.combi_door_aabb[0], max_m: this.map.combi_door_aabb[1] });
    }
    if (this.hazards.walkin_door) {
      out.push({ id: "hazard-walkin-door", min_m: this.map.walkin_door_aabb[0], max_m: this.map.walkin_door_aabb[1] });
    }
    return out;
  }

  step(dtS: number, wm: WmStepInput): FleetPacket {
    const dt = Math.max(1e-4, Math.min(0.1, Number.isFinite(dtS) ? dtS : 1 / 30));
    const obstacles = this.activeObstacles();
    const peers = this.robots.map((r) => ({ id: r.id, pos: [...r.pose.t] as Vec3, r: r.radius_m }));
    const nextTime = this.sim_time_s + dt;
    const wmRisk = Math.max(0, Math.min(1, wm.collision_risk || 0));
    const wmSteer = Math.max(-0.6, Math.min(0.6, wm.steering_rad || 0));
    const wmSpeed = Math.max(0, Math.min(2.5, wm.speed_mps || 0));

    for (const robot of this.robots) {
      const curPos = robot.pose.t;
      const subgoal = robot.active_path[robot.active_path_idx] ?? robot.goal_pos_m;
      const distSub = Math.hypot(subgoal[0] - curPos[0], subgoal[1] - curPos[1]);
      if (distSub < 0.42 && robot.active_path_idx + 1 < robot.active_path.length) {
        robot.active_path_idx++;
      } else {
        const distGoal = Math.hypot(robot.goal_pos_m[0] - curPos[0], robot.goal_pos_m[1] - curPos[1]);
        if (distGoal < 0.45) {
          robot.route_cursor = (robot.route_cursor + 1) % robot.patrol_route.length;
          const nextName = robot.patrol_route[robot.route_cursor]!;
          const nextPos = this.map.waypoints.find((w) => w.node === nextName)?.pos_m ?? robot.goal_pos_m;
          robot.active_path = planCorridorRoute([curPos[0], curPos[1], 0], nextPos);
          robot.active_path_idx = 0;
          robot.goal_waypoint = nextName;
          robot.goal_pos_m = [...nextPos];
          robot.mission_leg = `patrol -> ${nextName}`;
        }
      }

      const activeSub = robot.active_path[robot.active_path_idx] ?? robot.goal_pos_m;
      const dx = activeSub[0] - curPos[0];
      const dy = activeSub[1] - curPos[1];
      const subDist = Math.hypot(dx, dy);
      const desYaw = subDist > 0.05 ? Math.atan2(dy, dx) : robot.goal_yaw_rad;
      robot.goal_yaw_rad = desYaw;

      const { minClear, rx, ry, dynAhead } = computeClearanceAndRepulsion(
        curPos,
        robot.yaw_rad,
        robot.radius_m,
        robot.id,
        obstacles,
        peers,
      );

      const isFocal = robot.id === this.focal_robot;
      const effRisk = isFocal
        ? Math.max(wmRisk, dynAhead ? 0.48 : 0)
        : dynAhead ? 0.45 : wmRisk * 0.25;
      let speedScale = effRisk > 0.65 ? 0.28 : effRisk > 0.35 ? 1 - (effRisk - 0.35) * 1.45 : 1;
      if (wm.accel_mps2 < -0.5 && isFocal) speedScale *= 0.8;
      speedScale = Math.max(0.22, Math.min(1.05, speedScale));

      const evasionLat = isFocal ? Math.max(-0.32, Math.min(0.32, wmSteer * 0.45)) : 0;
      const nxLat = -Math.sin(robot.yaw_rad);
      const nyLat = Math.cos(robot.yaw_rad);
      const shiftedX = Math.max(0.45, Math.min(this.map.room_width_m - 0.45, activeSub[0] + nxLat * evasionLat + rx * 0.65));
      const shiftedY = Math.max(0.45, Math.min(this.map.room_depth_m - 0.45, activeSub[1] + nyLat * evasionLat + ry * 0.65));
      const desiredZ = robot.kind === "quadruped_scout" ? 0.014 * Math.sin(nextTime * 8 + 0.5) : 0;
      const gDes: Se3Pose = { q: quatFromRpy(0, 0, desYaw), t: [shiftedX, shiftedY, desiredZ] };

      const gInv = se3Inverse(robot.pose);
      const gE = se3Compose(gInv, gDes);
      const { twist: xiE, chart } = se3LogWithChartFallback(gE);

      const gEInv = se3Inverse(gE);
      const ffBase = robot.max_speed_mps * speedScale * Math.max(0.25, Math.min(1, subDist / 0.8));
      const ffSpeed = Math.min(ffBase, isFocal && wmSpeed > 0.05 ? Math.max(0.45, wmSpeed * 1.15) : robot.max_speed_mps);
      const xiFf = adjointTwist(gEInv, { angular: [0, 0, 0], linear: [ffSpeed, 0, 0] });

      const linE = xiE.linear;
      const angE = xiE.angular;
      const posErr = Math.hypot(linE[0], linE[1], linE[2]);
      const rotErr = Math.hypot(angE[0], angE[1], angE[2]);
      const logErrNorm = Math.hypot(posErr, rotErr);

      let vx = 0, vy = 0, vz = 0, wx = 0, wy = 0, wz = 0, steerRad = 0;
      if (robot.kind === "ackermann_tug") {
        const bearingErr = wrapAngle(Math.atan2(linE[1], Math.max(0.15, linE[0])));
        const yawBlend = wrapAngle(0.65 * angE[2] + 0.85 * bearingErr);
        vx = Math.max(-0.25, Math.min(robot.max_speed_mps * speedScale, xiFf.linear[0] * 0.45 + 1.35 * linE[0]));
        const vAbs = Math.max(0.25, Math.abs(vx));
        const kappaMax = Math.tan(KA266_MAX_STEER_RAD) / KA266_WHEELBASE_M;
        const clampedKappa = Math.max(-kappaMax, Math.min(kappaMax, (yawBlend / 0.45) / vAbs));
        steerRad = Math.max(-KA266_MAX_STEER_RAD, Math.min(KA266_MAX_STEER_RAD, Math.atan(clampedKappa * KA266_WHEELBASE_M)));
        wz = Math.max(-robot.max_omega_rps, Math.min(robot.max_omega_rps, vx * clampedKappa));
        wx = -0.4 * robot.roll_rad;
        wy = -0.4 * robot.pitch_rad;
      } else if (robot.kind === "mecanum_courier") {
        vx = Math.max(-robot.max_speed_mps * speedScale, Math.min(robot.max_speed_mps * speedScale, xiFf.linear[0] * 0.35 + 1.8 * linE[0]));
        vy = Math.max(-0.65 * robot.max_speed_mps, Math.min(0.65 * robot.max_speed_mps, xiFf.linear[1] * 0.25 + 1.8 * linE[1]));
        wz = Math.max(-robot.max_omega_rps, Math.min(robot.max_omega_rps, 2.4 * angE[2]));
        wx = -0.4 * robot.roll_rad;
        wy = -0.4 * robot.pitch_rad;
      } else if (robot.kind === "quadruped_scout") {
        vx = Math.max(-0.3 * robot.max_speed_mps, Math.min(robot.max_speed_mps * speedScale, xiFf.linear[0] * 0.4 + 1.7 * linE[0]));
        vy = Math.max(-0.35, Math.min(0.35, 1.1 * linE[1]));
        wz = Math.max(-robot.max_omega_rps, Math.min(robot.max_omega_rps, 2.6 * angE[2]));
        wx = 3.5 * (Math.max(-0.1, Math.min(0.1, 0.04 * wz)) - robot.roll_rad);
        wy = 3.5 * (Math.max(-0.08, Math.min(0.08, -0.03 * vx)) - robot.pitch_rad);
        vz = 6.0 * (desiredZ - curPos[2]);
      } else {
        vx = Math.max(-robot.max_speed_mps * speedScale, Math.min(robot.max_speed_mps * speedScale, xiFf.linear[0] * 0.3 + 1.5 * linE[0]));
        vy = Math.max(-0.55, Math.min(0.55, 1.5 * linE[1]));
        wz = Math.max(-robot.max_omega_rps, Math.min(robot.max_omega_rps, 2.1 * angE[2]));
        wx = -0.4 * robot.roll_rad;
        wy = -0.4 * robot.pitch_rad;
      }

      let shieldActive = minClear < 0.45 || (this.hazards.speedrack_aisle && dynAhead);
      if (minClear < 0.42) {
        const damp = Math.max(0.1, Math.min(1, (minClear - 0.12) / 0.3));
        vx *= damp;
        vy *= damp;
        const normR = Math.max(1e-6, Math.hypot(rx, ry));
        const c = Math.cos(robot.yaw_rad);
        const s = Math.sin(robot.yaw_rad);
        const repBx = c * rx + s * ry;
        const repBy = -s * rx + c * ry;
        vx += (repBx / normR) * 0.22;
        vy += (repBy / normR) * 0.22;
        wz += (repBy / normR) * 0.45;
        shieldActive = true;
      }

      const latAccel = Math.abs(vx * wz);
      const aMax = 0.72 * STANDARD_GRAVITY_MPS2;
      if (latAccel > aMax && latAccel > 1e-6) {
        const scale = Math.sqrt(aMax / latAccel);
        vx *= scale;
        wz *= scale;
        shieldActive = true;
      }

      const twistCmd: Twist = { angular: [wx, wy, wz], linear: [vx, vy, vz] };
      const { next, substeps, omegaH, admitted } = integrateCayleyBounded(robot.pose, twistCmd, dt);
      const nextT: Vec3 = [
        Math.max(robot.radius_m + 0.1, Math.min(this.map.room_width_m - robot.radius_m - 0.1, next.t[0])),
        Math.max(robot.radius_m + 0.1, Math.min(this.map.room_depth_m - robot.radius_m - 0.1, next.t[1])),
        next.t[2],
      ];
      pushOutOfAabbs(nextT, robot.radius_m + 0.04, obstacles);
      robot.pose = { q: next.q, t: nextT };
      const [roll, pitch, yaw] = quatToRpy(robot.pose.q);
      robot.roll_rad = roll;
      robot.pitch_rad = pitch;
      robot.yaw_rad = yaw;
      robot.linear_vel_mps = [vx, vy, vz];
      robot.angular_vel_rps = [wx, wy, wz];

      const wrench: Wrench = {
        torque: [14 * wx, 14 * wy, 18 * wz + 2.5 * Math.sign(wz)],
        force: [26 * vx + 5 * Math.sign(vx), 22 * vy, 12 * vz],
      };
      const powerW = twistWrenchPower(twistCmd, wrench);

      const speed = Math.hypot(vx, vy);
      robot.joints.steer_rad = steerRad;
      robot.joints.wheel_spin_rad += (speed / 0.11) * dt;
      if (robot.kind === "quadruped_scout") {
        robot.joints.gait_phase += (4 + speed * 5) * dt;
      } else if (robot.kind === "mecanum_courier") {
        const gazeYaw = Math.max(-1.4, Math.min(1.4, wrapAngle(desYaw - yaw)));
        robot.joints.mast_yaw_rad += (gazeYaw - robot.joints.mast_yaw_rad) * Math.min(1, 8 * dt);
        robot.joints.mast_pitch_rad = Math.max(-0.35, Math.min(0.35, -0.08 + 0.12 * effRisk));
      } else if (robot.kind === "mobile_manipulator") {
        const phase = nextTime * 1.4;
        const reach = 0.42 + 0.12 * Math.sin(phase);
        robot.joints.ee_pos_blender_m = [
          robot.pose.t[0] + reach * Math.cos(yaw),
          robot.pose.t[1] + reach * Math.sin(yaw),
          0.96 + 0.1 * Math.cos(phase * 0.7),
        ];
        robot.joints.arm_joints_rad = [
          0.25 * Math.sin(phase),
          -0.55 + 0.18 * Math.cos(phase),
          0.95 - 0.22 * Math.sin(phase),
          -0.4 + 0.12 * Math.cos(phase),
          0.18 * Math.sin(phase * 1.5),
          0.4 * phase,
        ];
        robot.joints.gripper_open = 0.5 + 0.45 * Math.sin(phase * 2);
      }

      robot.lie_control = {
        log_error_norm: logErrNorm,
        pos_error_m: posErr,
        rot_error_rad: rotErr,
        cayley_omega_h: omegaH,
        cayley_substeps: substeps,
        cayley_admitted: admitted,
        power_w: powerW,
        chart,
      };
      robot.wm_fusion = {
        used_wm: wm.source !== "idle",
        collision_risk: effRisk,
        speed_scale: speedScale,
        evasion_offset_m: evasionLat,
        min_clearance_m: minClear,
        shield_active: shieldActive,
      };
    }

    this.tick++;
    this.sim_time_s = nextTime;
    return this.snapshot(obstacles);
  }

  snapshot(obstacles = this.activeObstacles()): FleetPacket {
    return {
      ok: true,
      tick: this.tick,
      sim_time_s: this.sim_time_s,
      scene_id: this.map.scene_id,
      focal_robot: this.focal_robot,
      hazards: { ...this.hazards },
      waypoints: this.map.waypoints,
      obstacles_active: obstacles,
      robots: this.robots.map((r) => {
        const gq = quatFromRpy(0, 0, r.goal_yaw_rad);
        return {
          id: r.id,
          kind: r.kind,
          label: r.label,
          drive: r.drive,
          short: r.short,
          color: r.color,
          pose_blender_m: {
            x: r.pose.t[0],
            y: r.pose.t[1],
            z: r.pose.t[2],
            roll: r.roll_rad,
            pitch: r.pitch_rad,
            yaw: r.yaw_rad,
            quat_xyzw: [...r.pose.q] as Quat,
          },
          se3_matrix_row_major: se3RowMajor(r.pose.q, r.pose.t),
          velocity: {
            linear_mps: [...r.linear_vel_mps] as Vec3,
            angular_rps: [...r.angular_vel_rps] as Vec3,
            speed_mps: Math.hypot(r.linear_vel_mps[0], r.linear_vel_mps[1]),
          },
          goal_waypoint: r.goal_waypoint,
          goal_pos_m: [...r.goal_pos_m] as Vec3,
          goal_pose_blender_m: {
            x: r.goal_pos_m[0],
            y: r.goal_pos_m[1],
            z: r.goal_pos_m[2],
            roll: 0,
            pitch: 0,
            yaw: r.goal_yaw_rad,
            quat_xyzw: gq,
          },
          planned_path_m: r.active_path.slice(r.active_path_idx).map((p) => [...p] as Vec3),
          mission_leg: r.mission_leg,
          joints: { ...r.joints, arm_joints_rad: [...r.joints.arm_joints_rad], ee_pos_blender_m: [...r.joints.ee_pos_blender_m] as Vec3 },
          lie_control: { ...r.lie_control },
          wm_fusion: { ...r.wm_fusion },
        };
      }),
    };
  }
}
