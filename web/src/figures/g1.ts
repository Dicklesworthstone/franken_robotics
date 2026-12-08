/**
 * The Unitree G1, built from Unitree's own description of it (g1_model.ts, baked by src/bake-g1.ts from
 * `g1_29dof_rev_1_0.urdf`): every joint where Unitree puts it and turning about Unitree's axis, every link drawn with
 * Unitree's mesh and weighed with Unitree's mass and inertia. This is the 29-joint G1 EDU: six joints in each leg,
 * three at the waist, seven in each arm, and Unitree's rubber hands.
 *
 * The URDF gives every part one of two colours. The finishes here follow Unitree's product photographs instead: a
 * silver-white shell over the chest and limbs; dark grey at the head, pelvis, waist, hip and wrist motors and feet;
 * black rubber hands; black caps on the inner ends of the knee and elbow motors; and the visor's blue light.
 *
 * The URDF's axes are x forward, y left, z up; the figures' are x forward, y up, z right. A vector (x, y, z) of the
 * URDF is (x, z, −y) here, and a frame turns the same way. The meshes were turned when they were baked.
 *
 * This module imports the drawing kit from bodies.ts, which imports `g1` back to list it among the makers, so nothing
 * here may touch the kit while the module loads: every use is inside a function.
 */
import { cable, cyl, foot, Maker, still, TAU, type Body, type Mat, type Part, type Step, type V3 } from "./bodies";
import { G1_JOINTS, G1_LINKS, G1_SOURCE, type G1Joint } from "./g1_model";

/* ---------- Frames ---------- */

/** A 3×3 rotation, row by row. */
type M3 = [number, number, number, number, number, number, number, number, number];
const I3: M3 = [1, 0, 0, 0, 1, 0, 0, 0, 1];
const mul = (a: M3, b: M3): M3 => {
  const r = [0, 0, 0, 0, 0, 0, 0, 0, 0] as M3;
  for (let i = 0; i < 3; i++) for (let j = 0; j < 3; j++) r[3 * i + j] = a[3 * i]! * b[j]! + a[3 * i + 1]! * b[3 + j]! + a[3 * i + 2]! * b[6 + j]!;
  return r;
};
const apply = (m: M3, v: V3): V3 => [m[0] * v[0] + m[1] * v[1] + m[2] * v[2], m[3] * v[0] + m[4] * v[1] + m[5] * v[2], m[6] * v[0] + m[7] * v[1] + m[8] * v[2]];
const add3 = (a: V3, b: V3): V3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const sub3 = (a: V3, b: V3): V3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const cross = (a: V3, b: V3): V3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
/** A turn by angle a about the unit axis x, y or z. */
const about = (axis: 0 | 1 | 2, a: number): M3 => {
  const [c, s] = [Math.cos(a), Math.sin(a)];
  if (axis === 0) return [1, 0, 0, 0, c, -s, 0, s, c];
  if (axis === 1) return [c, 0, s, 0, 1, 0, -s, 0, c];
  return [c, -s, 0, s, c, 0, 0, 0, 1];
};
/** A URDF vector in the figures' axes. */
const fig = (v: V3): V3 => [v[0], v[2], -v[1]];
/** A URDF roll, pitch and yaw (turned about x, then y, then z of the parent), as a rotation in the figures' axes. */
function figTurn(rpy: V3): M3 {
  const u = mul(about(2, rpy[2]), mul(about(1, rpy[1]), about(0, rpy[0])));
  // C·R·Cᵀ, where C takes (x, y, z) to (x, z, −y).
  const C: M3 = [1, 0, 0, 0, 0, 1, 0, -1, 0];
  const Ct: M3 = [1, 0, 0, 0, 0, -1, 0, 1, 0];
  return mul(C, mul(u, Ct));
}
/** XYZ Euler angles, as three.js and `Link.set` read them, of a rotation. */
function euler(m: M3): V3 {
  const y = Math.asin(Math.max(-1, Math.min(1, m[2])));
  return Math.abs(m[2]) < 0.9999999 ? [Math.atan2(-m[5], m[8]), y, Math.atan2(-m[1], m[0])] : [Math.atan2(m[7], m[4]), y, 0];
}

/** A URDF joint in the figures' terms: where it is and how it is set in its parent's frame, and what it turns about. */
interface Axle {
  urdf: G1Joint;
  at: V3;
  set: M3;
  /** The figures' axis it turns about, and whether a positive URDF angle turns it the other way. */
  axis: 0 | 1 | 2;
  sign: 1 | -1;
}
const AXES = ["x", "y", "z"] as const;
function axle(j: G1Joint): Axle {
  const a = fig(j.axis ?? [1, 0, 0]);
  const axis = a.findIndex((v) => Math.abs(v) > 0.5) as 0 | 1 | 2;
  if (Math.abs(Math.abs(a[axis]) - 1) > 1e-9) throw new Error(`${j.name} does not turn about a principal axis`);
  return { urdf: j, at: fig(j.xyz), set: figTurn(j.rpy), axis, sign: a[axis] > 0 ? 1 : -1 };
}
const byName = new Map(G1_JOINTS.map((j) => [j.name, j]));
const joint = (name: string) => {
  const j = byName.get(name);
  if (!j) throw new Error(`no joint ${name} in ${G1_SOURCE}`);
  return j;
};

/* ---------- The legs ---------- */

const LEG = ["hip_pitch", "hip_roll", "hip_yaw", "knee", "ankle_pitch", "ankle_roll"] as const;
const legAxles = (side: -1 | 1) => LEG.map((n) => axle(joint(`${side < 0 ? "left" : "right"}_${n}_joint`)));
/** Where each leg joint is and what it turns about, in the pelvis's frame, and where the ankle's roll frame ends up. */
function legFrames(axles: Axle[], q: readonly number[]) {
  let R = I3;
  let p: V3 = [0, 0, 0];
  const origins: V3[] = [];
  const axes: V3[] = [];
  for (const [i, a] of axles.entries()) {
    p = add3(p, apply(R, a.at));
    R = mul(R, a.set);
    const e: V3 = [0, 0, 0];
    e[a.axis] = a.sign;
    origins.push(p);
    axes.push(apply(R, e));
    R = mul(R, about(a.axis, a.sign * q[i]!));
  }
  return { p, R, origins, axes };
}
/** Solves the 6×6 system A·x = b by elimination with partial pivoting. */
export function solve6(A: number[][], b: number[]) {
  const n = b.length;
  const M = A.map((row, i) => [...row, b[i]!]);
  for (let c = 0; c < n; c++) {
    let best = c;
    for (let r = c + 1; r < n; r++) if (Math.abs(M[r]![c]!) > Math.abs(M[best]![c]!)) best = r;
    [M[c], M[best]] = [M[best]!, M[c]!];
    for (let r = c + 1; r < n; r++) {
      const f = M[r]![c]! / M[c]![c]!;
      for (let k = c; k <= n; k++) M[r]![k]! -= f * M[c]![k]!;
    }
  }
  const x = Array<number>(n).fill(0);
  for (let r = n - 1; r >= 0; r--) {
    let s = M[r]![n]!;
    for (let k = r + 1; k < n; k++) s -= M[r]![k]! * x[k]!;
    x[r] = s / M[r]![r]!;
  }
  return x;
}
/**
 * The six URDF angles that put the ankle's roll frame at `target` in the pelvis's frame, square to it, so that the sole
 * lies flat and points straight ahead: Newton's method on the leg's own geometry, from `seed`.
 */
function legIK(axles: Axle[], target: V3, seed: readonly number[]) {
  const q = [...seed];
  for (let iter = 0; iter < 30; iter++) {
    const { p, R, origins, axes } = legFrames(axles, q);
    // Position error, and the small turn that would square the frame: the skew part of Rᵀ.
    const e = [...sub3(target, p), 0.5 * (R[5] - R[7]), 0.5 * (R[6] - R[2]), 0.5 * (R[1] - R[3])];
    if (Math.hypot(...e) < 1e-12) break;
    const J = e.map((_, row) => axes.map((a, i) => (row < 3 ? cross(a, sub3(p, origins[i]!))[row]! : a[row - 3]!)));
    // Gauss–Newton on the normal equations, with a trace of damping only so that the solve never meets a singular
    // matrix: the walk keeps the knee bent, well clear of the straight leg where the step would grow.
    const JtJ = axes.map((_, i) => axes.map((__, k) => J.reduce((s, r) => s + r[i]! * r[k]!, 0) + (i === k ? 1e-9 : 0)));
    const Jte = axes.map((_, i) => J.reduce((s, r, row) => s + r[i]! * e[row]!, 0));
    const dq = solve6(JtJ, Jte);
    for (let i = 0; i < 6; i++) q[i]! += dq[i]!;
  }
  return q;
}

/* ---------- Pose ---------- */

/**
 * Leg angles (hip pitch, roll, yaw, knee, ankle pitch, roll) to stand on: walking, knees bent 0.6 rad with the hip and
 * ankle pitching back half that each; standing, Unitree's own default pose. The sole is flat in both.
 */
const WALK = [-0.3, 0, 0, 0.6, -0.3, 0];
const STAND = [-0.1, 0, 0, 0.3, -0.2, 0];
/** Unitree's nominal sole contact points set the standing pelvis height. */
const URDF_CONTACT_DEPTH = 0.035;
/** The packed left and right treads reach 35.4045 and 35.4040 mm below the ankle-roll frame. */
const SOLE = 0.0354045;
/** The pelvis's height over the floor in a stance, and where each foot sits under it, forward and out. */
function stance(q: readonly number[]) {
  const left = legFrames(legAxles(-1), q).p;
  return { height: URDF_CONTACT_DEPTH - left[1], x: left[0], out: -left[2] };
}

/**
 * Finishes by mesh, from Unitree's photographs, where they differ from the URDF's light (the silver-white shell) or
 * dark (dark grey: the head, the pelvis, the hip-pitch motors and the feet). The pelvis's cover, the waist's motors and
 * the wrists' roll motors are dark grey too, and the hands black rubber.
 */
const FINISH: Record<string, Mat> = {
  pelvis_contour_link: "graphite",
  waist_yaw_link_rev_1_0: "graphite",
  waist_roll_link_rev_1_0: "graphite",
  left_wrist_roll_link: "graphite",
  right_wrist_roll_link: "graphite",
  left_rubber_hand: "rubber",
  right_rubber_hand: "rubber",
};
/**
 * Meshes moved a little in their link's frame, off a face that a neighbouring link's mesh nearly shares. The inner side
 * of Unitree's right foot (right_ankle_roll_link.STL) stands only 0.4 to 0.8 mm nearer the body's middle than the inner
 * side of the right shin (right_knee_link.STL), where the two overlap through much of the stride and flicker through
 * each other; 0.6 mm more toward the middle keeps the foot a clear millimetre in front. The left pair is more than 3 mm apart.
 */
const NUDGE: Record<string, V3> = { right_ankle_roll_link: [0, 0, -0.0006] };
/** A link's meshes as parts, moved by `shift` in its frame. */
function meshes(link: string, shift: V3 = [0, 0, 0]): Part[] {
  return (G1_LINKS[link]?.meshes ?? []).map((m) => {
    const name = m.file.replace(/\.stl$/i, "");
    return { s: `mesh:g1/${name}`, d: m.size, p: add3(add3(m.centre, shift), NUDGE[name] ?? [0, 0, 0]), m: FINISH[name] ?? m.mat };
  });
}
/*
 * The face, measured off Unitree's head mesh (head_link.STL; millimetres in the head's frame, URDF axes). The mesh
 * frames an open visor 82 mm across at its widest and 65 mm tall, centred 425.75 mm up, in a band 11 to 14 mm wide
 * that stands 45 mm forward at the brow and 52 mm at the chin: the face leans back 5.5°. Unitree's robot glazes the
 * opening with dark glass, runs a ring of blue light round the band two thirds of the way out, and lights a bar
 * across the glass under the depth camera's window.
 */
const FACE_Z = 0.42575;
const FACE_LEAN = 0.097;
/** The ring's middle, left half, from the chin round to the brow, every 10° about the visor's centre: y, z and x. */
const RING: readonly (readonly [number, number, number])[] = [
  [0, -42.1, 51.85], [7.31, -41.46, 51.72], [14.38, -39.52, 51.45], [20.95, -36.29, 50.91], [26.87, -32.02, 50.0],
  [31.96, -26.82, 48.99], [35.85, -20.7, 48.5], [39.13, -14.24, 47.56], [41.85, -7.38, 46.64], [44.01, 0, 45.97],
  [45.77, 8.07, 45.43], [46.0, 16.74, 44.88], [47.01, 27.14, 44.22], [40.06, 33.62, 44.99], [29.89, 35.62, 44.08],
  [21.25, 36.81, 44.55], [13.68, 37.59, 44.89], [6.7, 38.01, 45.15], [0, 38.3, 45.26],
];
/** The ring of light round the visor, in the head's frame and the figures' axes: a loop, sunk 0.5 mm into the band. */
function faceRing(): V3[] {
  const left = RING.map(([y, z, x]): V3 => [(x - 0.5) / 1000, FACE_Z + z / 1000, -y / 1000]);
  const right = left.slice(1, -1).map(([x, y, z]): V3 => [x, y, -z]).reverse();
  return [...left, ...right, left[0]!];
}
/** A cap on the inner end of a motor: its radius, and how far in from the link's origin its face is. */
const CAPS = {
  // The knee's, on the inside of the thigh's lower end (left_hip_yaw_link.STL).
  knee: { link: "hip_yaw_link", joint: "knee_joint", r: 0.0368, inset: 0.0454 },
  // The elbow's, on the inside of the upper arm's lower end (left_shoulder_yaw_link.STL).
  elbow: { link: "shoulder_yaw_link", joint: "elbow_joint", r: 0.0289, inset: 0.0414 },
};

/** The walk: 0.8 s a cycle, each foot down 60% of it, 0.336 m a stride, so 0.7 m/s. */
export const G1_GAIT: Step = { period: 0.8, duty: 0.6, stride: 0.336, lift: 0.08 };

/** The figures' name for a URDF joint: left_hip_pitch_joint is left.hip.pitch. */
const NAME: Record<string, string> = { head_joint: "head", left_hand_palm_joint: "left.hand", right_hand_palm_joint: "right.hand" };
const figName = (j: string) => NAME[j] ?? j.replace(/_joint$/, "").replace(/_/g, ".");

export function g1(idle: boolean): Body {
  const mk = new Maker();
  const g = idle ? still(G1_GAIT) : G1_GAIT;
  const seed = idle ? STAND : WALK;
  const at = stance(seed);
  const phase = (t: number, side: number) => t / g.period + (side < 0 ? 0 : 0.5);
  // The pelvis rides highest over the planted foot at mid-stance and shifts sideways over it.
  const bob = (t: number) => (idle ? 0.003 : 0.009) * Math.cos(2 * TAU * (t / g.period - 0.3));
  const sway = (t: number) => -(idle ? 0.006 : 0.022) * Math.cos(TAU * (t / g.period - 0.3));

  /*
   * Each leg puts its ankle where the gait wants the foot, under a pelvis that bobs and sways over the planted one,
   * the sole flat on the floor or carried flat through the air, as Unitree's walking controller carries it.
   */
  const legs = new Map<string, (t: number) => number>();
  for (const side of [-1, 1] as const) {
    const axles = legAxles(side);
    let memo = NaN;
    let q = seed;
    const solve = (t: number) => {
      if (t !== memo) {
        memo = t;
        const [X, up] = foot(phase(t, side), g);
        const target: V3 = [at.x + X, SOLE + up - (at.height + bob(t)), side * at.out - sway(t)];
        q = legIK(axles, target, seed);
      }
      return q;
    };
    for (const [i, n] of LEG.entries()) legs.set(`${side < 0 ? "left" : "right"}_${n}_joint`, (t) => solve(t)[i]!);
  }
  // Arms swing against the legs, the elbows bent so the forearms hang a little forward; the waist turns the chest
  // against the swing of the hips.
  const swing = (t: number, side: number) => (idle ? 0.03 : 0.22) * Math.cos(TAU * (phase(t, side) - 0.04));
  const motion: Record<string, (t: number) => number> = {
    waist_yaw_joint: (t) => (idle ? 0.01 : 0.07) * Math.sin(TAU * phase(t, -1)),
    left_shoulder_pitch_joint: (t) => 0.05 + swing(t, -1),
    right_shoulder_pitch_joint: (t) => 0.05 + swing(t, 1),
    left_shoulder_roll_joint: () => 0.13,
    right_shoulder_roll_joint: () => -0.13,
    left_elbow_joint: (t) => 1.2 - 0.6 * swing(t, -1),
    right_elbow_joint: (t) => 1.2 - 0.6 * swing(t, 1),
  };

  const index = new Map<string, number>();
  index.set("pelvis", mk.add({ name: "base", parent: -1, at: [0, 0, 0], joint: "free", parts: meshes("pelvis") }));
  // A fixed child that is not a link of its own is drawn in its parent (the pelvis's cover), unless it is turned in
  // it: those are the depth camera's and the lidar's frames, which carry no mesh.
  for (const j of G1_JOINTS) {
    const parent = index.get(j.parent);
    if (parent === undefined) continue;
    if (j.type === "fixed" && !NAME[j.name]) {
      if (j.rpy.some(Boolean)) continue;
      mk.links[parent]!.parts.push(...meshes(j.child, fig(j.xyz)));
      continue;
    }
    const a = axle(j);
    const turn = legs.get(j.name) ?? motion[j.name] ?? (() => 0);
    const set = euler(a.set);
    index.set(
      j.child,
      mk.add({
        name: figName(j.name),
        parent,
        at: a.at,
        set: set.some((v) => Math.abs(v) > 1e-12) ? set : undefined,
        joint: j.type === "fixed" ? "fixed" : AXES[a.axis],
        turn: j.type === "fixed" ? undefined : (t) => a.sign * turn(t),
        parts: meshes(j.child),
      }),
    );
  }

  // The face: the glass behind the band, leaning back with it and narrowing to the chin; the ring of light; and the
  // light bar across the glass a quarter of the way down, under the depth camera's window.
  const head = mk.links[index.get("head_link")!]!;
  const bar = 0.0132;
  head.parts.push(
    { s: "hull", d: [0.004, 0.064, 0.088], p: [0.0405, FACE_Z, 0], r: [0, 0, FACE_LEAN], m: "gloss" },
    ...cable(faceRing(), 0.0015, "led"),
    { s: "ovoid", d: [0.0012, 0.0015, 0.031], p: [0.0425 - FACE_LEAN * bar + 0.0008, FACE_Z + bar, 0], r: [0, 0, FACE_LEAN], m: "led" },
    // The depth camera, in the brow where Unitree's d435 frame puts it, looking down through the top of the visor. It
    // is not drawn close up: it marks where the kitchen's robot sees from.
    { s: "ball", d: [0.004, 0.004, 0.004], p: sub3(fig(joint("d435_joint").xyz), fig(joint("head_joint").xyz)), m: "lens", coarse: true },
  );
  // The black caps on the inner ends of the knee and elbow motors.
  for (const side of [-1, 1] as const)
    for (const c of Object.values(CAPS)) {
      const name = side < 0 ? "left" : "right";
      const pivot = fig(joint(`${name}_${c.joint}`).xyz);
      mk.links[index.get(`${name}_${c.link}`)!]!.parts.push(cyl(c.r, 0.0016, [pivot[0], pivot[1], -side * (c.inset + 0.0004)], "graphite", "z"));
    }

  const speed = idle ? 0 : g.stride / (g.duty * g.period);
  return {
    links: mk.links,
    height: at.height,
    speed,
    base: (t) => ({ y: bob(t), z: sway(t) }),
    travel: idle ? undefined : (t) => ({ x: speed * t, z: 0, yaw: 0 }),
    cycle: g.period,
    size: 1.0,
  };
}

/** For tests: the leg solver and the stances. */
export const g1Legs = { legAxles, legFrames, legIK, WALK, STAND, SOLE, stance };

/* ---------- The physics card ---------- */

/**
 * Every link's frame in the pelvis's, URDF axes, at the URDF angles `q` gives by joint name (0 for any it leaves out):
 * the rotation and the origin.
 */
function urdfFrames(q: (joint: string) => number) {
  const out = new Map<string, { R: M3; p: V3 }>([["pelvis", { R: I3, p: [0, 0, 0] }]]);
  for (const j of G1_JOINTS) {
    const parent = out.get(j.parent);
    if (!parent) continue;
    const [roll, pitch, yaw] = j.rpy;
    let R = mul(parent.R, mul(about(2, yaw), mul(about(1, pitch), about(0, roll))));
    if (j.type === "revolute") {
      const a = j.axis!;
      const i = a.findIndex((v) => Math.abs(v) > 0.5) as 0 | 1 | 2;
      R = mul(R, about(i, Math.sign(a[i]) * q(j.name)));
    }
    out.set(j.child, { R, p: add3(parent.p, apply(parent.R, j.xyz)) });
  }
  return out;
}

export interface G1Card {
  id: "g1";
  badge: string;
  /** Unitree's own figure: 1320 mm standing, 450 mm across, 200 mm deep. */
  heightM: number;
  /** The URDF's links, weighed together. */
  massKg: number;
  /** Standing in Unitree's default pose, from the floor point under the pelvis: forward, up, right. */
  centreOfMassM: V3;
  /** Yaw inertia about the vertical through the centre of mass, standing, from the links' own inertias. */
  inertiaYaw: number;
  /** The figure's walk, and the speed Unitree gives for the robot. */
  nominalSpeed: number;
  maxSpeed: number;
  /** Each actuated joint's limit from the URDF, by the body's link name: peak torque N·m, speed rad/s. */
  joints: Record<string, { effort: number; velocity: number }>;
  /** Unitree's pack: 13 lithium cells in series, 9000 mAh, about two hours a charge. */
  battery: { cells: number; mAh: number; hours: number };
  sensors: string[];
}

/**
 * Computed here, as the module loads, from the URDF alone: nothing in it may use the kit (see the head of the file).
 * Unitree's default standing pose bends the legs as STAND does and lets the arms hang.
 */
function card(): G1Card {
  const legs = new Map<string, number>(([-1, 1] as const).flatMap((s) => LEG.map((n, i) => [`${s < 0 ? "left" : "right"}_${n}_joint`, STAND[i]!] as const)));
  const world = urdfFrames((name) => legs.get(name) ?? 0);
  const height = stance(STAND).height;
  let mass = 0;
  const c: V3 = [0, 0, 0];
  const placed: { m: number; at: V3; izz: number }[] = [];
  for (const [name, f] of world) {
    const l = G1_LINKS[name];
    if (!l || !l.mass) continue;
    const at = add3(f.p, apply(f.R, l.com));
    // The vertical component of the link's inertia turned into the pelvis's frame: (R·I·Rᵀ)zz.
    const [xx, xy, xz, yy, yz, zz] = l.inertia;
    const r: V3 = [f.R[6], f.R[7], f.R[8]];
    const izz = r[0] * r[0] * xx + r[1] * r[1] * yy + r[2] * r[2] * zz + 2 * (r[0] * r[1] * xy + r[0] * r[2] * xz + r[1] * r[2] * yz);
    placed.push({ m: l.mass, at, izz });
    mass += l.mass;
    for (let k = 0; k < 3; k++) c[k]! += l.mass * at[k]!;
  }
  const com: V3 = [c[0] / mass, c[1] / mass, c[2] / mass];
  const inertiaYaw = placed.reduce((s, p) => s + p.izz + p.m * ((p.at[0] - com[0]) ** 2 + (p.at[1] - com[1]) ** 2), 0);
  const joints: G1Card["joints"] = {};
  for (const j of G1_JOINTS) if (j.type === "revolute" && j.limit) joints[figName(j.name)] = { effort: j.limit.effort, velocity: j.limit.velocity };
  return {
    id: "g1",
    badge: "G1",
    heightM: 1.32,
    massKg: mass,
    centreOfMassM: [com[0], com[2] + height, -com[1]],
    inertiaYaw,
    nominalSpeed: G1_GAIT.stride / (G1_GAIT.duty * G1_GAIT.period),
    maxSpeed: 2,
    joints,
    battery: { cells: 13, mAh: 9000, hours: 2 },
    sensors: ["Intel RealSense D435i depth camera", "Livox MID-360 lidar"],
  };
}
export const g1Card: G1Card = card();
