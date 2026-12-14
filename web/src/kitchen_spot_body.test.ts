import { expect, test } from "bun:test";
import {
  BD_SPOT_KNEE_TABLE, BD_SPOT_PUBLISHED, MENAGERIE_SPOT_ARM_LINKS, SPOT_HOME, SPOT_KNEE_ZERO, spotBody, spotEffort,
  spotKneeLimitNm, spotMassModel, spotUrdf, spotWorldAngle, spotWorldJoint,
} from "./kitchen/spot_body";
import { QUAD_ARM, SPOT_ARM_SHOULDER, quadArmGripLocal, quadArmLinkAngle, quadArmOpeningForHandle, quadArmReach } from "./figures/quad-arm";
import { quadArmUrdf } from "./kitchen/robot_urdf";
import { spotWorldModel, worldRobotModels } from "./kitchen/world_models";
import { CommissaryFleetController, projectRobotMotion, quadArmFolded } from "./kitchen/lie_fleet";
import { kitchenRobotBody } from "./kitchen/contact_footprints";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { frames } from "./figures/envelope";
import { Matrix4, Quaternion, Vector3 } from "three";
import { SpatialContactWorld, articulatedRobotDef, planarPose, poseFromThreeMatrix } from "./kitchen/spatial_contacts";

const deg = (r: number) => r * 180 / Math.PI;
const link = (name: string) => MENAGERIE_SPOT_ARM_LINKS.find((l) => l.name === name)!;

test("Menagerie's Spot masses contradict Boston Dynamics' published weights, and the reconciled body meets them", () => {
  const sum = (pick: (name: string) => boolean) =>
    MENAGERIE_SPOT_ARM_LINKS.filter((l) => pick(l.name)).reduce((s, l) => s + l.mass, 0);
  const arm = sum((n) => n.startsWith("arm_")), base = sum((n) => !n.startsWith("arm_"));
  // The body link alone is about the whole robot's published net weight; the legs come on top of it.
  expect(link("body").mass).toBe(32.86);
  expect(base).toBeCloseTo(50.34, 9);
  expect(base / BD_SPOT_PUBLISHED.netKg).toBeGreaterThan(1.5);
  expect(arm).toBeCloseTo(6.011001, 9);
  const model = spotMassModel(), total = model.links.reduce((s, l) => s + l.mass, 0);
  expect(model.bodyKg).toBeCloseTo(32.5 - 4 * (1.68 + 2.34 + 0.35), 9);
  expect(model.addedArmKg).toBeCloseTo(8 - 6.011001, 9);
  expect(total).toBeCloseTo(BD_SPOT_PUBLISHED.netKg + BD_SPOT_PUBLISHED.armKg, 9);
  // Leg links keep Menagerie's masses and inertias; the body's placeholder isotropic inertia becomes a box's.
  for (const l of model.links.filter((x) => /^(fl|fr|hl|hr)_/.test(x.name))) {
    expect(l.mass).toBe(link(l.name).mass);
    expect(l.inertia).toEqual(link(l.name).inertia);
  }
  const body = model.links.find((l) => l.name === "body")!, h = body.boxes[0]!.half;
  expect(body.inertia[0]).toBeCloseTo(body.mass / 3 * (h[1] ** 2 + h[2] ** 2), 12);
  expect(body.inertia[0]).not.toBeCloseTo(body.inertia[3], 3);
  console.info(JSON.stringify({ menagerieBaseKg: base, menagerieArmKg: arm, reconciledBodyKg: model.bodyKg,
    reconciledTotalKg: total, bdNetKg: BD_SPOT_PUBLISHED.netKg, bdArmKg: BD_SPOT_PUBLISHED.armKg }));
});

test("Menagerie's leg ranges match Boston Dynamics' published range of motion within a degree, but for the hip Y bias", () => {
  for (const leg of ["fl", "fr", "hl", "hr"]) {
    const hx = link(`${leg}_hip`).joint!, kn = link(`${leg}_lleg`).joint!, hy = link(`${leg}_uleg`).joint!;
    expect(deg(hx.upper)).toBeCloseTo(BD_SPOT_PUBLISHED.hipXDeg, 3);
    expect(deg(-hx.lower)).toBeCloseTo(BD_SPOT_PUBLISHED.hipXDeg, 3);
    // Knee: 14-160° from straight, as negative angles here.
    expect(Math.abs(deg(-kn.upper) - BD_SPOT_PUBLISHED.kneeDeg[0])).toBeLessThan(1);
    expect(Math.abs(deg(-kn.lower) - BD_SPOT_PUBLISHED.kneeDeg[1])).toBeLessThan(1);
    // Hip Y: the span is BD's ±91° within 3°; its middle sits ~10° short of BD's 50° bias (a zero-convention
    // difference, recorded, not hidden).
    const span = deg(hy.upper - hy.lower), middle = deg((hy.upper + hy.lower) / 2);
    expect(Math.abs(span - 2 * BD_SPOT_PUBLISHED.hipYDeg)).toBeLessThan(3);
    expect(middle).toBeGreaterThan(37);
    expect(middle).toBeLessThan(BD_SPOT_PUBLISHED.hipYBiasDeg - 8);
  }
  // The home keyframe stands inside every range.
  for (const l of MENAGERIE_SPOT_ARM_LINKS) {
    if (!l.joint) continue;
    const q = SPOT_HOME[l.joint.name]!;
    expect([l.joint.name, q >= l.joint.lower - 1e-9 && q <= l.joint.upper + 1e-9]).toEqual([l.joint.name, true]);
  }
});

test("the authored arm-dog's arm already has Spot's arm lengths; its trotter body and efforts are invented", () => {
  expect(link("arm_link_el0").xyz[0]).toBe(QUAD_ARM.upperM);
  expect(link("arm_link_el1").xyz[0]).toBe(QUAD_ARM.foreM);
  expect(link("arm_link_fngr").xyz[0]).toBe(QUAD_ARM.wristM);
  expect(Math.abs(link("arm_link_el1").xyz[2] - QUAD_ARM.elbowOffsetM)).toBeLessThan(0.004);
  const old = quadArmUrdf(), model = spotMassModel();
  const upper = Math.hypot(...link("fl_lleg").xyz), lower = -link("fl_lleg").spheres[0]!.center[2];
  const table = {
    totalKg: [old.massKg, model.links.reduce((s, l) => s + l.mass, 0)],
    armKg: [QUAD_ARM.armMassKg, BD_SPOT_PUBLISHED.armKg],
    legEffortNm: [48, spotEffort("fl_kn")],
    armEffortNm: [30, spotEffort("arm_sh0")],
    upperLegM: [null, upper],
    lowerLegM: [null, lower],
    hipSpacingM: [null, 2 * link("fl_hip").xyz[0]],
  };
  // The authored body's URDF weighs 32.114 kg against its declared 32 kg (its volume sharing; recorded here).
  expect(old.massKg).toBeCloseTo(32.11440910525824, 9);
  expect(QUAD_ARM.massKg).toBe(32);
  expect(table.totalKg[1]).toBeCloseTo(40.5, 9);
  console.info(JSON.stringify({ oldVsSpot: table }));
});

test("the world's Spot fixture is this module's URDF", async () => {
  const fixture = await Bun.file(new URL("../../apps/kitchen_world_wasm/tests/fixtures/spot.urdf", import.meta.url)).text();
  expect(fixture).toBe(spotUrdf());
  // Four foot spheres, a box per collision-bearing link, and every joint with a range and an effort.
  expect(fixture.match(/<sphere radius="0.036"\/>/g)).toHaveLength(4);
  expect(fixture.match(/type="revolute"/g)).toHaveLength(19);
  expect(fixture.match(/type="fixed"/g)).toHaveLength(1);
});

test("each knee is re-zeroed at Menagerie's home bend without moving the leg", () => {
  const urdf = spotUrdf();
  for (const leg of ["fl", "fr", "hl", "hr"]) {
    const kn = link(`${leg}_lleg`).joint!;
    const xml = urdf.match(new RegExp(`<joint name="${spotWorldJoint(`${leg}_kn`).replaceAll(".", "\\.")}".*?</joint>`))![0];
    const pitch = Number(xml.match(/rpy="0 (\S+) 0"/)![1]), lower = Number(xml.match(/lower="(\S+)"/)![1]);
    const upper = Number(xml.match(/upper="(\S+)"/)![1]);
    expect(pitch).toBe(SPOT_KNEE_ZERO);
    // The world imports at zero, which must lie in the range; Menagerie's own range excludes it.
    expect(kn.lower < 0 && kn.upper < 0).toBe(true);
    expect(lower < 0 && upper > 0).toBe(true);
    // The world's knee turns about -y (the arm-dog's sense), the frame's pitch about +y: R_y(pitch) R_-y(world) is
    // R_y(pitch - world), Menagerie's angle, at every angle in the range.
    expect(xml).toContain('<axis xyz="0 -1 0"/>');
    for (const q of [kn.lower, -1.8, -1.0, kn.upper]) {
      const world = spotWorldAngle(`${leg}_kn`, q);
      expect(pitch - world).toBeCloseTo(q, 12);
      expect(world >= lower - 1e-9 && world <= upper + 1e-9).toBe(true);
    }
  }
  // Every other joint keeps Menagerie's frame and range.
  expect(urdf.match(/rpy="0 -1\.8 0"/g)).toHaveLength(4);
  expect(spotWorldAngle("fl_hy", 1.04)).toBe(-1.04);
  expect(spotWorldAngle("fl_hx", 0.5)).toBe(0.5);
});

test("Spot carries the arm-dog's joint names and senses, so the world's controller and grips drive it as they drive the arm-dog", () => {
  const joints = (urdf: string) => [...urdf.matchAll(/<joint name="([^"]+)" type="revolute">.*?<axis xyz="([^"]+)"\/>.*?<\/joint>/g)]
    .map((m) => `${m[1]} ${m[2]}`).sort();
  const spot = joints(spotUrdf()), armDog = joints(quadArmUrdf().urdf);
  expect(spot).toHaveLength(19);
  expect(spot).toEqual(armDog);
  // Each Menagerie pitch joint keeps its range, turned to the arm-dog's sense; the jaw closes over the same 0 to 90°.
  const jaw = spotUrdf().match(/<joint name="arm\.jaw".*?<\/joint>/)![0];
  expect(jaw).toContain('lower="0" upper="1.57"');
  expect(spotWorldJoint("arm_f1x")).toBe("arm.jaw");
  expect(spotWorldJoint("fl_kn")).toBe("fore.left.shank");
});

test("Spot's leg efforts are Boston Dynamics' published motor limits, the knee's at its home bend", () => {
  for (const leg of ["fl", "fr", "hl", "hr"]) {
    expect(spotEffort(`${leg}_hx`)).toBeCloseTo(51 * 0.88, 9);
    expect(spotEffort(`${leg}_hy`)).toBeCloseTo(51 * 0.88, 9);
    expect(spotEffort(`${leg}_kn`)).toBeCloseTo(spotKneeLimitNm(SPOT_KNEE_ZERO), 12);
  }
  // Each row's output torque is the knee's 1.50 N m motor times its ratio, to the printed precision.
  expect(BD_SPOT_KNEE_TABLE).toHaveLength(101);
  for (const [, ratio, torque] of BD_SPOT_KNEE_TABLE) expect(Math.abs(1.5 * Math.abs(ratio) - torque)).toBeLessThan(2e-6);
  // It spans Menagerie's knee range from the folded end; the peak is 113.2 N m near -1.44 rad.
  expect(BD_SPOT_KNEE_TABLE[0]?.[0]).toBe(link("fl_lleg").joint?.lower);
  expect(spotKneeLimitNm(-1.443626)).toBeCloseTo(113.236015, 6);
  expect(spotKneeLimitNm(-1.8)).toBeGreaterThan(105.98);
  expect(spotKneeLimitNm(-1.8)).toBeLessThan(105.99);
  expect(spotKneeLimitNm(-3)).toBe(37.165077);
  // The URDF carries them; the arm keeps the Spot Arm URDF's.
  const urdf = spotUrdf();
  expect(urdf).toMatch(/<joint name="fore\.left\.shank"[^>]*>.*?effort="105\.98\d*"/);
  expect(urdf).toMatch(/<joint name="fore\.left\.hip"[^>]*>.*?effort="44\.88"/);
  expect(spotEffort("arm_sh0")).toBe(90);
  console.info(JSON.stringify({ spotEfforts: { hip: spotEffort("fl_hx"), knee: spotEffort("fl_kn"),
    kneeTrotRange: [spotKneeLimitNm(-2.1), spotKneeLimitNm(-1.44)] } }));
});

test("worldRobotModels keeps authored quad-arm default and selects Spot with Menagerie exclusions and home legs", () => {
  const authored = worldRobotModels();
  const spotModels = worldRobotModels({ armDogBody: "spot" });
  expect(authored["quad-arm"]!.massKg).toBeCloseTo(32, 0);
  expect(authored["quad-arm"]!.selfContactExclusions).toBeUndefined();
  expect(spotModels.g1).toBe(authored.g1);
  expect(spotModels.optimus).toBe(authored.optimus);
  const spot = spotModels["quad-arm"]!;
  expect(spot).toBe(spotWorldModel());
  expect(spot.massKg).toBeCloseTo(40.5, 9);
  expect(spot.urdf).toBe(spotUrdf());
  expect(spot.hullNames).toEqual([]);
  expect(spot.standHeight).toBeCloseTo(0.46, 6);
  expect(spot.selfContactExclusions).toEqual([
    ["base", "fore.left.thigh"],
    ["base", "fore.right.thigh"],
    ["base", "hind.left.thigh"],
    ["base", "hind.right.thigh"],
  ]);
  for (const leg of ["fore.left", "fore.right", "hind.left", "hind.right"]) {
    expect(spot.restAngles![`${leg}.thigh`]).toBeCloseTo(-1.04, 9);
    expect(spot.restAngles![`${leg}.shank`]).toBe(0);
    expect(spot.jointOffsets![`${leg}.shank`]).toBeCloseTo(1.8, 9);
  }
  expect(quadArmFolded(spot.restAngles)).toBe(true);
});

test("spotBody matches Menagerie shoulder and legs and stays self-contact free at home, deep knee bend, and pantry/soup reaches", () => {
  const authored = kitchenRobotBody("quad-arm");
  const spot = kitchenRobotBody("quad-arm", { armDogBody: "spot" });
  expect(authored.links.find((l) => l.name === "arm.shoulder.yaw")!.at).toEqual([0.018, 0.198, 0]);
  expect(spot.links.find((l) => l.name === "arm.shoulder.yaw")!.at).toEqual(SPOT_ARM_SHOULDER);
  expect(spot.height).toBeCloseTo(0.46, 6);
  // Spot-shoulder IK matches forward kinematics and reaches both pantry and soup handle offsets from Spot's docked base.
  const opening = quadArmOpeningForHandle(0.05);
  for (const target of [
    [1.084, 0.814 - 0.46, 0] as [number, number, number],
    [1.114, 0.989 - 0.46, 0] as [number, number, number],
  ]) {
    const solved = quadArmReach(target, opening, SPOT_ARM_SHOULDER);
    expect(solved).not.toBeNull();
    const fk = quadArmGripLocal(solved!.angles, solved!.opening, SPOT_ARM_SHOULDER);
    expect(new Vector3(...fk).distanceTo(new Vector3(...target))).toBeLessThan(1e-10);
  }
  // SpatialContactWorld accepts Spot's CAD figure at home (1.80 rad knee), deep flexion (1.95 rad, where authored
  // quad-mammal self-collides), and pantry reach without any self-contact.
  const body = spotBody(false), id = "spot";
  const def = articulatedRobotDef(id, body.links);
  const world = new SpatialContactWorld({ skin_m: 0.0015, slideIterations: 0 });
  world.registerAgent(def);
  const root = planarPose(0, 0, 0);
  const pose = (overrides: Record<string, number>) => {
    const links = body.links.map((l) => (l.name in overrides ? { ...l, turn: () => overrides[l.name]! } : l));
    const mats = frames({ ...body, links }).pose(0, new Matrix4());
    return Object.fromEntries(links.map((l, i) => [l.name, poseFromThreeMatrix(mats[i]!)]));
  };
  const rest = pose({});
  world.setAgentPose(id, root, rest);
  const checkClean = (from: typeof rest, to: typeof rest) => {
    const res = world.resolve([{
      id,
      root: { from: root, to: root },
      links: Object.fromEntries(Object.entries(from).map(([k, f]) => [k, { from: f, to: to[k]! }])),
    }]).agents.get(id)!;
    expect(res.fraction).toBe(1);
    expect(res.contacts).toHaveLength(0);
  };
  const deepBend = pose({
    "fore.left.shank": 1.95, "fore.right.shank": 1.95, "hind.left.shank": 1.95, "hind.right.shank": 1.95,
  });
  checkClean(rest, deepBend);
  const pantry = quadArmReach([1.084, 0.814 - 0.46, 0], opening, SPOT_ARM_SHOULDER)!;
  const reachOverrides: Record<string, number> = {};
  for (const l of body.links) {
    const a = quadArmLinkAngle(l.name, pantry.angles, pantry.opening);
    if (a !== undefined) reachOverrides[l.name] = a;
  }
  checkClean(rest, pose(reachOverrides));
});

test("CommissaryFleetController.setArmDogBody('spot') aligns ee_pos_blender_m with Spot CAD tool frame", () => {
  const controller = new CommissaryFleetController(undefined, "service");
  const authoredPacket = controller.snapshot();
  const authoredDog = authoredPacket.robots.find((r) => r.id === "quad-arm-01")!;
  expect(authoredDog.joints.arm_dog_body).toBeUndefined();

  controller.setArmDogBody("spot");
  const opening = quadArmOpeningForHandle(0.05);
  const target: [number, number, number] = [1.084, 0.814 - 0.46, 0];
  const solved = quadArmReach(target, opening, SPOT_ARM_SHOULDER)!;
  controller.setWorkArmCommand("quad-arm-01", { angles: [...solved.angles], opening: solved.opening });
  const spotPacket = controller.snapshot();
  const spotDog = spotPacket.robots.find((r) => r.id === "quad-arm-01")!;
  expect(spotDog.joints.arm_dog_body).toBe("spot");

  const cad = new KitchenCadFleet({ armDogBody: "spot" });
  cad.sync(spotPacket.robots, spotDog.id, null, false);
  const tool = new Vector3();
  expect(cad.readToolFrame("quad-arm-01", tool, new Quaternion())).toBe(true);
  // Three.js scene (x, y_up, z=-y_blender) vs Blender (x, y, z_up)
  const eeThree = new Vector3(spotDog.joints.ee_pos_blender_m[0], spotDog.joints.ee_pos_blender_m[2], -spotDog.joints.ee_pos_blender_m[1]);
  expect(tool.distanceTo(eeThree)).toBeLessThan(1e-6);

  // projectRobotMotion preserves Spot's shoulder/height when projecting a partial step.
  const projected = projectRobotMotion(spotPacket.robots.find((r) => r.id === "quad-arm-01")!, spotDog, 0.5);
  expect(projected.joints.arm_dog_body).toBe("spot");
  const projThree = new Vector3(projected.joints.ee_pos_blender_m[0], projected.joints.ee_pos_blender_m[2], -projected.joints.ee_pos_blender_m[1]);
  expect(projThree.distanceTo(eeThree)).toBeLessThan(1e-6);
});
