/**
 * The kitchen robots' descriptions for FrankenSim's world (`world_fleet.ts`), built on the page from their figures:
 * each robot's URDF and convex hulls (`robot_urdf.ts`) and its figure's standing root height. Plain data, so it can be
 * posted to the world's worker.
 */
import { makers } from "../figures/bodies";
import { robotUrdfs } from "./robot_urdf";
import { WORLD_ARCHETYPES, type WorldRobotModel } from "./world_fleet";

let cached: Record<string, WorldRobotModel> | null = null;

export function worldRobotModels(): Record<string, WorldRobotModel> {
  if (cached) return cached;
  const out: Record<string, WorldRobotModel> = {};
  for (const [archetype, r] of Object.entries(robotUrdfs())) {
    if (!WORLD_ARCHETYPES.has(archetype)) continue;
    const hullNames = Object.keys(r.hulls);
    out[archetype] = {
      urdf: r.urdf,
      hullNames,
      hullCounts: hullNames.map((n) => r.hulls[n]!.length),
      hullPoints: hullNames.flatMap((n) => r.hulls[n]!.flat()),
      standHeight: makers[archetype]!(true).height,
    };
  }
  cached = out;
  return out;
}
