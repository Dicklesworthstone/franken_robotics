/**
 * What a headless meal shift records beyond the meal's own receipts (`kitchen_service_mechanics.ts`): a per-tick state
 * digest, and, with the robots in FrankenSim's world, every fall, the controllers' QP failures, the world's split
 * substeps, culled contacts and narrowphase refusals, and how often a world robot's accepted motion was cut short by a
 * body outside the world (a cook or the mobile manipulator, which reach the world robots only through the scene's
 * acceptance of their predicted motion).
 *
 * Plain data and arithmetic: no clock, no randomness. Two runs of the same shift give the same record and digest.
 */
import type { ContactPoint } from "./spatial_contacts";
import type { WorldBox, WorldDiagnostics, WorldPhysics, WorldRobotReading, WorldRobotSpawn } from "./world_fleet";

/**
 * A 64-bit digest in two 32-bit lanes (FNV-1a and a multiply-xorshift lane) over the bit patterns of the numbers and
 * the characters of the strings fed to it, each value tagged with its kind, so that a number never hashes as a string
 * or an absent value.
 */
export class ShiftDigest {
  private a = 0x811c9dc5;
  private b = 0x9747b28c;
  private readonly f64 = new Float64Array(1);
  private readonly u32 = new Uint32Array(this.f64.buffer);

  private word(w: number) {
    this.a = Math.imul(this.a ^ w, 16777619);
    this.b = Math.imul(this.b ^ w, 0x85ebca6b) ^ (this.b >>> 13);
  }

  /** A number's exact bits (`-0` and `0` differ; every NaN is one NaN). */
  num(x: number) {
    this.word(0x4e);
    this.f64[0] = Number.isNaN(x) ? Number.NaN : x;
    this.word(this.u32[0]!);
    this.word(this.u32[1]!);
  }

  text(s: string) {
    this.word(0x53);
    this.word(s.length);
    for (let i = 0; i < s.length; i++) this.word(s.charCodeAt(i));
  }

  /** A number, string, boolean, `null` or `undefined`, each kind told apart. */
  value(x: number | string | boolean | null | undefined) {
    if (typeof x === "number") this.num(x);
    else if (typeof x === "string") this.text(x);
    else if (typeof x === "boolean") this.word(x ? 0x54 : 0x46);
    else this.word(x === null ? 0x30 : 0x55);
  }

  hex(): string {
    return (this.a >>> 0).toString(16).padStart(8, "0") + (this.b >>> 0).toString(16).padStart(8, "0");
  }
}

/**
 * FrankenSim's world read `delay` ticks late: commands reach the world at its own time, but the fleet controller reads
 * each robot as it stood `delay` world steps before, and decides its next commands from that (the page's world worker
 * keeps up to three ticks in flight, `world_worker_fleet.ts`). With `delay` 0 it is the world itself. Every tick is
 * stepped in full: nothing is merged or dropped.
 */
export class DelayedWorldPhysics implements WorldPhysics {
  private readonly history = new Map<string, (WorldRobotReading | null)[]>();

  constructor(readonly inner: WorldPhysics, readonly delay: number) {
    if (!Number.isInteger(delay) || delay < 0) throw new Error(`read delay must be a whole number of ticks, not ${delay}`);
  }

  get builds() { return this.inner.builds; }
  get lastStepMs() { return this.inner.lastStepMs; }
  has(id: string) { return this.inner.has(id); }
  figureJoints(id: string) { return this.inner.figureJoints(id); }
  sync(robots: readonly WorldRobotSpawn[], boxes: readonly WorldBox[]) { this.inner.sync(robots, boxes); }
  command(id: string, vx: number, vy: number, wz: number) { this.inner.command(id, vx, vy, wz); }
  posture(id: string, angles: Readonly<Record<string, number>> | null) { this.inner.posture(id, angles); }
  payload(id: string, kg: number, left?: number) { this.inner.payload(id, kg, left); }
  stance(id: string, target: readonly [number, number, number] | null) { this.inner.stance(id, target); }
  room() { return this.inner.room(); }

  step(dt: number) {
    this.inner.step(dt);
    for (const [id, h] of this.history) {
      if (!this.inner.has(id)) {
        this.history.delete(id);
        continue;
      }
      h.push(this.inner.read(id));
      if (h.length > this.delay + 1) h.shift();
    }
  }

  read(id: string): WorldRobotReading | null {
    if (!this.inner.has(id)) return null;
    let h = this.history.get(id);
    if (!h) this.history.set(id, h = [this.inner.read(id)]);
    return h[0] ?? null;
  }

  diagnostics(): WorldDiagnostics | undefined {
    return (this.inner as { diagnostics?: () => WorldDiagnostics }).diagnostics?.();
  }

  reset() {
    this.history.clear();
    this.inner.reset();
  }

  dispose() {
    this.history.clear();
    this.inner.dispose();
  }
}

/** The world as the recorder reads it: the true (undelayed) readings and the world's own counters. */
export interface RecordedWorld {
  readonly builds: number;
  has(id: string): boolean;
  read(id: string): WorldRobotReading | null;
  linkPoses(id: string): Map<string, number[]>;
  diagnostics(): WorldDiagnostics;
}

/** One robot's state on one tick, kept for the record of a fall. */
export interface TrailSample {
  tick: number;
  xy: [number, number];
  yaw: number;
  z: number;
  roll: number;
  pitch: number;
  bumper: [number, string | null, string | null];
  payloadKg: number;
}

export interface FallRecord {
  tick: number;
  /** Meal time at the fall [s]. */
  t: number;
  robot: string;
  archetype: string;
  /** The meal job the robot held, or null. */
  job: string | null;
  leg: string;
  /** The robot's lowest link that is not a foot, shin or ankle, and the height of its origin [m]. */
  link: string | null;
  linkZ: number | null;
  /** The strongest contact on the robot from anything but the floor: force [N], its link, and what it is from. */
  bumper: { forceN: number; link: string | null; with: string | null };
  baseZ: number;
  tiltDeg: number;
  payloadKg: number;
  /** The tick the robot stood again (a world rebuild stands its robots up), or null while it lies. */
  recoveredTick: number | null;
  /** The robot's last two seconds before the fall, one sample a tick. */
  before: TrailSample[];
}

export interface CounterRecord {
  total: number;
  firstTick: number | null;
  lastTick: number | null;
}

export interface CoverageTally {
  /** Ticks a world robot stood in the world and had its motion accepted by the scene. */
  worldRobotTicks: number;
  /** Of those, ticks its accepted fraction was below 1. */
  scaledTicks: number;
  /** Of those, ticks a contact with a body outside the world (or a load such a body carries) took part. */
  scaledByNonWorldTicks: number;
  /** `scaledByNonWorldTicks / worldRobotTicks`. */
  fraction: number;
  byRobot: Record<string, { ticks: number; scaled: number; byNonWorld: number }>;
  /** Ticks each outside body took part in scaling a world robot. */
  byBody: Record<string, number>;
}

/**
 * The bodies outside the world that took part in cutting a world robot's accepted motion short on one tick: the other
 * side of each of its blocking contacts, mapped to the outside body that is or carries it. Empty when the motion was
 * accepted in full, or was cut short only by fixtures, props at rest or other world robots.
 */
export function outsideScalers(
  id: string,
  fraction: number,
  contacts: readonly ContactPoint[],
  outsideOwner: (agent: string) => string | null,
): string[] {
  if (!(fraction < 1)) return [];
  const by = new Set<string>();
  for (const c of contacts) {
    const other = c.a.agent === id ? c.b.agent : c.b.agent === id ? c.a.agent : c.b.agent ?? c.a.agent;
    if (!other || other === id) continue;
    const owner = outsideOwner(other);
    if (owner) by.add(owner);
  }
  return [...by].sort();
}

/** Foot, ankle, toe, sole and shin links: those that stand on the floor (or brush it in a step) and are no fall. */
const STANDING_LINK = /ankle|toe|foot|sole|shank|shin/;
const TRAIL_TICKS = 60;

function tiltDeg(q: readonly [number, number, number, number]) {
  const [x, y] = q;
  return Math.acos(Math.max(-1, Math.min(1, 1 - 2 * (x * x + y * y)))) * 180 / Math.PI;
}

/** Tracks a world shift tick by tick; see the module comment. */
export class WorldShiftRecorder {
  readonly falls: FallRecord[] = [];
  private readonly lying = new Map<string, FallRecord>();
  private readonly trails = new Map<string, TrailSample[]>();
  /** Per robot: QP failures in worlds already rebuilt, the last count read in the present world, totals and ticks. */
  private readonly qp = new Map<string, { base: number; last: number; firstTick: number | null; firstJob: string | null; lastTick: number | null }>();
  private worldBase = { splits: 0, culled: 0, narrowphaseErrors: 0 };
  private worldLast = { splits: 0, culled: 0, narrowphaseErrors: 0 };
  private builds = 0;
  readonly splits: CounterRecord = { total: 0, firstTick: null, lastTick: null };
  readonly culled: CounterRecord = { total: 0, firstTick: null, lastTick: null };
  readonly narrowphaseErrors: CounterRecord = { total: 0, firstTick: null, lastTick: null };
  private readonly coverage: CoverageTally = {
    worldRobotTicks: 0, scaledTicks: 0, scaledByNonWorldTicks: 0, fraction: 0, byRobot: {}, byBody: {},
  };

  constructor(private readonly world: RecordedWorld) {}

  /**
   * After the fleet has stepped tick `tick`: read each world robot, record a new fall (or a robot standing again),
   * and accumulate the world's counters. Returns the falls first seen this tick.
   */
  observe(
    tick: number,
    t: number,
    robots: readonly { id: string; archetype_id: string; mission_leg: string; payload?: { mass_kg: number } }[],
    jobOf: (id: string) => string | null,
    digest?: ShiftDigest,
  ): FallRecord[] {
    const fresh: FallRecord[] = [];
    if (this.world.builds !== this.builds) {
      // A rebuilt world starts its counters (and its controllers' QP failures) at zero.
      this.worldBase = {
        splits: this.worldBase.splits + this.worldLast.splits,
        culled: this.worldBase.culled + this.worldLast.culled,
        narrowphaseErrors: this.worldBase.narrowphaseErrors + this.worldLast.narrowphaseErrors,
      };
      this.worldLast = { splits: 0, culled: 0, narrowphaseErrors: 0 };
      for (const q of this.qp.values()) {
        q.base += q.last;
        q.last = 0;
      }
      this.builds = this.world.builds;
    }
    for (const robot of robots) {
      const r = this.world.has(robot.id) ? this.world.read(robot.id) : null;
      if (!r) continue;
      if (digest) {
        digest.text(robot.id);
        for (const x of r.t) digest.num(x);
        for (const x of r.q) digest.num(x);
        for (const x of Object.values(r.angles)) digest.num(x);
      }
      const sample: TrailSample = {
        tick, xy: [r.station[0], r.station[1]], yaw: r.yaw, z: r.t[2], roll: r.roll, pitch: r.pitch,
        bumper: [r.bumper.forceN, r.bumper.link, r.bumper.with], payloadKg: robot.payload?.mass_kg ?? 0,
      };
      const trail = this.trails.get(robot.id) ?? [];
      trail.push(sample);
      if (trail.length > TRAIL_TICKS) trail.shift();
      this.trails.set(robot.id, trail);
      const lying = this.lying.get(robot.id);
      if (r.fallen && !lying) {
        let link: string | null = null, linkZ: number | null = null;
        for (const [name, pose] of this.world.linkPoses(robot.id)) {
          if (STANDING_LINK.test(name)) continue;
          if (linkZ === null || pose[2]! < linkZ) {
            link = name;
            linkZ = pose[2]!;
          }
        }
        const fall: FallRecord = {
          tick, t, robot: robot.id, archetype: robot.archetype_id, job: jobOf(robot.id), leg: robot.mission_leg,
          link, linkZ, bumper: { forceN: r.bumper.forceN, link: r.bumper.link, with: r.bumper.with },
          baseZ: r.t[2], tiltDeg: tiltDeg(r.q), payloadKg: robot.payload?.mass_kg ?? 0, recoveredTick: null, before: [...trail],
        };
        this.falls.push(fall);
        this.lying.set(robot.id, fall);
        fresh.push(fall);
      } else if (!r.fallen && lying) {
        lying.recoveredTick = tick;
        this.lying.delete(robot.id);
      }
      const failures = r.controller.qpFailures;
      const q = this.qp.get(robot.id) ?? { base: 0, last: 0, firstTick: null, firstJob: null, lastTick: null };
      if (failures > q.last) {
        q.firstTick ??= tick;
        q.firstJob ??= jobOf(robot.id);
        q.lastTick = tick;
      }
      q.last = failures;
      this.qp.set(robot.id, q);
    }
    const d = this.world.diagnostics();
    const now = { splits: d.splits, culled: d.culled, narrowphaseErrors: d.narrowphaseErrors };
    for (const key of ["splits", "culled", "narrowphaseErrors"] as const) {
      const total = this.worldBase[key] + now[key], counter = this[key];
      if (total > counter.total) {
        counter.firstTick ??= tick;
        counter.lastTick = tick;
      }
      counter.total = total;
    }
    this.worldLast = now;
    return fresh;
  }

  /** One world robot's accepted motion on one tick (see `outsideScalers`). */
  tallyAcceptance(id: string, fraction: number, outside: readonly string[]) {
    const c = this.coverage, row = c.byRobot[id] ??= { ticks: 0, scaled: 0, byNonWorld: 0 };
    c.worldRobotTicks++;
    row.ticks++;
    if (fraction < 1) {
      c.scaledTicks++;
      row.scaled++;
    }
    if (outside.length) {
      c.scaledByNonWorldTicks++;
      row.byNonWorld++;
      for (const body of outside) c.byBody[body] = (c.byBody[body] ?? 0) + 1;
    }
    c.fraction = c.worldRobotTicks ? c.scaledByNonWorldTicks / c.worldRobotTicks : 0;
  }

  /** Robots lying fallen now. */
  get fallen(): string[] {
    return [...this.lying.keys()];
  }

  report() {
    const qpFailures: Record<string, { count: number; firstTick: number | null; firstJob: string | null; lastTick: number | null }> = {};
    let qpTotal = 0;
    for (const [id, q] of [...this.qp].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
      const count = q.base + q.last;
      qpTotal += count;
      qpFailures[id] = { count, firstTick: q.firstTick, firstJob: q.firstJob, lastTick: q.lastTick };
    }
    return {
      falls: this.falls,
      fallenAtEnd: this.fallen,
      qpFailures: { total: qpTotal, byRobot: qpFailures },
      splitSubsteps: this.splits,
      contactsCulled: this.culled,
      narrowphaseErrors: this.narrowphaseErrors,
      builds: this.world.builds,
      coverage: this.coverage,
    };
  }
}

/** The meal's progress for stall detection: the jobs done, who holds which job in which phase, and its progress. */
export function progressKey(
  historyLength: number,
  assignments: Iterable<{ id: string; worker: string; phase: string; progress: number }>,
): string {
  const parts: string[] = [];
  for (const a of assignments) parts.push(`${a.worker}:${a.id}:${a.phase}:${a.progress}`);
  return historyLength + "#" + parts.sort().join("|");
}
