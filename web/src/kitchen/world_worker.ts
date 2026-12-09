/// <reference lib="webworker" />
/**
 * FrankenSim's kitchen world on its own thread (`world_fleet.ts` behind a worker): the page posts each tick's
 * commands, the worker steps the world and posts the robots' state back. Built as its own bundle (`src/build.ts`).
 */
import type { KitchenWorldBindings } from "./frankensim_world";
import { WorldFleet, type WorldBox, type WorldRobotModel, type WorldRobotReading, type WorldRobotSpawn } from "./world_fleet";

export type WorldWorkerRequest =
  | { type: "init"; url: string; models: Record<string, WorldRobotModel> }
  | {
    type: "tick";
    seq: number;
    dt: number;
    roster: WorldRobotSpawn[];
    /** The fixtures, when they changed since the last tick that carried them. */
    boxes?: WorldBox[];
    commands: [string, number, number, number][];
    postures: [string, Record<string, number> | null][];
    payloads: [string, number][];
    stances: [string, [number, number, number] | null][];
  };

export type WorldWorkerReply =
  | { type: "ready" }
  | {
    type: "state";
    seq: number;
    readings: Record<string, WorldRobotReading>;
    joints: Record<string, string[]>;
    stepMs: number;
    builds: number;
  }
  | { type: "error"; message: string };

let fleet: WorldFleet | null = null;
let boxes: WorldBox[] = [];
const scope = self as unknown as DedicatedWorkerGlobalScope;

scope.onmessage = async (e: MessageEvent<WorldWorkerRequest>) => {
  const m = e.data;
  try {
    if (m.type === "init") {
      const b = await import(/* @vite-ignore */ m.url);
      await b.default();
      fleet = new WorldFleet(b as KitchenWorldBindings, m.models);
      scope.postMessage({ type: "ready" } satisfies WorldWorkerReply);
      return;
    }
    if (!fleet) return;
    if (m.boxes) boxes = m.boxes;
    fleet.sync(m.roster, boxes);
    for (const [id, vx, vy, wz] of m.commands) fleet.command(id, vx, vy, wz);
    for (const [id, angles] of m.postures) fleet.posture(id, angles);
    for (const [id, kg] of m.payloads) fleet.payload(id, kg);
    for (const [id, target] of m.stances) fleet.stance(id, target);
    fleet.step(m.dt);
    const readings: Record<string, WorldRobotReading> = {}, joints: Record<string, string[]> = {};
    for (const r of m.roster) {
      const reading = fleet.read(r.id);
      if (!reading) continue;
      readings[r.id] = reading;
      joints[r.id] = fleet.figureJoints(r.id);
    }
    scope.postMessage({ type: "state", seq: m.seq, readings, joints, stepMs: fleet.lastStepMs, builds: fleet.builds } satisfies WorldWorkerReply);
  } catch (err) {
    scope.postMessage({ type: "error", message: err instanceof Error ? `${err.message}\n${err.stack ?? ""}` : String(err) } satisfies WorldWorkerReply);
  }
};
