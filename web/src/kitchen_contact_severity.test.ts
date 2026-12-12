import { expect, test } from "bun:test";
import {
  type BodyRegion,
  bodyRegionAt,
  ContactSeverityMonitor,
  type CookSample,
  ISO_TS_15066_REGIONS,
  permissibleSpeed,
  type RobotPoint,
  summarizeEncounters,
} from "./kitchen/contact_severity";
import type { StaffBonePose, StaffFrame, StaffVolume, Vec3 } from "./kitchen/kitchen_staff";

const manifest = await Bun.file(new URL("../static/kitchen/staff/staff_rig_manifest.json", import.meta.url)).json();

/** The p50 chef in its rig rest pose, stood at (x, y) facing `yaw` (the rig's forward is its local +y). */
function p50Cook(x: number, y: number, yaw: number) {
  const rig = manifest.rigs.p50;
  const turn = yaw - Math.PI / 2, c = Math.cos(turn), s = Math.sin(turn);
  const place = (v: number[]): Vec3 => [x + c * v[0]! - s * v[1]!, y + s * v[0]! + c * v[1]!, v[2]!];
  const bones: Record<string, StaffBonePose> = {};
  for (const b of rig.bones) bones[b.name] = { head: place(b.head_blender_m), tail: place(b.tail_blender_m), q: [0, 0, 0, 1] };
  const volumes: StaffVolume[] = rig.collision_capsules.map((cap: { capsule_id: string; bone_name: string;
    p0_m: number[]; p1_m: number[]; radius_m: number }) => ({
    id: `cook/${cap.capsule_id}`, staff_id: "cook", capsule_id: cap.capsule_id, part: "torso", bone: cap.bone_name,
    p0: place(cap.p0_m), p1: place(cap.p1_m), radius_m: cap.radius_m,
  }));
  const frame = { staff_id: "cook", bones, root: { x, y, yaw }, gaze_target: bones.gaze_target!.head, volumes };
  return frame as Pick<StaffFrame, "staff_id" | "bones" | "root" | "gaze_target" | "volumes">;
}

test("the transient model's permissible speed matches a hand computation", () => {
  // Chest against a 10 kg link: μ = 1/(1/40 + 1/10) = 8 kg, F_T = 2·140 N, k = 25 N/mm.
  expect(permissibleSpeed("chest", 10)).toBeCloseTo(280 / Math.sqrt(8 * 25_000), 12);
  expect(permissibleSpeed("chest", 10)).toBeCloseTo(0.6260990337, 9);
  // Hand against a 1.5 kg link: μ = 1/(1/0.6 + 1/1.5) = 0.428571 kg, F_T = 280 N, k = 75 N/mm.
  expect(permissibleSpeed("hand_fingers", 1.5)).toBeCloseTo(280 / Math.sqrt((1 / (1 / 0.6 + 1 / 1.5)) * 75_000), 12);
  // A heavier robot is never allowed to be faster, and no transient contact with the head or neck is permitted.
  expect(permissibleSpeed("thigh_knee", 30)).toBeLessThan(permissibleSpeed("thigh_knee", 3));
  for (const body of ["skull_forehead", "face", "neck"] as const) expect(permissibleSpeed(body, 5)).toBe(0);
  expect(() => permissibleSpeed("chest", 0)).toThrow();
  expect(() => permissibleSpeed("chest", Number.NaN)).toThrow();
});

test("the region table is the published reproduction, with its provenance labelled", () => {
  // arXiv:2311.13814 Table 1: region, F [N], k [N/mm], m_H [kg].
  const published: Record<BodyRegion, [number, number, number]> = {
    skull_forehead: [130, 150, 4.4], face: [65, 75, 4.4], neck: [150, 50, 1.2], back_shoulders: [210, 35, 40],
    chest: [140, 25, 40], abdomen: [110, 10, 40], pelvis: [180, 25, 40], upper_arm_elbow: [150, 30, 3],
    lower_arm_wrist: [160, 40, 2], hand_fingers: [140, 75, 0.6], thigh_knee: [220, 50, 75], lower_leg: [130, 60, 75],
  };
  expect(Object.keys(ISO_TS_15066_REGIONS).sort()).toEqual(Object.keys(published).sort());
  for (const [body, [f, k, m]] of Object.entries(published)) {
    const r = ISO_TS_15066_REGIONS[body as BodyRegion];
    expect([r.quasiStaticN, r.springNPerMm, r.massKg]).toEqual([f, k, m]);
    expect(r.values).toBe("published-anchor");
  }
  // Only the hands' 2x transient factor is anchored (280 N in arXiv:2203.02706); the rest are declared assumptions.
  expect(ISO_TS_15066_REGIONS.hand_fingers.transient).toBe("published-anchor");
  expect(Object.values(ISO_TS_15066_REGIONS).filter((r) => r.transient === "published-anchor")).toHaveLength(1);
});

test("a contact point on the p50 chef reads as the ISO region of its nearest bone, front and back apart", () => {
  for (const yaw of [0, 1.1, Math.PI]) {
    const cook = p50Cook(3, 4, yaw);
    const ahead = (d: number, z: number, side = 0): Vec3 =>
      [3 + d * Math.cos(yaw) + side * Math.sin(yaw), 4 + d * Math.sin(yaw) - side * Math.cos(yaw), z];
    const cases: [Vec3, BodyRegion][] = [
      [ahead(0.21, 1.25), "chest"],
      [ahead(-0.21, 1.25), "back_shoulders"],
      [ahead(0.2, 1.05), "abdomen"],
      [ahead(0.2, 0.93), "pelvis"],
      [ahead(0.1, 1.56), "face"],
      [ahead(-0.1, 1.62), "skull_forehead"],
      [ahead(0.0, 1.73), "skull_forehead"],
      [ahead(0.05, 1.47), "neck"],
      [ahead(0.06, 0.70), "thigh_knee"],
      [ahead(0.06, 0.25), "lower_leg"],
    ];
    for (const [p, body] of cases) expect([yaw, p, bodyRegionAt(cook, p)]).toEqual([yaw, p, body]);
    // The right hand hangs at the rig's local +x; its forearm and upper arm above it.
    const hand = cook.bones.hand_R!, fore = cook.bones.forearm_R!, upper = cook.bones.upper_arm_R!;
    const mid = (b: StaffBonePose): Vec3 => [(b.head[0] + b.tail[0]) / 2, (b.head[1] + b.tail[1]) / 2,
      (b.head[2] + b.tail[2]) / 2];
    expect(bodyRegionAt(cook, mid(hand))).toBe("hand_fingers");
    expect(bodyRegionAt(cook, mid(fore))).toBe("lower_arm_wrist");
    expect(bodyRegionAt(cook, mid(upper))).toBe("upper_arm_elbow");
  }
});

/** A robot link point closing on the chef's chest along -x from 0.5 m at `speed`, sampled every 4 ms. */
function approach(speed: number, mass: number, holdS = 0.2) {
  const cook = p50Cook(0, 0, 0), monitor = new ContactSeverityMonitor();
  const sample: CookSample = { frame: cook, endVelocities: new Map() };
  const calls: { link: string; u: Vec3 }[] = [];
  const meff = (_robot: string, link: string, _p: Vec3, u: Vec3) => (calls.push({ link, u }), mass);
  const chestR = cook.volumes.find((v) => v.capsule_id === "torso_upper")!.radius_m;
  let x = 0.5;
  for (let t = 0; t < 3; t += 0.004) {
    // Stop 1 cm short of the skin, wait, then back away at the same speed.
    const stopX = chestR + 0.01;
    const moving = x > stopX ? -speed : t > holdS + (0.5 - stopX) / speed ? speed : 0;
    const point: RobotPoint = { robot: "g1", link: "left_rubber_hand", p: [x, 0, 1.25], v: [moving, 0, 0] };
    monitor.observe(t, [point], [sample], meff);
    x = Math.max(stopX, x + moving * 0.004);
  }
  return { records: monitor.finish(), calls, chestR };
}

test("a fast approach to the chest is one encounter graded at the link's effective mass and exceeding the limit", () => {
  const { records, calls } = approach(1.2, 8);
  expect(records).toHaveLength(1);
  const [e] = records;
  expect([e!.robot, e!.cook, e!.link, e!.body]).toEqual(["g1", "cook", "left_rubber_hand", "chest"]);
  expect(e!.closingMps).toBeCloseTo(1.2, 12);
  expect(e!.effectiveMassKg).toBe(8);
  expect(e!.permissibleMps).toBeCloseTo(permissibleSpeed("chest", 8), 12);
  expect(e!.exceeded).toBe(true);
  expect(e!.minGapM).toBeCloseTo(0.01, 9);
  // The effective mass is asked along the unit approach direction, from the robot point toward the cook.
  for (const c of calls) {
    expect(c.u[0]).toBeCloseTo(-1, 12);
    expect(Math.hypot(...c.u)).toBeCloseTo(1, 12);
  }
  // The fastest closing moment is graded once, not every tick.
  expect(calls.length).toBe(1);
});

test("a slow approach is an encounter within the limit, and summaries count encounters and exceedances", () => {
  const slow = approach(0.3, 8).records, fast = approach(1.2, 8).records;
  expect(slow).toHaveLength(1);
  expect(slow[0]!.exceeded).toBe(false);
  const summary = summarizeEncounters([...slow, ...fast]);
  expect(summary.encounters).toBe(2);
  expect(summary.exceedances).toBe(1);
  expect(summary.byRobot.g1).toEqual({ encounters: 2, exceedances: 1 });
  expect(summary.byRegion.chest!.maxClosingMps).toBeCloseTo(1.2, 12);
  expect(summary.byRegion.chest!.minPermissibleMps).toBeCloseTo(permissibleSpeed("chest", 8), 12);
});

test("an encounter opens within the enter distance and survives jitter until the exit distance", () => {
  const cook = p50Cook(0, 0, 0), sample: CookSample = { frame: cook, endVelocities: new Map() };
  const r = cook.volumes.find((v) => v.capsule_id === "torso_upper")!.radius_m;
  const monitor = new ContactSeverityMonitor(0.05, 0.10);
  const at = (t: number, gap: number) => monitor.observe(t, [{ robot: "q", link: "base", p: [r + gap, 0, 1.25],
    v: [-0.1, 0, 0] }], [sample], () => 20);
  // Outside: nothing. In at 0.04, jitter between 0.04 and 0.09 (still inside the exit band), out at 0.12, back in.
  [0.2, 0.06, 0.04, 0.09, 0.045, 0.08, 0.12, 0.03, 0.2].forEach((gap, i) => at(i * 0.1, gap));
  const records = monitor.finish();
  expect(records.map((e) => [e.startS, e.endS])).toEqual([[0.2, 0.5], [0.7000000000000001, 0.7000000000000001]]);
  expect(records[0]!.minGapM).toBeCloseTo(0.04, 12);
  // A cook moving toward a still robot closes too: the cook's capsule velocity counts.
  const moving = new ContactSeverityMonitor();
  const toward: CookSample = { frame: cook, endVelocities: new Map([["torso_upper", [[0.8, 0, 0], [0.8, 0, 0]] as const]]) };
  moving.observe(0, [{ robot: "q", link: "base", p: [r + 0.02, 0, 1.25], v: [0, 0, 0] }], [toward], () => 20);
  expect(moving.finish()[0]!.closingMps).toBeCloseTo(0.8, 12);
});
