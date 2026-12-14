/**
 * The kitchen robots' descriptions for FrankenSim's world (`world_fleet.ts`), built on the page from their figures:
 * each robot's URDF and convex hulls (`robot_urdf.ts`) and its figure's standing root height. Plain data, so it can be
 * posted to the world's worker.
 */
import { makers } from "../figures/bodies";
import { quadArmCommand, quadArmLinkAngle } from "../figures/quad-arm";
import { robotUrdfs } from "./robot_urdf";
import { BD_SPOT_PUBLISHED, SPOT_HOME, SPOT_KNEE_ZERO, spotUrdf, spotWorldAngle, spotWorldJoint } from "./spot_body";
import { WORLD_ARCHETYPES, type WorldRobotModel } from "./world_fleet";

export type ArmDogBody = "authored" | "spot";

let cached: Record<string, WorldRobotModel> | null = null;
let cachedSpot: WorldRobotModel | null = null;

/** The arm-dog's arm folded back over its body, as it is drawn at rest (`quadArmCommand(0)`). Zero angles hold the arm
 * out level along the back, where a load bends the elbow down onto the body and the floor. */
function quadArmStowed(): Record<string, number> {
  const c = quadArmCommand(0), out: Record<string, number> = {};
  for (const n of ["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.elbow.roll", "arm.wrist.pitch", "arm.wrist.roll", "arm.jaw"]) {
    const a = quadArmLinkAngle(n, c.angles, c.opening);
    if (a !== undefined) out[n] = a;
  }
  return out;
}

/**
 * Menagerie Spot with its arm (`spot_body.ts`) packaged as the world's `quad-arm` body (40.5 kg, BD leg efforts,
 * bent-knee home pose, Menagerie body-thigh self-contact exclusions, and the shared stowed arm fold so the task layer's
 * fold check and figure match).
 */
export function spotWorldModel(): WorldRobotModel {
  if (cachedSpot) return cachedSpot;
  const restAngles: Record<string, number> = {};
  for (const [menagerieJoint, angle] of Object.entries(SPOT_HOME)) {
    restAngles[spotWorldJoint(menagerieJoint)] = spotWorldAngle(menagerieJoint, angle);
  }
  Object.assign(restAngles, quadArmStowed());
  const legs = ["fore.left", "fore.right", "hind.left", "hind.right"] as const;
  cachedSpot = {
    urdf: spotUrdf(),
    massKg: BD_SPOT_PUBLISHED.netKg + BD_SPOT_PUBLISHED.armKg,
    hullNames: [],
    hullCounts: [],
    hullPoints: [],
    standHeight: 0.46,
    restAngles,
    selfContactExclusions: legs.map((leg) => ["base", `${leg}.thigh`] as const),
    jointOffsets: Object.fromEntries(legs.map((leg) => [`${leg}.shank`, -SPOT_KNEE_ZERO])),
  };
  return cachedSpot;
}

/**
 * A humanoid's upper body as its figure stands idle (`turn(0)`): its waist and neck, arms and hands, and Optimus's
 * elbows bent the further 0.22 rad the renderer gives a standing figure. Zero angles hang the arms straight: the G1's
 * elbows then rest on its torso and Optimus's fingers on its hips, and the scene's contact check refused every arm
 * motion that began there. The G1's arms are held 0.08 rad further out: it stands in the world with its hips flexed
 * over bent knees, where the drawn idle arms leave its hands 2.5 mm from its hips (22 mm held out). The waist matters to
 * the meal: a work grip takes its neutral waist pitch from the figure, and Optimus's figure stands leaning 0.035 rad
 * forward; upright in the world, its shoulder stood 11 mm further back from the cold shelf than every grasp there was
 * fitted for, and its closing fingers met the produce tray.
 */
function humanoidArmsAtRest(archetype: string): Record<string, number> {
  const out: Record<string, number> = {};
  for (const link of makers[archetype]!(true).links) {
    if (link.joint === "fixed" || !link.turn || !/(waist|neck|head|shoulder|elbow|forearm|wrist|hand)/.test(link.name)) continue;
    let angle = link.turn(0);
    if (archetype === "optimus" && link.name.endsWith(".elbow")) angle -= 0.22;
    if (archetype === "g1" && link.name.endsWith(".shoulder.roll")) angle += link.name.startsWith("left.") ? 0.08 : -0.08;
    out[link.name] = angle;
  }
  return out;
}

export function worldRobotModels(options?: { armDogBody?: ArmDogBody }): Record<string, WorldRobotModel> {
  if (!cached) {
    const out: Record<string, WorldRobotModel> = {};
    for (const [archetype, r] of Object.entries(robotUrdfs())) {
      if (!WORLD_ARCHETYPES.has(archetype)) continue;
      const hullNames = Object.keys(r.hulls);
      out[archetype] = {
        urdf: r.urdf,
        massKg: r.massKg,
        hullNames,
        hullCounts: hullNames.map((n) => r.hulls[n]!.length),
        hullPoints: hullNames.flatMap((n) => r.hulls[n]!.flat()),
        standHeight: makers[archetype]!(true).height,
        restAngles: archetype === "quad-arm" ? quadArmStowed() : humanoidArmsAtRest(archetype),
      };
    }
    cached = out;
  }
  if (options?.armDogBody === "spot") return { ...cached, "quad-arm": spotWorldModel() };
  return cached;
}
