/**
 * URDF for each kitchen robot, for FrankenSim's importer (`fs_mbd_material::robot_import::import_urdf_str`) inside
 * `apps/kitchen_world_wasm`. The world imports the robot with a floating root and steps it with FrankenSim's
 * articulated dynamics and contact.
 *
 * - G1: Unitree's own URDF values, as `figures/g1_model.ts` bakes them (joint frames, axes, limits, efforts,
 *   velocities, link masses, centres of mass and inertia tensors). Collision: one enclosing hull per original STL.
 * - Optimus and the quad-arm: the figures' link trees (frames, joint axes), with the same collision solids the
 *   kitchen's contact layer uses (`bodyLinkShapes`). Masses and inertias are estimates, named below.
 *
 * Shapes URDF cannot state (frustums, ellipsoids, hulls) are emitted as `<mesh filename="hull:<robot>:<n>"/>` with
 * their points in `hulls`, in the link's URDF frame; the world builds a FrankenSim `ConvexHull` from them.
 *
 * Axes: the figures use x forward, y up, z right; URDF x forward, y left, z up. A figure vector v is C·v in URDF.
 */
import { makers, type Body, type Link } from "../figures/bodies";
import { G1_HULLS, G1_JOINTS, G1_LINKS } from "../figures/g1_model";
import { optimusCard } from "../figures/optimus";
import { QUAD_ARM } from "../figures/quad-arm";
import { bodyLinkShapes, type SolidShape } from "./spatial_contacts";

type V3 = [number, number, number];
type M3 = [number, number, number, number, number, number, number, number, number];

export interface RobotUrdf {
  id: string;
  urdf: string;
  /** Convex point sets by mesh filename, in their link's URDF frame. */
  hulls: Record<string, V3[]>;
  /** Total mass [kg]. */
  massKg: number;
}

const C: M3 = [1, 0, 0, 0, 0, -1, 0, 1, 0];
const mul = (a: M3, b: M3): M3 => {
  const e = (i: number, j: number) => a[3 * i]! * b[j]! + a[3 * i + 1]! * b[3 + j]! + a[3 * i + 2]! * b[6 + j]!;
  return [e(0, 0), e(0, 1), e(0, 2), e(1, 0), e(1, 1), e(1, 2), e(2, 0), e(2, 1), e(2, 2)];
};
const tr = (a: M3): M3 => [a[0], a[3], a[6], a[1], a[4], a[7], a[2], a[5], a[8]];
const apply = (m: M3, v: V3): V3 => [
  m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
  m[3] * v[0] + m[4] * v[1] + m[5] * v[2],
  m[6] * v[0] + m[7] * v[1] + m[8] * v[2],
];
const toUrdf = (v: V3): V3 => apply(C, v);
const rotToUrdf = (r: M3): M3 => mul(mul(C, r), tr(C));
const rx = (a: number): M3 => [1, 0, 0, 0, Math.cos(a), -Math.sin(a), 0, Math.sin(a), Math.cos(a)];
const ry = (a: number): M3 => [Math.cos(a), 0, Math.sin(a), 0, 1, 0, -Math.sin(a), 0, Math.cos(a)];
const rz = (a: number): M3 => [Math.cos(a), -Math.sin(a), 0, Math.sin(a), Math.cos(a), 0, 0, 0, 1];
/** three.js Euler, order XYZ (intrinsic): Rx·Ry·Rz. */
const eulerXYZ = (e: V3): M3 => mul(mul(rx(e[0]), ry(e[1])), rz(e[2]));
/** Quaternion [x, y, z, w] to a matrix. */
const quatM = (q: readonly number[]): M3 => {
  const [x, y, z, w] = q as [number, number, number, number];
  return [
    1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w),
    2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w),
    2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y),
  ];
};
/** URDF rpy (R = Rz(yaw)·Ry(pitch)·Rx(roll)) of a rotation matrix. */
const rpyOf = (m: M3): V3 => {
  const pitch = Math.asin(Math.max(-1, Math.min(1, -m[6])));
  if (Math.abs(m[6]) > 0.999999) return [Math.atan2(-m[5], m[4]), pitch, 0];
  return [Math.atan2(m[7], m[8]), pitch, Math.atan2(m[3], m[0])];
};
/** Rotation taking z onto unit direction d. */
const zTo = (d: V3): M3 => {
  const n = Math.hypot(...d);
  const z: V3 = [d[0] / n, d[1] / n, d[2] / n];
  const a: V3 = Math.abs(z[0]) < 0.9 ? [1, 0, 0] : [0, 1, 0];
  const x0: V3 = [a[1] * z[2] - a[2] * z[1], a[2] * z[0] - a[0] * z[2], a[0] * z[1] - a[1] * z[0]];
  const xn = Math.hypot(...x0);
  const x: V3 = [x0[0] / xn, x0[1] / xn, x0[2] / xn];
  const y: V3 = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
  return [x[0], y[0], z[0], x[1], y[1], z[1], x[2], y[2], z[2]];
};
const f = (n: number) => (Math.abs(n) < 1e-12 ? "0" : Number(n.toPrecision(9)).toString());
const vs = (v: readonly number[]) => v.map(f).join(" ");
const origin = (xyz: V3, rpy: V3 = [0, 0, 0]) => `<origin xyz="${vs(xyz)}" rpy="${vs(rpy)}"/>`;

interface Inertial { mass: number; com: V3; inertia: [number, number, number, number, number, number] }
const inertialXml = (i: Inertial) =>
  `<inertial>${origin(i.com)}<mass value="${f(i.mass)}"/><inertia ixx="${f(i.inertia[0])}" ixy="${f(i.inertia[1])}" ixz="${f(i.inertia[2])}" iyy="${f(i.inertia[3])}" iyz="${f(i.inertia[4])}" izz="${f(i.inertia[5])}"/></inertial>`;

/** One link-local collision mesh. The origin is already included in the points. */
function hullXml(robot: string, hulls: RobotUrdf["hulls"], vertices: V3[]): string {
  const name = `hull:${robot}:${Object.keys(hulls).length}`;
  hulls[name] = vertices;
  return `<collision>${origin([0, 0, 0])}<geometry><mesh filename="${name}"/></geometry></collision>`;
}

/** G1 from Unitree's URDF values. */
export function g1Urdf(): RobotUrdf {
  const parts: string[] = [];
  const hulls: RobotUrdf["hulls"] = {};
  for (const link of Object.values(G1_LINKS)) {
    const collisions = link.meshes.map(({ file }) => {
      const hull = G1_HULLS[file];
      if (!hull) throw new Error(`No G1 collision hull for ${file}`);
      return hullXml("g1", hulls, hull);
    });
    parts.push(`<link name="${link.name}">${inertialXml({ mass: link.mass, com: link.com as V3, inertia: link.inertia })}${collisions.join("")}</link>`);
  }
  for (const j of G1_JOINTS) {
    const limit = j.limit ? `<limit lower="${f(j.limit.lower)}" upper="${f(j.limit.upper)}" effort="${f(j.limit.effort)}" velocity="${f(j.limit.velocity)}"/>` : "";
    const axis = j.axis ? `<axis xyz="${vs(j.axis)}"/>` : "";
    parts.push(`<joint name="${j.name}" type="${j.type}"><parent link="${j.parent}"/><child link="${j.child}"/>${origin(j.xyz as V3, j.rpy as V3)}${axis}${limit}</joint>`);
  }
  const massKg = Object.values(G1_LINKS).reduce((m, l) => m + l.mass, 0);
  return { id: "g1", urdf: `<robot name="g1">${parts.join("")}</robot>`, hulls, massKg };
}

/** 26 directions: the axes, the edge diagonals and the corner diagonals of a cube. */
const SUPPORT_DIRS: V3[] = (() => {
  const d: V3[] = [];
  for (const x of [-1, 0, 1]) for (const y of [-1, 0, 1]) for (const z of [-1, 0, 1]) if (x || y || z) d.push([x, y, z]);
  return d;
})();
/**
 * A hull's support points along SUPPORT_DIRS: at most 26 points spanning its extremes. Contact queries cost in the
 * hull's vertex count; the dense shells of the figures carry thousands of points that change no contact visibly.
 */
const reduceHull = (pts: V3[]): V3[] => {
  if (pts.length <= 26) return pts;
  const keep = new Set<number>();
  for (const d of SUPPORT_DIRS) {
    let best = 0, bestDot = -Infinity;
    pts.forEach((p, i) => { const s = p[0] * d[0] + p[1] * d[1] + p[2] * d[2]; if (s > bestDot) { bestDot = s; best = i; } });
    keep.add(best);
  }
  return [...keep].map((i) => pts[i]!);
};

function shapeXml(robot: string, shape: SolidShape, hulls: Record<string, V3[]>, points: V3[]): string[] {
  const mesh = (all: V3[]) => {
    const pts = reduceHull(all);
    points.push(...pts);
    return hullXml(robot, hulls, pts.map(toUrdf));
  };
  // A shape's own axes (its half extents, a cylinder's length along its local z) are R's columns in the figure link
  // frame, so in the URDF link frame they are C·R's. (C·R·Cᵀ, right for a joint between two figure frames, turned
  // every box and cylinder: a box's height and width were swapped, a cylinder lay 90° off its axis.)
  const frame = (c: V3, q?: readonly number[]) => origin(toUrdf(c), rpyOf(mul(C, q ? quatM(q) : quatM([0, 0, 0, 1]))));
  switch (shape.kind) {
    case "sphere":
      points.push([shape.c[0] - shape.r, shape.c[1] - shape.r, shape.c[2] - shape.r], [shape.c[0] + shape.r, shape.c[1] + shape.r, shape.c[2] + shape.r]);
      return [`<collision>${origin(toUrdf(shape.c as V3))}<geometry><sphere radius="${f(shape.r)}"/></geometry></collision>`];
    case "capsule": {
      const a = shape.a as V3, b = shape.b as V3, r = shape.r;
      points.push(a, b);
      const out = [a, b].map((p) => `<collision>${origin(toUrdf(p))}<geometry><sphere radius="${f(r)}"/></geometry></collision>`);
      const d: V3 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
      const len = Math.hypot(...d);
      if (len > 1e-6) {
        const mid: V3 = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2, (a[2] + b[2]) / 2];
        out.push(`<collision>${origin(toUrdf(mid), rpyOf(mul(C, zTo(d))))}<geometry><cylinder radius="${f(r)}" length="${f(len)}"/></geometry></collision>`);
      }
      return out;
    }
    case "box": {
      const h = shape.half as V3, R = shape.q ? quatM(shape.q) : quatM([0, 0, 0, 1]);
      for (const sx of [-1, 1]) for (const sy of [-1, 1]) for (const sz of [-1, 1]) {
        const p = apply(R, [sx * h[0], sy * h[1], sz * h[2]]);
        points.push([shape.c[0] + p[0], shape.c[1] + p[1], shape.c[2] + p[2]]);
      }
      return [`<collision>${frame(shape.c as V3, shape.q)}<geometry><box size="${vs([2 * h[0], 2 * h[1], 2 * h[2]])}"/></geometry></collision>`];
    }
    case "cylinder": {
      const R = shape.q ? quatM(shape.q) : quatM([0, 0, 0, 1]);
      const ring = (z: number, r: number): V3[] => Array.from({ length: 12 }, (_, k) => {
        const p = apply(R, [r * Math.cos(k * Math.PI / 6), r * Math.sin(k * Math.PI / 6), z]);
        return [shape.c[0] + p[0], shape.c[1] + p[1], shape.c[2] + p[2]] as V3;
      });
      const pts = [...ring(shape.halfHeight, shape.rTop), ...ring(-shape.halfHeight, shape.rBottom)];
      if (Math.abs(shape.rTop - shape.rBottom) <= 0.05 * Math.max(shape.rTop, shape.rBottom)) {
        points.push(...pts);
        return [`<collision>${frame(shape.c as V3, shape.q)}<geometry><cylinder radius="${f(Math.max(shape.rTop, shape.rBottom))}" length="${f(2 * shape.halfHeight)}"/></geometry></collision>`];
      }
      return [mesh(pts)];
    }
    case "ellipsoid": {
      const R = shape.q ? quatM(shape.q) : quatM([0, 0, 0, 1]);
      const pts: V3[] = [];
      for (let i = 0; i <= 4; i++) for (let j = 0; j < 8; j++) {
        const th = (i / 4) * Math.PI, ph = (j / 8) * 2 * Math.PI;
        const p = apply(R, [shape.half[0] * Math.sin(th) * Math.cos(ph), shape.half[1] * Math.sin(th) * Math.sin(ph), shape.half[2] * Math.cos(th)]);
        pts.push([shape.c[0] + p[0], shape.c[1] + p[1], shape.c[2] + p[2]]);
      }
      return [mesh(pts)];
    }
    case "hull":
      return [mesh(shape.points.map((p) => [...p] as V3))];
  }
}

/** A solid box's inertia about its centre, [ixx, ixy, ixz, iyy, iyz, izz]. */
const boxInertia = (m: number, s: V3): Inertial["inertia"] =>
  [m / 12 * (s[1] ** 2 + s[2] ** 2), 0, 0, m / 12 * (s[0] ** 2 + s[2] ** 2), 0, m / 12 * (s[0] ** 2 + s[1] ** 2)];

/**
 * A figure body as URDF. `massOf` gives each link's mass from its name and collision-box volume; a link's centre of
 * mass is its collision box's centre, and its inertia the solid box's (estimates).
 */
function figureUrdf(id: string, body: Body, massOf: (link: Link, volumeM3: number, totalVolumeM3: number) => number, effortOf: (link: Link) => number, extraCollisions?: (link: Link) => string[]): RobotUrdf {
  const hulls: Record<string, V3[]> = {};
  const boxes = body.links.map((link) => {
    const points: V3[] = [];
    const xml = [...bodyLinkShapes(link).flatMap((s) => shapeXml(id, s, hulls, points)), ...(extraCollisions?.(link) ?? [])];
    if (!points.length) return { xml, lo: [0, 0, 0] as V3, hi: [0, 0, 0] as V3, volume: 0 };
    const lo = [0, 1, 2].map((k) => Math.min(...points.map((p) => p[k]!))) as V3;
    const hi = [0, 1, 2].map((k) => Math.max(...points.map((p) => p[k]!))) as V3;
    return { xml, lo, hi, volume: (hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2]) };
  });
  const total = boxes.reduce((v, b) => v + b.volume, 0);
  let massKg = 0;
  const parts: string[] = [];
  body.links.forEach((link, i) => {
    const b = boxes[i]!;
    // A link with no solid (a joint housing drawn as fine detail only) still needs a positive mass: 50 g (estimate).
    const mass = Math.max(0.05, massOf(link, b.volume, total));
    massKg += mass;
    const sizeFig: V3 = [Math.max(0.02, b.hi[0] - b.lo[0]), Math.max(0.02, b.hi[1] - b.lo[1]), Math.max(0.02, b.hi[2] - b.lo[2])];
    const com = toUrdf([(b.lo[0] + b.hi[0]) / 2, (b.lo[1] + b.hi[1]) / 2, (b.lo[2] + b.hi[2]) / 2]);
    const inertia = boxInertia(mass, [sizeFig[0], sizeFig[2], sizeFig[1]]);
    parts.push(`<link name="${link.name}">${inertialXml({ mass, com, inertia })}${b.xml.join("")}</link>`);
    if (link.parent < 0) return;
    const parent = body.links[link.parent]!;
    const rpy = rpyOf(rotToUrdf(eulerXYZ((link.set ?? [0, 0, 0]) as V3)));
    const at = toUrdf(link.at as V3);
    if (link.joint === "fixed" || link.joint === "free") {
      parts.push(`<joint name="${link.name}" type="fixed"><parent link="${parent.name}"/><child link="${link.name}"/>${origin(at, rpy)}</joint>`);
      return;
    }
    const axis = toUrdf(link.joint === "x" ? [1, 0, 0] : link.joint === "y" ? [0, 1, 0] : [0, 0, 1]);
    // Range: the figures' own motion stays well inside ±150° on every joint (estimate; the kitchen's stance and grip
    // drives clamp tighter operating bands themselves).
    // The arm-dog's jaw travels from closed to fully open (`figures/quad-arm.ts` jawAngle: 0 to π/2), as its hinge stops.
    const [lower, upper] = link.name === "arm.jaw" ? [0, Math.PI / 2] : [-2.618, 2.618];
    parts.push(`<joint name="${link.name}" type="revolute"><parent link="${parent.name}"/><child link="${link.name}"/>${origin(at, rpy)}<axis xyz="${vs(axis)}"/><limit lower="${f(lower)}" upper="${f(upper)}" effort="${f(effortOf(link))}" velocity="12"/></joint>`);
  });
  return { id, urdf: `<robot name="${id}">${parts.join("")}</robot>`, hulls, massKg };
}

/** Optimus segment masses (optimus.ts SEGMENTS) by the figure link that carries each segment. */
const OPTIMUS_SEGMENT_LINK: Record<string, string> = {
  head: "head", neck: "neck.pitch", torso: "waist.pitch", pelvis: "base",
  upper_arm: "shoulder.yaw", forearm: "forearm.roll", hand: "wrist.yaw",
  thigh: "hip.pitch", shin: "knee", foot: "ankle.roll",
};
/**
 * Joint efforts from Tesla's actuator classes (AI Day 2022). A linear actuator's force acts through its lever: 50 mm
 * at the hip, knee and ankle, 40 mm at the elbow and wrist (estimates). Hand joints: 2 N·m (estimate).
 */
function optimusEffort(link: Link): number {
  const key = Object.keys(optimusCard.joints).find((k) => link.name === k || link.name.endsWith(k.replace("*", "")));
  if (!key) return 2;
  const cls = optimusCard.actuators[optimusCard.joints[key]!]!;
  if (cls.kind === "rotary") return cls.rated;
  return cls.rated * (/elbow|wrist/.test(link.name) ? 0.04 : 0.05);
}

export function optimusUrdf(): RobotUrdf {
  const segments = (optimusCard as unknown as { segments: { name: string; massKg: number }[] }).segments;
  const assigned = new Map<string, number>();
  for (const s of segments) {
    const [side, part] = s.name.includes(".") ? s.name.split(".") as [string, string] : ["", s.name];
    const link = OPTIMUS_SEGMENT_LINK[part];
    if (link) assigned.set(side ? `${side}.${link}` : link, s.massKg);
  }
  return figureUrdf("optimus", makers["optimus"]!(), (link) => assigned.get(link.name) ?? 0.05, optimusEffort, optimusSole);
}

/**
 * A flat sole under each Optimus foot, as the real robot's foot has: a 0.19 × 0.09 m box, 2 cm deep, its underside at
 * the drawn foot's lowest point (z = -0.092 in the ankle-roll frame) and spanning the foot's length (x -0.065 to
 * 0.125). The drawn foot is a convex hull of a curved sole that touches flat ground along one fore-aft line, which left
 * the robot no sideways ankle control on one foot. Collision only: the foot's mass and inertia are unchanged.
 */
function optimusSole(link: Link): string[] {
  if (!/(^|\.)ankle\.roll$/.test(link.name)) return [];
  return [`<collision><origin xyz="0.03 0 -0.082" rpy="0 0 0"/><geometry><box size="0.19 0.09 0.02"/></geometry></collision>`];
}

/**
 * The quad-arm: 32 kg in all (`QUAD_ARM.massKg`), of which the arm and gripper take 8 kg. Each part's mass is
 * shared over its links by collision-box volume (estimate). Leg joints 48 N·m, arm joints 30 N·m (estimates for a
 * 24 kg trotter and an 8 kg arm).
 */
export function quadArmUrdf(): RobotUrdf {
  const body = makers["quad-arm"]!();
  const isArm = (l: Link) => l.name.startsWith("arm.");
  const vol = (arm: boolean) => body.links.filter((l) => isArm(l) === arm).reduce((v, l) => {
    const pts: V3[] = [];
    bodyLinkShapes(l).forEach((s) => shapeXml("probe", s, {}, pts));
    if (!pts.length) return v;
    const lo = [0, 1, 2].map((k) => Math.min(...pts.map((p) => p[k]!)));
    const hi = [0, 1, 2].map((k) => Math.max(...pts.map((p) => p[k]!)));
    return v + (hi[0]! - lo[0]!) * (hi[1]! - lo[1]!) * (hi[2]! - lo[2]!);
  }, 0);
  const armVol = vol(true), legVol = vol(false);
  return figureUrdf("quad-arm", body,
    (link, v) => isArm(link) ? QUAD_ARM.armMassKg * v / armVol : (QUAD_ARM.massKg - QUAD_ARM.armMassKg) * v / legVol,
    (link) => isArm(link) ? 30 : 48);
}

export const robotUrdfs = (): Record<string, RobotUrdf> => ({ g1: g1Urdf(), optimus: optimusUrdf(), "quad-arm": quadArmUrdf() });
