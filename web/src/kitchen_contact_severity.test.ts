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
import { KitchenStaffCrew, parseStaffManifest, type StaffBonePose, type StaffFrame, type StaffVolume, type Vec3 } from "./kitchen/kitchen_staff";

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
  let x = 0.5, leaving = false, closingTicks = 0;
  for (let t = 0; t < 3; t += 0.004) {
    // Stop 1 cm short of the skin, wait, then back away at the same speed.
    const stopX = chestR + 0.01;
    leaving ||= t > holdS + (0.5 - stopX) / speed;
    const moving = leaving ? speed : x > stopX ? -speed : 0;
    if (moving < 0 && x - chestR <= monitor.enterM) closingTicks++;
    const point: RobotPoint = { robot: "g1", link: "left_rubber_hand", p: [x, 0, 1.25], v: [moving, 0, 0] };
    monitor.observe(t, [point], [sample], meff);
    x = Math.max(stopX, x + moving * 0.004);
  }
  return { records: monitor.finish(), calls, chestR, closingTicks };
}

test("a fast approach to the chest is one encounter graded at the link's effective mass and exceeding the limit", () => {
  const { records, calls, closingTicks } = approach(1.2, 8);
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
  // Every closing moment while near is graded, and none while the robot holds still or backs away.
  expect(closingTicks).toBeGreaterThan(5);
  expect(calls.length).toBe(closingTicks);
  expect(e!.robotMps).toBeCloseTo(1.2, 12);
});

test("a slow approach is an encounter within the limit, and summaries count encounters and exceedances", () => {
  const slow = approach(0.3, 8).records, fast = approach(1.2, 8).records;
  expect(slow).toHaveLength(1);
  expect(slow[0]!.exceeded).toBe(false);
  const summary = summarizeEncounters([...slow, ...fast]);
  expect(summary.encounters).toBe(2);
  expect(summary.exceedances).toBe(1);
  expect(summary.byRobot.g1).toMatchObject({ encounters: 2, exceedances: 1, share: 0.5, robotAlone: 1 });
  // Between two encounters at 0.3 and 1.2 m/s the 95th percentile is 95% of the way up.
  expect(summary.all!.closingP95Mps).toBeCloseTo(0.3 + 0.95 * 0.9, 12);
  expect(summary.all!.ratioP95).toBeCloseTo((0.3 + 0.95 * 0.9) / permissibleSpeed("chest", 8), 12);
  expect(summarizeEncounters([]).all).toBeNull();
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

test("an encounter keeps the moment that goes furthest past its limit, not the fastest one", () => {
  const cook = p50Cook(0, 0, 0), sample: CookSample = { frame: cook, endVelocities: new Map() };
  const m = 2, monitor = new ContactSeverityMonitor();
  const near = (id: string, gap: number): [number, number, number] => {
    const v = cook.volumes.find((c) => c.capsule_id === id)!;
    return [(v.p0[0] + v.p1[0]) / 2 + v.radius_m + gap, (v.p0[1] + v.p1[1]) / 2, (v.p0[2] + v.p1[2]) / 2];
  };
  const chest = near("torso_upper", 0.04), head = near("head_neck", 0.04);
  // First a fast approach to the chest within its limit, then a slow one to the head, where none is permitted.
  const fast = 0.9 * permissibleSpeed("chest", m);
  monitor.observe(0, [{ robot: "q", link: "base", p: chest, v: [-fast, 0, 0] }], [sample], () => m);
  monitor.observe(1, [{ robot: "q", link: "arm.hand", p: head, v: [-0.05, 0, 0] }], [sample], () => m);
  const [e, ...rest] = monitor.finish();
  expect(rest).toHaveLength(0);
  expect(["face", "skull_forehead"]).toContain(e!.body);
  expect(e).toMatchObject({ link: "arm.hand", exceeded: true, atS: 1 });
  // The head's capsule leans, so part of that 0.05 m/s runs along it.
  expect(e!.closingMps).toBeGreaterThan(0.03);
  expect(e!.closingMps).toBeLessThanOrEqual(0.05);
  // Two links near at once: the farther, closing one is graded although the nearest stands still.
  const two = new ContactSeverityMonitor();
  two.observe(0, [{ robot: "q", link: "base", p: near("torso_upper", 0.02), v: [0, 0, 0] },
    { robot: "q", link: "arm.hand", p: near("torso_upper", 0.08), v: [-3, 0, 0] }], [sample], () => m);
  const [pair] = two.finish();
  expect(pair).toMatchObject({ link: "arm.hand", exceeded: true });
  expect(pair!.minGapM).toBeCloseTo(0.02, 3);
});

test("a cook who walks into a standing robot exceeds the limit without the robot's speed doing so", () => {
  const cook = p50Cook(0, 0, 0), r = cook.volumes.find((v) => v.capsule_id === "torso_upper")!.radius_m;
  const walking: CookSample = { frame: cook, endVelocities: new Map([["torso_upper", [[1.05, 0, 0], [1.05, 0, 0]] as const]]) };
  const monitor = new ContactSeverityMonitor();
  monitor.observe(0, [{ robot: "q", link: "base", p: [r + 0.02, 0, 1.25], v: [0, 0, 0] }], [walking], () => 60);
  const records = monitor.finish();
  expect(records[0]!.exceeded).toBe(true);
  expect(Math.abs(records[0]!.robotMps)).toBe(0);
  expect(summarizeEncounters(records).byRobot.q).toMatchObject({ exceedances: 1, robotAlone: 0 });
});

test("exact centerline overlap (d === 0) is graded as deep penetration instead of silently skipped", () => {
  const cook = p50Cook(0, 0, 0);
  const torso = cook.volumes.find((v) => v.capsule_id === "torso_upper")!;
  const mid: Vec3 = [
    (torso.p0[0] + torso.p1[0]) / 2,
    (torso.p0[1] + torso.p1[1]) / 2,
    (torso.p0[2] + torso.p1[2]) / 2,
  ];
  const sample: CookSample = { frame: cook, endVelocities: new Map() };
  const monitor = new ContactSeverityMonitor();
  const exceeded = monitor.observePair(0, "g1", [{ robot: "g1", link: "hand", p: mid, v: [-1.5, 0, 0] }], sample, () => 10);
  expect(exceeded).toBe(true);
  const [e] = monitor.finish();
  expect(e).toBeDefined();
  expect(e!.minGapM).toBeCloseTo(-torso.radius_m, 9);
  expect(e!.closingMps).toBeCloseTo(1.5, 9);
  expect(e!.exceeded).toBe(true);
});

test("bodyRegionAt classifies face vs skull_forehead on real KitchenStaffCrew frames across presets and activities", () => {
  const parsed = parseStaffManifest(manifest);
  const sub3 = (a: Vec3, b: Vec3): Vec3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
  const unit3 = (v: Vec3): Vec3 => {
    const l = Math.hypot(...v);
    return [v[0] / l, v[1] / l, v[2] / l];
  };
  for (const preset of ["p05", "p50", "p95"] as const) {
    for (const mode of ["idle", "walk", "carry", "prep"] as const) {
      const crew = new KitchenStaffCrew(parsed);
      const start = { x: 4, y: 8, yaw: 0.4 };
      const goal = mode === "walk" || mode === "carry" ? { x: 6, y: 8.8, yaw: 0.4 } : start;
      crew.dispatch({
        staff_id: "chef",
        preset,
        seq: 1,
        at: start,
        goal,
        ...(mode === "idle" || mode === "prep" ? { walk_facing_rad: 0.4 } : {}),
        activity: mode === "prep" ? "prep" : mode === "carry" ? "carry" : "walk",
        ...(mode === "prep" ? { work_point: { x: 4.5, y: 8.2, z: 0.92 }, gesture: "touch" as const } : {}),
      });
      let frame!: StaffFrame;
      for (let i = 0; i < 20; i++) {
        frame = crew.step(1 / 30)[0]!;
      }
      const head = frame.bones.head!;
      const eye = frame.bones.gaze_target!.head;
      const headAxis = sub3(head.tail, head.head);
      const headUp = unit3(headAxis);
      const eyeProj = (headAxis[0] * (eye[0] - head.head[0]) + headAxis[1] * (eye[1] - head.head[1]) +
        headAxis[2] * (eye[2] - head.head[2])) / (headAxis[0] ** 2 + headAxis[1] ** 2 + headAxis[2] ** 2);
      const eyeOnAxis: Vec3 = [
        head.head[0] + eyeProj * headAxis[0],
        head.head[1] + eyeProj * headAxis[1],
        head.head[2] + eyeProj * headAxis[2],
      ];
      const headFwd = unit3(sub3(eye, eyeOnAxis));
      const belowEyeInFront: Vec3 = [
        eye[0] + 0.02 * headFwd[0] - 0.025 * headUp[0],
        eye[1] + 0.02 * headFwd[1] - 0.025 * headUp[1],
        eye[2] + 0.02 * headFwd[2] - 0.025 * headUp[2],
      ];
      const aboveEyeInFront: Vec3 = [
        eye[0] + 0.02 * headFwd[0] + 0.035 * headUp[0],
        eye[1] + 0.02 * headFwd[1] + 0.035 * headUp[1],
        eye[2] + 0.02 * headFwd[2] + 0.035 * headUp[2],
      ];
      const behindHead: Vec3 = [
        eyeOnAxis[0] - 0.08 * headFwd[0],
        eyeOnAxis[1] - 0.08 * headFwd[1],
        eyeOnAxis[2] - 0.08 * headFwd[2],
      ];
      expect(bodyRegionAt(frame, belowEyeInFront), `${preset}/${mode} face`).toBe("face");
      expect(bodyRegionAt(frame, aboveEyeInFront), `${preset}/${mode} forehead`).toBe("skull_forehead");
      expect(bodyRegionAt(frame, behindHead), `${preset}/${mode} occiput`).toBe("skull_forehead");
    }
  }
});

test("ContactSeverityMonitor.observe closes open encounters when a robot or cook is absent on a clear tick", () => {
  const cook = p50Cook(0, 0, 0), sample: CookSample = { frame: cook, endVelocities: new Map() };
  const r = cook.volumes.find((v) => v.capsule_id === "torso_upper")!.radius_m;
  const near: RobotPoint = { robot: "g1", link: "base", p: [r + 0.03, 0, 1.25], v: [-0.2, 0, 0] };
  const monitor = new ContactSeverityMonitor(0.05, 0.10);
  monitor.observe(0, [near], [sample], () => 10);
  // Empty points array on a clear tick must close the open encounter rather than leaving it hanging.
  monitor.observe(0.1, [], [sample], () => 10);
  monitor.observe(5.0, [near], [sample], () => 10);
  const records = monitor.finish();
  expect(records).toHaveLength(2);
  expect(records.map((e) => [e.startS, e.endS])).toEqual([[0, 0], [5, 5]]);
});
