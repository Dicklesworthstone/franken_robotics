/**
 * The page's side of FrankenSim's world on a worker (`world_worker.ts`): the fleet controller's commands go out with
 * each tick and the robots' state comes back, so the world's step never holds up a drawn frame. The fleet reads the
 * last state the worker sent, one tick behind (as a robot's own sensors are). If the worker falls behind, pending
 * ticks are merged into one longer step, so world time keeps pace with the kitchen's clock.
 */
import { WORLD_ARCHETYPES, type FixtureTwinAsset, type WorldBox, type WorldDiagnostics, type WorldFleetOptions, type WorldPhysics, type WorldRobotModel, type WorldRobotReading, type WorldRobotSpawn } from "./world_fleet";
import type { WorldWorkerReply, WorldWorkerRequest } from "./world_worker";
import { movingBoxRows, type FixtureMotion } from "./moving_fixtures";

/** Ticks the worker may have in hand before the page merges further ones into one step. */
const MAX_IN_FLIGHT = 3;
/** The longest step the page merges for a worker that is behind [s]. */
const MAX_MERGED_S = 0.1;

export class WorldWorkerFleet implements WorldPhysics {
  builds = 0;
  lastStepMs = 0;
  /** Seconds of world time merged into later steps because the worker was behind. */
  mergedS = 0;
  /** Seconds of kitchen time the worker dropped under load or rejected before stepping. */
  droppedS = 0;
  private workerError: string | null = null;
  private stepError: string | null = null;
  get error(): string | null { return this.workerError ?? this.stepError; }
  /** The worker's slowest step so far, with the world's diagnostics just after it. */
  worst: { ms: number; dt: number; diag: WorldDiagnostics } | null = null;
  firstFall: { t: number; id: string; commands: [string, number, number, number][]; diag: WorldDiagnostics } | null = null;
  private readonly worker: Worker;
  private disposed = false;
  private ready = false;
  movingBoxSupport = false;
  private generation = 0;
  private seq = 0;
  private acked = 0;
  private pendingDt = 0;
  private readonly pendingMoving = new Map<FixtureMotion["id"], { motion: FixtureMotion; spanS: number }>();
  private roster: (WorldRobotSpawn & { spawnSeq: number })[] = [];
  private boxes: readonly WorldBox[] = [];
  private boxesKey = "";
  private sentBoxesKey = "";
  private readonly commands = new Map<string, [number, number, number]>();
  private readonly postures = new Map<string, Record<string, number> | null>();
  private readonly payloads = new Map<string, [number, number]>();
  private readonly stances = new Map<string, [number, number, number] | null>();
  private readonly stanceFresh = new Set<string>();
  private readonly readings = new Map<string, WorldRobotReading>();
  private readonly joints = new Map<string, string[]>();

  constructor(workerUrl: string, worldUrl: string, models: Record<string, WorldRobotModel>, fixtures: FixtureTwinAsset | null = null,
    options: WorldFleetOptions = {}) {
    this.worker = new Worker(workerUrl, { type: "module", name: "frankensim-world" });
    this.worker.onerror = event => {
      if (this.disposed) return;
      event.preventDefault();
      this.failWorker(event.message || "The world worker failed to load");
    };
    this.worker.onmessageerror = () => {
      if (!this.disposed) this.failWorker("The world worker reply could not be read");
    };
    this.worker.onmessage = (e: MessageEvent<WorldWorkerReply>) => {
      if (this.disposed || this.workerError !== null) return;
      const m = e.data;
      if (m.type !== "ready" && m.generation !== undefined && m.generation !== this.generation) return;
      if (m.type === "ready") {
        this.movingBoxSupport = m.movingBoxSupport;
        this.ready = true;
      }
      else if (m.type === "error") {
        if (m.seq !== undefined) {
          if (m.seq <= this.acked) return;
          this.acked = m.seq;
          this.droppedS += m.droppedS ?? 0;
        }
        if (m.generation === undefined) this.failWorker(m.message);
        else this.stepError = m.message;
      }
      else {
        if (m.seq <= this.acked) return;
        this.stepError = null;
        this.acked = m.seq;
        this.lastStepMs = m.stepMs;
        this.worst = m.worst;
        this.firstFall = m.firstFall;
        this.builds = m.builds;
        for (const { id, spawnSeq } of this.roster) {
          if (m.seq < spawnSeq) continue;
          if (Object.hasOwn(m.readings, id)) this.readings.set(id, m.readings[id]!);
          if (Object.hasOwn(m.joints, id)) this.joints.set(id, m.joints[id]!);
        }
      }
    };
    this.worker.postMessage({ type: "init", url: worldUrl, models, fixtures, options } satisfies WorldWorkerRequest);
  }

  private failWorker(message: string) {
    this.workerError ??= message;
    this.ready = false;
    this.worker.terminate();
  }

  private requireWorker() {
    if (this.disposed) throw new Error("FrankenSim world worker disposed");
    if (this.workerError !== null) throw new Error("FrankenSim world worker stopped: " + this.workerError);
  }

  has(id: string): boolean {
    return this.roster.some(r => r.id === id);
  }

  retire(id: string) {
    if (this.has(id)) this.sync(this.roster.filter(r => r.id !== id), this.boxes);
  }

  figureJoints(id: string): string[] {
    return this.joints.get(id) ?? [];
  }

  sync(robots: readonly WorldRobotSpawn[], boxes: readonly WorldBox[]) {
    if (this.disposed) return;
    const continuing = new Set<string>();
    this.roster = robots.filter(r => WORLD_ARCHETYPES.has(r.archetype)).map(r => {
      const old = this.roster.find(p => p.id === r.id && p.archetype === r.archetype);
      if (old) continuing.add(r.id);
      return { ...r, spawnSeq: old?.spawnSeq ?? this.seq + 1 };
    });
    for (const map of [this.readings, this.joints, this.commands, this.postures, this.payloads, this.stances] as const) {
      for (const id of map.keys()) if (!continuing.has(id)) map.delete(id);
    }
    for (const id of this.stanceFresh) if (!continuing.has(id)) this.stanceFresh.delete(id);
    const key = boxes.map((b) => `${b.id}:${b.min_m.join(",")}:${b.max_m.join(",")}`).join("|");
    if (key !== this.boxesKey) {
      this.boxesKey = key;
      this.boxes = boxes.map((b) => ({ id: b.id, min_m: [...b.min_m] as [number, number, number], max_m: [...b.max_m] as [number, number, number] }));
    }
  }

  command(id: string, vx: number, vy: number, wz: number) {
    if (this.disposed) return;
    this.commands.set(id, [vx, vy, wz]);
  }

  posture(id: string, angles: Readonly<Record<string, number>> | null) {
    if (this.disposed) return;
    this.postures.set(id, angles ? { ...angles } : null);
  }

  payload(id: string, kg: number, left = 0) {
    if (this.disposed) return;
    this.payloads.set(id, [kg, left]);
  }

  stance(id: string, target: readonly [number, number, number] | null, holdFresh = false) {
    if (this.disposed) return;
    this.stances.set(id, target ? [target[0], target[1], target[2]] : null);
    if (holdFresh) this.stanceFresh.add(id);
    else this.stanceFresh.delete(id);
  }

  room(): number {
    this.requireWorker();
    // Before the world is loaded the robots are on the planar mechanics, which keep any pace.
    if (!this.ready) return Infinity;
    // A loaded stance (including a one-tick dock-reset pulse or near-dock precision recovery)
    // needs a new measurement of foot support before the next arm correction or step.
    // Several ticks in one draw would all see the same pose, even on a fast worker.
    const placing = this.roster.some(({ id }) =>
      (this.stances.get(id) || this.stanceFresh.has(id)) && (this.payloads.get(id)?.[0] ?? 0) > 0);
    return Math.max(0, (placing ? 1 : MAX_IN_FLIGHT) - (this.seq - this.acked));
  }

  step(dt: number, moving?: readonly FixtureMotion[]) {
    this.requireWorker();
    // Until the world is loaded the robots stay on the planar mechanics; its clock starts with the first tick sent.
    if (!Number.isFinite(dt) || !(dt > 0) || !this.ready) return;
    for (const entry of this.pendingMoving.values()) entry.spanS += dt;
    for (const m of moving ?? []) {
      const prev = this.pendingMoving.get(m.id);
      if (prev) {
        const prevYaw = prev.motion.to[3];
        const nextYaw = prevYaw + Math.atan2(Math.sin(m.to[3] - prevYaw), Math.cos(m.to[3] - prevYaw));
        prev.motion = { ...m, from: prev.motion.from, to: [m.to[0], m.to[1], m.to[2], nextYaw] };
      } else {
        this.pendingMoving.set(m.id, { motion: { ...m, from: [...m.from], to: [...m.to] }, spanS: dt });
      }
    }
    if (this.seq - this.acked >= MAX_IN_FLIGHT) {
      // Merge into the next step, up to MAX_MERGED_S: a world slower than the kitchen's clock must not be handed ever
      // longer steps. Beyond that, world time is given up and counted.
      const room = Math.max(0, MAX_MERGED_S - this.pendingDt);
      this.mergedS += Math.min(dt, room);
      this.droppedS += Math.max(0, dt - room);
      this.pendingDt += Math.min(dt, room);
      return;
    }
    let sendDt: number;
    if (this.pendingDt > 0) {
      const cap = Math.max(MAX_MERGED_S, dt);
      const room = Math.max(0, cap - this.pendingDt);
      const kept = Math.min(dt, room);
      this.droppedS += Math.max(0, dt - kept);
      sendDt = this.pendingDt + kept;
    } else {
      sendDt = dt;
    }
    const mergedMoving = this.pendingMoving.size ? [...this.pendingMoving.values()].map(({ motion, spanS }) => {
      if (!(spanS > sendDt)) return motion;
      // Preserve true fixture velocity across dropped time by advancing `from` along `from -> to`
      // so `(to - from) / sendDt` matches `(to - from_orig) / spanS` instead of compressing dropped travel.
      const scale = sendDt / spanS;
      return {
        ...motion,
        from: [
          motion.to[0] - (motion.to[0] - motion.from[0]) * scale,
          motion.to[1] - (motion.to[1] - motion.from[1]) * scale,
          motion.to[2] - (motion.to[2] - motion.from[2]) * scale,
          motion.to[3] - (motion.to[3] - motion.from[3]) * scale,
        ] as FixtureMotion["from"],
      };
    }) : undefined;
    this.pendingMoving.clear();
    const message: WorldWorkerRequest = {
      type: "tick", generation: this.generation, seq: ++this.seq, dt: sendDt, roster: this.roster,
      moving: mergedMoving ? movingBoxRows(mergedMoving) : undefined,
      commands: [...this.commands].map(([id, c]) => [id, ...c] as [string, number, number, number]),
      postures: [...this.postures],
      payloads: [...this.payloads].map(([id, [kg, left]]) => [id, kg, left] as [string, number, number]),
      stances: [...this.stances],
    };
    if (this.boxesKey !== this.sentBoxesKey) {
      message.boxes = this.boxes as WorldBox[];
      this.sentBoxesKey = this.boxesKey;
    }
    this.pendingDt = 0;
    // Transfer the single native buffer. The fitted rack alone has thousands of CAD boxes.
    this.worker.postMessage(message, message.moving ? [message.moving.buffer] : []);
  }

  /** The last state the worker sent for this robot, or null before its first. */
  read(id: string): WorldRobotReading | null {
    return this.readings.get(id) ?? null;
  }

  reset() {
    this.requireWorker();
    this.generation++;
    this.stepError = null;
    this.worker.postMessage({ type: "reset", generation: this.generation } satisfies WorldWorkerRequest);
    this.roster = [];
    this.sentBoxesKey = "";
    this.seq = this.acked = 0;
    this.pendingDt = this.mergedS = this.droppedS = 0;
    this.pendingMoving.clear();
    this.lastStepMs = this.builds = 0;
    this.worst = this.firstFall = null;
    this.commands.clear();
    this.postures.clear();
    this.payloads.clear();
    this.stances.clear();
    this.stanceFresh.clear();
    this.readings.clear();
    this.joints.clear();
  }

  dispose() {
    this.disposed = true;
    this.ready = false;
    this.worker.terminate();
    this.roster = [];
    this.seq = this.acked = 0;
    this.pendingDt = 0;
    this.pendingMoving.clear();
    this.commands.clear();
    this.postures.clear();
    this.payloads.clear();
    this.stances.clear();
    this.stanceFresh.clear();
    this.readings.clear();
    this.joints.clear();
  }
}
