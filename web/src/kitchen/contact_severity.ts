/**
 * ISO/TS 15066 contact severity for robot-cook encounters.
 *
 * Peak contact forces in the kitchen are 1/h artefacts of the integrator, so this does not grade contact by force.
 * It uses the technical specification's power-and-force-limiting transient-contact model instead. A contact between
 * a body region (effective mass m_H, effective spring constant k) and a robot (effective mass m_R along the approach)
 * stays within the region's transient force F_T when the relative speed is at most
 *   v_max = F_T / sqrt(μ k),   μ = (1/m_H + 1/m_R)⁻¹.
 * m_R is the effective mass of the robot's closest link point along the approach, 1 / (J M⁻¹ Jᵀ), from the world's mass
 * matrix (`KitchenWorld.point_effective_mass`).
 *
 * Provenance. The region values (quasi-static force F, spring constant k, effective mass m_H) are ISO/TS 15066's, as
 * reproduced in Ghanbarzadeh A, Najafi E, "Safe Physical Human-Robot Interaction through Variable Impedance Control
 * based on ISO/TS 15066", arXiv:2311.13814 (2023), Table 1, which also states the model above (its Eqs. 1-2). They are
 * labelled `published-anchor`. They were not transcribed from a licensed copy of the specification. The transient
 * force is twice the quasi-static force: Kirschner RJ, Mansfeld N, Abdolshah S, Haddadin S, "ISO/TS 15066: How
 * Different Interpretations Affect Risk Assessment", arXiv:2203.02706 (2022), cite 280 N for a hand (2 × 140 N), so
 * the factor is a published anchor for hands and `assumed` for the other regions. Transient contact with the head and
 * neck is treated as never permissible (`assumed`). This is a severity screen for the simulation. It makes no
 * conformity claim.
 */
import type { StaffFrame, Vec3 } from "./kitchen_staff";

export type BodyRegion =
  | "skull_forehead" | "face" | "neck" | "back_shoulders" | "chest" | "abdomen" | "pelvis"
  | "upper_arm_elbow" | "lower_arm_wrist" | "hand_fingers" | "thigh_knee" | "lower_leg";

export type Provenance = "published-anchor" | "assumed";

export interface RegionLimit {
  /** Maximum permissible quasi-static force [N]. */
  quasiStaticN: number;
  /** Effective spring constant of the region [N/mm]. */
  springNPerMm: number;
  /** Effective mass of the region [kg]. */
  massKg: number;
  /** Transient force as a multiple of the quasi-static force; 0 where no transient contact is permissible. */
  transientFactor: number;
  values: Provenance;
  transient: Provenance;
}

const region = (quasiStaticN: number, springNPerMm: number, massKg: number, transientFactor: number,
  transient: Provenance): RegionLimit =>
  ({ quasiStaticN, springNPerMm, massKg, transientFactor, values: "published-anchor", transient });

/** ISO/TS 15066 body-region values as reproduced in arXiv:2311.13814 Table 1 (see the module comment). */
export const ISO_TS_15066_REGIONS: Readonly<Record<BodyRegion, RegionLimit>> = {
  skull_forehead: region(130, 150, 4.4, 0, "assumed"),
  face: region(65, 75, 4.4, 0, "assumed"),
  neck: region(150, 50, 1.2, 0, "assumed"),
  back_shoulders: region(210, 35, 40, 2, "assumed"),
  chest: region(140, 25, 40, 2, "assumed"),
  abdomen: region(110, 10, 40, 2, "assumed"),
  pelvis: region(180, 25, 40, 2, "assumed"),
  upper_arm_elbow: region(150, 30, 3, 2, "assumed"),
  lower_arm_wrist: region(160, 40, 2, 2, "assumed"),
  hand_fingers: region(140, 75, 0.6, 2, "published-anchor"),
  thigh_knee: region(220, 50, 75, 2, "assumed"),
  lower_leg: region(130, 60, 75, 2, "assumed"),
};

/** The largest relative speed [m/s] at which a transient contact with `body` keeps within its transient force. */
export function permissibleSpeed(body: BodyRegion, robotMassKg: number): number {
  const r = ISO_TS_15066_REGIONS[body];
  if (!(robotMassKg > 0) || !Number.isFinite(robotMassKg)) throw new RangeError(`robot effective mass ${robotMassKg}`);
  if (r.transientFactor === 0) return 0;
  const mu = 1 / (1 / r.massKg + 1 / robotMassKg);
  return r.transientFactor * r.quasiStaticN / Math.sqrt(mu * r.springNPerMm * 1000);
}

const STILL: Vec3 = [0, 0, 0];
const sub = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const lerp = (a: Vec3, b: Vec3, s: number): Vec3 => [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s,
  a[2] + (b[2] - a[2]) * s];

/** The parameter in [0, 1] of the point of segment a-b nearest to p. */
function nearestOnSegment(p: Vec3, a: Vec3, b: Vec3) {
  const ab = sub(b, a), len2 = dot(ab, ab);
  return len2 > 0 ? Math.min(1, Math.max(0, dot(sub(p, a), ab) / len2)) : 0;
}

/** The cook's bone each ISO region is read from. Front and back split the trunk and the head. */
const BONE_REGION: Record<string, BodyRegion | "trunk" | "head"> = {
  pelvis: "pelvis", spine_01: "abdomen", spine_02: "trunk", spine_03: "trunk",
  clavicle_L: "back_shoulders", clavicle_R: "back_shoulders", neck: "neck", head: "head",
  upper_arm_L: "upper_arm_elbow", upper_arm_R: "upper_arm_elbow", forearm_L: "lower_arm_wrist",
  forearm_R: "lower_arm_wrist", hand_L: "hand_fingers", hand_R: "hand_fingers", thigh_L: "thigh_knee",
  thigh_R: "thigh_knee", shin_L: "lower_leg", shin_R: "lower_leg", foot_L: "lower_leg", foot_R: "lower_leg",
  toe_L: "lower_leg", toe_R: "lower_leg",
};

/**
 * The ISO body region of a point on or near a cook: the region of the posed bone nearest to it. Points in front of
 * the cook (along its root's facing) on the upper trunk are chest, and those behind are back and shoulders. On the
 * head, points in front and below the eyes are face, and the rest is skull and forehead. Feet count as lower legs,
 * which is `assumed`: the reproduced table has no foot row.
 */
export function bodyRegionAt(frame: Pick<StaffFrame, "bones" | "root" | "gaze_target">, p: Vec3): BodyRegion {
  let best: { name: string; d: number; at: Vec3; bone: StaffFrame["bones"][string] } | null = null;
  for (const [name, bone] of Object.entries(frame.bones)) {
    if (!(name in BONE_REGION)) continue;
    const at = lerp(bone.head, bone.tail, nearestOnSegment(p, bone.head, bone.tail)), d = Math.hypot(...sub(p, at));
    if (!best || d < best.d) best = { name, d, at, bone };
  }
  if (!best) throw new RangeError("cook frame has no body bones");
  const r = BONE_REGION[best.name]!;
  const forward: Vec3 = [Math.cos(frame.root.yaw), Math.sin(frame.root.yaw), 0];
  const front = dot(sub(p, best.at), forward) > 0;
  if (r === "trunk") return front ? "chest" : "back_shoulders";
  if (r === "head") {
    const eye = frame.bones.gaze_target?.head;
    if (eye) {
      const headAxis = sub(best.bone.tail, best.bone.head);
      const eyeOnAxis = lerp(best.bone.head, best.bone.tail, nearestOnSegment(eye, best.bone.head, best.bone.tail));
      const headForward = sub(eye, eyeOnAxis);
      const headFront = dot(headForward, headForward) > 1e-12 ? dot(sub(p, best.at), headForward) > 0 : front;
      return headFront && dot(sub(p, eye), headAxis) <= 0 ? "face" : "skull_forehead";
    }
    return front && p[2] <= frame.gaze_target[2] ? "face" : "skull_forehead";
  }
  return r;
}

/** A collider point of a robot link in the kitchen frame, with its velocity [m/s]. */
export interface RobotPoint {
  robot: string;
  link: string;
  p: Vec3;
  v: Vec3;
}

/** A cook's capsules now, with each capsule end's velocity (`[v0, v1]` by capsule id) over the last step. */
export interface CookSample {
  frame: Pick<StaffFrame, "staff_id" | "bones" | "root" | "gaze_target" | "volumes">;
  endVelocities: ReadonlyMap<string, readonly [Vec3, Vec3]>;
}

/** m_eff [kg] of a robot link's material point `p` along unit direction `u` (the world's `point_effective_mass`). */
export type EffectiveMass = (robot: string, link: string, p: Vec3, u: Vec3) => number;

export interface Encounter {
  robot: string;
  cook: string;
  startS: number;
  endS: number;
  /** The smallest robot-to-skin gap during the encounter [m] (negative: overlapping). */
  minGapM: number;
  /** The graded moment: the one whose closing speed goes furthest past what its body region and link permit. */
  atS: number;
  /** The gap between that robot point and the cook at that moment [m]. */
  gapM: number;
  link: string;
  body: BodyRegion;
  /** The relative speed along the approach, positive when closing [m/s]. */
  closingMps: number;
  /** The robot point's own share of it: its speed toward the cook [m/s]. The rest is the cook's. */
  robotMps: number;
  effectiveMassKg: number;
  permissibleMps: number;
  exceeded: boolean;
}

interface Open {
  startS: number;
  endS: number;
  minGapM: number;
  worst: Omit<Encounter, "robot" | "cook" | "startS" | "endS" | "minGapM"> | null;
}

/**
 * Near-contact encounters between robots and cooks. An encounter opens when a robot collider point comes within
 * `enterM` of a cook's capsule surface, and closes once every point is beyond `exitM`. While it is open, every point
 * within `exitM` that closes on the cook is graded with the ISO/TS 15066 transient model at its link's effective mass
 * along the approach, and the encounter keeps the moment that goes furthest past its permissible speed. The fastest
 * moment alone is not enough: a slower approach to the face or by a heavier link can exceed where a faster one to the
 * thigh does not.
 */
export class ContactSeverityMonitor {
  private open = new Map<string, Open>();
  readonly encounters: Encounter[] = [];
  constructor(readonly enterM = 0.05, readonly exitM = 0.10) {
    if (!(enterM < exitM)) throw new RangeError("enter distance must be below exit distance");
  }

  observe(t: number, points: readonly RobotPoint[], cooks: readonly CookSample[], effectiveMass: EffectiveMass) {
    const robots = new Map<string, RobotPoint[]>();
    for (const p of points) (robots.get(p.robot) ?? robots.set(p.robot, []).get(p.robot)!).push(p);
    const seen = new Set<string>();
    for (const [robot, pts] of robots) for (const cook of cooks) {
      seen.add(`${robot}\u0000${cook.frame.staff_id}`);
      this.observePair(t, robot, pts, cook, effectiveMass);
    }
    this.closeUnseen(seen);
  }

  /** Close any open encounter whose `robot\0cook` key was not observed on this tick. */
  closeUnseen(seen: ReadonlySet<string>) {
    for (const [key, o] of [...this.open]) {
      if (seen.has(key)) continue;
      const [robot, cook] = key.split("\u0000") as [string, string];
      this.close(robot, cook, o);
    }
  }

  /** One moment of one robot and one cook. Give it every tick the pair is followed: with no point near, an open
   * encounter closes. True when, in an open encounter, some point is closing faster than it may at this moment. */
  observePair(t: number, robot: string, pts: readonly RobotPoint[], cook: CookSample, effectiveMass: EffectiveMass): boolean {
    const key = `${robot}\u0000${cook.frame.staff_id}`;
    const near: { rp: RobotPoint; skin: Vec3; vc: Vec3; n: Vec3; gap: number }[] = [];
    let gap = Infinity;
    for (const rp of pts) {
      let best = Infinity, at: (typeof near)[number] | null = null;
      for (const vol of cook.frame.volumes) {
        const s = nearestOnSegment(rp.p, vol.p0, vol.p1), axis = lerp(vol.p0, vol.p1, s);
        const toCook = sub(axis, rp.p), d = Math.hypot(...toCook), g = d - vol.radius_m;
        if (g >= best) continue;
        const [v0, v1] = cook.endVelocities.get(vol.capsule_id) ?? [STILL, STILL];
        const vc = lerp(v0, v1, s);
        let n: Vec3;
        if (d > 0) {
          n = [toCook[0] / d, toCook[1] / d, toCook[2] / d];
        } else {
          // Point coincides with the capsule axis (maximum penetration): grade along relative motion.
          const rel = sub(rp.v, vc), relMag = Math.hypot(...rel);
          n = relMag > 0 ? [rel[0] / relMag, rel[1] / relMag, rel[2] / relMag] : [1, 0, 0];
        }
        best = g;
        // The skin point faces the robot: the capsule's axis point moved back along the approach by its radius.
        const skin: Vec3 = d > 0
          ? [axis[0] - n[0] * vol.radius_m, axis[1] - n[1] * vol.radius_m, axis[2] - n[2] * vol.radius_m]
          : axis;
        at = { rp, skin, vc, n, gap: g };
      }
      if (at && best <= this.exitM) near.push(at);
      gap = Math.min(gap, best);
    }
    const open = this.open.get(key);
    if (!near.length || gap > (open ? this.exitM : this.enterM)) {
      if (open) this.close(robot, cook.frame.staff_id, open);
      return false;
    }
    const o = open ?? { startS: t, endS: t, minGapM: gap, worst: null };
    this.open.set(key, o);
    o.endS = t;
    o.minGapM = Math.min(o.minGapM, gap);
    let over = false;
    for (const { rp, skin, vc, n, gap: gapM } of near) {
      const robotMps = dot(rp.v, n), closing = robotMps - dot(vc, n);
      // A parting point exceeds nothing. Keep one only until a closing moment comes.
      if (closing <= 0 && o.worst && (o.worst.closingMps > 0 || closing <= o.worst.closingMps)) continue;
      const body = bodyRegionAt(cook.frame, skin);
      const m = effectiveMass(robot, rp.link, rp.p, n);
      const vmax = permissibleSpeed(body, m);
      if (closing > vmax) over = true;
      if (o.worst && (closing <= 0 || o.worst.closingMps > 0) &&
          closing - vmax <= o.worst.closingMps - o.worst.permissibleMps) continue;
      o.worst = { atS: t, gapM, link: rp.link, body, closingMps: closing, robotMps, effectiveMassKg: m,
        permissibleMps: vmax, exceeded: closing > vmax };
    }
    return over;
  }

  /** Close every encounter still open (end of the run). */
  finish() {
    for (const [key, o] of this.open) {
      const [robot, cook] = key.split("\u0000") as [string, string];
      this.close(robot, cook, o);
    }
    return this.encounters;
  }

  private close(robot: string, cook: string, o: Open) {
    this.open.delete(`${robot}\u0000${cook}`);
    if (o.worst) this.encounters.push({ robot, cook, startS: o.startS, endS: o.endS, minGapM: o.minGapM, ...o.worst });
  }
}

/** The `q` quantile of a sample by linear interpolation between order statistics; null for an empty sample. */
function quantile(values: readonly number[], q: number): number | null {
  if (!values.length) return null;
  const v = [...values].sort((a, b) => a - b), k = q * (v.length - 1), i = Math.floor(k);
  return v[i]! + (k - i) * ((v[i + 1] ?? v[i]!) - v[i]!);
}

export interface SeverityGroup {
  encounters: number;
  exceedances: number;
  /** Share of the encounters that exceed their permissible speed. */
  share: number;
  /** Encounters that would exceed on the robot's own speed, with the cook standing still. */
  robotAlone: number;
  /** 95th percentile over the encounters of the closing speed [m/s], the effective mass [kg], and the closing speed as
   * a multiple of the permissible one (head and neck, where nothing is permitted, are left out of the last). */
  closingP95Mps: number;
  massP95Kg: number;
  ratioP95: number | null;
  minGapM: number;
}

function minMax(values: readonly number[]): [number, number] {
  let lo = Infinity, hi = -Infinity;
  for (const v of values) {
    if (v < lo) lo = v;
    if (v > hi) hi = v;
  }
  return [lo, hi];
}

function group(list: readonly Encounter[]): SeverityGroup {
  const exceedances = list.filter((e) => e.exceeded).length;
  const [minGapM] = minMax(list.map((e) => e.minGapM));
  return {
    encounters: list.length, exceedances, share: exceedances / list.length,
    robotAlone: list.filter((e) => e.robotMps > e.permissibleMps).length,
    closingP95Mps: quantile(list.map((e) => e.closingMps), .95)!, massP95Kg: quantile(list.map((e) => e.effectiveMassKg), .95)!,
    ratioP95: quantile(list.filter((e) => e.permissibleMps > 0).map((e) => e.closingMps / e.permissibleMps), .95),
    minGapM,
  };
}

/** Per-run summary: counts, share over the limit and 95th percentiles for all encounters and per robot, and per body
 * region the speeds met and permitted. */
export function summarizeEncounters(encounters: readonly Encounter[]) {
  const robots = new Map<string, Encounter[]>(), regions = new Map<BodyRegion, Encounter[]>();
  for (const e of encounters) {
    (robots.get(e.robot) ?? robots.set(e.robot, []).get(e.robot)!).push(e);
    (regions.get(e.body) ?? regions.set(e.body, []).get(e.body)!).push(e);
  }
  const byRegion: Partial<Record<BodyRegion, SeverityGroup & { maxClosingMps: number; minPermissibleMps: number;
    maxPermissibleMps: number }>> = {};
  for (const [body, list] of regions) {
    const [, maxClosingMps] = minMax(list.map((e) => e.closingMps));
    const [minPermissibleMps, maxPermissibleMps] = minMax(list.map((e) => e.permissibleMps));
    byRegion[body] = { ...group(list), maxClosingMps, minPermissibleMps, maxPermissibleMps };
  }
  return { encounters: encounters.length, exceedances: encounters.filter((e) => e.exceeded).length,
    all: encounters.length ? group(encounters) : null,
    byRobot: Object.fromEntries([...robots].map(([id, list]) => [id, group(list)])), byRegion };
}
