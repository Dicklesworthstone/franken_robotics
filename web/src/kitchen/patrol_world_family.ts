import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex, utf8ToBytes } from "@noble/hashes/utils.js";
import type { HazardState } from "./lie_fleet";

/** Coordinates use the kitchen's world frame in metres, positive Z up. */
export const PATROL_FAMILY = {
  schema: "frob.kitchen.patrol-family/1", provenance: "assumed",
  draw: "unsigned 32-bit FNV-1a over ASCII seed/factor, Murmur3 fmix32, divided by 2^32",
  start: {xM: .16, yM: .22, yawRad: .18},
  goal: "Rotate each robot's original patrol waypoint order by the drawn index",
  rack: {centerM: [7.30, 7.55], jitterM: [.16, .72], sizeM: [.70, .70, 1.80]},
  door: ["combi_door", "walkin_door"],
  wet: {centerM: [7.35, 8.70], jitterM: [.20, .90], sizeM: [1.60, 3.00], friction: .14},
  peerDelayS: [0, 1.5],
  exclusion: "Reject a seeded start whose chassis overlaps a physical obstacle, wall or peer at tick zero. Never resample.",
} as const;
export const PATROL_FAMILY_SHA256 = bytesToHex(sha256(utf8ToBytes(JSON.stringify(PATROL_FAMILY))));

export function parsePatrolSeed(value: string | null): number | undefined {
  if (value === null) return undefined;
  if (!/^(?:0|[1-9]\d{0,9})$/.test(value) || Number(value) > 0xffffffff) {
    throw new RangeError("Patrol seed must be a decimal integer between 0 and 4294967295");
  }
  return Number(value);
}

export function patrolDraw(seed: number, factor: string) {
  let h = 2166136261;
  const key = seed + "/" + factor;
  for (let i = 0; i < key.length; i++) h = Math.imul(h ^ key.charCodeAt(i), 16777619);
  h = Math.imul(h ^ h >>> 16, 0x85ebca6b);
  h = Math.imul(h ^ h >>> 13, 0xc2b2ae35);
  return ((h ^ h >>> 16) >>> 0) / 4294967296;
}

function jitter(seed: number, key: string, range: number) { return (2 * patrolDraw(seed, key) - 1) * range; }

export function patrolWorld(seed: number) {
  const {rack, wet, door} = PATROL_FAMILY;
  function center(key: string, spec: typeof rack | typeof wet): [number, number] {
    return [spec.centerM[0] + jitter(seed, key + ".x", spec.jitterM[0]),
      spec.centerM[1] + jitter(seed, key + ".y", spec.jitterM[1])];
  }
  return {seed, family_sha256: PATROL_FAMILY_SHA256, rackCenterM: center("rack", rack),
    wetCenterM: center("wet", wet), door: door[Math.floor(patrolDraw(seed, "door") * door.length)]!};
}
export type PatrolWorld = ReturnType<typeof patrolWorld>;

/** Capture the legacy start separately from the numbered members of the same declared family. */
export function patrolRecord(member?: PatrolWorld, hazards?: HazardState) {
  // Placement alone cannot distinguish two recordings with the same seed and a toggled hazard.
  const active_hazards = hazards ? Object.entries(hazards).filter(([,active]) => active).map(([id]) => id).sort() : [];
  return {...(member ?? {seed: null, family_sha256: PATROL_FAMILY_SHA256}), active_hazards};
}

export function patrolRobot(seed: number, id: string, position: [number, number, number], yaw: number, route: string[]) {
  const limits = PATROL_FAMILY.start, prefix = "robot." + id + ".";
  const offset = Math.floor(patrolDraw(seed, prefix + "goal") * route.length);
  const start: [number, number, number] = [position[0] + jitter(seed, prefix + "x", limits.xM),
    position[1] + jitter(seed, prefix + "y", limits.yM), position[2]];
  return {position: start, yaw: yaw + jitter(seed, prefix + "yaw", limits.yawRad),
    route: [...route.slice(offset), ...route.slice(0, offset)],
    delayS: patrolDraw(seed, prefix + "delay") * PATROL_FAMILY.peerDelayS[1]};
}
