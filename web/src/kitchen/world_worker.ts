/// <reference lib="webworker" />
/**
 * FrankenSim's kitchen world on its own thread (`world_fleet.ts` behind a worker): the page posts each tick's
 * commands, the worker steps the world and posts the robots' state back. Built as its own bundle (`src/build.ts`).
 */
import type { KitchenWorldBindings } from "./frankensim_world";
import { WorldFleet, type FixtureTwinAsset, type WorldBox, type WorldDiagnostics, type WorldFleetOptions, type WorldRobotModel, type WorldRobotReading, type WorldRobotSpawn } from "./world_fleet";

export type WorldWorkerRequest =
  | { type: "init"; url: string; models: Record<string, WorldRobotModel>; fixtures?: FixtureTwinAsset | null; options?: WorldFleetOptions }
  | { type: "reset"; generation: number }
  | {
    type: "tick";
    generation: number;
    seq: number;
    dt: number;
    roster: WorldRobotSpawn[];
    /** The fixtures, when they changed since the last tick that carried them. */
    boxes?: WorldBox[];
    moving?: Float64Array;
    commands: [string, number, number, number][];
    postures: [string, Record<string, number> | null][];
    payloads: [string, number, number][];
    stances: [string, [number, number, number] | null][];
  };

export type WorldWorkerReply =
  | { type: "ready"; movingBoxSupport: boolean }
  | {
    type: "state";
    generation: number;
    seq: number;
    readings: Record<string, WorldRobotReading>;
    joints: Record<string, string[]>;
    stepMs: number;
    builds: number;
    /** The slowest step so far, the world time it covered, and the world's diagnostics just after it. */
    worst: { ms: number; dt: number; diag: WorldDiagnostics };
    /** The first time (world seconds) a robot was seen fallen, which, and the commands it had. */
    firstFall: { t: number; id: string; commands: [string, number, number, number][]; diag: WorldDiagnostics } | null;
  }
  | { type: "error"; message: string; generation?: number; seq?: number; droppedS?: number };

let fleet: WorldFleet | null = null;
const emptyWorst = { ms: 0, dt: 0, diag: { contacts: 0, splits: 0, culled: 0, narrowphaseErrors: 0 } satisfies WorldDiagnostics };
let worst: { ms: number; dt: number; diag: WorldDiagnostics } = emptyWorst;
let firstFall: { t: number; id: string; commands: [string, number, number, number][]; diag: WorldDiagnostics } | null = null;
let worldT = 0;
let boxes: WorldBox[] = [];
const scope = self as unknown as DedicatedWorkerGlobalScope;

scope.onmessage = async (e: MessageEvent<WorldWorkerRequest>) => {
  const m = e.data;
  let stepped = false;
  try {
    if (m.type === "init") {
      const b = await import(/* @vite-ignore */ m.url);
      await b.default();
      fleet = new WorldFleet(b as KitchenWorldBindings, m.models, m.fixtures ?? null, m.options ?? {});
      scope.postMessage({ type: "ready", movingBoxSupport: fleet.movingBoxSupport } satisfies WorldWorkerReply);
      return;
    }
    if (m.type === "reset") {
      fleet?.reset();
      worst = emptyWorst;
      firstFall = null;
      worldT = 0;
      boxes = [];
      return;
    }
    if (!fleet) return;
    if (m.boxes) boxes = m.boxes;
    fleet.sync(m.roster, boxes);
    for (const [id, vx, vy, wz] of m.commands) fleet.command(id, vx, vy, wz);
    for (const [id, angles] of m.postures) fleet.posture(id, angles);
    for (const [id, kg, left] of m.payloads) fleet.payload(id, kg, left);
    for (const [id, target] of m.stances) fleet.stance(id, target);
    if (Number.isFinite(m.dt) && m.dt > 0) {
      fleet.step(m.dt, m.moving);
      stepped = true;
      worldT += m.dt;
      if (fleet.lastStepMs > worst.ms) worst = { ms: fleet.lastStepMs, dt: m.dt, diag: fleet.diagnostics() };
    }
    const readings: Record<string, WorldRobotReading> = {}, joints: Record<string, string[]> = {};
    for (const r of m.roster) {
      const reading = fleet.read(r.id);
      if (!reading) continue;
      if (reading.fallen && !firstFall) firstFall = { t: worldT, id: r.id, commands: m.commands, diag: fleet.diagnostics() };
      readings[r.id] = reading;
      joints[r.id] = fleet.figureJoints(r.id);
    }
    scope.postMessage({ type: "state", generation: m.generation, seq: m.seq, readings, joints, stepMs: fleet.lastStepMs, builds: fleet.builds, worst, firstFall } satisfies WorldWorkerReply);
  } catch (err) {
    // A rejected request still retires its slot. A failed readback after a step loses no world time.
    scope.postMessage({ type: "error", generation: m.type === "init" ? undefined : m.generation,
      ...(m.type === "tick" && { seq: m.seq, droppedS: stepped ? 0 : m.dt }),
      message: err instanceof Error ? `${err.message}\n${err.stack ?? ""}` : String(err) } satisfies WorldWorkerReply);
  }
};
