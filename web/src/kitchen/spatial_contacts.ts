/**
 * Continuous 3D solid contact for the kitchen: staff bodies, posed robot links, fixtures and carried vessels.
 *
 * A proposed step for every moving agent is resolved here before it enters the scene. All proposals of one
 * `resolve` move at the same time. Large motor or chassis turns are sampled through their joint hierarchy. Between
 * samples each solid translates and rotates rigidly; conservative advancement on its GJK distance finds the first
 * contact. Yielding parties stop in time order, then sweep any remaining root translation along the contact normals.
 *
 * Frame: the kitchen (Blender) world, x and y on the floor, z up, metres, the frame of `RobotPacket.pose_blender_m`
 * and of the fixture manifest. A three.js world point (x, y, z) is the kitchen point (x, -z, y).
 */
import {type BufferGeometry, InstancedMesh, Matrix4, Mesh, Object3D, Quaternion, Vector3, Euler} from 'three';
import {ConvexHull} from 'three/addons/math/ConvexHull.js';
import type {Link, Part} from '../figures/bodies';
import {isMesh, isOptimusShell, rounding} from '../figures/bodies';
import {isShoulderTrim, shoulderCollisionPieces} from '../figures/optimus-socket';
import {solid} from '../figures/three-kit';
import type {ArchetypePhysicsSpec} from './frankensim_physics';

export type Vec3 = [number, number, number];
/** Unit quaternion [x, y, z, w], the order `lie_fleet` uses. */
export type Quat = [number, number, number, number];
export interface RigidPose {
  p: Vec3;
  q: Quat;
}

/** A convex solid, in its link frame for agents and in the world frame for fixtures. Cylinders lie along local z. */
export type SolidShape =
  | {kind: 'sphere'; c: Vec3; r: number}
  | {kind: 'capsule'; a: Vec3; b: Vec3; r: number}
  | {kind: 'box'; c: Vec3; q?: Quat; half: Vec3; r?: number}
  | {kind: 'cylinder'; c: Vec3; q?: Quat; halfHeight: number; rTop: number; rBottom: number}
  | {kind: 'ellipsoid'; c: Vec3; q?: Quat; half: Vec3}
  | {kind: 'hull'; points: Vec3[]; r?: number};

export type ContactAgentKind = 'human' | 'robot' | 'vessel' | 'kinematic';
export interface ContactLinkDef {
  id: string;
  shapes: SolidShape[];
  /** Rigid body and its parent. A robot link with no joint record is a separate collidable body. */
  joint?: { body: string; parent: string | null };
}
export interface ContactAgentDef {
  id: string;
  kind: ContactAgentKind;
  links: ContactLinkDef[];
  /** Specific CAD solids interlocked at a compound joint in its assembled pose. */
  bearings?: Array<[string, number, string, number]>;
  /** CAD frame hierarchy, including intermediate axes without solids, in parent-before-child order. */
  frames?: readonly {id: string; parent: number}[];
  /** `kinematic` agents are never clipped: the others yield to them. Defaults to `kinematic` for that kind. */
  authority?: 'yield' | 'kinematic';
  /** Keep slides on the floor plane. Defaults to true for humans and robots. */
  planar?: boolean;
}
export interface LinkMotion {
  from: RigidPose;
  to: RigidPose;
}
export interface AgentProposal {
  id: string;
  root: LinkMotion;
  /** World poses of the registered links at both ends of the step. A missing link follows the root rigidly. */
  links: Record<string, LinkMotion>;
  /**
   * World poses of carried vessels at both ends. A vessel id the world does not know is registered from `shapes` (in
   * the vessel frame) and attached to this agent. A vessel attached without a link offset that a later proposal of its
   * carrier leaves out is set down where it was last held.
   */
  carried?: Record<string, LinkMotion & {shapes?: SolidShape[]}>;
}
export interface ContactSide {
  agent?: string;
  link?: string;
  fixture?: string;
  node?: string;
  /** Index of the solid within its link's shapes, or within its fixture (see `fixtureSolids`). */
  shape: number;
  /** The hinge mount whose bearing region holds this fixture solid (see `allowHingeMount`). */
  mount?: string;
}
/** Picks solids by owner: every field given must match. */
export interface PairSelector {
  agent?: string;
  link?: string;
  fixture?: string;
  node?: string;
  /**
   * One solid, or several: its index within the link's `shapes` (see `bodyLinkShapeIndices`, `solidsNear`), or within
   * the fixture as `fixtureSolids` lists it and as `ContactSide.shape` reports it.
   */
  shape?: number | readonly number[];
  /** Fixture solids inside a hinge mount's bearing region, by the id `allowHingeMount` returned. */
  mount?: string;
}
/**
 * A hinge's bearing region: a prism around the hinge axis whose cross-section is a regular octagon with apothem
 * `radius_m` (so it holds the cylinder of that radius and reaches 1.083 times as far at its corners).
 */
export interface HingeMount {
  /** A point on the hinge axis in the kitchen frame; [x, y] for a vertical axis. */
  pivot: Vec3 | [number, number];
  /** Direction of the axis. Default +z. */
  axis?: Vec3;
  radius_m: number;
  /** Only the parent's solids from this mesh node. */
  node?: string;
}
export interface ContactPoint {
  a: ContactSide;
  b: ContactSide;
  /** Fraction of the step at first touch, in the pass that found it. */
  toi: number;
  /** 0: the proposal, 1 and up: the slide passes. */
  pass: number;
  point: Vec3;
  /** Unit normal from b toward a. */
  normal: Vec3;
  /** Signed gap at the reported witness; a rejected sweep can precede the final pose. */
  gap_m: number;
  /** Signed distance of this self-contact pair after the service commits its final fitted pose. */
  committed_gap_m?: number;
  /** The pair already overlapped at the start of the step, deeper than the skin allows (or its give, if compliant). */
  penetrating?: boolean;
  /** A compliant pair (`allowCompliantContact`): a negative gap down to its give is the press, not a fault. */
  compliant?: boolean;
}
/** A fixture solid holding up a vessel solid (see `SpatialContactWorld.restingSupport`). */
export interface RestingSupport {
  /** The vessel's solid: its agent, link and shape index. */
  a: ContactSide;
  /** The fixture's solid. */
  b: ContactSide;
  /** Surface gap at the queried pose: clearance above the fixture, or (negative) how far the vessel sits into it. */
  gap_m: number;
  /** Contact normal from the fixture toward the vessel. */
  normal: Vec3;
  /** Midway between the nearest points. */
  point: Vec3;
}
export interface AgentResolution {
  id: string;
  /** Share of the proposed articulation that was executed. Re-pose the rig at this phase. */
  fraction: number;
  root: RigidPose;
  links: Record<string, RigidPose>;
  carried: Record<string, RigidPose>;
  /** Translation added by the slide passes. */
  slide: Vec3;
  slid: boolean;
  /**
   * Compliant pairs (`allowCompliantContact`) of this agent's solids that touch at the accepted poses, gap at most the
   * skin, pressing or not, carried loads included. `toi` is 1. Only a press past the give blocks, in `contacts`.
   */
  touches: ContactPoint[];
  contacts: ContactPoint[];
}
export interface ContactStats {
  staticSolids: number;
  bodies: number;
  staticPairs: number;
  dynamicPairs: number;
  gjkCalls: number;
  events: number;
  passes: number;
  maxLinkRotation_rad: number;
  ms: number;
}
export interface FrameResolution {
  agents: Map<string, AgentResolution>;
  contacts: ContactPoint[];
  stats: ContactStats;
}
export interface SpatialContactOptions {
  /** Gap kept at first touch. */
  skin_m?: number;
  /** Gap below which a pair already in contact may come no closer. */
  floor_m?: number;
  slideIterations?: number;
  /** Plan-view cell of the static grid. */
  cell_m?: number;
  /**
   * Carried vessels also collide with their own carrier's solids, under the same exemptions and compliant pairs as
   * any other contact. A solid the carrier holds still relative to the vessel over the step is not swept against it.
   * Defaults to false for other links. Kitchen staff torsos always meet their loads.
   * Individual carriers can opt in for every link with `sweepCarried`.
   */
  carrierContact?: boolean;
}

const IDQ: Quat = [0, 0, 0, 1];
const ZERO: Vec3 = [0, 0, 0];

/* ---------- Quaternion and vector arithmetic ---------- */

function qMul(a: Quat, b: Quat): Quat {
  return [
    a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
    a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
    a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
    a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
  ];
}
function qNorm(q: Quat): Quat {
  const n = Math.hypot(q[0], q[1], q[2], q[3]) || 1;
  return [q[0] / n, q[1] / n, q[2] / n, q[3] / n];
}
/** Rotate (x, y, z) by q, writing into out[o..o+2]. */
function qRot(q: Quat, x: number, y: number, z: number, out: number[] | Float64Array, o = 0) {
  const qx = q[0], qy = q[1], qz = q[2], qw = q[3];
  const tx = 2 * (qy * z - qz * y), ty = 2 * (qz * x - qx * z), tz = 2 * (qx * y - qy * x);
  out[o] = x + qw * tx + qy * tz - qz * ty;
  out[o + 1] = y + qw * ty + qz * tx - qx * tz;
  out[o + 2] = z + qw * tz + qx * ty - qy * tx;
}
/** Rotate by the inverse of q. */
function qRotInv(q: Quat, x: number, y: number, z: number, out: number[] | Float64Array, o = 0) {
  const qx = -q[0], qy = -q[1], qz = -q[2], qw = q[3];
  const tx = 2 * (qy * z - qz * y), ty = 2 * (qz * x - qx * z), tz = 2 * (qx * y - qy * x);
  out[o] = x + qw * tx + qy * tz - qz * ty;
  out[o + 1] = y + qw * ty + qz * tx - qx * tz;
  out[o + 2] = z + qw * tz + qx * ty - qy * tx;
}
/** Rotation angle from a to b along the shorter way, in [0, pi]. */
export function quatAngle(a: Quat, b: Quat): number {
  const dot = quatDot(a, b);
  if (Math.abs(dot) > nlerpCosine) {
    // Near identity the unit-quaternion chord retains small rotations that acos(dot) loses to rounding.
    const sign = dot < 0 ? -1 : 1;
    const x = a[0] - sign * b[0], y = a[1] - sign * b[1], z = a[2] - sign * b[2], w = a[3] - sign * b[3];
    return 4 * Math.asin(Math.sqrt(x*x + y*y + z*z + w*w) / 2);
  }
  return 2 * Math.acos(Math.abs(dot));
}
function quatDot(a: Quat, b: Quat) {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
}
/** At exactly half a turn either path is shortest. Choose its axis consistently for q and −q. */
function shortestTurnSign(a: Quat, b: Quat, dot: number) {
  if (dot !== 0) return dot < 0 ? -1 : 1;
  const relative = qMul(b, [-a[0], -a[1], -a[2], a[3]]);
  return (relative[0] || relative[1] || relative[2]) < 0 ? -1 : 1;
}
const nlerpCosine = 0.9999995;
const nlerpAngle = 2 * Math.acos(nlerpCosine);
function qSlerp(a: Quat, b: Quat, t: number, out: Quat) {
  let bx = b[0], by = b[1], bz = b[2], bw = b[3];
  let cos = quatDot(a, b);
  if (shortestTurnSign(a, b, cos) < 0) {
    cos = -cos;
    bx = -bx; by = -by; bz = -bz; bw = -bw;
  }
  let k0: number, k1: number;
  if (cos > nlerpCosine) {
    k0 = 1 - t;
    k1 = t;
  } else {
    const th = Math.acos(cos), s = Math.sin(th);
    k0 = Math.sin((1 - t) * th) / s;
    k1 = Math.sin(t * th) / s;
  }
  out[0] = k0 * a[0] + k1 * bx;
  out[1] = k0 * a[1] + k1 * by;
  out[2] = k0 * a[2] + k1 * bz;
  out[3] = k0 * a[3] + k1 * bw;
  const n = Math.hypot(out[0], out[1], out[2], out[3]) || 1;
  out[0] /= n; out[1] /= n; out[2] /= n; out[3] /= n;
}
export function quatFromYaw(yaw: number): Quat {
  return [0, 0, Math.sin(yaw / 2), Math.cos(yaw / 2)];
}
/** The smallest rotation taking unit vector u to unit vector v. */
export function quatBetween(u: Vec3, v: Vec3): Quat {
  const d = u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
  if (d < -0.999999) {
    // Half a turn about any axis normal to u.
    const ax: Vec3 = Math.abs(u[0]) < 0.9 ? [0, -u[2], u[1]] : [-u[1], u[0], 0];
    const n = Math.hypot(...ax);
    return [ax[0] / n, ax[1] / n, ax[2] / n, 0];
  }
  return qNorm([u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0], 1 + d]);
}
export function composePose(a: RigidPose, b: RigidPose): RigidPose {
  const p: number[] = [0, 0, 0];
  qRot(a.q, b.p[0], b.p[1], b.p[2], p);
  return {p: [a.p[0] + p[0]!, a.p[1] + p[1]!, a.p[2] + p[2]!], q: qNorm(qMul(a.q, b.q))};
}
export function invertPose(a: RigidPose): RigidPose {
  const p: number[] = [0, 0, 0];
  qRotInv(a.q, -a.p[0], -a.p[1], -a.p[2], p);
  return {p: [p[0]!, p[1]!, p[2]!], q: [-a.q[0], -a.q[1], -a.q[2], a.q[3]]};
}
/** Pose at fraction t of a rigid motion: position lerped, rotation slerped. */
export function interpolatePose(m: LinkMotion, t: number): RigidPose {
  const q: Quat = [0, 0, 0, 1];
  qSlerp(m.from.q, m.to.q, t, q);
  const a = m.from.p, b = m.to.p;
  return {p: [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t], q};
}
export function transformPoint(pose: RigidPose, v: Vec3): Vec3 {
  const out: number[] = [0, 0, 0];
  qRot(pose.q, v[0], v[1], v[2], out);
  return [out[0]! + pose.p[0], out[1]! + pose.p[1], out[2]! + pose.p[2]];
}

/* ---------- Convex solids: support mappings ---------- */

const K_POINT = 0, K_SEGMENT = 1, K_BOX = 2, K_CYL = 3, K_ELLIPSOID = 4, K_HULL = 5;

interface Convex {
  kind: number;
  c: Vec3;
  q: Quat | null;
  /** Segment ends, box half sizes, ellipsoid half sizes. */
  a: Vec3;
  b: Vec3;
  /** Cylinder half height and end radii. */
  hh: number;
  rTop: number;
  rBot: number;
  pts: Float64Array | null;
  hullEdges?: number[][];
  supportVertex?: number;
  hullBounds?: {center: Vec3; half: Vec3};
  /** Inflation of the core. */
  radius: number;
  /** Bounding sphere of the inflated solid in the owner frame. */
  bc: Vec3;
  br: number;
}

function compileShape(s: SolidShape): Convex {
  const base: Convex = {
    kind: K_POINT, c: [0, 0, 0], q: null, a: [0, 0, 0], b: [0, 0, 0], hh: 0, rTop: 0, rBot: 0, pts: null,
    radius: 0, bc: [0, 0, 0], br: 0,
  };
  const finite = (v: number) => {
    if (!Number.isFinite(v)) throw new Error(`spatial_contacts: non-finite ${s.kind} dimension`);
    return v;
  };
  const nonNeg = (v: number) => {
    if (!Number.isFinite(v) || v < 0) throw new Error(`spatial_contacts: invalid ${s.kind} radius ${v}`);
    return v;
  };
  const finiteVec = (v: Vec3): Vec3 => [finite(v[0]), finite(v[1]), finite(v[2])];
  const finiteQuat = (q: Quat | undefined): Quat | null => {
    if (!q) return null;
    const qq: Quat = [finite(q[0]), finite(q[1]), finite(q[2]), finite(q[3])];
    if (!(Math.hypot(qq[0], qq[1], qq[2], qq[3]) > 1e-12)) {
      throw new Error(`spatial_contacts: degenerate ${s.kind} quaternion`);
    }
    return qNorm(qq);
  };
  switch (s.kind) {
    case 'sphere':
      base.c = finiteVec(s.c);
      base.radius = nonNeg(s.r);
      base.bc = [...base.c];
      base.br = base.radius;
      break;
    case 'capsule': {
      base.kind = K_SEGMENT;
      base.a = finiteVec(s.a);
      base.b = finiteVec(s.b);
      base.radius = nonNeg(s.r);
      base.bc = [(base.a[0] + base.b[0]) / 2, (base.a[1] + base.b[1]) / 2, (base.a[2] + base.b[2]) / 2];
      base.br = Math.hypot(base.b[0] - base.a[0], base.b[1] - base.a[1], base.b[2] - base.a[2]) / 2 + base.radius;
      break;
    }
    case 'box':
      base.kind = K_BOX;
      base.c = finiteVec(s.c);
      base.q = finiteQuat(s.q);
      base.a = [Math.abs(finite(s.half[0])), Math.abs(finite(s.half[1])), Math.abs(finite(s.half[2]))];
      base.radius = nonNeg(s.r ?? 0);
      base.bc = [...base.c];
      base.br = Math.hypot(...base.a) + base.radius;
      break;
    case 'cylinder':
      base.kind = K_CYL;
      base.c = finiteVec(s.c);
      base.q = finiteQuat(s.q);
      base.hh = Math.abs(finite(s.halfHeight));
      base.rTop = Math.abs(finite(s.rTop));
      base.rBot = Math.abs(finite(s.rBottom));
      base.bc = [...base.c];
      base.br = Math.hypot(base.hh, Math.max(base.rTop, base.rBot));
      break;
    case 'ellipsoid':
      base.kind = K_ELLIPSOID;
      base.c = finiteVec(s.c);
      base.q = finiteQuat(s.q);
      base.a = [Math.abs(finite(s.half[0])), Math.abs(finite(s.half[1])), Math.abs(finite(s.half[2]))];
      base.bc = [...base.c];
      base.br = Math.max(...base.a);
      break;
    case 'hull': {
      if (!s.points.length) throw new Error('spatial_contacts: empty hull');
      base.kind = K_HULL;
      const pts = new Float64Array(s.points.length * 3);
      let cx = 0, cy = 0, cz = 0;
      s.points.forEach((p, i) => {
        pts[3 * i] = finite(p[0]);
        pts[3 * i + 1] = finite(p[1]);
        pts[3 * i + 2] = finite(p[2]);
        cx += p[0]; cy += p[1]; cz += p[2];
      });
      const n = s.points.length;
      base.pts = pts;
      base.hullEdges = cadHullEdges.get(s);
      if (base.hullEdges) {
        const min: Vec3 = [Infinity, Infinity, Infinity], max: Vec3 = [-Infinity, -Infinity, -Infinity];
        for (const p of s.points) for (let j = 0; j < 3; j++) {
          min[j] = Math.min(min[j]!, p[j]!); max[j] = Math.max(max[j]!, p[j]!);
        }
        const center = min.map((v,j) => (v + max[j]!) / 2) as Vec3;
        base.hullBounds = {center, half: max.map((v,j) => v - center[j]!) as Vec3};
      }
      base.radius = nonNeg(s.r ?? 0);
      base.bc = [cx / n, cy / n, cz / n];
      let br = 0;
      for (let i = 0; i < n; i++) {
        br = Math.max(br, Math.hypot(pts[3 * i]! - base.bc[0], pts[3 * i + 1]! - base.bc[1], pts[3 * i + 2]! - base.bc[2]));
      }
      base.br = br + base.radius;
      break;
    }
  }
  return base;
}

const _sd: number[] = [0, 0, 0];
/** Support point scratch for the closing bound. */
const _bs: number[] = [0, 0, 0];
/** Support point of the core of `cv` in owner-frame direction d. */
function supportCore(cv: Convex, dx: number, dy: number, dz: number, out: number[], o: number) {
  switch (cv.kind) {
    case K_POINT:
      out[o] = cv.c[0]; out[o + 1] = cv.c[1]; out[o + 2] = cv.c[2];
      return;
    case K_SEGMENT: {
      const da = cv.a[0] * dx + cv.a[1] * dy + cv.a[2] * dz;
      const db = cv.b[0] * dx + cv.b[1] * dy + cv.b[2] * dz;
      const e = da >= db ? cv.a : cv.b;
      out[o] = e[0]; out[o + 1] = e[1]; out[o + 2] = e[2];
      return;
    }
    case K_HULL: {
      const pts = cv.pts!;
      // Concave fixtures contribute individual triangles. Preserve the first
      // vertex on a tie, just as in the general support scan below.
      if (pts.length === 9) {
        const a = pts[0]! * dx + pts[1]! * dy + pts[2]! * dz;
        const b = pts[3]! * dx + pts[4]! * dy + pts[5]! * dz;
        const c = pts[6]! * dx + pts[7]! * dy + pts[8]! * dz;
        const i = b > a ? (c > b ? 6 : 3) : (c > a ? 6 : 0);
        out[o] = pts[i]!; out[o + 1] = pts[i + 1]!; out[o + 2] = pts[i + 2]!;
        return;
      }
      let best = -Infinity, bi = 0;
      if (cv.hullEdges) {
        // For a convex polytope a linear support function attains a global
        // maximum wherever no incident edge ascends. Consecutive contact
        // directions commonly start on the same face of the factory mesh.
        let vertex = cv.supportVertex ?? 0;
        bi = 3 * vertex;
        best = pts[bi]! * dx + pts[bi + 1]! * dy + pts[bi + 2]! * dz;
        for (;;) {
          const previous = vertex;
          for (const adjacent of cv.hullEdges[previous]!) {
            const i = 3 * adjacent, v = pts[i]! * dx + pts[i + 1]! * dy + pts[i + 2]! * dz;
            if (v > best) { best = v; vertex = adjacent; }
          }
          if (previous === vertex) break;
        }
        cv.supportVertex = vertex;
        bi = 3 * vertex;
      } else {
        for (let i = 0; i < pts.length; i += 3) {
          const v = pts[i]! * dx + pts[i + 1]! * dy + pts[i + 2]! * dz;
          if (v > best) { best = v; bi = i; }
        }
      }
      out[o] = pts[bi]!; out[o + 1] = pts[bi + 1]!; out[o + 2] = pts[bi + 2]!;
      return;
    }
  }
  // Solids with their own frame: turn the direction into it.
  let lx = dx, ly = dy, lz = dz;
  if (cv.q) {
    qRotInv(cv.q, dx, dy, dz, _sd);
    lx = _sd[0]!; ly = _sd[1]!; lz = _sd[2]!;
  }
  let sx: number, sy: number, sz: number;
  if (cv.kind === K_BOX) {
    sx = lx >= 0 ? cv.a[0] : -cv.a[0];
    sy = ly >= 0 ? cv.a[1] : -cv.a[1];
    sz = lz >= 0 ? cv.a[2] : -cv.a[2];
  } else if (cv.kind === K_CYL) {
    const rad = Math.hypot(lx, ly);
    const ux = rad > 1e-12 ? lx / rad : 0, uy = rad > 1e-12 ? ly / rad : 0;
    const top = cv.rTop * rad + cv.hh * lz, bot = cv.rBot * rad - cv.hh * lz;
    if (top >= bot) {
      sx = cv.rTop * ux; sy = cv.rTop * uy; sz = cv.hh;
    } else {
      sx = cv.rBot * ux; sy = cv.rBot * uy; sz = -cv.hh;
    }
  } else {
    // Ellipsoid of half sizes h: support = H^2 d / |H d|.
    const hx = cv.a[0], hy = cv.a[1], hz = cv.a[2];
    const n = Math.hypot(hx * lx, hy * ly, hz * lz) || 1;
    sx = (hx * hx * lx) / n; sy = (hy * hy * ly) / n; sz = (hz * hz * lz) / n;
  }
  if (cv.q) {
    qRot(cv.q, sx, sy, sz, _sd);
    sx = _sd[0]!; sy = _sd[1]!; sz = _sd[2]!;
  }
  out[o] = cv.c[0] + sx; out[o + 1] = cv.c[1] + sy; out[o + 2] = cv.c[2] + sz;
}

const _ld: number[] = [0, 0, 0];
/** Support of the core in world direction d, for a solid placed at `pose` (null: already in world). */
function supportWorld(cv: Convex, pose: RigidPose | null, dx: number, dy: number, dz: number, out: number[], o: number) {
  if (!pose) {
    supportCore(cv, dx, dy, dz, out, o);
    return;
  }
  qRotInv(pose.q, dx, dy, dz, _ld);
  supportCore(cv, _ld[0]!, _ld[1]!, _ld[2]!, out, o);
  qRot(pose.q, out[o]!, out[o + 1]!, out[o + 2]!, out, o);
  out[o] = out[o]! + pose.p[0];
  out[o + 1] = out[o + 1]! + pose.p[1];
  out[o + 2] = out[o + 2]! + pose.p[2];
}

/** World AABB of the inflated solid at a pose: [minx, miny, minz, maxx, maxy, maxz]. */
function solidAabb(cv: Convex, pose: RigidPose | null, out: Float64Array, inflate = 0) {
  const r = cv.radius + inflate;
  if (cv.kind === K_BOX || cv.hullBounds) {
    // One transformed local bounding box covers the full CAD shell. GJK still
    // takes support on the original hull when the broad-phase boxes overlap.
    const center = cv.hullBounds?.center ?? cv.c, half = cv.hullBounds?.half ?? cv.a;
    const c = pose ? transformPoint(pose, center) : center;
    const q = pose && cv.q ? qMul(pose.q, cv.q) : pose?.q ?? cv.q;
    const x = q?.[0] ?? 0, y = q?.[1] ?? 0, z = q?.[2] ?? 0, w = q?.[3] ?? 1;
    const dx = Math.abs(1-2*(y*y+z*z))*half[0] + 2*Math.abs(x*y-z*w)*half[1] + 2*Math.abs(x*z+y*w)*half[2] + r;
    const dy = 2*Math.abs(x*y+z*w)*half[0] + Math.abs(1-2*(x*x+z*z))*half[1] + 2*Math.abs(y*z-x*w)*half[2] + r;
    const dz = 2*Math.abs(x*z-y*w)*half[0] + 2*Math.abs(y*z+x*w)*half[1] + Math.abs(1-2*(x*x+y*y))*half[2] + r;
    out[0] = c[0]-dx; out[1] = c[1]-dy; out[2] = c[2]-dz;
    out[3] = c[0]+dx; out[4] = c[1]+dy; out[5] = c[2]+dz;
    return;
  }
  if (cv.kind === K_POINT || cv.kind === K_SEGMENT) {
    const first = cv.kind === K_POINT ? cv.c : cv.a;
    const a = pose ? transformPoint(pose, first) : first;
    const b = cv.kind === K_POINT ? a : pose ? transformPoint(pose, cv.b) : cv.b;
    for (let i = 0; i < 3; i++) {
      out[i] = Math.min(a[i]!, b[i]!) - r;
      out[i + 3] = Math.max(a[i]!, b[i]!) + r;
    }
    return;
  }
  if (cv.kind === K_CYL || cv.kind === K_ELLIPSOID) {
    const center = pose ? transformPoint(pose, cv.c) : cv.c;
    const [x, y, z, w] = pose && cv.q ? qMul(pose.q, cv.q) : pose?.q ?? cv.q ?? IDQ;
    // Each world coordinate is one row of the rotation acting on the local solid.
    const extent = (k: number, dx: number, dy: number, dz: number) => {
      const c = center[k]!;
      if (cv.kind === K_CYL) {
        const radial = Math.hypot(dx, dy), axial = cv.hh * dz;
        const top = cv.rTop * radial, bottom = cv.rBot * radial;
        out[k] = c + Math.min(axial - top, -axial - bottom) - r;
        out[k + 3] = c + Math.max(axial + top, -axial + bottom) + r;
      } else {
        const radius = Math.hypot(cv.a[0] * dx, cv.a[1] * dy, cv.a[2] * dz) + r;
        out[k] = c - radius;
        out[k + 3] = c + radius;
      }
    };
    extent(0, 1 - 2 * (y*y + z*z), 2 * (x*y - z*w), 2 * (x*z + y*w));
    extent(1, 2 * (x*y + z*w), 1 - 2 * (x*x + z*z), 2 * (y*z - x*w));
    extent(2, 2 * (x*z - y*w), 2 * (y*z + x*w), 1 - 2 * (x*x + y*y));
    return;
  }
  const s: number[] = [0, 0, 0];
  for (let axis = 0; axis < 3; axis++) {
    const d0 = axis === 0 ? 1 : 0, d1 = axis === 1 ? 1 : 0, d2 = axis === 2 ? 1 : 0;
    supportWorld(cv, pose, d0, d1, d2, s, 0);
    out[3 + axis] = s[axis]! + r;
    supportWorld(cv, pose, -d0, -d1, -d2, s, 0);
    out[axis] = s[axis]! - r;
  }
}

/* ---------- GJK closest points between two cores ---------- */

/** Result of a distance query between two inflated solids. */
export interface GapResult {
  /** Signed surface gap: core distance minus both radii (negative: overlap). */
  gap: number;
  /** The cores intersect: the gap is a bound, not a depth. */
  coresOverlap: boolean;
  /** Unit normal from B toward A. */
  n: Vec3;
  /** Nearest surface points. */
  pa: Vec3;
  pb: Vec3;
}

/** Expansion steps of the penetration search: polytope cores settle in a few, curved ones are cut off here. */
const EPA_MAX_ITERATIONS = 64;
const SIMPLEX_FACES = [[0, 1, 2, 3], [0, 1, 3, 2], [0, 2, 3, 1], [1, 2, 3, 0]] as const;

class Gjk {
  // Simplex: up to four vertices of A-B with their A and B support points.
  readonly w = new Float64Array(12);
  readonly sa = new Float64Array(12);
  readonly sb = new Float64Array(12);
  readonly lambda = new Float64Array(4);
  n = 0;
  calls = 0;
  needsPlaneCheck = false;
  private readonly tmpA: number[] = [0, 0, 0];
  private readonly tmpB: number[] = [0, 0, 0];

  private push(ax: number, ay: number, az: number, bx: number, by: number, bz: number) {
    const i = 3 * this.n;
    this.sa[i] = ax; this.sa[i + 1] = ay; this.sa[i + 2] = az;
    this.sb[i] = bx; this.sb[i + 1] = by; this.sb[i + 2] = bz;
    this.w[i] = ax - bx; this.w[i + 1] = ay - by; this.w[i + 2] = az - bz;
    this.n++;
  }
  private readonly activeWeights = new Float64Array(4);
  private readonly faceWeights = new Float64Array(4);
  private readonly edgeWeights = new Float64Array(4);
  private keep(weights: Float64Array) {
    let kept = 0;
    for (let src = 0; src < this.n; src++) {
      if (!(weights[src]! > 0)) continue;
      if (kept !== src) {
        for (let c = 0; c < 3; c++) {
          const from = 3 * src + c, to = 3 * kept + c;
          this.w[to] = this.w[from]!;
          this.sa[to] = this.sa[from]!;
          this.sb[to] = this.sb[from]!;
        }
      }
      this.lambda[kept++] = weights[src]!;
    }
    this.n = kept;
  }
  /** Squared distance from the origin to the triangle with barycentric weights indexed by simplex vertex. */
  private triangle(i: number, j: number, k: number, weights: Float64Array): number {
    const w = this.w;
    const ax = w[3 * i]!, ay = w[3 * i + 1]!, az = w[3 * i + 2]!;
    const bx = w[3 * j]!, by = w[3 * j + 1]!, bz = w[3 * j + 2]!;
    const cx = w[3 * k]!, cy = w[3 * k + 1]!, cz = w[3 * k + 2]!;
    const abx = bx - ax, aby = by - ay, abz = bz - az;
    const acx = cx - ax, acy = cy - ay, acz = cz - az;
    const pt = (u: number, v: number, x: number): number => {
      const px = u * ax + v * bx + x * cx, py = u * ay + v * by + x * cy, pz = u * az + v * bz + x * cz;
      // A face overwrites three weights. Only the opposite vertex can
      // retain a weight from a previous simplex (indices sum to six).
      weights[6 - i - j - k] = 0;
      weights[i] = u; weights[j] = v; weights[k] = x;
      return px * px + py * py + pz * pz;
    };
    const d1 = -(abx * ax + aby * ay + abz * az), d2 = -(acx * ax + acy * ay + acz * az);
    if (d1 <= 0 && d2 <= 0) return pt(1, 0, 0);
    const d3 = -(abx * bx + aby * by + abz * bz), d4 = -(acx * bx + acy * by + acz * bz);
    if (d3 >= 0 && d4 <= d3) return pt(0, 1, 0);
    // The scalar triple products are signed subtriangle areas. Subtracting
    // products of the edge dots loses their sign and the face weights on the
    // metre-long tapered facets of the rolled steel (millimetre-scale gaps).
    const nx = aby * acz - abz * acy, ny = abz * acx - abx * acz, nz = abx * acy - aby * acx;
    const vc = nx * (ay * abz - az * aby) + ny * (az * abx - ax * abz) + nz * (ax * aby - ay * abx);
    if (vc <= 0 && d1 >= 0 && d3 <= 0) {
      const v = d1 / (d1 - d3);
      return pt(1 - v, v, 0);
    }
    const d5 = -(abx * cx + aby * cy + abz * cz), d6 = -(acx * cx + acy * cy + acz * cz);
    if (d6 >= 0 && d5 <= d6) return pt(0, 0, 1);
    const vb = nx * (acy * az - acz * ay) + ny * (acz * ax - acx * az) + nz * (acx * ay - acy * ax);
    if (vb <= 0 && d2 >= 0 && d6 <= 0) {
      const v = d2 / (d2 - d6);
      return pt(1 - v, 0, v);
    }
    const bcx = cx - bx, bcy = cy - by, bcz = cz - bz;
    const va = nx * (by * bcz - bz * bcy) + ny * (bz * bcx - bx * bcz) + nz * (bx * bcy - by * bcx);
    if (va <= 0 && d4 - d3 >= 0 && d5 - d6 >= 0) {
      const v = (d4 - d3) / (d4 - d3 + (d5 - d6));
      return pt(0, 1 - v, v);
    }
    const sum = nx * nx + ny * ny + nz * nz;
    if (!(Math.abs(sum) > 1e-300)) {
      // Degenerate (collinear) triangle: the best of its edges.
      let best = this.segment(i, j, weights);
      const other = this.edgeWeights;
      const jk = this.segment(j, k, other);
      if (jk < best) { best = jk; weights.set(other); }
      const ik = this.segment(i, k, other);
      if (ik < best) { best = ik; weights.set(other); }
      return best;
    }
    const v = vb / sum, x = vc / sum;
    return pt(1 - v - x, v, x);
  }
  private segment(i: number, j: number, weights: Float64Array): number {
    const w = this.w;
    const ax = w[3 * i]!, ay = w[3 * i + 1]!, az = w[3 * i + 2]!;
    const dx = w[3 * j]! - ax, dy = w[3 * j + 1]! - ay, dz = w[3 * j + 2]! - az;
    const len = dx * dx + dy * dy + dz * dz;
    let t = len > 1e-300 ? -(ax * dx + ay * dy + az * dz) / len : 0;
    t = Math.min(1, Math.max(0, t));
    const px = ax + t * dx, py = ay + t * dy, pz = az + t * dz;
    const d = px * px + py * py + pz * pz;
    if (this.n > 2) weights.fill(0);
    weights[i] = 1 - t; weights[j] = t;
    return d;
  }
  /** Reduce the simplex to the subset supporting its closest point; false when the origin is enclosed. */
  private solve(): boolean {
    if (this.n === 1) {
      this.lambda[0] = 1;
      return true;
    }
    if (this.n === 2) {
      this.segment(0, 1, this.activeWeights);
      this.keep(this.activeWeights);
      return true;
    }
    if (this.n === 3) {
      this.triangle(0, 1, 2, this.activeWeights);
      this.keep(this.activeWeights);
      return true;
    }
    // Tetrahedron: the origin is inside unless it lies beyond some face.
    const w = this.w;
    let best = Infinity;
    let outside = false;
    for (const face of SIMPLEX_FACES) {
      const i = face[0], j = face[1], k = face[2], l = face[3];
      const ax = w[3 * i]!, ay = w[3 * i + 1]!, az = w[3 * i + 2]!;
      const ux = w[3 * j]! - ax, uy = w[3 * j + 1]! - ay, uz = w[3 * j + 2]! - az;
      const vx = w[3 * k]! - ax, vy = w[3 * k + 1]! - ay, vz = w[3 * k + 2]! - az;
      const nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
      const sOrigin = -(nx * ax + ny * ay + nz * az);
      const sOther = nx * (w[3 * l]! - ax) + ny * (w[3 * l + 1]! - ay) + nz * (w[3 * l + 2]! - az);
      // A face whose plane separates the origin from the fourth vertex (or a flat tetrahedron) is a candidate.
      if (sOrigin * sOther < 0 || Math.abs(sOther) <= 1e-14 * Math.max(Math.hypot(nx, ny, nz), 1e-300)) {
        const candidate = this.triangle(i, j, k, this.faceWeights);
        if (!outside || candidate < best) {
          best = candidate;
          this.activeWeights.set(this.faceWeights);
        }
        outside = true;
      }
    }
    if (!outside) return false;
    this.keep(this.activeWeights);
    return true;
  }

  /**
   * Core distance between A at pose PA and B at pose PB. Writes the witness points of the cores to pa/pb.
   * Returns -1 when the cores intersect.
   */
  distance(A: Convex, PA: RigidPose | null, B: Convex, PB: RigidPose | null, pa: number[], pb: number[], initial?: Vec3): number {
    this.calls++;
    this.needsPlaneCheck = true;
    const ta = this.tmpA, tb = this.tmpB;
    // First direction: between the bounding centres.
    const ca = PA ? transformPoint(PA, A.bc) : A.bc, cb = PB ? transformPoint(PB, B.bc) : B.bc;
    let dx = cb[0] - ca[0], dy = cb[1] - ca[1], dz = cb[2] - ca[2];
    if (initial) [dx, dy, dz] = initial;
    if (dx * dx + dy * dy + dz * dz < 1e-24) { dx = 1; dy = 0; dz = 0; }
    this.n = 0;
    supportWorld(A, PA, -dx, -dy, -dz, ta, 0);
    supportWorld(B, PB, dx, dy, dz, tb, 0);
    this.push(ta[0]!, ta[1]!, ta[2]!, tb[0]!, tb[1]!, tb[2]!);
    this.lambda[0] = 1;
    let vx = this.w[0]!, vy = this.w[1]!, vz = this.w[2]!;
    let vv = vx * vx + vy * vy + vz * vz;
    for (let iter = 0; iter < 64; iter++) {
      if (vv < 1e-24) return this.finish(pa, pb, true);
      supportWorld(A, PA, -vx, -vy, -vz, ta, 0);
      supportWorld(B, PB, vx, vy, vz, tb, 0);
      const wx = ta[0]! - tb[0]!, wy = ta[1]! - tb[1]!, wz = ta[2]! - tb[2]!;
      // Converged when the new support point cannot bring the simplex closer.
      if (vv - (vx * wx + vy * wy + vz * wz) <= 1e-11 * vv + 1e-20) {
        this.needsPlaneCheck = false;
        break;
      }
      // A repeated vertex also means convergence.
      let repeated = false;
      for (let i = 0; i < this.n; i++) {
        if (Math.abs(this.w[3 * i]! - wx) + Math.abs(this.w[3 * i + 1]! - wy) + Math.abs(this.w[3 * i + 2]! - wz) < 1e-15) {
          repeated = true;
        }
      }
      if (repeated) break;
      this.push(ta[0]!, ta[1]!, ta[2]!, tb[0]!, tb[1]!, tb[2]!);
      if (!this.solve()) return this.finish(pa, pb, true);
      let nx = 0, ny = 0, nz = 0;
      for (let i = 0; i < this.n; i++) {
        const l = this.lambda[i]!;
        nx += l * this.w[3 * i]!; ny += l * this.w[3 * i + 1]!; nz += l * this.w[3 * i + 2]!;
      }
      const nvv = nx * nx + ny * ny + nz * nz;
      if (nvv >= vv) {
        // A degenerate simplex can lose its normal here. The caller verifies
        // the returned witness against the actual extremal support planes.
        if (nvv > vv * (1 + 1e-12)) break;
      }
      vx = nx; vy = ny; vz = nz; vv = nvv;
    }
    return this.finish(pa, pb, false);
  }
  /**
   * Penetration of two crossing cores, by EPA from the simplex `distance` left enclosing the origin. `u` receives the
   * outward normal of A − B nearest the origin: moving A by −depth·u separates the cores. pa/pb receive the deepest
   * points. The depth is the support of A − B along u, so it is exact along u even when the expansion stops at its
   * bound; a flat or thinner A − B has depth 0 along its own normal.
   */
  penetration(A: Convex, PA: RigidPose | null, B: Convex, PB: RigidPose | null, hint: Vec3, u: number[], pa: number[], pb: number[]): number {
    const vw: number[] = [], vsa: number[] = [], vsb: number[] = [];
    const ta = this.tmpA, tb = this.tmpB;
    const support = (x: number, y: number, z: number) => {
      supportWorld(A, PA, x, y, z, ta, 0);
      supportWorld(B, PB, -x, -y, -z, tb, 0);
      vsa.push(ta[0]!, ta[1]!, ta[2]!);
      vsb.push(tb[0]!, tb[1]!, tb[2]!);
      vw.push(ta[0]! - tb[0]!, ta[1]! - tb[1]!, ta[2]! - tb[2]!);
      return vw.length / 3 - 1;
    };
    const drop = () => { vw.length -= 3; vsa.length -= 3; vsb.length -= 3; };
    const sub = (i: number, j: number): Vec3 => [vw[3 * i]! - vw[3 * j]!, vw[3 * i + 1]! - vw[3 * j + 1]!, vw[3 * i + 2]! - vw[3 * j + 2]!];
    // The depth along a direction is the support of A − B there; its support points are the deepest points.
    const along = (x: number, y: number, z: number) => {
      const l = Math.hypot(x, y, z);
      x /= l; y /= l; z /= l;
      const i = support(x, y, z);
      u[0] = x; u[1] = y; u[2] = z;
      for (let c = 0; c < 3; c++) { pa[c] = vsa[3 * i + c]!; pb[c] = vsb[3 * i + c]!; }
      return x * vw[3 * i]! + y * vw[3 * i + 1]! + z * vw[3 * i + 2]!;
    };
    // A − B without volume holds the origin in its plane, line or point: depth 0 along the normal nearest `hint`
    // (−hint is the side A is on, seen from B), with GJK's own coincident witnesses.
    const touchA = [pa[0]!, pa[1]!, pa[2]!], touchB = [pb[0]!, pb[1]!, pb[2]!];
    const flat = (axes: Vec3[]) => {
      let x = -hint[0], y = -hint[1], z = -hint[2];
      for (const e of axes) {
        const d = x * e[0] + y * e[1] + z * e[2];
        x -= d * e[0]; y -= d * e[1]; z -= d * e[2];
      }
      if (Math.hypot(x, y, z) < 1e-9) {
        if (axes.length === 2) [x, y, z] = cross3(axes[0]!, axes[1]!);
        else if (axes.length === 1) {
          const e = axes[0]!;
          const ref: Vec3 = Math.abs(e[0]) < 0.6 ? [1, 0, 0] : Math.abs(e[1]) < 0.6 ? [0, 1, 0] : [0, 0, 1];
          [x, y, z] = cross3(e, ref);
        } else [x, y, z] = [0, 0, -1];
      }
      const depth = along(x, y, z);
      for (let c = 0; c < 3; c++) { pa[c] = touchA[c]!; pb[c] = touchB[c]!; }
      return depth;
    };
    const unit = (v: Vec3): Vec3 => { const l = Math.hypot(...v); return [v[0] / l, v[1] / l, v[2] / l]; };
    // Start from the affinely independent part of the enclosing simplex, then raise it to a tetrahedron. Each test
    // is a distance in metres (from the first point, its line, its plane), so a sliver within rounding counts as flat.
    const EPS = 1e-10;
    const offLine = (i: number) => {
      const e = unit(sub(1, 0));
      return Math.hypot(...cross3(sub(i, 0), e));
    };
    const offPlane = (i: number) => Math.abs(dot3(sub(i, 0), unit(cross3(sub(1, 0), sub(2, 0)))));
    const independent = (i: number) => {
      const k = vw.length / 3 - 1;
      if (k === 0) return true;
      if (k === 1) return Math.hypot(...sub(i, 0)) > EPS;
      if (k === 2) return offLine(i) > EPS;
      return offPlane(i) > EPS;
    };
    for (let s = 0; s < this.n && vw.length < 12; s++) {
      vw.push(this.w[3 * s]!, this.w[3 * s + 1]!, this.w[3 * s + 2]!);
      vsa.push(this.sa[3 * s]!, this.sa[3 * s + 1]!, this.sa[3 * s + 2]!);
      vsb.push(this.sb[3 * s]!, this.sb[3 * s + 1]!, this.sb[3 * s + 2]!);
      if (!independent(vw.length / 3 - 1)) drop();
    }
    if (vw.length === 0) support(1, 0, 0);
    if (vw.length === 3) {
      for (const d of [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]] as Vec3[]) {
        if (independent(support(...d))) break;
        drop();
      }
      if (vw.length === 3) return flat([]);
    }
    if (vw.length === 6) {
      const e = unit(sub(1, 0));
      const k = Math.abs(e[0]) < 0.6 ? 0 : Math.abs(e[1]) < 0.6 ? 1 : 2;
      const ref: Vec3 = [0, 0, 0];
      ref[k] = 1;
      const d1 = unit(cross3(e, ref)), d2 = cross3(e, d1);
      for (let s = 0; s < 6; s++) {
        const c = Math.cos((s * Math.PI) / 3), sn = Math.sin((s * Math.PI) / 3);
        if (independent(support(c * d1[0] + sn * d2[0], c * d1[1] + sn * d2[1], c * d1[2] + sn * d2[2]))) break;
        drop();
      }
      if (vw.length === 6) return flat([e]);
    }
    if (vw.length === 9) {
      const e1 = unit(sub(1, 0)), nt = unit(cross3(e1, sub(2, 0)));
      for (const s of [1, -1]) {
        if (independent(support(s * nt[0], s * nt[1], s * nt[2]))) break;
        drop();
      }
      if (vw.length === 9) return flat([e1, cross3(nt, e1)]);
    }
    // Expand. Faces are kept wound outward; the first tetrahedron's centroid stays inside throughout.
    const cx = (vw[0]! + vw[3]! + vw[6]! + vw[9]!) / 4, cy = (vw[1]! + vw[4]! + vw[7]! + vw[10]!) / 4, cz = (vw[2]! + vw[5]! + vw[8]! + vw[11]!) / 4;
    interface Face { i: number; j: number; k: number; n: Vec3; d: number }
    const faces: Face[] = [];
    const makeFace = (i: number, j: number, k: number): Face | null => {
      const nrm = cross3(sub(j, i), sub(k, i));
      const l = Math.hypot(...nrm);
      if (!(l > 1e-18)) return null;
      let n: Vec3 = [nrm[0] / l, nrm[1] / l, nrm[2] / l];
      if (n[0] * (vw[3 * i]! - cx) + n[1] * (vw[3 * i + 1]! - cy) + n[2] * (vw[3 * i + 2]! - cz) < 0) {
        [j, k] = [k, j];
        n = [-n[0], -n[1], -n[2]];
      }
      return {i, j, k, n, d: n[0] * vw[3 * i]! + n[1] * vw[3 * i + 1]! + n[2] * vw[3 * i + 2]!};
    };
    for (const [i, j, k] of [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]] as const) {
      const f = makeFace(i, j, k);
      if (f) faces.push(f);
    }
    let best = faces[0]!;
    for (let iter = 0; iter < EPA_MAX_ITERATIONS; iter++) {
      best = faces.reduce((m, f) => (f.d < m.d ? f : m));
      const w = support(...best.n);
      const ext = dot3(best.n, [vw[3 * w]!, vw[3 * w + 1]!, vw[3 * w + 2]!]);
      if (ext - best.d <= 1e-10) break;
      // Remove every face the new point sees; the edges seen once form the horizon.
      const edges: Array<[number, number]> = [];
      const addEdge = (a: number, b: number) => {
        const r = edges.findIndex(([x, y]) => x === b && y === a);
        if (r >= 0) edges.splice(r, 1);
        else edges.push([a, b]);
      };
      const wp: Vec3 = [vw[3 * w]!, vw[3 * w + 1]!, vw[3 * w + 2]!];
      for (let f = faces.length - 1; f >= 0; f--) {
        const F = faces[f]!;
        if (dot3(F.n, wp) - F.d > 1e-12) {
          addEdge(F.i, F.j); addEdge(F.j, F.k); addEdge(F.k, F.i);
          faces.splice(f, 1);
        }
      }
      let ok = true;
      for (const [a, b] of edges) {
        const f = makeFace(a, b, w);
        if (!f) { ok = false; break; }
        faces.push(f);
      }
      if (!ok || !faces.length) break;
    }
    const depth = along(...best.n);
    // Witnesses inside the closest face where the origin projects into it: the middle of a face-to-face overlap
    // rather than one corner of it.
    const q: Vec3 = [best.n[0] * best.d, best.n[1] * best.d, best.n[2] * best.d];
    const v0 = sub(best.j, best.i), v1 = sub(best.k, best.i);
    const v2: Vec3 = [q[0] - vw[3 * best.i]!, q[1] - vw[3 * best.i + 1]!, q[2] - vw[3 * best.i + 2]!];
    const d00 = dot3(v0, v0), d01 = dot3(v0, v1), d11 = dot3(v1, v1), d20 = dot3(v2, v0), d21 = dot3(v2, v1);
    const den = d00 * d11 - d01 * d01;
    if (den > 1e-24) {
      const lj = (d11 * d20 - d01 * d21) / den, lk = (d00 * d21 - d01 * d20) / den, li = 1 - lj - lk;
      if (li >= -1e-9 && lj >= -1e-9 && lk >= -1e-9) {
        for (let c = 0; c < 3; c++) {
          pa[c] = li * vsa[3 * best.i + c]! + lj * vsa[3 * best.j + c]! + lk * vsa[3 * best.k + c]!;
          pb[c] = li * vsb[3 * best.i + c]! + lj * vsb[3 * best.j + c]! + lk * vsb[3 * best.k + c]!;
        }
      }
    }
    return depth;
  }
  private finish(pa: number[], pb: number[], overlap: boolean): number {
    let ax = 0, ay = 0, az = 0, bx = 0, by = 0, bz = 0;
    for (let i = 0; i < this.n; i++) {
      const l = this.lambda[i]!;
      ax += l * this.sa[3 * i]!; ay += l * this.sa[3 * i + 1]!; az += l * this.sa[3 * i + 2]!;
      bx += l * this.sb[3 * i]!; by += l * this.sb[3 * i + 1]!; bz += l * this.sb[3 * i + 2]!;
    }
    pa[0] = ax; pa[1] = ay; pa[2] = az;
    pb[0] = bx; pb[1] = by; pb[2] = bz;
    return overlap ? -1 : Math.hypot(ax - bx, ay - by, az - bz);
  }
}

const sharedGjk = new Gjk();

function dot3(a: Vec3, b: Vec3) {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}
function cross3(a: Vec3, b: Vec3): Vec3 {
  return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
}

function triangleNormal(shape: Convex, pose: RigidPose | null): Vec3 | undefined {
  const p = shape.pts;
  if (p?.length !== 9) return;
  const e: Vec3 = [p[3]! - p[0]!, p[4]! - p[1]!, p[5]! - p[2]!];
  const f: Vec3 = [p[6]! - p[0]!, p[7]! - p[1]!, p[8]! - p[2]!];
  const n = cross3(e, f), length = Math.hypot(...n);
  if (!length) return;
  n[0] /= length; n[1] /= length; n[2] /= length;
  if (pose) qRot(pose.q, n[0], n[1], n[2], n);
  return n;
}

function gapBetween(gjk: Gjk, A: Convex, PA: RigidPose | null, B: Convex, PB: RigidPose | null, out: GapResult) {
  const pa: number[] = [0, 0, 0], pb: number[] = [0, 0, 0];
  let d = gjk.distance(A, PA, B, PB, pa, pb);
  if (d > 1e-12 && gjk.needsPlaneCheck) {
    let best = -Infinity, bestNormal: Vec3 = [0,0,1];
    for (let attempt = 0; attempt < 3; ++attempt) {
      const n: Vec3 = [(pa[0]! - pb[0]!) / d, (pa[1]! - pb[1]!) / d, (pa[2]! - pb[2]!) / d];
      const lower = gapAlong(A, PA, B, PB, n, out).gap;
      if (lower + A.radius + B.radius >= d - 1e-8) break;
      if (lower > best) { best = lower; bestNormal = n; }
      let seed = n;
      if (attempt === 0 && (A.pts?.length === 9 || B.pts?.length === 9)) {
        // For a long, thin facet a nearly correct simplex point can give a
        // very poor normal. Its own face can prove separation in either order.
        const ca = PA ? transformPoint(PA, A.bc) : A.bc, cb = PB ? transformPoint(PB, B.bc) : B.bc;
        const ab: Vec3 = [ca[0] - cb[0], ca[1] - cb[1], ca[2] - cb[2]];
        for (const face of [triangleNormal(A, PA), triangleNormal(B, PB)]) {
          if (!face) continue;
          if (dot3(ab, face) < 0) { face[0] *= -1; face[1] *= -1; face[2] *= -1; }
          const separation = gapAlong(A, PA, B, PB, face, out).gap;
          if (separation > 0 && separation > best) {
            best = separation;
            bestNormal = seed = face;
          }
        }
      }
      // The simplex distance is an upper bound. Restart along the measured
      // direction when its plane misses the closest faces (as on the wrist cuff).
      if (attempt === 2) return gapAlong(A, PA, B, PB, bestNormal, out);
      d = gjk.distance(A, PA, B, PB, pa, pb, attempt === 0 ? seed : [n[1], -n[0], n[2]]);
      if (d <= 1e-12 && best > 0) return gapAlong(A, PA, B, PB, bestNormal, out);
      if (d <= 1e-12 || !gjk.needsPlaneCheck) break;
    }
  }
  if (d > 1e-12) {
    const nx = (pa[0]! - pb[0]!) / d, ny = (pa[1]! - pb[1]!) / d, nz = (pa[2]! - pb[2]!) / d;
    out.gap = d - A.radius - B.radius;
    out.coresOverlap = false;
    out.n = [nx, ny, nz];
    out.pa = [pa[0]! - nx * A.radius, pa[1]! - ny * A.radius, pa[2]! - nz * A.radius];
    out.pb = [pb[0]! + nx * B.radius, pb[1]! + ny * B.radius, pb[2]! + nz * B.radius];
    return out;
  }
  // The cores touch or cross: the exact penetration, along the direction in which A leaves B soonest. Where A − B is
  // flat the direction between the bounding centres picks the side.
  const ca = PA ? transformPoint(PA, A.bc) : A.bc, cb = PB ? transformPoint(PB, B.bc) : B.bc;
  let hx = ca[0] - cb[0], hy = ca[1] - cb[1], hz = ca[2] - cb[2];
  const hn = Math.hypot(hx, hy, hz);
  if (hn > 1e-12) { hx /= hn; hy /= hn; hz /= hn; } else { hx = 0; hy = 0; hz = 1; }
  const u = [0, 0, 0];
  const depth = gjk.penetration(A, PA, B, PB, [hx, hy, hz], u, pa, pb);
  const nx = -u[0]!, ny = -u[1]!, nz = -u[2]!;
  // A nearly coplanar simplex can select the penetration path for disjoint
  // solids. Negative support depth proves a separating plane. Use its actual
  // support witnesses and keep any rounded skins in the surface-gap result.
  if (depth < -1e-12) return gapAlong(A, PA, B, PB, [nx, ny, nz], out);
  out.gap = -depth - A.radius - B.radius;
  out.coresOverlap = true;
  out.n = [nx, ny, nz];
  out.pa = [pa[0]! - nx * A.radius, pa[1]! - ny * A.radius, pa[2]! - nz * A.radius];
  out.pb = [pb[0]! + nx * B.radius, pb[1]! + ny * B.radius, pb[2]! + nz * B.radius];
  return out;
}

/**
 * The gap along a fixed direction n (from B toward A): how far A's lowest point along n sits above B's highest. It
 * is never more than the true gap, and for crossing solids it is minus the depth of their overlap along n.
 */
function gapAlong(A: Convex, PA: RigidPose | null, B: Convex, PB: RigidPose | null, n: Vec3, out: GapResult) {
  const sa = _bsA, sb = _bsB;
  supportWorld(A, PA, -n[0], -n[1], -n[2], sa, 0);
  supportWorld(B, PB, n[0], n[1], n[2], sb, 0);
  const core = n[0] * (sa[0]! - sb[0]!) + n[1] * (sa[1]! - sb[1]!) + n[2] * (sa[2]! - sb[2]!);
  out.gap = core - A.radius - B.radius;
  out.coresOverlap = core < 0;
  out.n[0] = n[0]; out.n[1] = n[1]; out.n[2] = n[2];
  for (let c = 0; c < 3; c++) {
    out.pa[c] = sa[c]! - n[c]! * A.radius;
    out.pb[c] = sb[c]! + n[c]! * B.radius;
  }
  return out;
}
const _bsA: number[] = [0, 0, 0], _bsB: number[] = [0, 0, 0];

/** Surface gap between two solids at two poses (null: the shape is already in the world frame). */
export function solidGap(a: SolidShape, poseA: RigidPose | null, b: SolidShape, poseB: RigidPose | null): GapResult {
  if ((poseA && !finitePose(poseA)) || (poseB && !finitePose(poseB))) {
    throw new RangeError('spatial_contacts: non-finite rigid pose');
  }
  const out: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
  return gapBetween(sharedGjk, compileShape(a), poseA, compileShape(b), poseB, out);
}

/** Test successive poses of two rigid links against the same minimum surface separation.
 * The shapes belong to the links' local frames. Compile them once for the actuator search. */
export function rigidLinkClearance(a: readonly SolidShape[], b: readonly SolidShape[], clearanceM: number) {
  if (!Number.isFinite(clearanceM) || clearanceM < 0) throw new RangeError('Invalid link clearance');
  const prepare = (shapes: readonly SolidShape[]) => shapes.map(s => ({cv: compileShape(s), box: new Float64Array(6)}));
  const first = prepare(a), second = prepare(b);
  const result: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
  return (poseA: RigidPose, poseB: RigidPose): boolean => {
    if (!finitePose(poseA) || !finitePose(poseB)) return false;
    for (const part of first) solidAabb(part.cv, poseA, part.box, clearanceM);
    for (const part of second) solidAabb(part.cv, poseB, part.box);
    for (const x of first) for (const y of second) {
      if (overlaps(x.box, y.box) && !(gapBetween(sharedGjk, x.cv, poseA, y.cv, poseB, result).gap >= clearanceM)) return false;
    }
    return true;
  };
}

/* ---------- Bodies in one pass ---------- */

interface ShapeRec {
  cv: Convex;
  /** Agent or fixture that owns the shape, for reports. */
  agent?: string;
  fixture?: string;
  link?: string;
  node?: string;
  index: number;
  bearings?: Set<ShapeRec>;
  /** Farthest point of the solid from its owner's origin (agent links; fixtures do not turn). */
  reach?: number;
  /** Hinge mount whose bearing region holds this fixture solid. */
  mount?: string;
}
interface StaticSolid extends ShapeRec {
  aabb: Float64Array;
  /** The solid as registered, in the world frame. */
  src: SolidShape;
}
interface FixtureEntry {
  shape: SolidShape;
  node?: string;
  index: number;
  agent?: string;
  mount?: string;
}
/** A symbol identifies a single unannotated robot link without aliasing any named welded body. */
type RigidBodyId = string | symbol;
interface AgentState {
  def: ContactAgentDef;
  kinematic: boolean;
  planar: boolean;
  links: Map<string, ShapeRec[]>;
  rigidBodies: Map<string, RigidBodyId>;
  frameParents: Map<string, string>;
  /** Largest distance of any of a link's solids from the link origin. */
  reach: Map<string, number>;
  committed: Map<string, RigidPose> | null;
  committedRoot: RigidPose | null;
  /** Set while carried by another agent. */
  carrier: string | null;
  carrierLink: string | null;
  carrierOffset: RigidPose | null;
  /** Ids of fixtures standing for this vessel while it is set down. */
  placed: boolean;
}

interface Body {
  group: number;
  shapes: ShapeRec[];
  from: RigidPose;
  to: RigidPose;
  dp: Vec3;
  translation: number;
  theta: number;
  reach: number;
  aabb: Float64Array;
  /** Swept box of each shape over the pass. */
  shapeAabbs: Float64Array[];
  /** World axis of the link's turn (constant along a slerp), unit; zero when it does not turn. */
  axis: Vec3;
  linkId: string;
  agentId: string;
  staffTorso: boolean;
  rigidBody?: RigidBodyId;
  /** Shared-frame displacement, calculated once for overlapping internal pairs. */
  displacement?: RigidPose;
  parentMotion?: LinkMotion;
  localMotion?: LinkMotion;
}
interface Group {
  id: string;
  kinematic: boolean;
  moving: boolean;
  /** Fraction of this pass's motion executed. */
  s: number;
  siblingPlane?: boolean;
  bodies: number[];
  contacts: ContactPoint[];
}
interface GroupPose {
  root: RigidPose;
  links: Map<string, RigidPose>;
  carried: Map<string, RigidPose>;
}
interface GroupMotion {
  root: LinkMotion;
  links: Map<string, LinkMotion>;
  carried: Map<string, LinkMotion>;
}
interface ShapePair {
  bi: number;
  si: number;
  /** Second body, or -1 for a static solid. */
  bj: number;
  sj: number;
  solid: StaticSolid | null;
  /** Gap below which the pair is in contact; set from the gap at the start of the pass. */
  tau: number;
  initialOverlap: boolean;
  /** A conservative bound proved separation for the whole pass, even if one group stops early. */
  apart?: boolean;
  /**
   * The cores already crossed at the start of the pass: their exit direction (from B toward A). Along it the pair
   * may separate or slide but not get deeper than it started.
   */
  sep?: Vec3;
  /** The contacts the pass reported for that starting overlap, which a later stop on the same pair updates. */
  reported?: ContactPoint[];
  /** Admissible press of a compliant pair (`allowCompliantContact`), metres. */
  give?: number;
}
interface Event {
  t: number;
  pair: ShapePair;
  gap: GapResult;
}

const MAX_CA_ITERATIONS = 64;
/** Distance at which conservative advancement counts a closing pair as touching. */
const CONTACT_TOLERANCE = 1e-4;
// At most 32 segments for the shortest rotation of one hinge. Ordinary 32 Hz work-arm steps
// stay below one interval. An unusually fast reach or a reset to gait can sweep a curved path.
const JOINT_ARC_INTERVAL = Math.PI / 32;
const JOINT_ARC_WORLD_COS = Math.cos(JOINT_ARC_INTERVAL / 4);
/** Support queries: core distances under this fix no normal; the vessel is then raised by SUPPORT_LIFT to read one. */
const SUPPORT_TOUCH = 1e-7;
const SUPPORT_LIFT = 1e-5;
/**
 * Closing rates at or below this (metres per step) count as none at the contact level: they come from the last bits
 * of a contact normal against a tangent motion. Such a pair still only advances as far as its gap provably allows.
 */
const CLOSING_RATE_FLOOR = 1e-9;

/**
 * The contact world: fixture solids, registered agents and their last committed poses.
 */
export class SpatialContactWorld {
  readonly skin: number;
  readonly floor: number;
  readonly slideIterations: number;
  readonly cell: number;
  readonly carrierContact: boolean;
  /** Carriers whose loads are swept against them by `sweepCarried`, with how many callers asked. */
  private readonly sweptCarriers = new Map<string, number>();
  private readonly statics: Array<StaticSolid | undefined> = [];
  private readonly freeStaticSlots: number[] = [];
  private readonly grid = new Map<number, number[]>();
  private readonly heightBands = new WeakMap<number[], Map<number, number[]>>();
  private seenSlots = new Uint32Array(0);
  private readonly fixtures = new Map<string, number[]>();
  private readonly agents = new Map<string, AgentState>();
  private readonly gjk = new Gjk();
  // Each surviving pair keeps only a direction. It must establish fresh support
  // separation under the requested motion before it can reject this pass.
  private readonly separated = new WeakMap<ShapeRec, WeakMap<ShapeRec, Vec3>>();
  private readonly ignored: Array<[PairSelector, PairSelector]> = [];
  private readonly compliance: Array<{a: PairSelector; b: PairSelector; depth: number}> = [];
  private mountCount = 0;
  private fixtureRev = 0;

  constructor(options: SpatialContactOptions = {}) {
    this.skin = options.skin_m ?? 0.003;
    this.floor = options.floor_m ?? this.skin / 4;
    this.slideIterations = options.slideIterations ?? 2;
    this.cell = options.cell_m ?? 0.5;
    this.carrierContact = options.carrierContact ?? false;
    if (!(this.skin > this.floor && this.floor > 0)) throw new Error('spatial_contacts: need skin > floor > 0');
  }

  /* ----- fixtures ----- */

  get staticSolidCount() {
    return this.statics.length - this.freeStaticSlots.length;
  }
  get fixtureRevision() {
    return this.fixtureRev;
  }
  hasFixture(id: string): boolean {
    return this.fixtures.has(id);
  }
  fixtureIds(): string[] {
    return [...this.fixtures.keys()];
  }

  /** Test an unoccupied roster volume against the fixture mesh and every committed actor link.
   * The caller can name the retained robots so an old mesh from a removal or replacement within
   * this frame cannot block the newly chosen body. Crew, carried items, and placed vessels still count.
   * `oriented` tests that box turned about the vertical instead (its centre, half extents and heading); `min` and
   * `max` then only bound it. */
  placementClear(min: Vec3, max: Vec3, retainedRobots?: ReadonlySet<string>,
    oriented?: {center_m: Vec3; half_m: Vec3; yaw_rad: number}): boolean {
    if (oriented) {
      if (!oriented.center_m.every(Number.isFinite) || !oriented.half_m.every(Number.isFinite) || !Number.isFinite(oriented.yaw_rad)) {
        return false;
      }
    } else if (!min.every(Number.isFinite) || !max.every(Number.isFinite)) {
      return false;
    }
    const half: Vec3 = [(max[0] - min[0]) / 2, (max[1] - min[1]) / 2, (max[2] - min[2]) / 2];
    const probe = compileShape(oriented
      ? {kind: 'box', c: oriented.center_m, half: oriented.half_m,
        q: [0, 0, Math.sin(oriented.yaw_rad / 2), Math.cos(oriented.yaw_rad / 2)]}
      : {kind: 'box', c: [min[0] + half[0], min[1] + half[1], min[2] + half[2]], half});
    const box = new Float64Array(6), linkBox = new Float64Array(6);
    solidAabb(probe, null, box, this.skin);
    const g: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
    // Query with a fresh support seed so testing a placement cannot alter the next solver step.
    const blocked = (cv: Convex, pose: RigidPose | null) =>
      !(gapBetween(sharedGjk, probe, null, {...cv, supportVertex: 0}, pose, g).gap > this.skin);
    const seen = new Set<number>();
    for (const key of this.cellsOf(box)) {
      const column = this.grid.get(key);
      if (!column) continue;
      for (const i of this.atHeight(column, box)) {
        if (seen.has(i)) continue;
        seen.add(i);
        const solid = this.statics[i]!;
        if (overlaps(box, solid.aabb) && blocked(solid.cv, null)) return false;
      }
    }
    for (const [id, actor] of this.agents) {
      if (actor.placed || !actor.committed ||
          (actor.def.kind === 'robot' && retainedRobots && !retainedRobots.has(id))) continue;
      for (const [link, shapes] of actor.links) {
        const pose = actor.committed.get(link);
        if (!pose) continue;
        for (const {cv} of shapes) {
          solidAabb(cv, pose, linkBox);
          if (overlaps(box, linkBox) && blocked(cv, pose)) return false;
        }
      }
    }
    return true;
  }

  /** Register static solids in the world frame. A solid's position in `solids` is its `shape` index. */
  addFixture(id: string, solids: Array<{shape: SolidShape; node?: string}>) {
    this.insertFixture(id, solids.map(({shape, node}, index) => ({shape, node, index})));
  }

  private insertFixture(id: string, entries: FixtureEntry[]) {
    if (this.fixtures.has(id)) this.removeFixture(id);
    const indices: number[] = [];
    for (const e of entries) {
      const cv = compileShape(e.shape);
      const aabb = new Float64Array(6);
      solidAabb(cv, null, aabb);
      const rec: StaticSolid = {cv, src: e.shape, fixture: id, node: e.node, index: e.index, aabb};
      if (e.agent !== undefined) rec.agent = e.agent;
      if (e.mount !== undefined) rec.mount = e.mount;
      const at = this.freeStaticSlots.pop() ?? this.statics.length;
      this.statics[at] = rec;
      indices.push(at);
      for (const key of this.cellsOf(aabb)) {
        const list = this.grid.get(key);
        if (list) {
          list.push(at);
          this.heightBands.delete(list);
        }
        else this.grid.set(key, [at]);
      }
    }
    this.fixtures.set(id, indices);
    this.fixtureRev++;
  }

  /**
   * A fixture's solids as the world holds them, in the world frame. `shape` is the index that selectors match and
   * contacts report: the solid's position in `addFixture`, or for glTF fixtures its place in the extraction order
   * (meshes depth-first in child order, then each mesh's convex parts and triangles in index order), which is stable
   * for the same file and options. Pieces split off for a hinge mount keep their solid's index.
   */
  fixtureSolids(id: string): Array<{shape: number; node?: string; mount?: string; solid: SolidShape; aabb: number[]}> {
    return (this.fixtures.get(id) ?? []).map((i) => {
      const s = this.statics[i]!;
      const out: {shape: number; node?: string; mount?: string; solid: SolidShape; aabb: number[]} = {shape: s.index, solid: s.src, aabb: [...s.aabb]};
      if (s.node !== undefined) out.node = s.node;
      if (s.mount !== undefined) out.mount = s.mount;
      return out;
    });
  }

  /**
   * Let a hinged leaf touch its own parent fixture at the hinge, and nowhere else. The parent's solids that cross the
   * bearing region (see `HingeMount`) are split exactly into convex pieces inside and outside it; boxes and hulls
   * split, round solids count as inside only when wholly inside. Then the leaf (`leaf`, usually `{agent}` or
   * `{agent, link}`) may pass through the inside pieces, while it still meets every other part of the parent,
   * including the rest of a solid the region cuts through, and people and robots still meet the whole parent.
   * Returns the mount id (`PairSelector.mount`, `ContactSide.mount`) and a function that lifts the exemption.
   */
  allowHingeMount(leaf: PairSelector, parentFixture: string, hinge: HingeMount): {mount: string; undo: () => void} {
    const indices = this.fixtures.get(parentFixture);
    if (!indices) throw new Error(`spatial_contacts: unknown fixture ${parentFixture}`);
    if (!(hinge.radius_m > 0) || !Number.isFinite(hinge.radius_m)) throw new Error('spatial_contacts: hinge radius must be positive');
    const mount = `hinge:${parentFixture}:${++this.mountCount}`;
    const pivot: Vec3 = hinge.pivot.length === 3 ? [...hinge.pivot] : [hinge.pivot[0], hinge.pivot[1], 0];
    const planes = bearingPlanes(pivot, hinge.axis ?? [0, 0, 1], hinge.radius_m);
    const entries: FixtureEntry[] = [];
    for (const i of indices) {
      const s = this.statics[i]!;
      const keep: FixtureEntry = {shape: s.src, node: s.node, index: s.index, agent: s.agent, mount: s.mount};
      if (s.mount !== undefined || (hinge.node !== undefined && s.node !== hinge.node)) {
        entries.push(keep);
        continue;
      }
      const corners = polytopePoints(s.src);
      if (!corners) {
        const inside = planes.every(({n, d}) => n[0] * s.cv.bc[0] + n[1] * s.cv.bc[1] + n[2] * s.cv.bc[2] + s.cv.br <= d);
        entries.push(inside ? {...keep, mount} : keep);
        continue;
      }
      const pieces = splitByRegion(corners, planes);
      if (!pieces) {
        entries.push(keep);
        continue;
      }
      const r = s.src.kind === 'box' || s.src.kind === 'hull' ? s.src.r : undefined;
      for (const piece of pieces) {
        const shape: SolidShape = r ? {kind: 'hull', points: piece.points, r} : {kind: 'hull', points: piece.points};
        entries.push({...keep, shape, mount: piece.inside ? mount : undefined});
      }
    }
    this.insertFixture(parentFixture, entries);
    return {mount, undo: this.allowContact(leaf, {fixture: parentFixture, mount})};
  }

  removeFixture(id: string) {
    const indices = this.fixtures.get(id);
    if (!indices) return;
    const gone = new Set(indices);
    const occupiedCells = new Set<number>();
    for (const index of indices) {
      for (const key of this.cellsOf(this.statics[index]!.aabb)) occupiedCells.add(key);
    }
    for (const key of occupiedCells) {
      const kept = this.grid.get(key)!.filter((i) => !gone.has(i));
      if (kept.length) this.grid.set(key, kept);
      else this.grid.delete(key);
    }
    // No cell refers to these slots now. Other fixtures retain their indices when a pan moves.
    for (const index of indices) {
      this.statics[index] = undefined;
      this.freeStaticSlots.push(index);
    }
    this.fixtures.delete(id);
    this.fixtureRev++;
  }

  /**
   * Register the solids of a kitchen glTF scene (three.js Y-up world). Each top-level node is a fixture. Its meshes
   * are split into connected components: a convex component becomes one convex solid, a non-convex one keeps its
   * triangles, so openings and the space under raised equipment stay open. Call before `batchStaticMeshes`.
   */
  addFixturesFromGltf(
    root: Object3D,
    options: {
      /** Node names left out with their subtrees. Default: the floor and the walk-in's PVC strip curtain. */
      exclude?: RegExp;
      /** Further subtrees to leave out, e.g. door leaves and rolling racks registered as kinematic agents. */
      skip?: (node: Object3D) => boolean;
      fixtureId?: (node: Object3D) => string;
    } = {},
  ): string[] {
    const exclude = options.exclude ?? /floor|pvc_strip/i;
    const skip = (node: Object3D) => exclude.test(node.name) || (options.skip?.(node) ?? false);
    root.updateMatrixWorld(true);
    const added: string[] = [];
    for (const node of root.children) {
      if (skip(node)) continue;
      const solids: Array<{shape: SolidShape; node?: string}> = [];
      const walk = (child: Object3D) => {
        if (skip(child)) return;
        if (child instanceof Mesh && !('isSkinnedMesh' in child)) {
          for (const shape of meshSolids(child)) solids.push({shape, node: child.name});
        }
        for (const c of child.children) walk(c);
      };
      walk(node);
      if (!solids.length) continue;
      const id = options.fixtureId ? options.fixtureId(node) : node.name;
      this.addFixture(id, solids);
      added.push(id);
    }
    return added;
  }

  private cellsOf(aabb: Float64Array): number[] {
    if (aabb[0] === Infinity && aabb[3] === -Infinity) return [];
    if (!Number.isFinite(aabb[0]!) || !Number.isFinite(aabb[1]!) || !Number.isFinite(aabb[3]!) || !Number.isFinite(aabb[4]!)) {
      throw new RangeError('spatial_contacts: non-finite AABB bounds');
    }
    const c = this.cell;
    const x0 = Math.floor(aabb[0]! / c), x1 = Math.floor(aabb[3]! / c);
    const y0 = Math.floor(aabb[1]! / c), y1 = Math.floor(aabb[4]! / c);
    const keys: number[] = [];
    for (let x = x0; x <= x1; x++) for (let y = y0; y <= y1; y++) keys.push(gridKey(x, y));
    return keys;
  }

  /** Skip distant shelves and overhead equipment in a dense floor cell while preserving candidate order. */
  private atHeight(column: number[], box: Float64Array): number[] {
    if (column.length < 64) return column;
    const level = Math.floor(box[2]! / this.cell), low = level * this.cell, high = (level + 2) * this.cell;
    if (box[2]! < low || box[5]! > high) return column;
    let bands = this.heightBands.get(column);
    if (!bands) {
      bands = new Map();
      this.heightBands.set(column, bands);
    }
    let kept = bands.get(level);
    if (!kept) {
      // Bound storage for a probe that visits many altitudes in the same column.
      if (bands.size >= 16) bands.clear();
      kept = column.filter(i => {
        const bounds = this.statics[i]!.aabb;
        return bounds[2]! <= high && bounds[5]! >= low;
      });
      bands.set(level, kept);
    }
    return kept;
  }

  /* ----- agents ----- */

  registerAgent(def: ContactAgentDef) {
    const links = new Map<string, ShapeRec[]>();
    const rigidBodies = new Map<string, RigidBodyId>();
    const reach = new Map<string, number>();
    for (const link of def.links) {
      if (link.joint) rigidBodies.set(link.id, link.joint.body);
      else if (def.kind === 'robot') rigidBodies.set(link.id, Symbol(link.id));
      const recs = link.shapes.map((shape, index): ShapeRec => {
        const cv = compileShape(shape);
        return {cv, agent: def.id, link: link.id, index, reach: Math.hypot(...cv.bc) + cv.br};
      });
      links.set(link.id, recs);
      reach.set(link.id, recs.reduce((m, r) => Math.max(m, r.reach!), 0));
    }
    const prior = this.agents.get(def.id);
    for (const [a, i, b, j] of def.bearings ?? []) {
      const one = links.get(a)![i]!, two = links.get(b)![j]!;
      (one.bearings ??= new Set()).add(two);
      (two.bearings ??= new Set()).add(one);
    }
    const kinematic = (def.authority ?? (def.kind === 'kinematic' ? 'kinematic' : 'yield')) === 'kinematic';
    const committedRoot = prior?.committedRoot ? clonePose(prior.committedRoot) : null;
    let committed: Map<string, RigidPose> | null = null;
    if (prior?.committed || committedRoot) {
      committed = new Map();
      for (const linkId of links.keys()) {
        const prevPose = prior?.committed?.get(linkId);
        if (prevPose) committed.set(linkId, clonePose(prevPose));
        else if (committedRoot) committed.set(linkId, clonePose(committedRoot));
      }
      if (committed.size !== links.size) committed = null;
    }
    let placed = prior?.placed ?? false;
    if (placed && !committedRoot) {
      this.removeFixture(vesselFixtureId(def.id));
      placed = false;
    }
    this.agents.set(def.id, {
      def,
      kinematic,
      planar: def.planar ?? (def.kind === 'human' || def.kind === 'robot'),
      links,
      rigidBodies,
      frameParents: new Map(def.frames?.flatMap(f => f.parent < 0 ? [] : [[f.id, def.frames![f.parent]!.id] as const])),
      reach,
      committed,
      committedRoot,
      carrier: prior?.carrier ?? null,
      carrierLink: prior?.carrierLink ?? null,
      carrierOffset: prior?.carrierOffset ?? null,
      placed,
    });
    if (placed && committedRoot) this.detachVessel(def.id, committedRoot);
  }

  removeAgent(id: string) {
    const a = this.agents.get(id);
    if (!a) return;
    if (a.placed) this.removeFixture(vesselFixtureId(id));
    this.agents.delete(id);
    for (const v of this.agents.values()) {
      if (v.carrier !== id) continue;
      v.carrier = null;
      v.carrierLink = null;
      v.carrierOffset = null;
      if (v.committedRoot && !v.committed) {
        v.committed = new Map([...v.links.keys()].map(linkId => [linkId, clonePose(v.committedRoot!)]));
      }
    }
  }

  hasAgent(id: string) {
    return this.agents.has(id);
  }

  /** Place an agent without a sweep (spawn, teleport). Links missing from `links` follow the root rigidly. */
  setAgentPose(id: string, root: RigidPose, links: Record<string, RigidPose> = {}) {
    const a = this.mustAgent(id);
    const committed = new Map<string, RigidPose>();
    for (const linkId of a.links.keys()) {
      const given = links[linkId];
      if (given) committed.set(linkId, clonePose(given));
      else if (a.committed?.get(linkId) && a.committedRoot) {
        committed.set(linkId, composePose(root, composePose(invertPose(a.committedRoot), a.committed.get(linkId)!)));
      } else committed.set(linkId, clonePose(root));
    }
    a.committed = committed;
    a.committedRoot = clonePose(root);
  }

  /**
   * Attach a vessel to a carrier link at an offset, or supply its motion in each proposal's `carried` field.
   * With `carrierContact` or `sweepCarried`, relative motion between the vessel and its carrier is swept
   * against their actual solids. The grasp's pair-specific contact allowances still apply.
   */
  attachVessel(vesselId: string, carrierId: string, linkId?: string, offset?: RigidPose) {
    const v = this.mustAgent(vesselId);
    this.mustAgent(carrierId);
    if (v.placed) {
      this.removeFixture(vesselFixtureId(vesselId));
      v.placed = false;
    }
    v.carrier = carrierId;
    v.carrierLink = linkId ?? null;
    v.carrierOffset = offset ? clonePose(offset) : null;
  }

  /** Set a vessel down: it becomes a static solid at `placed`, which agents then sweep against. */
  detachVessel(vesselId: string, placed: RigidPose) {
    const v = this.mustAgent(vesselId);
    v.carrier = null;
    v.carrierLink = null;
    v.carrierOffset = null;
    const solids: Array<{shape: SolidShape; node?: string}> = [];
    for (const [linkId, recs] of v.links) {
      for (const rec of recs) solids.push({shape: placeShape(v.def.links.find((l) => l.id === linkId)!.shapes[rec.index]!, placed), node: linkId});
    }
    this.addFixture(vesselFixtureId(vesselId), solids);
    // The set-down vessel keeps its agent id, so contact exemptions written for it still apply.
    for (const i of this.fixtures.get(vesselFixtureId(vesselId))!) this.statics[i]!.agent = vesselId;
    v.placed = true;
    this.setAgentPose(vesselId, placed);
  }

  /**
   * Let an intended contact through, e.g. `{agent: 'chef-prep', link: 'hand_R'}` with `{agent: 'stockpot-1'}` while
   * stirring, or a hand with a counter's worktop node. Every field a selector names must match; fields it leaves out
   * match anything. Every other pair keeps colliding. Returns a function that removes the exemption.
   */
  allowContact(a: PairSelector, b: PairSelector): () => void {
    const entry: [PairSelector, PairSelector] = [{...a}, {...b}];
    this.ignored.push(entry);
    return () => {
      const i = this.ignored.indexOf(entry);
      if (i >= 0) this.ignored.splice(i, 1);
    };
  }

  /**
   * A finite-compliance contact between named solids, such as a gripper's rubber pad
   * (`{agent, link, shape: bodyLinkShapeIndices(...)}`) and the measured handle of a vessel
   * (`{agent: vessel, shape: solidsNear(...)}`).
   * - The pair may press in by up to `depth_m`, the pad's give, and slide or turn along the contact freely.
   * - A crossing deeper than that is blocked like any contact. If the pair already starts deeper, it may come out but
   *   not go further in.
   * - Every solid either selector leaves out keeps colliding as usual.
   * - Each step the pair is reported in `AgentResolution.touches` while it touches (gap at most the skin).
   *
   * An `allowContact` exemption covering the same pair takes precedence for blocking. Returns a function that removes
   * the rule.
   */
  allowCompliantContact(a: PairSelector, b: PairSelector, depth_m: number): () => void {
    if (!(Number.isFinite(depth_m) && depth_m > 0)) throw new Error('spatial_contacts: compliant depth must be a length > 0');
    return this.registerContactDepth(a, b, depth_m);
  }

  /** The pair can reach its actual hard surfaces through the navigation skin, with zero permitted penetration. */
  allowSurfaceContact(a: PairSelector, b: PairSelector): () => void {
    return this.registerContactDepth(a, b, 0);
  }

  private registerContactDepth(a: PairSelector, b: PairSelector, depth_m: number): () => void {
    const entry = {a: {...a}, b: {...b}, depth: depth_m};
    this.compliance.push(entry);
    return () => {
      const i = this.compliance.indexOf(entry);
      if (i >= 0) this.compliance.splice(i, 1);
    };
  }

  /** The deepest registered allowance, zero for hard surface contact, undefined for ordinary navigation clearance. */
  private giveOf(x: ShapeRec, y: ShapeRec): number | undefined {
    let give: number | undefined;
    for (const {a, b, depth} of this.compliance) {
      if ((selects(a, x) && selects(b, y)) || (selects(a, y) && selects(b, x))) give = Math.max(give ?? 0, depth);
    }
    return give;
  }

  /** Whether this contact permits touching at zero navigation skin (compliant or hard surface-allowed). */
  private allowsZeroSkin(c: ContactPoint): boolean {
    if (c.compliant) return true;
    if (!this.compliance.length) return false;
    const match = (sel: PairSelector, s: ContactSide) => {
      const agent = s.agent ?? (s.fixture?.startsWith('vessel:') ? s.fixture.slice(7) : undefined);
      return (sel.agent === undefined || sel.agent === agent) &&
        (sel.link === undefined || sel.link === s.link) &&
        (sel.fixture === undefined || sel.fixture === s.fixture) &&
        (sel.node === undefined || sel.node === s.node) &&
        (sel.shape === undefined || (typeof sel.shape === 'number' ? sel.shape === s.shape : sel.shape.includes(s.shape))) &&
        (sel.mount === undefined || sel.mount === s.mount);
    };
    return this.compliance.some(({a, b}) =>
      (match(a, c.a) && match(b, c.b)) || (match(a, c.b) && match(b, c.a)));
  }

  /** An agent's solids as registered, each in its link's frame, with the index selectors and contacts use. */
  agentSolids(id: string): Array<{link: string; shape: number; solid: SolidShape}> {
    const a = this.mustAgent(id);
    return a.def.links.flatMap((l) => l.shapes.map((solid, shape) => ({link: l.id, shape, solid})));
  }

  /** Record each reported self pair's gap at the last commit without changing its sweep witness. */
  measureCommittedSelfGaps(contacts: readonly ContactPoint[]) {
    for (const c of contacts) {
      const {a, b} = c;
      if (a.agent === undefined || a.agent !== b.agent || a.link === undefined || b.link === undefined) continue;
      const actor = this.agents.get(a.agent);
      const x = actor?.links.get(a.link)?.[a.shape], y = actor?.links.get(b.link)?.[b.shape];
      const px = actor?.committed?.get(a.link), py = actor?.committed?.get(b.link);
      if (!x || !y || !px || !py) continue;
      const g: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
      // The hull search remembers its support vertex. Share the immutable geometry
      // but keep both search seeds and the solver's GJK scratch out of the readback.
      c.committed_gap_m = gapBetween(sharedGjk, {...x.cv, supportVertex: 0}, px, {...y.cv, supportVertex: 0}, py, g).gap;
    }
  }

  /**
   * An agent's solids within `within_m` of a point given in their link's frame (a vessel's: the vessel frame), nearest
   * first, by their exact surface distance (negative inside). This is how a measured grip anchor names its handle.
   */
  solidsNear(id: string, point: Vec3, within_m: number, link?: string): Array<{link: string; shape: number; gap_m: number}> {
    const a = this.mustAgent(id);
    const probe = compileShape({kind: 'sphere', c: [...point], r: 0});
    const g: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
    const out: Array<{link: string; shape: number; gap_m: number}> = [];
    for (const [linkId, recs] of a.links) {
      if (link !== undefined && linkId !== link) continue;
      for (const rec of recs) {
        gapBetween(this.gjk, rec.cv, null, probe, null, g);
        if (g.gap <= within_m) out.push({link: linkId, shape: rec.index, gap_m: g.gap});
      }
    }
    return out.sort((x, y) => x.gap_m - y.gap_m);
  }

  /**
   * Every pair of solids, one named by each selector, whose exact gap at the committed poses is at most `within_m`
   * (negative: overlapping by that depth), as contacts from `a`'s side, toi 1. Placed vessels and fixtures count where
   * they lie, a carried load where its carrier last put it, and a load against its own carrier too. Solids of one agent
   * are never paired with each other. This measures a grasp: which solids of a hand touch which of a vessel, and how
   * deep.
   */
  gapsBetween(a: PairSelector, b: PairSelector, within_m: number): ContactPoint[] {
    if (!(Number.isFinite(within_m) && within_m >= 0)) throw new Error('spatial_contacts: gapsBetween needs a distance >= 0');
    return this.pairsWithin([[a, b]], within_m, true).map(({x, y, g}) => this.touchContact(x, y, g, false));
  }

  /** Can the actor and its load translate through these successive offsets, holding every link's current attitude?
   * Each pair's starting support plane must keep its clearance, up to the skin. Gait still goes through resolve(). */
  translationClear(id: string, offsets: readonly Vec3[]): boolean {
    const actor = this.mustAgent(id);
    if (!actor.committed || actor.placed || actor.carrier) throw new Error('translationClear requires a posed free actor');
    if (!offsets.length) return true;
    const low: Vec3 = [0, 0, 0], high: Vec3 = [0, 0, 0];
    for (const offset of offsets) {
      for (const i of [0, 1, 2] as const) {
        if (!Number.isFinite(offset[i])) throw new Error('translationClear requires finite offsets');
        low[i] = Math.min(low[i], offset[i]);
        high[i] = Math.max(high[i], offset[i]);
      }
    }
    type Solid = {cv: Convex; pose: RigidPose | null; box: Float64Array};
    const moving: Solid[] = [], peers: Solid[] = [];
    for (const [key, other] of this.agents) {
      if (other.placed || !other.committed) continue;
      const translates = key === id || other.carrier === id;
      for (const [link, shapes] of other.links) {
        const pose = other.committed.get(link);
        if (!pose) continue;
        for (const {cv} of shapes) {
          const box = new Float64Array(6);
          solidAabb(cv, pose, box, translates ? this.skin : 0);
          (translates ? moving : peers).push({cv, pose, box});
        }
      }
    }
    if (!moving.length) return true;
    const entire = new Float64Array([Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity]);
    for (const {box} of moving) for (const i of [0, 1, 2] as const) {
      entire[i] = Math.min(entire[i]!, box[i]! + low[i]);
      entire[i + 3] = Math.max(entire[i + 3]!, box[i + 3]! + high[i]);
    }
    // A dense kitchen column can contain thousands of fitted triangles. Collect the ones near the entire
    // worker once, then test their bounds against each moving solid's actual path.
    const nearby = peers.filter(s => overlaps(entire, s.box)), seen = new Set<number>();
    for (const key of this.cellsOf(entire)) {
      const column = this.grid.get(key);
      if (!column) continue;
      for (const index of this.atHeight(column, entire)) {
        const solid = this.statics[index]!;
        if (!overlaps(entire, solid.aabb) || seen.has(index)) continue;
        seen.add(index);
        nearby.push({cv: solid.cv, pose: null, box: solid.aabb});
      }
    }
    const swept = new Float64Array(6);
    const g: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
    for (const body of moving) {
      for (const i of [0, 1, 2] as const) {
        swept[i] = body.box[i]! + low[i];
        swept[i + 3] = body.box[i + 3]! + high[i];
      }
      const blocked = nearby.some(other => {
        if (!overlaps(swept, other.box) || !crossesTranslation(body.box, other.box, offsets)) return false;
        // Both support seeds are private to the query. Use actual extreme points along the chosen plane.
        const a = {...body.cv, supportVertex: 0}, b = {...other.cv, supportVertex: 0};
        gapBetween(sharedGjk, a, body.pose, b, other.pose, g);
        const minimum = Math.min(g.gap, this.skin) - 1e-8;
        gapAlong(a, body.pose, b, other.pose, g.n, g);
        if (g.gap < minimum) return true;
        return offsets.some(d => g.gap + d[0] * g.n[0] + d[1] * g.n[1] + d[2] * g.n[2] < minimum);
      });
      if (blocked) return false;
    }
    return true;
  }

  /** A pair found at the committed poses, as a contact from x's side. */
  private touchContact(x: ShapeRec, y: ShapeRec, g: GapResult, compliant: boolean): ContactPoint {
    const side = (rec: ShapeRec): ContactSide => {
      if ((rec as StaticSolid).aabb && rec.fixture !== undefined) {
        const b: ContactSide = {fixture: rec.fixture, shape: rec.index};
        if (rec.node !== undefined) b.node = rec.node;
        if (rec.mount !== undefined) b.mount = rec.mount;
        return b;
      }
      return {agent: rec.agent, link: rec.link, shape: rec.index};
    };
    return {
      a: side(x), b: side(y), toi: 1, pass: 0,
      point: [(g.pa[0] + g.pb[0]) / 2, (g.pa[1] + g.pb[1]) / 2, (g.pa[2] + g.pb[2]) / 2],
      normal: [...g.n], gap_m: g.gap, ...(compliant ? {compliant: true} : {}),
    };
  }

  /**
   * The compliant pairs touching at the committed poses, gap at most the skin. Each rule's solids are found by its
   * selectors, so a pad on the handle of a carried load counts as well as one on a placed vessel.
   */
  private compliantTouches(): Array<{x: ShapeRec; y: ShapeRec; yStatic: boolean; g: GapResult}> {
    if (!this.compliance.length) return [];
    const soft = this.compliance.filter(rule => rule.depth > 0);
    return this.pairsWithin(soft.map(({a, b}) => [a, b] as const), this.skin, false);
  }

  /**
   * Pairs of solids named by each selector pair, at most `within` apart at the committed poses. Unordered pairs are
   * found from both sides once; `ordered` keeps x on the first selector's side.
   */
  private pairsWithin(
    rules: ReadonlyArray<readonly [PairSelector, PairSelector]>, within: number, ordered: boolean,
  ): Array<{x: ShapeRec; y: ShapeRec; yStatic: boolean; g: GapResult}> {
    const out: Array<{x: ShapeRec; y: ShapeRec; yStatic: boolean; g: GapResult}> = [];
    const margin = Math.max(within, this.skin);
    type Held = {rec: ShapeRec; pose: RigidPose | null; owner: string; isStatic: boolean; box: Float64Array};
    const solidsOf = (sel: PairSelector): Held[] => {
      const found: Held[] = [];
      for (const [id, a] of this.agents) {
        if (sel.agent !== undefined && sel.agent !== id) continue;
        if (a.placed || !a.committed) continue;
        for (const [linkId, recs] of a.links) {
          const pose = a.committed.get(linkId);
          if (!pose) continue;
          for (const rec of recs) {
            if (!selects(sel, rec)) continue;
            const box = new Float64Array(6);
            solidAabb(rec.cv, pose, box, margin);
            found.push({rec, pose, owner: id, isStatic: false, box});
          }
        }
      }
      const fixtureIds = sel.fixture !== undefined ? [sel.fixture] : sel.agent !== undefined ? [vesselFixtureId(sel.agent)] : [...this.fixtures.keys()];
      for (const fid of fixtureIds) {
        for (const i of this.fixtures.get(fid) ?? []) {
          const s = this.statics[i]!;
          if (selects(sel, s)) found.push({rec: s, pose: null, owner: s.agent ?? `fixture:${fid}`, isStatic: true, box: s.aabb});
        }
      }
      return found;
    };
    const pairSeen = new Map<ShapeRec, Set<ShapeRec>>();
    for (const [a, b] of rules) {
      const left = solidsOf(a), right = solidsOf(b);
      const orders: ReadonlyArray<readonly [Held[], Held[]]> = ordered ? [[left, right]] : [[left, right], [right, left]];
      for (const [xs, ys] of orders) {
        for (const x of xs) {
          // Unordered, a moving solid leads; ordered, x keeps its side and only fixture pairs are left out.
          if (x.isStatic && !ordered) continue;
          for (const y of ys) {
            if ((x.isStatic && y.isStatic) || x.owner === y.owner || !overlaps(x.box, y.box)) continue;
            const done = pairSeen.get(x.rec) ?? new Set<ShapeRec>();
            if (done.has(y.rec) || pairSeen.get(y.rec)?.has(x.rec)) continue;
            done.add(y.rec);
            pairSeen.set(x.rec, done);
            const g: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
            gapBetween(this.gjk, x.rec.cv, x.pose, y.rec.cv, y.pose, g);
            if (g.gap <= within) out.push({x: x.rec, y: y.rec, yStatic: y.isStatic, g});
          }
        }
      }
    }
    return out;
  }

  private exempt(x: ShapeRec, y: ShapeRec): boolean {
    for (const [a, b] of this.ignored) {
      if ((selects(a, x) && selects(b, y)) || (selects(a, y) && selects(b, x))) return true;
    }
    return false;
  }

  committedPose(id: string): {root: RigidPose; links: Record<string, RigidPose>} | null {
    const a = this.agents.get(id);
    if (!a?.committed || !a.committedRoot) return null;
    return {root: clonePose(a.committedRoot), links: Object.fromEntries([...a.committed].map(([k, v]) => [k, clonePose(v)]))};
  }

  /** True when any vessel is currently attached to `id` as its carrier. */
  hasCarriedVessel(id: string): boolean {
    for (const v of this.agents.values()) if (v.carrier === id) return true;
    return false;
  }

  /**
   * How a named fixture holds up a vessel at `pose`: the vessel's world pose, as accepted (null: its committed pose).
   * The result comes from the actual solids, the vessel's own in its frame (as carried) and the fixture's as
   * registered. A pair supports when:
   * - its surface gap lies within `tolerance_m`, whether above the fixture or sunk into it by no more than that;
   * - its contact normal (from the fixture toward the vessel) has an upward component of at least `minUp`
   *   (default cos 45°).
   *
   * Where the surfaces touch so closely that the gap fixes no normal (core distance under 0.1 µm), the normal is
   * measured with the vessel raised 10 µm, and raising it must open the gap: a solid beside the vessel or above it
   * gives no support. Returns the supporting pair with the smallest gap magnitude, or null. Whether the vessel's
   * weight lies over its supports is not judged.
   */
  restingSupport(vesselId: string, pose: RigidPose | null, fixtureId: string, tolerance_m = 0.002, minUp = Math.SQRT1_2): RestingSupport | null {
    const v = this.mustAgent(vesselId);
    const at = pose ?? v.committedRoot;
    if (!at) throw new Error(`spatial_contacts: ${vesselId} has no pose to test for support`);
    const indices = this.fixtures.get(fixtureId);
    if (!indices) throw new Error(`spatial_contacts: unknown fixture ${fixtureId}`);
    if (!(Number.isFinite(tolerance_m) && tolerance_m >= 0)) throw new Error('spatial_contacts: support tolerance must be a finite length >= 0');
    if (!(minUp > 0 && minUp <= 1)) throw new Error('spatial_contacts: minUp must lie in (0, 1]');
    const raised: RigidPose = {p: [at.p[0], at.p[1], at.p[2] + SUPPORT_LIFT], q: at.q};
    const g: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
    const lifted: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
    const box = new Float64Array(6);
    let best: RestingSupport | null = null;
    for (const recs of v.links.values()) {
      for (const rec of recs) {
        solidAabb(rec.cv, at, box, tolerance_m);
        for (const i of indices) {
          const s = this.statics[i]!;
          if (!overlaps(box, s.aabb)) continue;
          gapBetween(this.gjk, rec.cv, at, s.cv, null, g);
          if (g.gap > tolerance_m || g.gap < -tolerance_m) continue;
          const radii = rec.cv.radius + s.cv.radius;
          let n: Vec3 = g.n, pa: Vec3 = g.pa;
          const pb: Vec3 = g.pb;
          if (Math.abs(g.gap + radii) < SUPPORT_TOUCH) {
            gapBetween(this.gjk, rec.cv, raised, s.cv, null, lifted);
            if (lifted.gap + radii < SUPPORT_TOUCH || lifted.gap - g.gap < 0.5 * SUPPORT_LIFT * minUp) continue;
            n = lifted.n;
            pa = [lifted.pa[0], lifted.pa[1], lifted.pa[2] - SUPPORT_LIFT];
          }
          if (!(n[2] >= minUp)) continue;
          if (best && Math.abs(best.gap_m) <= Math.abs(g.gap)) continue;
          const b: ContactSide = {fixture: fixtureId, shape: s.index};
          if (s.node !== undefined) b.node = s.node;
          if (s.mount !== undefined) b.mount = s.mount;
          best = {
            a: {agent: vesselId, link: rec.link, shape: rec.index}, b, gap_m: g.gap, normal: [n[0], n[1], n[2]],
            point: [(pa[0] + pb[0]) / 2, (pa[1] + pb[1]) / 2, (pa[2] + pb[2]) / 2],
          };
        }
      }
    }
    return best;
  }

  /** Whether a named fixture holds up a vessel at `pose`, as `restingSupport` finds it. */
  restingOn(vesselId: string, pose: RigidPose | null, fixtureId: string, tolerance_m = 0.002): boolean {
    return this.restingSupport(vesselId, pose, fixtureId, tolerance_m) !== null;
  }

  private mustAgent(id: string): AgentState {
    const a = this.agents.get(id);
    if (!a) throw new Error(`spatial_contacts: unknown agent ${id}`);
    return a;
  }

  /* ----- resolution ----- */

  /**
   * Resolve one step of simultaneous proposals against the fixtures, the stationary agents and each other.
   * The accepted poses are committed and returned.
   */
  resolve(proposals: AgentProposal[]): FrameResolution {
    const t0 = performance.now();
    const gjkCalls0 = this.gjk.calls;
    const stats: ContactStats = {
      staticSolids: this.staticSolidCount, bodies: 0, staticPairs: 0, dynamicPairs: 0, gjkCalls: 0, events: 0, passes: 0,
      maxLinkRotation_rad: 0, ms: 0,
    };
    const byId = new Map<string, AgentProposal>();
    for (const p of proposals) {
      if (byId.has(p.id)) throw new Error(`spatial_contacts: two proposals for ${p.id}`);
      const a = this.mustAgent(p.id);
      if (a.carrier) throw new Error(`spatial_contacts: ${p.id} is carried by ${a.carrier}; propose the carrier`);
      byId.set(p.id, p);
    }
    // Vessels picked up or set down by this step's proposals.
    for (const p of proposals) {
      for (const [vid, m] of Object.entries(p.carried ?? {})) {
        let v = this.agents.get(vid);
        if (!v) {
          if (!m.shapes?.length) throw new Error(`spatial_contacts: ${p.id} carries unknown vessel ${vid} without shapes`);
          this.registerAgent({id: vid, kind: 'vessel', links: [{id: 'body', shapes: m.shapes}]});
          v = this.agents.get(vid)!;
        }
        if (v.carrier !== p.id) this.attachVessel(vid, p.id);
        if (!v.committedRoot) this.setAgentPose(vid, m.from);
      }
    }
    for (const [vid, v] of this.agents) {
      const p = v.carrier ? byId.get(v.carrier) : undefined;
      if (p && !v.carrierLink && !p.carried?.[vid] && v.committedRoot) this.detachVessel(vid, v.committedRoot);
    }

    // Link motions for every agent that takes part: proposed, or stationary at its committed pose.
    const motions = new Map<string, GroupMotion>();
    for (const [id, a] of this.agents) {
      if (a.carrier || a.placed) continue;
      const p = byId.get(id);
      const links = new Map<string, LinkMotion>();
      let root: LinkMotion;
      if (p) {
        root = {from: clonePose(p.root.from), to: clonePose(p.root.to)};
        for (const linkId of a.links.keys()) {
          const m = p.links[linkId];
          if (m) links.set(linkId, {from: clonePose(m.from), to: clonePose(m.to)});
          else {
            const rel = this.relativeToRoot(a, linkId);
            links.set(linkId, {from: composePose(root.from, rel), to: composePose(root.to, rel)});
          }
        }
      } else {
        if (!a.committed || !a.committedRoot) continue;
        root = {from: clonePose(a.committedRoot), to: clonePose(a.committedRoot)};
        for (const [linkId, pose] of a.committed) links.set(linkId, {from: clonePose(pose), to: clonePose(pose)});
      }
      motions.set(id, {root, links, carried: new Map()});
    }
    // Carried vessels ride in their carrier's group.
    for (const [id, v] of this.agents) {
      if (!v.carrier) continue;
      const carrier = motions.get(v.carrier);
      if (!carrier) continue;
      const p = byId.get(v.carrier);
      let m: LinkMotion | undefined = p?.carried?.[id];
      if (!m && v.carrierLink && v.carrierOffset) {
        const lm = carrier.links.get(v.carrierLink);
        if (!lm) throw new Error(`spatial_contacts: ${v.carrier} has no link ${v.carrierLink} for ${id}`);
        m = {from: composePose(lm.from, v.carrierOffset), to: composePose(lm.to, v.carrierOffset)};
      }
      if (!m && v.committedRoot) m = {from: clonePose(v.committedRoot), to: clonePose(v.committedRoot)};
      if (!m) throw new Error(`spatial_contacts: no motion for carried vessel ${id}`);
      carrier.carried.set(id, {from: clonePose(m.from), to: clonePose(m.to)});
    }

    // A distal body's origin follows its upstream hinges. Sample all participants
    // on the same clock when a motor step needs intermediate FK configurations.
    const groupIds = [...motions.keys()];
    const arcs = new Map<string, NonNullable<ReturnType<typeof jointArc>>>();
    let pieces = 1;
    for (const p of proposals) {
      const frames = this.mustAgent(p.id).def.frames;
      const arc = frames && jointArc(p, frames);
      if (arc) { arcs.set(p.id, arc); pieces = Math.max(pieces, arc.pieces); }
    }
    const configuration = (id: string, t: number): GroupPose => {
      const m = motions.get(id)!;
      const joints = t > 0 && t < 1 ? arcs.get(id)?.at(t) : undefined;
      const sample = (lm: LinkMotion) => t === 0 ? lm.from : t === 1 ? lm.to : interpolatePose(lm, t);
      const links = new Map<string, RigidPose>();
      m.links.forEach((lm, k) => links.set(k, joints?.get(k) ?? sample(lm)));
      const carried = new Map<string, RigidPose>();
      for (const [vid, lm] of m.carried) {
        const v = this.mustAgent(vid);
        const wrist = v.carrierLink && joints?.get(v.carrierLink);
        carried.set(vid, wrist && v.carrierOffset && !byId.get(id)?.carried?.[vid]
          ? composePose(wrist, v.carrierOffset) : sample(lm));
      }
      return {root: sample(m.root), links, carried};
    };
    const fraction = new Map<string, number>();
    const contacts = new Map<string, ContactPoint[]>();
    let direct = pieces === 1 ? this.buildPass(groupIds, id => motions.get(id)!, byId, stats) : null;
    if (direct) {
      this.runPass(direct, 0, stats);
      // An external stop part way through a small step still needs the true mounted axle positions.
      if (direct.groups.some(g => g.siblingPlane && g.s > 0 && g.s < 1)) direct = null;
    }
    if (!direct) {
      // Another robot's faster motor or an earlier impact puts every participant on an
      // intermediate clock. The world-space chord between two axle ends cuts through their caps.
      for (const p of proposals) {
        const frames = this.mustAgent(p.id).def.frames;
        if (!frames || arcs.has(p.id)) continue;
        const arc = jointArc(p, frames, true);
        if (arc) {
          arcs.set(p.id, arc);
          pieces = Math.max(pieces, arc.pieces);
        }
      }
    }
    const pass = direct ?? this.sweepJointArcs(groupIds, byId, configuration, pieces, stats);
    const all = pass.found;
    const accepted = new Map<string, GroupPose>();
    for (const g of pass.groups) {
      fraction.set(g.id, g.s);
      contacts.set(g.id, g.contacts);
      accepted.set(g.id, configuration(g.id, g.s));
    }

    // Slide passes: the clipped yielding agents translate along their contact normals.
    const sameGroup = (groupId: string, c: ContactPoint) => {
      const ownerOf = (s: ContactSide) => (s.agent ? (this.agents.get(s.agent)?.carrier ?? s.agent) : null);
      const oa = ownerOf(c.a), ob = ownerOf(c.b);
      return oa !== null && ob !== null && oa === ob && oa === groupId;
    };
    const slide = new Map<string, Vec3>();
    for (let iteration = 1; iteration <= this.slideIterations; iteration++) {
      const sliding = new Map<string, Vec3>();
      for (const [id, m] of motions) {
        const a = this.agents.get(id)!;
        if (a.kinematic || !byId.has(id)) continue;
        const cs = (contacts.get(id) ?? []).filter(c => !sameGroup(id, c));
        if (!cs.length) continue;
        const acc = accepted.get(id)!;
        const remaining: Vec3 = [
          m.root.to.p[0] - acc.root.p[0], m.root.to.p[1] - acc.root.p[1], m.root.to.p[2] - acc.root.p[2],
        ];
        const skipPush = new Set<ContactPoint>(cs.filter(c => this.allowsZeroSkin(c)));
        const r = slideTranslation(remaining, cs, this.skin, a.planar, iteration - 1, skipPush);
        if (Math.hypot(...r) < 1e-6) continue;
        sliding.set(id, r);
      }
      if (!sliding.size) break;
      const slideMotion = (id: string) => {
        const acc = accepted.get(id)!;
        const r = sliding.get(id) ?? ZERO;
        const shift = (p: RigidPose): LinkMotion => ({from: clonePose(p), to: {p: [p.p[0] + r[0], p.p[1] + r[1], p.p[2] + r[2]], q: [...p.q]}});
        return {
          root: shift(acc.root),
          links: new Map([...acc.links].map(([k, p]) => [k, shift(p)])),
          carried: new Map([...acc.carried].map(([k, p]) => [k, shift(p)])),
        };
      };
      const pass = this.buildPass(groupIds, slideMotion, sliding, stats);
      this.runPass(pass, iteration, stats);
      for (const g of pass.groups) {
        const r = sliding.get(g.id);
        if (!r) continue;
        const s = g.s;
        const acc = accepted.get(g.id)!;
        const move = (p: RigidPose): RigidPose => ({p: [p.p[0] + r[0] * s, p.p[1] + r[1] * s, p.p[2] + r[2] * s], q: p.q});
        acc.root = move(acc.root);
        for (const [k, p] of acc.links) acc.links.set(k, move(p));
        for (const [k, p] of acc.carried) acc.carried.set(k, move(p));
        const prev = slide.get(g.id) ?? [0, 0, 0];
        slide.set(g.id, [prev[0] + r[0] * s, prev[1] + r[1] * s, prev[2] + r[2] * s]);
        contacts.get(g.id)!.push(...g.contacts);
      }
      all.push(...pass.found);
    }

    // Commit and report.
    const out = new Map<string, AgentResolution>();
    for (const [id, acc] of accepted) {
      const a = this.agents.get(id)!;
      a.committedRoot = clonePose(acc.root);
      a.committed = new Map([...acc.links].map(([k, p]) => [k, clonePose(p)]));
      for (const [vid, pose] of acc.carried) this.setAgentPose(vid, pose);
      if (!byId.has(id)) continue;
      const s = slide.get(id) ?? [0, 0, 0];
      out.set(id, {
        id,
        fraction: fraction.get(id) ?? 1,
        root: clonePose(acc.root),
        links: Object.fromEntries([...acc.links].map(([k, p]) => [k, clonePose(p)])),
        carried: Object.fromEntries([...acc.carried].map(([k, p]) => [k, clonePose(p)])),
        slide: s,
        slid: Math.hypot(...s) > 0,
        contacts: contacts.get(id) ?? [],
        touches: [],
      });
    }
    // Compliant pairs touching at the accepted poses, on the side of each proposing agent (or its carrier).
    const ownerOf = (rec: ShapeRec) => {
      if (rec.agent === undefined) return undefined;
      return this.agents.get(rec.agent)?.carrier ?? rec.agent;
    };
    for (const {x, y, yStatic, g} of this.compliantTouches()) {
      const c = this.touchContact(x, y, g, true);
      const ox = ownerOf(x), oy = yStatic ? undefined : ownerOf(y);
      if (ox !== undefined) out.get(ox)?.touches.push(c);
      if (oy !== undefined && oy !== ox) out.get(oy)?.touches.push(flipContact(c));
    }
    stats.gjkCalls = this.gjk.calls - gjkCalls0;
    stats.ms = performance.now() - t0;
    return {agents: out, contacts: all, stats};
  }

  /** A link's pose relative to the root, from the last commit; the root frame itself when never committed. */
  private relativeToRoot(a: AgentState, linkId: string): RigidPose {
    if (a.committed?.get(linkId) && a.committedRoot) {
      return composePose(invertPose(a.committedRoot), a.committed.get(linkId)!);
    }
    return {p: [0, 0, 0], q: [...IDQ]};
  }

  /**
   * Sweep the loads `carrier` carries against its own solids, as `carrierContact` does for every carrier, under the
   * same exemptions and compliant pairs. Returns a function that stops it.
   */
  sweepCarried(carrier: string): () => void {
    const n = (this.sweptCarriers.get(carrier) ?? 0) + 1;
    this.sweptCarriers.set(carrier, n);
    let done = false;
    return () => {
      if (done) return;
      done = true;
      const left = (this.sweptCarriers.get(carrier) ?? 1) - 1;
      if (left > 0) this.sweptCarriers.set(carrier, left);
      else this.sweptCarriers.delete(carrier);
    };
  }

  /** Whether loads carried by `carrier` are swept against it (`carrierContact`, or `sweepCarried`). */
  sweepsCarried(carrier: string): boolean {
    return this.carrierContact || this.sweptCarriers.has(carrier);
  }

  /**
   * A joint can drive one link into another while the base stays still. Sweep distinct robot bodies and
   * carried loads in the same group. The earliest impact limits their shared articulation fraction.
   */
  private internalPairs(bodies: Body[], groups: Group[], i: number, j: number, out: ShapePair[][]) {
    const P = bodies[i]!, Q = bodies[j]!;
    const g = groups[P.group]!;
    if (!g.moving || g.kinematic) return;
    let vi: number, li: number;
    if (P.agentId === Q.agentId) {
      if (P.rigidBody === Q.rigidBody) return;
      [vi, li] = [i, j];
    } else {
      if (this.agents.get(P.agentId)?.carrier === Q.agentId) [vi, li] = [i, j];
      else if (this.agents.get(Q.agentId)?.carrier === P.agentId) [vi, li] = [j, i];
      else return;
      const carrier = bodies[li]!;
      if (!carrier.staffTorso && !this.sweepsCarried(carrier.agentId)) return;
    }
    const V = bodies[vi]!, L = bodies[li]!;
    const r0 = V.displacement ??= composePose(V.to, invertPose(V.from));
    const r1 = L.displacement ??= composePose(L.to, invertPose(L.from));
    const still = Math.hypot(r1.p[0] - r0.p[0], r1.p[1] - r0.p[1], r1.p[2] - r0.p[2]) < 1e-9 && quatAngle(r0.q, r1.q) < 1e-9;
    if (still) return;
    V.shapes.forEach((sv, si) => {
      const boxV = V.shapeAabbs[si]!;
      if (!overlaps(boxV, L.aabb)) return;
      L.shapes.forEach((sl, sj) => {
        if (sv.bearings?.has(sl)) return;
        if (!overlaps(boxV, L.shapeAabbs[sj]!)) return;
        if (V.agentId === L.agentId && V.parentMotion && V.parentMotion === L.parentMotion &&
          sv.cv.kind === K_CYL && sl.cv.kind === K_CYL && keepAxialPlane(V, sv, L, sl)) {
          g.siblingPlane = true;
          return;
        }
        if (this.ignored.length && this.exempt(sv, sl)) return;
        const pair: ShapePair = {bi: vi, si, bj: li, sj, solid: null, tau: NaN, initialOverlap: false};
        if (this.compliance.length) {
          const give = this.giveOf(sv, sl);
          if (give !== undefined) pair.give = give;
        }
        out[V.group]!.push(pair);
      });
    });
  }

  private buildPass(
    groupIds: string[],
    motionOf: (id: string, index: number) => GroupMotion,
    movers: Map<string, unknown>,
    stats: ContactStats,
    stationaryBodies?: WeakMap<GroupMotion, Body[]>,
  ) {
    const bodies: Body[] = [];
    const groups: Group[] = [];
    const endBounds = new Float64Array(6);
    for (const id of groupIds) {
      const a = this.agents.get(id)!;
      const m = motionOf(id, groups.length);
      const g: Group = {id, kinematic: a.kinematic, moving: false, s: 1, bodies: [], contacts: []};
      const existing = stationaryBodies?.get(m);
      if (existing) {
        for (const body of existing) {
          g.bodies.push(bodies.length);
          bodies.push(body);
        }
        groups.push(g);
        continue;
      }
      const supplied = (movers.get(id) as AgentProposal | undefined)?.links;
      const fullHierarchy = supplied && a.def.frames?.every(frame => supplied[frame.id]);
      const addBody = (agentId: string, linkId: string, shapes: ShapeRec[], lm: LinkMotion, reach: number) => {
        const dp: Vec3 = [lm.to.p[0] - lm.from.p[0], lm.to.p[1] - lm.from.p[1], lm.to.p[2] - lm.from.p[2]];
        const theta = quatAngle(lm.from.q, lm.to.q);
        const translation = Math.hypot(dp[0], dp[1], dp[2]);
        const moving = movers.has(id) && (translation > 1e-12 || theta > 1e-12);
        if (moving) g.moving = true;
        stats.maxLinkRotation_rad = Math.max(stats.maxLinkRotation_rad, theta);
        const shapeAabbs = shapes.map((s) => {
          const box = new Float64Array(6);
          sweptAabb(s, lm, theta, this.skin + CONTACT_TOLERANCE, box, endBounds);
          return box;
        });
        // A single-solid link already has its exact swept bounds. Only a
        // compound link needs a separate union during each joint-arc probe.
        const aabb = shapeAabbs.length === 1 ? shapeAabbs[0]! :
          new Float64Array([Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity]);
        if (shapeAabbs.length !== 1) {
          for (const box of shapeAabbs) {
            for (let i = 0; i < 3; i++) {
              aabb[i] = Math.min(aabb[i]!, box[i]!);
              aabb[i + 3] = Math.max(aabb[i + 3]!, box[i + 3]!);
            }
          }
        }
        // The slerp turns about one world axis: the vector part of to·from⁻¹.
        const turn = qMul(lm.to.q, [-lm.from.q[0], -lm.from.q[1], -lm.from.q[2], lm.from.q[3]]);
        const tl = Math.hypot(turn[0], turn[1], turn[2]);
        const sign = shortestTurnSign(lm.from.q, lm.to.q, quatDot(lm.from.q, lm.to.q));
        const axis: Vec3 = theta > 0 && tl > 1e-15 ? [sign * turn[0] / tl, sign * turn[1] / tl, sign * turn[2] / tl] : [0, 0, 0];
        g.bodies.push(bodies.length);
        const agent = this.agents.get(agentId)!, parent = agent.frameParents.get(linkId);
        bodies.push({group: groups.length, shapes, from: lm.from, to: lm.to, dp, translation, theta, reach, aabb, shapeAabbs, axis,
          linkId, agentId, rigidBody: agent.rigidBodies.get(linkId),
          staffTorso: agent.def.kind === 'human' && (linkId === 'torso_upper' || linkId === 'torso_lower'),
          parentMotion: fullHierarchy && parent && agentId === id ? m.links.get(parent) : undefined});
      };
      for (const [linkId, lm] of m.links) addBody(id, linkId, a.links.get(linkId)!, lm, a.reach.get(linkId)!);
      for (const [vid, lm] of m.carried) {
        const v = this.agents.get(vid)!;
        for (const [linkId, shapes] of v.links) addBody(vid, linkId, shapes, lm, v.reach.get(linkId)!);
      }
      if (stationaryBodies && !g.moving) stationaryBodies.set(m, g.bodies.map(i => bodies[i]!));
      groups.push(g);
    }
    stats.bodies = Math.max(stats.bodies, bodies.length);
    return {bodies, groups, found: [] as ContactPoint[]};
  }

  /** Follow the same simulated time for every arm, door and load. Once a group
   * stops, later arrivals meet it at its actual accepted configuration. */
  private sweepJointArcs(
    ids: string[], movers: Map<string, AgentProposal>, configuration: (id: string, t: number) => GroupPose,
    pieces: number, stats: ContactStats,
  ) {
    const groups = ids.map(id => ({id, s: 1, contacts: [] as ContactPoint[]}));
    const found: ContactPoint[] = [];
    const settledPairs = new Set<number>();
    const slice = (a: Map<string, RigidPose>, b: Map<string, RigidPose>) => {
      const links = new Map<string, LinkMotion>();
      a.forEach((from, key) => links.set(key, {from, to: b.get(key)!}));
      return links;
    };
    // A clipped group stays at its first contact while other groups finish the tick.
    // Keep its FK, per-solid indices and bounds across probes of this sweep only.
    const poses = groups.map(() => new Map<number, GroupPose>());
    const fixedMotions = new WeakMap<GroupPose, GroupMotion>();
    const fixedBodies = new WeakMap<GroupMotion, Body[]>();
    function interval(a: GroupPose, b: GroupPose) {
      return {root: {from: a.root, to: b.root}, links: slice(a.links, b.links), carried: slice(a.carried, b.carried)};
    }
    function state(t: number) {
      return groups.map((g, i) => {
        const time = Math.min(t, g.s), cache = poses[i]!;
        let pose = cache.get(time);
        if (!pose) {
          pose = configuration(g.id, time);
          cache.set(time, pose);
        }
        return pose;
      });
    }
    const probe = (before: GroupPose[], end: number, initial = false) => {
      const after = state(end);
      const pass = this.buildPass(ids, (_, i) => {
        const a = before[i]!, b = after[i]!;
        if (a !== b) return interval(a, b);
        let motion = fixedMotions.get(a);
        if (!motion) {
          motion = interval(a, a);
          fixedMotions.set(a, motion);
        }
        return motion;
      }, movers, stats, fixedBodies);
      const event = this.runPass(pass, 0, stats, initial, settledPairs);
      if (initial) {
        found.push(...pass.found);
        for (const [i, g] of pass.groups.entries()) groups[i]!.contacts.push(...g.contacts);
      }
      return {pass, event};
    };
    const same = (a: ContactSide, b: ContactSide) =>
      a.agent === b.agent && a.link === b.link && a.fixture === b.fixture && a.shape === b.shape;
    function record(list: ContactPoint[], contact: ContactPoint) {
      const initial = list.find(c => c.penetrating && same(c.a, contact.a) && same(c.b, contact.b));
      if (initial) Object.assign(initial, contact, {penetrating: true});
      else list.push(contact);
    }
    let lo = 0, initial = true;
    for (let i = 1; i <= pieces; i++) {
      const end = i / pieces;
      while (lo < end) {
        const before = state(lo);
        let {event, pass} = probe(before, end, initial);
        initial = false;
        if (!event) { lo = end; break; }
        // A chord hit gives a candidate time. Recheck the actual shortened FK
        // endpoints of both sides before accepting them, just as for a fixture.
        let time = lo + (end - lo) * event.t;
        for (let retry = 0; time > lo; retry++) {
          const trial = probe(before, time);
          if (!trial.event) break;
          event = trial.event;
          pass = trial.pass;
          time = retry === 2 ? lo : lo + (time - lo) * event.t * (retry === 0 ? .999 : .5);
        }
        const A = pass.bodies[event.pair.bi]!, B = pass.bodies[event.pair.bj];
        const accepted = state(time);
        const poseOf = (body: Body) => {
          const owner = accepted[body.group]!;
          return ids[body.group] === body.agentId ? owner.links.get(body.linkId)! : owner.carried.get(body.agentId)!;
        };
        const gap: GapResult = {gap: 0, coresOverlap: false, n: [0,0,1], pa: [0,0,0], pb: [0,0,0]};
        gapBetween(this.gjk, A.shapes[event.pair.si]!.cv, poseOf(A),
          B ? B.shapes[event.pair.sj]!.cv : event.pair.solid!.cv, B ? poseOf(B) : null, gap);
        const hit = this.contactFor({...event, t: time, gap}, pass.bodies, 0);
        stats.events++;
        record(found, hit);
        const stop = (g: number, c: ContactPoint) => {
          record(groups[g]!.contacts, c);
          if (!pass.groups[g]!.kinematic) groups[g]!.s = Math.min(time, groups[g]!.s);
        };
        stop(A.group, hit);
        if (B && A.group !== B.group) {
          stop(B.group, flipContact(hit));
          // Both yielding participants are now stopped. A kinematic partner
          // continues, and unrelated actors can still reach either of them.
          settledPairs.add(pairKey(A.group, B.group, ids.length));
        }
        lo = time;
      }
    }
    return {groups, found};
  }

  /** Time-ordered events for one pass; sets each group's executed fraction. */
  private runPass(pass: {bodies: Body[]; groups: Group[]; found: ContactPoint[]}, passIndex: number, stats: ContactStats,
    reportOverlaps = true, firstExcept?: ReadonlySet<number>) {
    const {bodies, groups} = pass;
    stats.passes++;
    const staticPairs: ShapePair[][] = groups.map(() => []);
    const dynamicPairs = new Map<number, ShapePair[]>();
    // Fixture slots can be sparse after removal. Stamp them with the
    // one-based body index so a multi-cell solid is visited once per body.
    if (this.seenSlots.length < this.statics.length) this.seenSlots = new Uint32Array(this.statics.length);
    else this.seenSlots.fill(0);
    const seen = this.seenSlots;
    const candidates: number[] = [];

    // Broad phase against the fixtures: moving yielding groups only (kinematic ones pass through fixtures).
    for (let bi = 0; bi < bodies.length; bi++) {
      const body = bodies[bi]!;
      const g = groups[body.group]!;
      if (!g.moving || g.kinematic || !body.shapes.length) continue;
      candidates.length = 0;
      const box = body.aabb;
      for (const key of this.cellsOf(box)) {
        const column = this.grid.get(key);
        if (!column) continue;
        for (const si of this.atHeight(column, box)) {
          if (seen[si] === bi + 1) continue;
          seen[si] = bi + 1;
          const s = this.statics[si]!;
          if (overlaps(box, s.aabb)) candidates.push(si);
        }
      }
      if (!candidates.length) continue;
      body.shapes.forEach((shape, si) => {
        const shapeBox = body.shapeAabbs[si]!;
        for (const ci of candidates) {
          const solid = this.statics[ci]!;
          if (!overlaps(shapeBox, solid.aabb)) continue;
          if (this.ignored.length && this.exempt(shape, solid)) continue;
          const pair: ShapePair = {bi, si, bj: -1, sj: solid.index, solid, tau: NaN, initialOverlap: false};
          if (this.compliance.length) {
            const give = this.giveOf(shape, solid);
            if (give !== undefined) pair.give = give;
          }
          staticPairs[body.group]!.push(pair);
        }
      });
    }

    // Broad phase between bodies: sort and sweep on x.
    const order = bodies.map((_, i) => i).sort((i, j) => bodies[i]!.aabb[0]! - bodies[j]!.aabb[0]!);
    for (let k = 0; k < order.length; k++) {
      const bi = order[k]!;
      const A = bodies[bi]!;
      for (let l = k + 1; l < order.length; l++) {
        const bj = order[l]!;
        const B = bodies[bj]!;
        if (B.aabb[0]! > A.aabb[3]!) break;
        if (!overlaps(A.aabb, B.aabb)) continue;
        if (A.group === B.group) {
          if (A.agentId === B.agentId ? A.rigidBody !== undefined && B.rigidBody !== undefined :
              A.staffTorso || B.staffTorso || this.carrierContact || this.sweptCarriers.size) {
            this.internalPairs(bodies, groups, bi, bj, staticPairs);
          }
          continue;
        }
        const ga = groups[A.group]!, gb = groups[B.group]!;
        if (!ga.moving && !gb.moving) continue;
        if (ga.kinematic && gb.kinematic) continue;
        const key = pairKey(A.group, B.group, groups.length);
        if (firstExcept?.has(key)) continue;
        const list = dynamicPairs.get(key) ?? [];
        A.shapes.forEach((sa, si) => {
          const boxA = A.shapeAabbs[si]!;
          if (!overlaps(boxA, B.aabb)) return;
          B.shapes.forEach((sb, sj) => {
            if (!overlaps(boxA, B.shapeAabbs[sj]!)) return;
            if (this.ignored.length && this.exempt(sa, sb)) return;
            // Orient pairs so that bi belongs to the lower group index.
            const pair: ShapePair = A.group < B.group
              ? {bi, si, bj, sj, solid: null, tau: NaN, initialOverlap: false}
              : {bi: bj, si: sj, bj: bi, sj: si, solid: null, tau: NaN, initialOverlap: false};
            if (this.compliance.length) {
              const give = this.giveOf(sa, sb);
              if (give !== undefined) pair.give = give;
            }
            list.push(pair);
          });
        });
        if (list.length) dynamicPairs.set(key, list);
      }
    }
    for (const l of staticPairs) stats.staticPairs += l.length;
    for (const l of dynamicPairs.values()) stats.dynamicPairs += l.length;

    // First events.
    const staticEvent: Array<Event | null> = groups.map((g, gi) =>
      g.moving && !g.kinematic ? this.earliest(staticPairs[gi]!, bodies, groups, 0) : null);
    const pairEvent = new Map<number, Event | null>();
    for (const [key, list] of dynamicPairs) pairEvent.set(key, this.earliest(list, bodies, groups, 0));

    // Pairs whose cores already crossed when the pass began are reported, with their depth and exit direction. They
    // block only a motion that would take them deeper.
    if (passIndex === 0 && reportOverlaps) {
      const report = (pair: ShapePair) => {
        if (!pair.sep) return;
        const body = bodies[pair.bi]!;
        const g: GapResult = {gap: 0, coresOverlap: true, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
        const pa: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]}, pb: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]};
        poseAt(body, groups[body.group]!, 0, pa);
        const other = pair.bj >= 0 ? bodies[pair.bj]! : null;
        if (other) poseAt(other, groups[other.group]!, 0, pb);
        gapBetween(this.gjk, body.shapes[pair.si]!.cv, pa, other ? other.shapes[pair.sj]!.cv : pair.solid!.cv, other ? pb : null, g);
        const c = this.contactFor({t: 0, pair, gap: g}, bodies, passIndex);
        groups[body.group]!.contacts.push(c);
        pair.reported = [c];
        if (other && other.group !== body.group) {
          const f = flipContact(c);
          groups[other.group]!.contacts.push(f);
          pair.reported.push(f);
        }
        pass.found.push(c);
      };
      for (const list of staticPairs) list.forEach(report);
      for (const list of dynamicPairs.values()) list.forEach(report);
    }

    let first: Event | undefined;
    for (let guard = 0; guard < 4 * groups.length + 8; guard++) {
      let best: Event | null = null;
      let bestIsStatic = true;
      let bestKey = -1;
      for (let gi = 0; gi < staticEvent.length; gi++) {
        const e = staticEvent[gi];
        if (e && (!best || e.t < best.t)) {
          best = e;
          bestIsStatic = true;
          bestKey = gi;
        }
      }
      for (const [key, e] of pairEvent) {
        if (e && (!best || e.t < best.t)) {
          best = e;
          bestIsStatic = false;
          bestKey = key;
        }
      }
      if (!best) break;
      const ev: Event = best;
      if (firstExcept) return ev;
      first ??= ev;
      const bestKind = bestIsStatic ? 'static' : 'pair';
      stats.events++;
      const stopped: number[] = [];
      const A = bodies[ev.pair.bi]!;
      const ga = groups[A.group]!;
      const contactA = this.contactFor(ev, bodies, passIndex);
      // A starting overlap that now stops its motion is already reported: the report takes the stop instead.
      const known = ev.pair.reported;
      const record = (g: Group, c: ContactPoint, k: number) => {
        const r = known?.[k];
        if (r) Object.assign(r, {toi: c.toi, point: c.point, normal: c.normal, gap_m: c.gap_m});
        else g.contacts.push(c);
      };
      if (bestKind === 'static') {
        staticEvent[bestKey] = null;
        if (ga.s > ev.t) {
          ga.s = ev.t;
          stopped.push(A.group);
        }
        record(ga, contactA, 0);
        if (!known) pass.found.push(contactA);
      } else {
        pairEvent.set(bestKey, null);
        const B = bodies[ev.pair.bj]!;
        const gb = groups[B.group]!;
        const contactB = flipContact(contactA);
        for (const [g, gi, c, k] of [[ga, A.group, contactA, 0], [gb, B.group, contactB, 1]] as const) {
          record(g, c, k);
          if (!g.kinematic && g.s > ev.t) {
            g.s = ev.t;
            stopped.push(gi);
          }
        }
        if (!known) pass.found.push(contactA);
      }
      // Clipped groups no longer move after ev.t: their fixture events lapse and their pairs are re-timed.
      for (const gi of stopped) {
        staticEvent[gi] = null;
        for (const [key, list] of dynamicPairs) {
          const [x, y] = unpairKey(key, groups.length);
          if ((x !== gi && y !== gi) || (bestKind === 'pair' && key === bestKey)) continue;
          const gx = groups[x]!, gy = groups[y]!;
          const movesAfter = (g: Group) => g.moving && (g.kinematic || g.s > ev.t);
          pairEvent.set(key, movesAfter(gx) || movesAfter(gy) ? this.earliest(list, bodies, groups, ev.t) : null);
        }
      }
    }
    return first;
  }

  private contactFor(ev: Event, bodies: Body[], passIndex: number): ContactPoint {
    const A = bodies[ev.pair.bi]!;
    const ra = A.shapes[ev.pair.si]!;
    const a: ContactSide = {agent: ra.agent, link: ra.link, shape: ra.index};
    let b: ContactSide;
    if (ev.pair.solid) {
      const s = ev.pair.solid;
      b = {fixture: s.fixture, node: s.node, shape: s.index};
      if (s.mount !== undefined) b.mount = s.mount;
    } else {
      const rb = bodies[ev.pair.bj]!.shapes[ev.pair.sj]!;
      b = {agent: rb.agent, link: rb.link, shape: rb.index};
    }
    const g = ev.gap;
    return {
      a, b, toi: ev.t, pass: passIndex,
      point: [(g.pa[0] + g.pb[0]) / 2, (g.pa[1] + g.pb[1]) / 2, (g.pa[2] + g.pb[2]) / 2],
      normal: [...g.n], gap_m: g.gap, penetrating: ev.pair.initialOverlap || undefined,
      ...(ev.pair.give ? {compliant: true} : {}),
    };
  }

  /** Earliest contact over a list of pairs from time t0, pruned by the best found so far. */
  private earliest(pairs: ShapePair[], bodies: Body[], groups: Group[], t0: number): Event | null {
    let best: Event | null = null;
    for (const pair of pairs) {
      const e = this.pairToi(pair, bodies, groups, t0, best ? best.t : 1);
      if (e && (!best || e.t < best.t)) best = e;
    }
    return best;
  }

  /**
   * Conservative advancement on one pair. The gap along the current closest direction n can shrink no faster than
   * the relative translation along n plus each link's rotation angle times its reach, so stepping by
   * (gap - tau) / rate never steps past first contact.
   */
  private pairToi(pair: ShapePair, bodies: Body[], groups: Group[], t0: number, tMax: number): Event | null {
    if (pair.apart) return null;
    const A = bodies[pair.bi]!;
    const ga = groups[A.group]!;
    const B = pair.bj >= 0 ? bodies[pair.bj]! : null;
    const gb = B ? groups[B.group]! : null;
    const recA = A.shapes[pair.si]!, recB = B ? B.shapes[pair.sj]! : null;
    const ca = recA.cv;
    const cb = recB ? recB.cv : pair.solid!.cv;
    // Lever arm of each link's turn for this solid: its farthest point from the turn axis through the link origin.
    // A turn about that axis keeps the distance, so the solid's bounding sphere bounds it for the whole motion.
    const leverArm = (body: Body, rec: ShapeRec) => {
      const reach = rec.reach ?? body.reach;
      if (!(body.theta > 0)) return reach;
      const c = transformPoint({p: [0, 0, 0], q: body.from.q}, rec.cv.bc);
      const ax = body.axis, along = c[0] * ax[0] + c[1] * ax[1] + c[2] * ax[2];
      return Math.min(reach, Math.hypot(c[0] - along * ax[0], c[1] - along * ax[1], c[2] - along * ax[2]) + rec.cv.br);
    };
    const reachA = leverArm(A, recA), reachB = B ? leverArm(B, recB!) : 0;
    const pa: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]};
    const pb: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]};
    const gap: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 1], pa: [0, 0, 0], pb: [0, 0, 0]};
    const at = (t: number) => {
      poseAt(A, ga, t, pa);
      if (B) poseAt(B, gb!, t, pb);
      return gapBetween(this.gjk, ca, pa, cb, B ? pb : null, gap);
    };
    let startGap: GapResult | null = null;
    if (Number.isNaN(pair.tau)) {
      // Before any GJK: bounding spheres that cannot close to the skin over the whole pass never touch. Points of a
      // solid move at most the link's translation plus its rotation angle times the solid's reach.
      const sa = transformPoint(A.from, ca.bc), sb = B ? transformPoint(B.from, cb.bc) : cb.bc;
      const travel = A.translation + A.theta * reachA + (B ? B.translation + B.theta * reachB : 0);
      if (Math.hypot(sa[0] - sb[0], sa[1] - sb[1], sa[2] - sb[2]) - ca.br - cb.br - travel > this.skin + CONTACT_TOLERANCE) {
        pair.apart = true;
        return null;
      }
      const other = recB ?? pair.solid!;
      // Match the surface contact level used below for rigid links of the same agent.
      const clearance = pair.give === 0 || (B && A.agentId === B.agentId && !pair.give) ? 0 : this.skin;
      let neighbors = this.separated.get(recA);
      const plane = neighbors?.get(other);
      if (plane) {
        // Either group can stop during the sweep. Bound only translation toward
        // this plane; a turn about the normal cannot close the projected gap.
        const room = gapAlong(ca, A.from, cb, B ? B.from : null, plane, gap).gap - clearance - CONTACT_TOLERANCE;
        if (room > 0) {
          let closure = travelTowardPlane(A, reachA, plane, -1) + (B ? travelTowardPlane(B, reachB, plane, 1) : 0);
          if (closure >= room && (A.theta > 0 || (B && B.theta > 0))) {
            closure = arcTowardPlane(A, ca, reachA, plane, -1, gap.pa) +
              (B ? arcTowardPlane(B, cb, reachB, plane, 1, gap.pb) : 0);
          }
          if (room > closure) {
            pair.apart = true;
            return null;
          }
        }
      }
      // The contact level comes from the gap at the start of the pass.
      const g0 = at(0);
      if (g0.gap > clearance + CONTACT_TOLERANCE) {
        const n = g0.n, norm = Math.hypot(...n);
        if (norm > 0) {
          if (!neighbors) {
            neighbors = new WeakMap();
            this.separated.set(recA, neighbors);
          }
          neighbors.set(other, [n[0] / norm, n[1] / norm, n[2] / norm]);
        }
      }
      if (t0 === 0) startGap = g0;
      pair.initialOverlap = pair.give ? g0.gap + pair.give < 0 : g0.coresOverlap || g0.gap < 0;
      if (pair.give) {
        // A compliant pair may press in to its give; already there or deeper, no further than it starts.
        pair.tau = g0.gap + pair.give >= this.floor ? -pair.give :
          Math.max(Math.min(-pair.give, g0.gap), g0.gap - 1e-5);
      } else if (g0.coresOverlap) {
        // Recover along the exit normal without spending fresh penetration on every motor tick.
        pair.sep = [g0.n[0], g0.n[1], g0.n[2]];
        pair.tau = g0.gap;
      } else if ((pair.give === 0 || (B && A.agentId === B.agentId)) && g0.gap >= 0) {
        // Machined links and neighbouring fingers routinely have sub-millimetre working clearances.
        // Sweep to their actual surfaces; the clearance kept from an aisle fixture would jam these parts.
        pair.tau = 0;
      } else if (g0.gap >= this.skin + this.floor) {
        pair.tau = this.skin;
      } else if (g0.gap - this.floor >= this.floor) {
        pair.tau = Math.min(this.skin, g0.gap - this.floor);
      } else {
        // A hard pair closer than the floor may still slide or open. Never consume its actual surface.
        pair.tau = Math.min(g0.gap, Math.max(0, g0.gap - 1e-5));
      }
    }
    // A pair whose cores crossed at the start is held by its gap along its fixed exit direction, which the closing
    // bound covers for any direction.
    const sep = pair.sep;
    const look = sep
      ? (t: number) => {
        poseAt(A, ga, t, pa);
        if (B) poseAt(B, gb!, t, pb);
        return gapAlong(ca, pa, cb, B ? pb : null, sep, gap);
      }
      : at;
    // A held vessel and an explicitly hard fixture bearing may need to close
    // the last few micrometres of air before the fixture can bear its weight.
    const touchTolerance = !B && A.agentId !== ga.id && pair.give === 0 && this.agents.get(A.agentId)?.def.kind === 'vessel'
      ? SUPPORT_TOUCH : CONTACT_TOLERANCE;
    let t = t0;
    for (let iter = 0; iter < MAX_CA_ITERATIONS; iter++) {
      // The first look at a fresh pair is the gap that set its contact level.
      const g = iter === 0 && startGap ? startGap : look(t);
      // Crossing cores stop an ordinary pair at once. A compliant pair presses on: its gap there is the exact depth
      // along the EPA normal, which bounds the true gap from below as any separating direction does.
      if (g.coresOverlap && !sep && !pair.give) return {t, pair, gap: {...g, n: [...g.n], pa: [...g.pa], pb: [...g.pb]}};
      // Along n the gap closes by at most a·s + b·s²/2 over the next s of step time.
      const [a, b] = this.closingBound(A, ga, ca, pa, reachA, B, gb, cb, pb, reachB, g.n, t);
      const room = Math.max(0, g.gap - pair.tau);
      const contact = (): Event => ({t, pair, gap: {...g, n: [...g.n], pa: [...g.pa], pb: [...g.pb]}});
      // At the contact level, a pair closing at first order is a contact (stepping on would only crawl toward it).
      if (room <= touchTolerance && a > CLOSING_RATE_FLOOR) {
        const kindA = this.agents.get(A.agentId)?.def.kind, kindB = B && this.agents.get(B.agentId)?.def.kind;
        const robotAndCook = kindA === 'robot' && kindB === 'human' || kindA === 'human' && kindB === 'robot';
        const withdrawingLoad = !B && kindA === 'vessel' && A.agentId !== ga.id &&
          pair.give === undefined && ca.kind !== K_SEGMENT;
        if (B && gb && (A.theta > 0 || B.theta > 0) && (ga.moving && gb.moving ||
            (robotAndCook || ca.kind === K_SEGMENT && cb.kind === K_SEGMENT) && A.agentId === ga.id && B.agentId === gb.id) ||
            !B && A.theta > 0 && (pair.give !== undefined || ca.kind === K_SEGMENT || withdrawingLoad)) {
          // A wrist or shoe can rotate away from the stationary cook even while a
          // remote corner approaches the contact plane. Certify the whole interval
          // on the actual solids, including a wrist on a fixed handle or a sole rolling clear of a table rail.
          const advance = separatingLinkTurns(A, ga, ca, pa, reachA, B, gb, cb, B ? pb : null, reachB, g.n, pair.tau, t, tMax, withdrawingLoad);
          if (advance > 0) {
            t += advance;
            if (t >= tMax) return null;
            continue;
          }
        }
        // A hinged door or a compressed pad can rotate off its stationary contact
        // while a distant corner moves toward the current world-space plane.
        if (!B && A.theta > nlerpAngle && ((pair.give ?? 0) > 0 || this.agents.get(A.agentId)?.def.kind === 'kinematic')) {
          const end = Math.min(ga.s, tMax);
          const advance = separatingTurnFromStatic(A, ga, ca, cb, pa, g.n, pair.tau, t, end);
          if (advance > 0) {
            t += advance;
            if (t >= end) return null;
            continue;
          }
        }
        return contact();
      }
      // Otherwise step as far as the gap provably stays at or above the contact level: the root of
      // a·s + b·s²/2 = room. A pair at rest, sliding along its contact or turning about its normal (a <= 0, b = 0)
      // never closes.
      let s: number;
      if (b > 1e-15) s = a >= 0 ? (2 * room) / (a + Math.sqrt(a * a + 2 * b * room)) : (-a + Math.sqrt(a * a + 2 * b * room)) / b;
      else if (a > 0) s = room / a;
      else return null;
      if (!(s > 1e-12)) return contact();
      t += s;
      if (t >= tMax) return null;
    }
    // Out of iterations: stop here, which is before contact.
    const g = look(t);
    return {t, pair, gap: {...g, n: [...g.n], pa: [...g.pa], pb: [...g.pb]}};
  }

  /**
   * Bound on how the gap along n (from B toward A) can close after t: by at most a·s + b·s²/2 over the next s of
   * step time. A link moves by its translation and turns at the constant rate theta about the world axis â. A point
   * of it at r from the link origin closes the gap at theta·r·m, where m = â × n for A and n × â for B, so the solid
   * closes it at theta·max r·m. That maximum is the solid's support h(m) now; after the link turns by phi it is at
   * most max(h, 0) + L·|m|·phi, L being the solid's farthest reach from the axis. So a gathers the translations and
   * theta·max(h, 0), and b gathers theta²·L·|m|. A turn about n itself (m = 0) cannot close the gap.
   */
  private closingBound(
    A: Body, ga: Group, ca: Convex, pa: RigidPose, reachA: number,
    B: Body | null, gb: Group | null, cb: Convex, pb: RigidPose, reachB: number,
    n: Vec3, t: number,
  ): [number, number] {
    let a = 0, b = 0;
    const part = (body: Body, g: Group, cv: Convex, pose: RigidPose, reach: number, sign: number) => {
      if (!g.moving || (!g.kinematic && g.s <= t)) return;
      const along = sign * (body.dp[0] * n[0] + body.dp[1] * n[1] + body.dp[2] * n[2]);
      // A group clipped later in the step moves, then stands still: a separating translation may stop separating.
      a += !g.kinematic && g.s < 1 ? Math.max(0, along) : along;
      if (!(body.theta > 0)) return;
      const ax = body.axis;
      // m = â × n for A (sign -1) and n × â for B (sign +1).
      const mx = -sign * (ax[1] * n[2] - ax[2] * n[1]), my = -sign * (ax[2] * n[0] - ax[0] * n[2]), mz = -sign * (ax[0] * n[1] - ax[1] * n[0]);
      const ml = Math.hypot(mx, my, mz);
      if (ml < 1e-12) return;
      supportWorld(cv, pose, mx, my, mz, _bs, 0);
      const h = (_bs[0]! - pose.p[0]) * mx + (_bs[1]! - pose.p[1]) * my + (_bs[2]! - pose.p[2]) * mz + cv.radius * ml;
      a += body.theta * Math.max(0, h);
      b += body.theta * body.theta * reach * ml;
    };
    part(A, ga, ca, pa, reachA, -1);
    if (B && gb) part(B, gb, cb, pb, reachB, 1);
    return [a, b];
  }
}

/* ---------- Pass helpers ---------- */

/** In their moving common parent, the interpolated joint origins move linearly. A
 * separating plane through two sleeve ends remains separating under any spin about
 * its normal. Independently tilting either sleeve reduces the bound below. */
function keepAxialPlane(A: Body, a: ShapeRec, B: Body, b: ShapeRec): boolean {
  const local = (body: Body) => body.localMotion ??= {
    from: composePose(invertPose(body.parentMotion!.from), body.from),
    to: composePose(invertPose(body.parentMotion!.to), body.to),
  };
  const first = local(A), second = local(B);
  const n: Vec3 = [second.from.p[0] - first.from.p[0], second.from.p[1] - first.from.p[1],
    second.from.p[2] - first.from.p[2]];
  const distance = Math.hypot(...n);
  if (distance < 1e-9) return false;
  for (let i = 0; i < 3; ++i) n[i]! /= distance;
  const projection = (v: number[]) => n[0] * v[0]! + n[1] * v[1]! + n[2] * v[2]!;
  const extent = (motion: LinkMotion, shape: ShapeRec, sign: number) => {
    const p: number[] = [], from: number[] = [], to: number[] = [];
    qRotInv(motion.from.q, ...n, from);
    qRotInv(motion.to.q, ...n, to);
    // For a shortest slerp the chord swept by a unit direction grows monotonically
    // through the step. Support in any intervening direction moves at most R times
    // the full chord, including the centre offset and all material of the sleeve.
    const chord = Math.hypot(to[0]! - from[0]!, to[1]! - from[1]!, to[2]! - from[2]!);
    supportCore(shape.cv, sign * from[0]!, sign * from[1]!, sign * from[2]!, p, 0);
    return sign * (from[0]! * p[0]! + from[1]! * p[1]! + from[2]! * p[2]!) +
      shape.cv.radius + shape.reach! * chord;
  };
  const separation = Math.min(distance, projection(second.to.p) - projection(first.to.p));
  const error = 16 * Number.EPSILON * Math.max(1, ...A.from.p.map(Math.abs), ...B.from.p.map(Math.abs),
    ...A.to.p.map(Math.abs), ...B.to.p.map(Math.abs));
  return separation - extent(first, a, 1) - extent(second, b, -1) >= -error;
}

/** On a fixed separating plane, translating link origins have zero acceleration.
 * Every pair of material points has projected acceleration bounded by the sum K
 * of the two centripetal bounds. Its arc therefore stays above its chord minus
 * K*s*(h-s)/2, even when other vertices take over as the support points. */
function separatingLinkTurns(
  a: Body, ga: Group, ca: Convex, pa: RigidPose, reachA: number,
  b: Body | null, gb: Group | null, cb: Convex, pb: RigidPose | null, reachB: number,
  normal: Vec3, level: number, start: number, end: number, requireOpening: boolean,
): number {
  const support: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 0], pa: [0, 0, 0], pb: [0, 0, 0]};
  let initial = gapAlong(ca, pa, cb, pb, normal, support).gap;
  const refineForWithdrawal = initial < level && level === 0 && a.agentId === b?.agentId;
  if (refineForWithdrawal) {
    // At a nanometre-scale joint clearance, subtracting nearly identical GJK
    // witnesses can give a poor direction. Estimate it with the same features
    // slightly farther apart, then prove the plane on the original solids.
    const offset: RigidPose = {q: pa.q, p: [
      pa.p[0] + CONTACT_TOLERANCE * normal[0], pa.p[1] + CONTACT_TOLERANCE * normal[1],
      pa.p[2] + CONTACT_TOLERANCE * normal[2],
    ]};
    normal = [...gapBetween(sharedGjk, ca, offset, cb, pb, support).n];
    initial = gapAlong(ca, pa, cb, pb, normal, support).gap;
  }
  if (initial < level) return 0;
  let curvature = 0;
  for (const [body, group, reach] of [[a, ga, reachA], [b, gb, reachB]] as const) {
    if (!body || !group || !group.kinematic && group.s <= start) continue;
    // A contact may stop either group first. Start a new bound at that breakpoint.
    if (!group.kinematic) end = Math.min(end, group.s);
    // SLERP turns at constant speed. Below 0.002 rad the normalized-lerp
    // angular acceleration plus squared speed is bounded by twice theta².
    curvature += reach * body.theta ** 2 * (body.theta <= nlerpAngle ? 2 : 1);
  }
  const endA: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]};
  const endB: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]};
  let prefix = 0;
  for (let h = end - start, i = 0; i < 8 && h > 1e-9; i++, h *= .5) {
    poseAt(a, ga, start + h, endA);
    if (b && gb) poseAt(b, gb, start + h, endB);
    const last = gapAlong(ca, endA, cb, b ? endB : null, normal, support).gap;
    // A chord rising this much guarantees the initial clearance for every s in [0,h].
    if (last - initial >= .5 * curvature * h * h + 1e-10) return h;
    if (b && pb && a.agentId === b.agentId && level === 0 && initial < 1e-8) {
      // A cuff can turn off a flat face while another corner crosses the old
      // plane. Interpolate the two unit normals. Their chord has norm <= 1,
      // so a positive projection still proves clearance, including round skins.
      // For each material pair, dotting the two chords subtracts at most
      // u(1-u) |delta normal| |delta position| from the endpoint chord.
      // Also pay the arc error above. GJK only proposes the second direction.
      const n = gapBetween(sharedGjk, ca, endA, cb, endB, support).n;
      const gap = gapAlong(ca, endA, cb, endB, n, support).gap;
      const turn = Math.hypot(n[0] - normal[0], n[1] - normal[1], n[2] - normal[2]);
      const travel = Math.hypot(...a.dp) + Math.hypot(...b.dp) +
        2 * (reachA * a.theta + reachB * b.theta);
      if (gap - initial >= .5 * curvature * h * h + turn * travel * h + 1e-10) return h;
    }
    // A recovered joint normal or a load backing off a fixture must certify an
    // opening plane. A short closing step inside the contact skin still stops.
    if (refineForWithdrawal || requireOpening) continue;
    // A nearly constant bearing clearance can be certified even when neither
    // end is opening. Every point-pair lies above its endpoint chord minus
    // K*h*h/8, so this also covers a closest vertex changing mid-swing.
    if (Math.min(initial, last) - curvature * h * h / 8 > level + 1e-10) return h;
    if (a.agentId === b?.agentId && initial > level + 1e-10) {
      // Two links can separate while the closest normal turns away from this plane.
      // Every point-pair stays above initial - rate*s for s in [0,h], by the
      // same chord bound. Advance only that clear prefix, then find the new normal.
      const rate = (initial - last) / h + .5 * curvature * h;
      const safe = rate > 0 ? Math.min(h, (initial - level - 1e-10) / rate) : h;
      prefix = Math.max(prefix, safe);
    }
  }
  return prefix > 1e-9 ? prefix : 0;
}

/** Prove that the entire interval stays above the starting gap using a plane fixed
 * to the turning solid. In its frame each static obstacle point rotates through
 * -theta while the origin translates. Its projected acceleration is bounded by
 * K = radius*theta² + 2*theta*|translation|. Thus along an interval of length h
 * its arc falls below its endpoint chord by at most K*s*(h-s)/2. If the endpoint
 * support gap rises by K*h²/2, even the lowest point stays above the start for
 * the whole interval. The bound includes all vertices and changes of support point. */
function separatingTurnFromStatic(
  body: Body, group: Group, moving: Convex, obstacle: Convex, from: RigidPose,
  normal: Vec3, level: number, start: number, end: number,
): number {
  const sample: GapResult = {gap: 0, coresOverlap: false, n: [0, 0, 0], pa: [0, 0, 0], pb: [0, 0, 0]};
  const initial = gapAlong(moving, from, obstacle, null, normal, sample).gap;
  if (initial < level) return 0;
  const local: Vec3 = [0, 0, 0], direction: Vec3 = [0, 0, 0];
  qRotInv(from.q, ...normal, local);
  const p = obstacle.bc, origin = body.from.p, travel = Math.hypot(...body.dp);
  const radius = Math.hypot(p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]) + obstacle.br + travel;
  const curvature = radius * body.theta * body.theta + 2 * body.theta * travel;
  const pose: RigidPose = {p: [0, 0, 0], q: [0, 0, 0, 1]};
  let span = end - start;
  for (let i = 0; i < 8 && span > 1e-9; i++, span *= .5) {
    poseAt(body, group, start + span, pose);
    qRot(pose.q, ...local, direction);
    const gap = gapAlong(moving, pose, obstacle, null, direction, sample).gap;
    if (gap - initial >= .5 * curvature * span * span + 1e-10) return span;
  }
  return 0;
}

/** Maximum projected closure of any point on one rigid body, for any fraction of this pass. */
function travelTowardPlane(body: Body, reach: number, n: Vec3, sign: number): number {
  const translation = Math.max(0, sign * dot3(body.dp, n));
  if (body.theta === 0) return translation;
  return translation + body.theta * reach * Math.hypot(...cross3(body.axis, n));
}

/** Bound translation and rotation separately. A point's circular arc departs from its chord
 * by at most reach·theta²/8, regardless of the speed used to interpolate that arc. */
function arcTowardPlane(body: Body, cv: Convex, reach: number, n: Vec3, sign: number, start: Vec3): number {
  const translation = Math.max(0, sign * dot3(body.dp, n));
  if (body.theta === 0) return translation;
  supportWorld(cv, body.to, sign * n[0], sign * n[1], sign * n[2], _bs, 0);
  // The starting witness includes the solid's surface radius. Compare supports after removing root translation.
  let growth = cv.radius;
  for (let i = 0; i < 3; i++) growth += sign * n[i]! * (_bs[i]! - start[i]! - body.dp[i]!);
  const sagitta = body.theta * body.theta * reach * Math.hypot(...cross3(body.axis, n)) / 8;
  return translation + Math.max(0, growth) + sagitta;
}

function poseAt(body: Body, g: Group, t: number, out: RigidPose) {
  const u = g.kinematic ? t : Math.min(t, g.s);
  const f = body.from, to = body.to;
  out.p[0] = f.p[0] + (to.p[0] - f.p[0]) * u;
  out.p[1] = f.p[1] + (to.p[1] - f.p[1]) * u;
  out.p[2] = f.p[2] + (to.p[2] - f.p[2]) * u;
  if (body.theta > 0) qSlerp(f.q, to.q, u, out.q);
  else {
    out.q[0] = f.q[0]; out.q[1] = f.q[1]; out.q[2] = f.q[2]; out.q[3] = f.q[3];
  }
}

/**
 * Bound a rigid shape over the full step. Translation follows its chord exactly. Under slerp, a point at radius r
 * has acceleration at most r·theta² on the unit time interval, so its deviation from the chord is at most r·theta²/8.
 * For the small-angle normalized-lerp branch in qSlerp, retain the full angular displacement bound.
 */
function sweptAabb(shape: ShapeRec, m: LinkMotion, theta: number, margin: number, out: Float64Array, end: Float64Array) {
  const reach = shape.reach ?? Math.hypot(...shape.cv.bc) + shape.cv.br;
  const pad = margin + reach * (theta <= nlerpAngle ? theta : theta * theta / 8);
  solidAabb(shape.cv, m.from, out, pad);
  if (theta === 0) {
    for (let i = 0; i < 3; i++) {
      const delta = m.to.p[i]! - m.from.p[i]!;
      out[i] = out[i]! + Math.min(0, delta);
      out[i + 3] = out[i + 3]! + Math.max(0, delta);
    }
    return;
  }
  solidAabb(shape.cv, m.to, end, pad);
  for (let i = 0; i < 3; i++) {
    out[i] = Math.min(out[i]!, end[i]!);
    out[i + 3] = Math.max(out[i + 3]!, end[i + 3]!);
  }
}

/** Whether a translated box intersects a second box on any complete path segment. */
function crossesTranslation(a: Float64Array, b: Float64Array, offsets: readonly Vec3[]): boolean {
  let from: Vec3 = [0, 0, 0];
  for (const to of offsets) {
    let entry = 0, exit = 1;
    for (const i of [0, 1, 2] as const) {
      const distance = to[i] - from[i];
      const lo = b[i]! - a[i + 3]! - from[i], hi = b[i + 3]! - a[i]! - from[i];
      if (distance === 0) {
        if (lo > 0 || hi < 0) { exit = -1; break; }
      } else {
        entry = Math.max(entry, Math.min(lo / distance, hi / distance));
        exit = Math.min(exit, Math.max(lo / distance, hi / distance));
        if (entry > exit) break;
      }
    }
    if (entry <= exit) return true;
    from = to;
  }
  return false;
}

function overlaps(a: Float64Array, b: Float64Array) {
  return a[0]! <= b[3]! && b[0]! <= a[3]! && a[1]! <= b[4]! && b[1]! <= a[4]! && a[2]! <= b[5]! && b[2]! <= a[5]!;
}
function gridKey(x: number, y: number) {
  return (x + 32768) * 65536 + (y + 32768);
}
function pairKey(a: number, b: number, n: number) {
  return a < b ? a * n + b : b * n + a;
}
function unpairKey(key: number, n: number): [number, number] {
  return [Math.floor(key / n), key % n];
}
function flipContact(c: ContactPoint): ContactPoint {
  return {...c, a: c.b, b: c.a, normal: [-c.normal[0], -c.normal[1], -c.normal[2]]};
}
/* ---------- Hinge mounts: exact convex splitting by the bearing region ---------- */

interface Plane {
  n: Vec3;
  d: number;
}
/** The octagonal prism around an axis, as half-spaces n·x <= d. */
function bearingPlanes(pivot: Vec3, axis: Vec3, radius: number): Plane[] {
  const al = Math.hypot(...axis);
  if (!(al > 1e-12)) throw new Error('spatial_contacts: hinge axis has no direction');
  const a: Vec3 = [axis[0] / al, axis[1] / al, axis[2] / al];
  // u: perpendicular to the axis, from the world axis least aligned with it; v completes the frame.
  const e: Vec3 = Math.abs(a[0]) <= Math.abs(a[1]) && Math.abs(a[0]) <= Math.abs(a[2]) ? [1, 0, 0] : Math.abs(a[1]) <= Math.abs(a[2]) ? [0, 1, 0] : [0, 0, 1];
  const ed = e[0] * a[0] + e[1] * a[1] + e[2] * a[2];
  const u0: Vec3 = [e[0] - ed * a[0], e[1] - ed * a[1], e[2] - ed * a[2]];
  const ul = Math.hypot(...u0);
  const u: Vec3 = [u0[0] / ul, u0[1] / ul, u0[2] / ul];
  const v: Vec3 = [a[1] * u[2] - a[2] * u[1], a[2] * u[0] - a[0] * u[2], a[0] * u[1] - a[1] * u[0]];
  const planes: Plane[] = [];
  for (let k = 0; k < 8; k++) {
    const c = Math.cos((k * Math.PI) / 4), s = Math.sin((k * Math.PI) / 4);
    const n: Vec3 = [c * u[0] + s * v[0], c * u[1] + s * v[1], c * u[2] + s * v[2]];
    planes.push({n, d: n[0] * pivot[0] + n[1] * pivot[1] + n[2] * pivot[2] + radius});
  }
  return planes;
}
/** Corner points of a box or hull, world frame; null for round solids. */
function polytopePoints(s: SolidShape): Vec3[] | null {
  if (s.kind === 'hull') return s.points.map((p) => [p[0], p[1], p[2]]);
  if (s.kind !== 'box') return null;
  const pose: RigidPose = {p: s.c, q: s.q ?? [0, 0, 0, 1]};
  const out: Vec3[] = [];
  for (const x of [-1, 1]) for (const y of [-1, 1]) for (const z of [-1, 1]) out.push(transformPoint(pose, [x * s.half[0], y * s.half[1], z * s.half[2]]));
  return out;
}
const planeSide = (p: Plane, x: Vec3) => p.n[0] * x[0] + p.n[1] * x[1] + p.n[2] * x[2] - p.d;
const SPLIT_EPS = 1e-9;
/**
 * Split the convex hull of `points` by a convex region: null when it lies wholly outside one face (untouched),
 * otherwise convex pieces whose union is the hull, each wholly inside or outside. Piece k lies outside face k and
 * inside faces 0..k-1; the remainder lies inside all of them. Slivers of zero thickness across a cut are dropped.
 */
function splitByRegion(points: Vec3[], planes: Plane[]): Array<{points: Vec3[]; inside: boolean}> | null {
  for (const p of planes) if (points.every((x) => planeSide(p, x) >= -SPLIT_EPS)) return null;
  const pieces: Array<{points: Vec3[]; inside: boolean}> = [];
  let rest: Vec3[] | null = points;
  for (const p of planes) {
    if (!rest) break;
    const flipped: Plane = {n: [-p.n[0], -p.n[1], -p.n[2]], d: -p.d};
    const out = clipHalfSpace(rest, flipped);
    if (out && out.some((x) => planeSide(p, x) > SPLIT_EPS)) pieces.push({points: out, inside: false});
    rest = clipHalfSpace(rest, p);
    if (rest && !rest.some((x) => planeSide(p, x) < -SPLIT_EPS)) rest = null;
  }
  if (rest) pieces.push({points: rest, inside: true});
  return pieces;
}
/**
 * The convex hull of `points` cut to n·x <= d, as points whose hull it is: the points on that side, plus the
 * corners of the cut face. Every chord between a point inside and one outside crosses the cut face inside the hull,
 * so the hull of those crossings is the cut face and only its corners are kept.
 */
function clipHalfSpace(points: Vec3[], plane: Plane): Vec3[] | null {
  const side = points.map((x) => planeSide(plane, x));
  const kept = points.filter((_, i) => side[i]! <= SPLIT_EPS);
  if (!kept.length) return null;
  if (kept.length === points.length) return points;
  const cut: Vec3[] = [];
  for (let i = 0; i < points.length; i++) {
    const si = side[i]!;
    if (si >= -SPLIT_EPS) continue;
    for (let j = 0; j < points.length; j++) {
      const sj = side[j]!;
      if (sj <= SPLIT_EPS) continue;
      const t = si / (si - sj);
      const a = points[i]!, b = points[j]!;
      cut.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]);
    }
  }
  return [...kept, ...planarHullCorners(cut, plane.n)];
}
/** Corners of the 2D convex hull of points lying in a plane with normal n (monotone chain). */
function planarHullCorners(points: Vec3[], n: Vec3): Vec3[] {
  if (points.length <= 2) return points;
  const e: Vec3 = Math.abs(n[0]) < 0.9 ? [1, 0, 0] : [0, 1, 0];
  const nd = e[0] * n[0] + e[1] * n[1] + e[2] * n[2];
  const u0: Vec3 = [e[0] - nd * n[0], e[1] - nd * n[1], e[2] - nd * n[2]];
  const ul = Math.hypot(...u0);
  const u: Vec3 = [u0[0] / ul, u0[1] / ul, u0[2] / ul];
  const v: Vec3 = [n[1] * u[2] - n[2] * u[1], n[2] * u[0] - n[0] * u[2], n[0] * u[1] - n[1] * u[0]];
  const flat = points.map((p, i) => ({i, x: p[0] * u[0] + p[1] * u[1] + p[2] * u[2], y: p[0] * v[0] + p[1] * v[1] + p[2] * v[2]}));
  flat.sort((a, b) => a.x - b.x || a.y - b.y);
  const cross = (o: (typeof flat)[number], a: (typeof flat)[number], b: (typeof flat)[number]) => (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
  const chain = (list: typeof flat) => {
    const h: typeof flat = [];
    for (const p of list) {
      while (h.length >= 2 && cross(h[h.length - 2]!, h[h.length - 1]!, p) <= 1e-18) h.pop();
      h.push(p);
    }
    h.pop();
    return h;
  };
  const hull = [...chain(flat), ...chain([...flat].reverse())];
  // All crossings coincide or lie on one line: keep the two extremes.
  if (hull.length < 2) return [points[flat[0]!.i]!, points[flat[flat.length - 1]!.i]!];
  return hull.map((p) => points[p.i]!);
}

function selects(sel: PairSelector, rec: ShapeRec): boolean {
  return (sel.agent === undefined || sel.agent === rec.agent) && (sel.link === undefined || sel.link === rec.link) &&
    (sel.fixture === undefined || sel.fixture === rec.fixture) && (sel.node === undefined || sel.node === rec.node) &&
    (sel.shape === undefined || (typeof sel.shape === 'number' ? sel.shape === rec.index : sel.shape.includes(rec.index))) &&
    (sel.mount === undefined || sel.mount === rec.mount);
}
function finitePose(p: RigidPose): boolean {
  const q0 = p.q[0], q1 = p.q[1], q2 = p.q[2], q3 = p.q[3];
  return Number.isFinite(p.p[0]) && Number.isFinite(p.p[1]) && Number.isFinite(p.p[2]) &&
    Number.isFinite(q0) && Number.isFinite(q1) && Number.isFinite(q2) && Number.isFinite(q3) &&
    q0 * q0 + q1 * q1 + q2 * q2 + q3 * q3 > 1e-24;
}
function clonePose(p: RigidPose): RigidPose {
  if (!finitePose(p)) throw new RangeError('spatial_contacts: non-finite rigid pose');
  return {p: [p.p[0], p.p[1], p.p[2]], q: [p.q[0], p.q[1], p.q[2], p.q[3]]};
}

/** Interpolate motor rotations in their parent frames, including a changing
 * chassis orientation. Intermediate axes without geometry still move their descendants. */
function jointArc(proposal: AgentProposal, frames: NonNullable<ContactAgentDef['frames']>, retainSmall = false) {
  // A joint's rotation is bounded by the sum of its child's and parent's world turns.
  if (!retainSmall && !frames.some(({id}) => {
    const m = proposal.links[id];
    return m && Math.abs(quatDot(m.from.q, m.to.q)) < JOINT_ARC_WORLD_COS;
  })) return;
  const local: LinkMotion[] = [];
  let largest = 0;
  for (const {id, parent} of frames) {
    const m = proposal.links[id];
    if (!m) return;
    const p = parent < 0 ? null : proposal.links[frames[parent]!.id]!;
    const joint = p ? {from: composePose(invertPose(p.from), m.from), to: composePose(invertPose(p.to), m.to)} : m;
    local.push(joint);
    largest = Math.max(largest, quatAngle(joint.from.q, joint.to.q));
  }
  const pieces = Math.max(1, Math.ceil(largest / JOINT_ARC_INTERVAL));
  if (pieces < 2 && !retainSmall) return;
  const at = (t: number) => {
    const world: RigidPose[] = [];
    return new Map(frames.map((f, i) => {
      const joint = interpolatePose(local[i]!, t), pose = f.parent < 0 ? joint : composePose(world[f.parent]!, joint);
      world.push(pose);
      return [f.id, pose];
    }));
  };
  return {pieces, at};
}
function vesselFixtureId(id: string) {
  return `vessel:${id}`;
}

/**
 * The remaining translation after first contact, with the parts that run into the contact normals removed, plus a
 * push back out to the skin where a contact sits closer than that.
 */
function slideTranslation(
  remaining: Vec3,
  contacts: ContactPoint[],
  skin: number,
  planar: boolean,
  pushPass = 0,
  skipPush?: ReadonlySet<ContactPoint>,
): Vec3 {
  const r: Vec3 = [...remaining];
  // A starting overlap holds the slide off its exit direction too, but is not pushed out (that is the caller's).
  // Only freshly observed non-compliant/non-surface contacts from the prior pass contribute skin pushout.
  const normals = contacts.map((c) => {
    const n: Vec3 = [...c.normal];
    if (planar) {
      n[2] = 0;
      const l = Math.hypot(n[0], n[1]);
      if (l < 1e-9) return null;
      n[0] /= l; n[1] /= l;
    }
    return {
      n,
      gap: c.gap_m,
      canPush: c.penetrating !== true && c.pass === pushPass && !skipPush?.has(c),
    };
  }).filter((x): x is {n: Vec3; gap: number; canPush: boolean} => x !== null);
  for (let sweep = 0; sweep < 3; sweep++) {
    for (const {n} of normals) {
      const d = r[0] * n[0] + r[1] * n[1] + r[2] * n[2];
      if (d < 0) {
        r[0] -= d * n[0]; r[1] -= d * n[1]; r[2] -= d * n[2];
      }
    }
  }
  // Two opposing walls (a crease): keep only the motion along both.
  for (const {n} of normals) {
    if (r[0] * n[0] + r[1] * n[1] + r[2] * n[2] < -1e-9) return [0, 0, 0];
  }
  let push: Vec3 = [0, 0, 0];
  for (const {n, gap, canPush} of normals) {
    if (!canPush) continue;
    const lack = skin - gap;
    if (lack > 0) push = [push[0] + n[0] * lack, push[1] + n[1] * lack, push[2] + n[2] * lack];
  }
  if (planar) {
    r[2] = 0;
    push[2] = 0;
  }
  const pushLength = Math.hypot(...push);
  if (pushLength > skin) push = [push[0] * skin / pushLength, push[1] * skin / pushLength, push[2] * skin / pushLength];
  return [r[0] + push[0], r[1] + push[1], r[2] + push[2]];
}

function placeShape(shape: SolidShape, pose: RigidPose): SolidShape {
  switch (shape.kind) {
    case 'sphere':
      return {...shape, c: transformPoint(pose, shape.c)};
    case 'capsule':
      return {...shape, a: transformPoint(pose, shape.a), b: transformPoint(pose, shape.b)};
    case 'box':
    case 'cylinder':
    case 'ellipsoid':
      return {...shape, c: transformPoint(pose, shape.c), q: qNorm(qMul(pose.q, shape.q ?? IDQ))};
    case 'hull':
      return {...shape, points: shape.points.map((p) => transformPoint(pose, p))};
  }
}

/* ---------- Fixture meshes ---------- */

/** three.js world (Y up) to the kitchen frame (Z up). */
export function kitchenFromThree(x: number, y: number, z: number): Vec3 {
  return [x, -z, y];
}
/** The kitchen frame to three.js world. */
export function threeFromKitchen(v: Vec3): Vec3 {
  return [v[0], v[2], -v[1]];
}
const Q_THREE_TO_KITCHEN: Quat = [Math.SQRT1_2, 0, 0, Math.SQRT1_2];
/**
 * Kitchen pose of a three.js node whose solids are in its own three.js local frame (`bodyLinkShapes`,
 * `shapesFromObject(node, 'three')`).
 */
export function poseFromThreeMatrix(m: Matrix4): RigidPose {
  const p = new Vector3(), q = new Quaternion(), s = new Vector3();
  m.decompose(p, q, s);
  return {p: kitchenFromThree(p.x, p.y, p.z), q: qNorm(qMul(Q_THREE_TO_KITCHEN, [q.x, q.y, q.z, q.w]))};
}
/**
 * Kitchen pose of a three.js node whose solids are in its local frame with kitchen axes (`shapesFromObject(node)`).
 * A node at three position (x, 0, -y) turned by `rotation.y = yaw` gives `planarPose(x, y, yaw)`.
 */
export function kitchenLocalPoseFromThreeMatrix(m: Matrix4): RigidPose {
  const pose = poseFromThreeMatrix(m);
  return {p: pose.p, q: qNorm(qMul(pose.q, [-Math.SQRT1_2, 0, 0, Math.SQRT1_2]))};
}

/**
 * Solids of a three.js subtree (a prop, a door leaf, a rack) in the root's local frame: with kitchen axes (z up) by
 * default, or the root's three.js axes. Meshes are split as fixtures are, so a pan's walls stay walls and its inside
 * stays open.
 */
export function shapesFromObject(root: Object3D, axes: 'kitchen' | 'three' = 'kitchen'): SolidShape[] {
  root.updateMatrixWorld(true);
  const toRoot = root.matrixWorld.clone().invert();
  const shapes: SolidShape[] = [];
  const m = new Matrix4();
  root.traverse((node) => {
    if (!(node instanceof Mesh) || 'isSkinnedMesh' in node) return;
    m.multiplyMatrices(toRoot, node.matrixWorld);
    shapes.push(...meshSolids(node, m, axes));
  });
  return shapes;
}

/**
 * Convex solids of one mesh: each connected component of welded vertices becomes a convex hull if it is convex, or
 * its own triangles if not. By default in the kitchen world frame; with `transform`, in the frame that matrix maps
 * the mesh into (three.js axes, converted to kitchen axes unless `axes` is 'three').
 */
export function meshSolids(mesh: Mesh, transform: Matrix4 = mesh.matrixWorld, axes: 'kitchen' | 'three' = 'kitchen'): SolidShape[] {
  if (!(mesh instanceof InstancedMesh)) return geometrySolids(mesh.geometry, transform, axes);
  const instance = new Matrix4(), placed = new Matrix4(), solids: SolidShape[] = [];
  for (let i = 0; i < mesh.count; i++) {
    mesh.getMatrixAt(i, instance);
    placed.multiplyMatrices(transform, instance);
    solids.push(...geometrySolids(mesh.geometry, placed, axes));
  }
  return solids;
}

function geometrySolids(geometry: BufferGeometry, transform: Matrix4, axes: 'kitchen' | 'three'): SolidShape[] {
  const pos = geometry.getAttribute('position');
  if (!pos) return [];
  const index = geometry.getIndex();
  const v = new Vector3();
  const world: Vec3[] = [];
  for (let i = 0; i < pos.count; i++) {
    v.fromBufferAttribute(pos, i).applyMatrix4(transform);
    world.push(axes === 'kitchen' ? kitchenFromThree(v.x, v.y, v.z) : [v.x, v.y, v.z]);
  }
  // Weld coincident vertices.
  const weld = new Map<string, number>();
  const id = new Int32Array(pos.count);
  const points: Vec3[] = [];
  for (let i = 0; i < pos.count; i++) {
    const p = world[i]!;
    const key = `${Math.round(p[0] * 1e5)},${Math.round(p[1] * 1e5)},${Math.round(p[2] * 1e5)}`;
    let w = weld.get(key);
    if (w === undefined) {
      w = points.length;
      weld.set(key, w);
      points.push(p);
    }
    id[i] = w;
  }
  const triCount = index ? index.count / 3 : pos.count / 3;
  const tris: Array<[number, number, number]> = [];
  for (let t = 0; t < triCount; t++) {
    const i0 = index ? index.getX(3 * t) : 3 * t, i1 = index ? index.getX(3 * t + 1) : 3 * t + 1, i2 = index ? index.getX(3 * t + 2) : 3 * t + 2;
    const tri: [number, number, number] = [id[i0]!, id[i1]!, id[i2]!];
    if (tri[0] === tri[1] || tri[1] === tri[2] || tri[0] === tri[2]) continue;
    tris.push(tri);
  }
  // Connected components by shared vertices.
  const parent = points.map((_, i) => i);
  const find = (x: number): number => {
    while (parent[x] !== x) {
      parent[x] = parent[parent[x]!]!;
      x = parent[x]!;
    }
    return x;
  };
  for (const [a, b, c] of tris) {
    const ra = find(a);
    for (const o of [b, c]) {
      const ro = find(o);
      if (ro !== ra) parent[ro] = ra;
    }
  }
  const components = new Map<number, Array<[number, number, number]>>();
  for (const tri of tris) {
    const r = find(tri[0]);
    const list = components.get(r);
    if (list) list.push(tri);
    else components.set(r, [tri]);
  }
  const solids: SolidShape[] = [];
  for (const comp of components.values()) {
    const vids = [...new Set(comp.flat())];
    const verts = vids.map((i) => points[i]!);
    const lo: Vec3 = [...verts[0]!], hi: Vec3 = [...lo];
    for (const p of verts) {
      for (let axis = 0; axis < 3; axis++) {
        lo[axis] = Math.min(lo[axis]!, p[axis]!);
        hi[axis] = Math.max(hi[axis]!, p[axis]!);
      }
    }
    const extent = Math.max(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
    const eps = Math.max(1e-5, extent * 1e-4);
    if (isConvex(comp, points, verts, eps)) solids.push({kind: 'hull', points: verts});
    else for (const [a, b, c] of comp) solids.push({kind: 'hull', points: [points[a]!, points[b]!, points[c]!]});
  }
  return solids;
}

function isConvex(tris: Array<[number, number, number]>, points: Vec3[], verts: Vec3[], eps: number) {
  for (const [ia, ib, ic] of tris) {
    const a = points[ia]!, b = points[ib]!, c = points[ic]!;
    const ux = b[0] - a[0], uy = b[1] - a[1], uz = b[2] - a[2];
    const vx = c[0] - a[0], vy = c[1] - a[1], vz = c[2] - a[2];
    let nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
    const nn = Math.hypot(nx, ny, nz);
    if (nn < 1e-14) continue;
    nx /= nn; ny /= nn; nz /= nn;
    for (const p of verts) {
      if (nx * (p[0] - a[0]) + ny * (p[1] - a[1]) + nz * (p[2] - a[2]) > eps) return false;
    }
  }
  return true;
}

/* ---------- Adapters: staff, robots, vessels ---------- */

/** One posed staff collision capsule in the kitchen frame (the shape NobleHollow's crew publishes). */
export interface StaffVolume {
  id: string;
  staff_id: string;
  capsule_id: string;
  part?: string;
  p0: Vec3;
  p1: Vec3;
  radius_m: number;
}
export interface CarriedLoad {
  id: string;
  center: Vec3;
  /** Half sizes of the load's box, used when the world first sees the load. */
  half_m?: Vec3;
  /** Solids of the load in its own frame, in place of the box. */
  shapes?: SolidShape[];
  yaw: number;
  q?: Quat;
}
export interface StaffMotionProposal {
  staff_id: string;
  from: {x: number; y: number; yaw: number};
  to: {x: number; y: number; yaw: number};
  volumes_from: StaffVolume[];
  volumes_to: StaffVolume[];
  carried_from?: CarriedLoad | null;
  carried_to?: CarriedLoad | null;
}

function capsuleFrame(v: StaffVolume): {pose: RigidPose; axis: Vec3; length: number} {
  const d: Vec3 = [v.p1[0] - v.p0[0], v.p1[1] - v.p0[1], v.p1[2] - v.p0[2]];
  const length = Math.hypot(...d);
  const axis: Vec3 = length > 1e-9 ? [d[0] / length, d[1] / length, d[2] / length] : [0, 0, 1];
  const mid: Vec3 = [(v.p0[0] + v.p1[0]) / 2, (v.p0[1] + v.p1[1]) / 2, (v.p0[2] + v.p1[2]) / 2];
  return {pose: {p: mid, q: quatBetween([0, 0, 1], axis)}, axis, length};
}

/** A staff member as a contact agent: one rigid link per capsule, centred on it, its axis along local z. */
export function staffAgentDef(staffId: string, volumes: StaffVolume[]): ContactAgentDef {
  return {
    id: staffId,
    kind: 'human',
    links: volumes.map((v) => {
      const {length} = capsuleFrame(v);
      return {id: v.capsule_id, shapes: [{kind: 'capsule', a: [0, 0, -length / 2], b: [0, 0, length / 2], r: v.radius_m}]};
    }),
  };
}

/** A carried load (tray, pan, pot) as a vessel agent. */
export function vesselAgentDef(id: string, half: Vec3, shapes?: SolidShape[]): ContactAgentDef {
  return {id, kind: 'vessel', links: [{id: 'body', shapes: shapes ?? [{kind: 'box', c: [0, 0, 0], half}]}]};
}

function loadPose(l: CarriedLoad): RigidPose {
  return {p: [...l.center], q: l.q ? qNorm([...l.q]) : quatFromYaw(l.yaw)};
}

/**
 * A staff proposal from capsule pairs at both ends. Each capsule moves as a rigid segment: its midpoint is lerped and
 * its axis turns along the shorter arc, so its length must match at both ends.
 */
export function staffProposal(p: StaffMotionProposal): AgentProposal {
  const to = new Map(p.volumes_to.map((v) => [v.capsule_id, v]));
  const links: Record<string, LinkMotion> = {};
  for (const v0 of p.volumes_from) {
    const v1 = to.get(v0.capsule_id);
    if (!v1) throw new Error(`spatial_contacts: ${p.staff_id} capsule ${v0.capsule_id} missing at the end of the step`);
    const f0 = capsuleFrame(v0), f1 = capsuleFrame(v1);
    if (Math.abs(f0.length - f1.length) > 1e-3) {
      throw new Error(`spatial_contacts: ${p.staff_id} capsule ${v0.capsule_id} changes length by ${(f1.length - f0.length).toFixed(4)} m`);
    }
    const q1 = qNorm(qMul(quatBetween(f0.axis, f1.axis), f0.pose.q));
    links[v0.capsule_id] = {from: f0.pose, to: {p: f1.pose.p, q: q1}};
  }
  const proposal: AgentProposal = {
    id: p.staff_id,
    root: {from: {p: [p.from.x, p.from.y, 0], q: quatFromYaw(p.from.yaw)}, to: {p: [p.to.x, p.to.y, 0], q: quatFromYaw(p.to.yaw)}},
    links,
  };
  if (p.carried_from && p.carried_to) {
    const load = p.carried_from;
    if (load.id !== p.carried_to.id) throw new Error('spatial_contacts: carried load changes identity within a step');
    const shapes = load.shapes ?? (load.half_m ? [{kind: 'box', c: [0, 0, 0], half: load.half_m} satisfies SolidShape] : undefined);
    proposal.carried = {[load.id]: {from: loadPose(load), to: loadPose(p.carried_to), shapes}};
  }
  return proposal;
}

/** Robot pose in the kitchen frame from its planar pose. */
export function planarPose(x: number, y: number, yaw: number, z = 0): RigidPose {
  return {p: [x, y, z], q: quatFromYaw(yaw)};
}

/** A robot as one rigid 3D box of its hull footprint and its real height, for co-occupancy with staff. */
export function robotEnvelopeAgent(id: string, spec: Pick<ArchetypePhysicsSpec, 'height_m' | 'hull_half_len_m' | 'hull_half_wid_m'>): ContactAgentDef {
  const h = spec.height_m;
  return {
    id,
    kind: 'robot',
    links: [{id: 'base', shapes: [{kind: 'box', c: [0, 0, h / 2], half: [spec.hull_half_len_m, spec.hull_half_wid_m, h / 2]}]}],
  };
}

const Q_Z_TO_Y: Quat = [-Math.SQRT1_2, 0, 0, Math.SQRT1_2];

/**
 * Solids of one CAD link (`figures/bodies`) in the link's own frame. Round solids lie along local y. Fine parts lie
 * inside the rest of the body; coarse parts stand in for fine ones; parts that stretch between moving points are left
 * out. Hollow parts (arcs, fenders) become a chain of segments that leaves their opening empty.
 */
export function bodyLinkShapes(link: Link, mates?: Map<SolidShape, readonly string[]>): SolidShape[] {
  const shapes: SolidShape[] = [];
  for (const part of link.parts) {
    if (part.fine || part.coarse || part.span) continue;
    const solids = partShapes(part);
    if (mates && part.bearingMates) for (const solid of solids) mates.set(solid, part.bearingMates);
    shapes.push(...solids);
  }
  return shapes;
}

/** Register the same link solids the kitchen poses, with welded parts sharing their physical body. */
export function articulatedRobotDef(id: string, links: readonly Link[]): ContactAgentDef {
  const bodies: NonNullable<ContactLinkDef['joint']>[] = [];
  const solids: ContactLinkDef[] = [];
  const bind = new Map<string, RigidPose>(), named = new Map<string, NonNullable<ContactLinkDef['joint']>>();
  const bearings: NonNullable<ContactAgentDef['bearings']> = [];
  const mates = new Map<SolidShape, readonly string[]>();
  const axes = {x: new Vector3(1, 0, 0), y: new Vector3(0, 1, 0), z: new Vector3(0, 0, 1)};
  for (const link of links) {
    const parent = bodies[link.parent], shapes = bodyLinkShapes(link, mates);
    const joint = parent && link.joint === 'fixed' ? parent :
      {body: link.name, parent: parent?.body ?? null};
    bodies.push(joint);
    named.set(joint.body, joint);
    const rotation = new Quaternion().setFromEuler(new Euler(...(link.set ?? [0, 0, 0])));
    if (link.joint === 'x' || link.joint === 'y' || link.joint === 'z') {
      rotation.multiply(new Quaternion().setFromAxisAngle(axes[link.joint], link.turn?.(0) ?? 0));
    }
    const local: RigidPose = {p: [...link.at], q: [rotation.x, rotation.y, rotation.z, rotation.w]};
    bind.set(link.name, parent ? composePose(bind.get(links[link.parent]!.name)!, local) : local);
    if (shapes.length) solids.push({id: link.name, shapes, joint});
  }
  const seatOf = (joint: NonNullable<ContactLinkDef['joint']>) => {
    const name = joint.body.replace(/\.(pitch|yaw|roll)$/, '');
    let parent = joint.parent;
    while (parent && parent.replace(/\.(pitch|yaw|roll)$/, '') === name) parent = named.get(parent)!.parent;
    return parent;
  };
  // A closed chain also joins links that are not parent and child: a tie rod's far ball joint in the other arm.
  const pins = new Map(links.map(l => [l.name, l.pins ?? []] as const));
  const pinned = (x: string, y: string) => pins.get(x)?.includes(y) || pins.get(y)?.includes(x);
  for (const [i, a] of solids.entries()) for (const b of solids.slice(i + 1)) {
    const ja = a.joint!, jb = b.joint!;
    // Two serial axes can share one bearing block. Only the solids already engaged at that
    // interface mate; a forearm, an opposite limb, and the rest of either housing still collide.
    if (!(ja.parent === jb.body || jb.parent === ja.body || seatOf(ja) === jb.body || seatOf(jb) === ja.body ||
          (ja.parent && named.get(ja.parent)?.parent === jb.body) ||
          (jb.parent && named.get(jb.parent)?.parent === ja.body) || pinned(a.id, b.id))) continue;
    for (const [ai, sa] of a.shapes.entries()) for (const [bi, sb] of b.shapes.entries()) {
      if (mates.get(sa)?.includes(b.id) === false || mates.get(sb)?.includes(a.id) === false) continue;
      // An assembled journal can also have a very small running clearance. The arm-dog
      // elbow race has a 7.6 µm gap to its cowl throughout the calibrated swing.
      if (solidGap(sa, bind.get(a.id)!, sb, bind.get(b.id)!).gap <= 1e-5) bearings.push([a.id, ai, b.id, bi]);
    }
  }
  return {id, kind: 'robot', links: solids, bearings, frames: links.map(l => ({id: l.name, parent: l.parent}))};
}

/**
 * Indices, within `bodyLinkShapes(link)`, of the solids that come from the parts `pick` chooses: a measured pad such
 * as the knit fingertip of an Optimus digit (`p => p.m === 'knit'`) or the rubber palm of a G1 hand, for a selector's
 * `shape`.
 */
export function bodyLinkShapeIndices(link: Link, pick: (part: Part, index: number) => boolean): number[] {
  const out: number[] = [];
  let k = 0;
  link.parts.forEach((part, i) => {
    if (part.fine || part.coarse || part.span) return;
    const n = partShapes(part).length;
    if (pick(part, i)) for (let j = 0; j < n; j++) out.push(k + j);
    k += n;
  });
  return out;
}

const cadHullEdges = new WeakMap<SolidShape, number[][]>();
const shellHulls = new WeakMap<BufferGeometry, {points: Vec3[]; edges: number[][]}>();
const placedShells = new WeakMap<Part, {geometry: BufferGeometry; shapes: SolidShape[]}>();
function cadShellHull(geometry: BufferGeometry, pose: RigidPose): SolidShape {
  let hull = shellHulls.get(geometry);
  if (!hull) {
    const positions = geometry.getAttribute('position');
    const vertices = Array.from({length: positions.count}, (_, i) => new Vector3().fromBufferAttribute(positions, i));
    const geometryHull = new ConvexHull().setFromPoints(vertices), indices = new Map<Vector3, number>();
    const points: Vec3[] = [], neighbours: Set<number>[] = [];
    const index = (p: Vector3) => {
      const existing = indices.get(p);
      if (existing !== undefined) return existing;
      const i = points.length;
      indices.set(p, i); points.push([p.x, p.y, p.z]); neighbours.push(new Set());
      return i;
    };
    for (const {edge} of geometryHull.faces) {
      const a = index(edge.vertex.point), b = index(edge.next.vertex.point), c = index(edge.prev.vertex.point);
      neighbours[a]!.add(b).add(c); neighbours[b]!.add(a).add(c); neighbours[c]!.add(a).add(b);
    }
    hull = {points, edges: neighbours.map(e => [...e])};
    shellHulls.set(geometry, hull);
  }
  const shape: SolidShape = {kind: 'hull', points: hull.points.map(p => transformPoint(pose, p))};
  if (hull.points.length >= 48) cadHullEdges.set(shape, hull.edges);
  return shape;
}

function cadShellSolids(part: Part, pose: RigidPose): SolidShape[] {
  const geometry = solid(part.s, part.d);
  const placed = placedShells.get(part);
  if (placed?.geometry === geometry) return placed.shapes;
  const shapes = (shoulderCollisionPieces.get(geometry) ?? [geometry]).map(piece => cadShellHull(piece, pose));
  placedShells.set(part, {geometry, shapes});
  return shapes;
}

function partShapes(part: Part): SolidShape[] {
  const tq = new Quaternion().setFromEuler(new Euler(...(part.r ?? [0, 0, 0])));
  const q: Quat = [tq.x, tq.y, tq.z, tq.w];
  const c: Vec3 = [...part.p];
  const d = part.d;
  const alongY = (rTop: number, length: number, rBottom: number): SolidShape => ({
    kind: 'cylinder', c, q: qNorm(qMul(q, Q_Z_TO_Y)), halfHeight: length / 2, rTop, rBottom,
  });
  const roundedBox = (r: number): SolidShape => ({
    kind: 'box', c, q, half: [d[0] / 2 - r, d[1] / 2 - r, d[2] / 2 - r], r,
  });
  const s = String(part.s);
  if (isMesh(part.s) || isOptimusShell(part.s) || isShoulderTrim(part.s) || part.s === 'pod') return cadShellSolids(part, {p: c, q});
  switch (s) {
    case 'box':
    case 'hull':
      if (s === 'box' && part.machinedContactEdges) return [roundedBox(rounding(d))];
      return [{kind: 'box', c, q, half: [d[0] / 2, d[1] / 2, d[2] / 2]}];
    case 'pillow':
    case 'panel': {
      // RoundedBoxGeometry on the drawn palm leaves room for the knuckles to curl.
      return [roundedBox(Math.min(...d) * (s === 'pillow' ? 0.42 : 0.2))];
    }
    case 'ball':
      return [{kind: 'sphere', c, r: d[0]}];
    case 'ovoid':
    case 'egg':
      return [{kind: 'ellipsoid', c, q, half: [d[0], d[1], d[2]]}];
    case 'cap': {
      const r = Math.max(d[0], d[2]);
      const a = transformPoint({p: c, q}, [0, -d[1] / 2, 0]), b = transformPoint({p: c, q}, [0, d[1] / 2, 0]);
      return [{kind: 'capsule', a, b, r}];
    }
    case 'cyl':
      return [alongY(d[0], d[1], d[2])];
    case 'barrel':
      return [alongY(Math.max(d[0], d[2]), d[1], Math.max(d[0], d[2]))];
    case 'tire':
    case 'gear':
    case 'pulley':
    case 'web':
    case 'bellows':
    case 'fins':
    case 'hex':
      return [alongY(d[0], d[1], d[0])];
    case 'coil':
      return [alongY(d[0] * 1.15, d[1], d[0] * 1.15)];
    case 'ring':
      return [alongY(d[0] + d[1], 2 * d[1], d[0] + d[1])];
    case 'arc':
    case 'fender': {
      // Sweep about local y from local x: a chain of short segments along the arc.
      const radius = d[0], tube = s === 'arc' ? d[1] : 0.01 * radius + 0.004, sweep = d[2];
      const steps = Math.max(2, Math.ceil(Math.abs(sweep) / 0.35));
      const out: SolidShape[] = [];
      for (let i = 0; i < steps; i++) {
        const a0 = (sweep * i) / steps, a1 = (sweep * (i + 1)) / steps;
        const pa = transformPoint({p: c, q}, [radius * Math.cos(a0), 0, -radius * Math.sin(a0)]);
        const pb = transformPoint({p: c, q}, [radius * Math.cos(a1), 0, -radius * Math.sin(a1)]);
        if (s === 'arc') out.push({kind: 'capsule', a: pa, b: pb, r: tube});
        else {
          const w = transformPoint({p: [0, 0, 0], q}, [0, d[1] / 2, 0]);
          out.push({kind: 'hull', r: tube, points: [
            [pa[0] - w[0], pa[1] - w[1], pa[2] - w[2]], [pa[0] + w[0], pa[1] + w[1], pa[2] + w[2]],
            [pb[0] - w[0], pb[1] - w[1], pb[2] - w[2]], [pb[0] + w[0], pb[1] + w[1], pb[2] + w[2]],
          ]});
        }
      }
      return out;
    }
    case 'bolts':
      return [];
    default:
      if (s.startsWith('mesh:')) return [{kind: 'box', c, q, half: [d[0] / 2, d[1] / 2, d[2] / 2]}];
      return [{kind: 'box', c, q, half: [d[0] / 2, d[1] / 2, d[2] / 2]}];
  }
}
