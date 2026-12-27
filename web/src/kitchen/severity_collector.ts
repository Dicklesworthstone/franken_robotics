/**
 * Feeds `ContactSeverityMonitor` from a running shift: each tick, the robot points near each cook, their velocities,
 * and the effective masses the world gives for them.
 *
 * - Points: every pair of a robot's and a cook's solids within the monitor's exit distance, at the poses the scene
 *   accepted (`SpatialContactWorld.gapsBetween`). The robot's point is its surface at the closest approach.
 * - Velocities: the accepted poses' change over the tick, so a peak shorter than a tick is averaged over it.
 * - A load in a robot's hands is not a point of the robot: a held pan that nears a cook is not graded.
 * - The scene's accepted motion already stops short of contact, so these are near misses and slow touches. The grade
 *   asks what a contact at that speed would have been, and is not a measured impact.
 */
import { makers } from "../figures/bodies";
import { ContactSeverityMonitor, summarizeEncounters, type CookSample, type EffectiveMass, type RobotPoint } from "./contact_severity";
import type { StaffFrame, Vec3 } from "./kitchen_staff";
import { invertPose, transformPoint, type RigidPose, type SpatialContactWorld } from "./spatial_contacts";

/** The world's effective mass for a figure's link (`WorldFleet.effectiveMass`); null for a robot it does not hold. */
export type FigureMass = (robot: string, figureLink: string, p: Vec3, u: Vec3) => number | null;

const carriers = new Map<string, ReadonlyMap<string, string>>();
/** Each of a figure's links by name, and the link it moves with: itself, or for a fixed one the jointed link it is on. */
export function movingLinks(archetype: string): ReadonlyMap<string, string> {
  let out = carriers.get(archetype);
  if (!out) {
    const bodies: string[] = [];
    out = new Map(makers[archetype]!(true).links.map((link) => {
      const body = link.parent >= 0 && link.joint === "fixed" ? bodies[link.parent]! : link.name;
      bodies.push(body);
      return [link.name, body];
    }));
    carriers.set(archetype, out);
  }
  return out;
}

export class SeverityCollector {
  readonly monitor = new ContactSeverityMonitor();
  private robotWas = new Map<string, Record<string, RigidPose>>();
  private cookWas = new Map<string, ReadonlyMap<string, readonly [Vec3, Vec3]>>();
  /** Robot-and-cook pairs looked at, and those within the monitor's enter distance. */
  readonly ticks = { observed: 0, near: 0 };

  constructor(private readonly scene: Pick<SpatialContactWorld, "gapsBetween" | "committedPose" | "hasAgent">,
    private readonly massOf: FigureMass) {}

  /** One accepted tick of `dt` seconds ending at `t`. `robots` are the ones whose mass the world holds. Returns which
   * of them closed on a cook faster than permitted in it (the `pfl_exceed` label); a robot seen for the first time
   * has no velocity yet and is left out. */
  observe(t: number, dt: number, robots: readonly { id: string; archetype: string }[],
    cooks: readonly StaffFrame[]): ReadonlyMap<string, boolean> {
    if (!Number.isFinite(t)) throw new RangeError("SeverityCollector.observe requires finite t");
    if (!Number.isFinite(dt) || !(dt > 0)) throw new RangeError("SeverityCollector.observe requires finite positive dt");
    const over = new Map<string, boolean>();
    const activeCooks = new Set<string>();
    const samples: CookSample[] = [];
    for (const frame of cooks) {
      if (!this.scene.hasAgent(frame.staff_id)) continue;
      activeCooks.add(frame.staff_id);
      const was = this.cookWas.get(frame.staff_id);
      const per = (now: Vec3, then: Vec3): Vec3 => [(now[0] - then[0]) / dt, (now[1] - then[1]) / dt, (now[2] - then[2]) / dt];
      const ends = new Map<string, readonly [Vec3, Vec3]>();
      for (const v of frame.volumes) {
        const old = was?.get(v.capsule_id);
        if (old) ends.set(v.capsule_id, [per(v.p0, old[0]), per(v.p1, old[1])]);
      }
      this.cookWas.set(frame.staff_id, new Map(frame.volumes.map((v) => [v.capsule_id, [[...v.p0] as Vec3, [...v.p1] as Vec3] as const])));
      samples.push({ frame, endVelocities: ends });
    }
    for (const id of [...this.cookWas.keys()]) {
      if (!activeCooks.has(id)) this.cookWas.delete(id);
    }
    const activeRobots = new Set<string>();
    const seenPairs = new Set<string>();
    for (const robot of robots) {
      const links = this.scene.committedPose(robot.id)?.links, before = this.robotWas.get(robot.id);
      if (!links) continue;
      activeRobots.add(robot.id);
      this.robotWas.set(robot.id, links);
      if (!before) continue;
      over.set(robot.id, false);
      const moving = movingLinks(robot.archetype);
      const mass: EffectiveMass = (id, link, p, u) => {
        const m = this.massOf(id, moving.get(link) ?? link, p, u);
        if (m === null) throw new Error(`the world gives no effective mass for ${id} ${link}`);
        return m;
      };
      for (const cook of samples) {
        // A cook's first tick has no velocity yet.
        if (!cook.endVelocities.size) continue;
        seenPairs.add(`${robot.id}\u0000${cook.frame.staff_id}`);
        this.ticks.observed++;
        const points: RobotPoint[] = [];
        for (const c of this.scene.gapsBetween({ agent: robot.id }, { agent: cook.frame.staff_id }, this.monitor.exitM)) {
          const link = c.a.link!, now = links[link], then = before[link];
          if (!now || !then) continue;
          // The contact's point is midway between the two surfaces and its normal points from the cook to the robot.
          const p = c.point.map((x, i) => x + c.normal[i]! * c.gap_m / 2) as Vec3;
          const old = transformPoint(then, transformPoint(invertPose(now), p));
          points.push({ robot: robot.id, link, p, v: [(p[0] - old[0]) / dt, (p[1] - old[1]) / dt, (p[2] - old[2]) / dt] });
        }
        // With no point near, the monitor still has to see the pair part.
        if (points.length) this.ticks.near++;
        if (this.monitor.observePair(t, robot.id, points, cook, mass)) over.set(robot.id, true);
      }
    }
    for (const id of [...this.robotWas.keys()]) {
      if (!activeRobots.has(id)) this.robotWas.delete(id);
    }
    this.monitor.closeUnseen(seenPairs);
    return over;
  }

  report() {
    const encounters = this.monitor.finish();
    return { enterM: this.monitor.enterM, exitM: this.monitor.exitM, pairTicks: this.ticks.observed,
      nearPairTicks: this.ticks.near, summary: summarizeEncounters(encounters), encounters };
  }
}
