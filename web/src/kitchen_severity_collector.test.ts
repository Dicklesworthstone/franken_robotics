import { beforeAll, expect, test } from "bun:test";
import { MeshoptDecoder } from "three/examples/jsm/libs/meshopt_decoder.module.js";
import { addPack } from "./figures/three-kit";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { permissibleSpeed } from "./kitchen/contact_severity";
import type { StaffBonePose, StaffFrame, StaffVolume, Vec3 } from "./kitchen/kitchen_staff";
import { BUILTIN_COMMISSARY, CommissaryFleetController } from "./kitchen/lie_fleet";
import { movingLinks, SeverityCollector } from "./kitchen/severity_collector";
import { articulatedRobotDef, poseFromThreeMatrix, SpatialContactWorld, staffAgentDef, staffProposal } from "./kitchen/spatial_contacts";

const manifest = await Bun.file(new URL("../static/kitchen/staff/staff_rig_manifest.json", import.meta.url)).json();

beforeAll(async () => {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  expect(await initKitchenWasm()).toBeDefined();
}, 60_000);

/** The p50 chef in its rig rest pose at (x, 0), facing +x (the rig's forward is its local +y). */
function cookAt(x: number) {
  const rig = manifest.rigs.p50, place = (v: number[]): Vec3 => [x + v[1]!, -v[0]!, v[2]!];
  const bones: Record<string, StaffBonePose> = {};
  for (const b of rig.bones) bones[b.name] = { head: place(b.head_blender_m), tail: place(b.tail_blender_m), q: [0, 0, 0, 1] };
  const volumes: StaffVolume[] = rig.collision_capsules.map((cap: { capsule_id: string; bone_name: string; p0_m: number[]; p1_m: number[]; radius_m: number }) =>
    ({ id: `cook/${cap.capsule_id}`, staff_id: "cook", capsule_id: cap.capsule_id, part: "torso", bone: cap.bone_name,
      p0: place(cap.p0_m), p1: place(cap.p1_m), radius_m: cap.radius_m }));
  return { staff_id: "cook", bones, root: { x, y: 0, yaw: 0 }, gaze_target: bones.gaze_target!.head, volumes } as unknown as StaffFrame;
}

const dt = 1 / 30, mass = 10;
/** Optimus comes at the cook along -x from 1.6 m with its own solids, the cook walks at it, and both stop 2 cm apart. */
function meeting(robotMps: number, cookMps: number) {
  const id = "optimus-01", cad = new KitchenCadFleet(), scene = new SpatialContactWorld({ skin_m: .0015 });
  const robot = new CommissaryFleetController(BUILTIN_COMMISSARY, "service").snapshot().robots.find((r) => r.id === id)!;
  const posed = (x: number) => {
    Object.assign(robot.pose_blender_m, { x, y: 0, z: 0, yaw: Math.PI, roll: 0, pitch: 0 });
    cad.sync([robot], id, null, false);
    const rig = cad.visuals.get(id)!;
    rig.container.updateWorldMatrix(true, true);
    return { def: () => articulatedRobotDef(id, rig.posed.map((p) => p.link)), root: poseFromThreeMatrix(rig.modelRoot.matrixWorld),
      links: Object.fromEntries(rig.posed.map((p) => [p.link.name, poseFromThreeMatrix(p.node.matrixWorld)])) };
  };
  scene.registerAgent(posed(1.6).def());
  scene.registerAgent(staffAgentDef("cook", cookAt(0).volumes));
  const asked: { link: string; u: Vec3 }[] = [];
  const collector = new SeverityCollector(scene, (_id, link, _p, u) => (asked.push({ link, u }), mass));
  const over: { t: number; over: boolean | undefined }[] = [];
  let x = 1.6, cookX = 0, gap = Infinity;
  for (let i = 0; i < 90; i++) {
    if (gap > .02 + (robotMps + cookMps) * dt) { x -= robotMps * dt; cookX += cookMps * dt; }
    const r = posed(x), cook = cookAt(cookX), at = { x: cookX, y: 0, yaw: 0 };
    scene.setAgentPose(id, r.root, r.links);
    const held = staffProposal({ staff_id: "cook", from: at, to: at, volumes_from: cook.volumes, volumes_to: cook.volumes } as unknown as Parameters<typeof staffProposal>[0]);
    scene.setAgentPose("cook", held.root.to, Object.fromEntries(Object.entries(held.links).map(([k, m]) => [k, m.to])));
    gap = Math.min(Infinity, ...scene.gapsBetween({ agent: id }, { agent: "cook" }, .3).map((c) => c.gap_m));
    over.push({ t: i * dt, over: collector.observe(i * dt, dt, [{ id, archetype: "optimus" }], [cook]).get(id) });
  }
  cad.sync([], "", null, false);
  return { ...collector.report(), asked, gap, over };
}

test("a robot's fixed parts are graded on the jointed link that carries them", () => {
  const optimus = movingLinks("optimus"), g1 = movingLinks("g1"), dog = movingLinks("quad-arm");
  expect([optimus.get("head"), optimus.get("base"), optimus.get("left.knee")]).toEqual(["neck.pitch", "base", "left.knee"]);
  expect([g1.get("head"), g1.get("left.hand")]).toEqual(["waist.pitch", "left.wrist.yaw"]);
  expect([dog.get("arm.saddle"), dog.get("arm.pad.moving")]).toEqual(["base", "arm.jaw"]);
}, 60_000);

test("Optimus walking up to a standing cook is one encounter at its own speed, graded along the approach", () => {
  const r = meeting(.9, 0);
  expect(r.gap).toBeGreaterThan(.015);
  expect(r.gap).toBeLessThan(.05 + 1e-9);
  expect(r.encounters).toHaveLength(1);
  const e = r.encounters[0]!;
  expect([e.robot, e.cook]).toEqual(["optimus-01", "cook"]);
  // The body comes at 0.9 m/s; a surface point met at an angle closes with that speed's share along the approach.
  expect(e.closingMps).toBeGreaterThan(.45);
  expect(e.closingMps).toBeLessThanOrEqual(.9 + 1e-6);
  expect(e.robotMps).toBeCloseTo(e.closingMps, 9);
  expect(e.permissibleMps).toBeCloseTo(permissibleSpeed(e.body, mass), 12);
  expect(e.minGapM).toBeCloseTo(r.gap, 3);
  for (const a of r.asked) {
    expect(Math.hypot(...a.u)).toBeCloseTo(1, 9);
    expect(a.u[0]).toBeLessThan(0);
  }
  expect(r.nearPairTicks).toBeGreaterThan(30);
  expect(r.summary.byRobot["optimus-01"]!.encounters).toBe(1);
  // Over the limit at the graded moment, and not while it was still more than the enter distance away.
  expect(e.exceeded).toBe(true);
  expect(r.over.find((o) => o.t === e.atS)!.over).toBe(true);
  expect(r.over.filter((o) => o.over).every((o) => o.t >= e.startS && o.t <= e.endS)).toBe(true);
}, 60_000);

test("a cook walking up to a standing Optimus closes at the cook's speed, and none of it is the robot's", () => {
  const e = meeting(0, .9).encounters[0]!;
  expect(e.closingMps).toBeGreaterThan(.45);
  expect(Math.abs(e.robotMps)).toBeLessThan(1e-6);
  // Walking at each other adds the two speeds.
  const both = meeting(.45, .45).encounters[0]!;
  expect(both.robotMps / both.closingMps).toBeCloseTo(.5, 6);
}, 60_000);

test("a robot and a cook who stay apart are watched and give no encounter", () => {
  const r = meeting(0, 0);
  expect(r.pairTicks).toBe(89);
  expect([r.nearPairTicks, r.encounters.length]).toEqual([0, 0]);
  // Ungraded on its first tick, which has no velocity yet; graded and under the limit from then on.
  expect(r.over.map((o) => o.over)).toEqual([undefined, ...Array(89).fill(false)]);
}, 60_000);

test("SeverityCollector.observe rejects non-positive or non-finite dt and non-finite t", () => {
  const scene = new SpatialContactWorld({ skin_m: .0015 });
  const collector = new SeverityCollector(scene, () => mass);
  for (const badDt of [0, -1 / 30, NaN, Infinity, -Infinity]) {
    expect(() => collector.observe(0, badDt, [], [])).toThrow(RangeError);
  }
  expect(() => collector.observe(NaN, 1 / 30, [], [])).toThrow(RangeError);
  expect(() => collector.observe(Infinity, 1 / 30, [], [])).toThrow(RangeError);
});

test("SeverityCollector closes open encounters on cook departure and clears stale poses across skipped ticks", () => {
  const id = "optimus-01", cad = new KitchenCadFleet(), scene = new SpatialContactWorld({ skin_m: .0015 });
  const robot = new CommissaryFleetController(BUILTIN_COMMISSARY, "service").snapshot().robots.find((r) => r.id === id)!;
  const poseRobot = (x: number) => {
    Object.assign(robot.pose_blender_m, { x, y: 0, z: 0, yaw: Math.PI, roll: 0, pitch: 0 });
    cad.sync([robot], id, null, false);
    const rig = cad.visuals.get(id)!;
    rig.container.updateWorldMatrix(true, true);
    return {
      def: () => articulatedRobotDef(id, rig.posed.map((p) => p.link)),
      root: poseFromThreeMatrix(rig.modelRoot.matrixWorld),
      links: Object.fromEntries(rig.posed.map((p) => [p.link.name, poseFromThreeMatrix(p.node.matrixWorld)])),
    };
  };
  const placeCook = (x: number) => {
    const cook = cookAt(x), at = { x, y: 0, yaw: 0 };
    const held = staffProposal({ staff_id: "cook", from: at, to: at, volumes_from: cook.volumes, volumes_to: cook.volumes } as unknown as Parameters<typeof staffProposal>[0]);
    scene.setAgentPose("cook", held.root.to, Object.fromEntries(Object.entries(held.links).map(([k, m]) => [k, m.to])));
    return cook;
  };
  scene.registerAgent(poseRobot(1.6).def());
  scene.registerAgent(staffAgentDef("cook", cookAt(0).volumes));

  // Find an x where robot-to-cook surface gap is strictly inside enterM (0.05 m) without overlapping.
  let nearX = 1.6;
  const cook0 = placeCook(0);
  for (let x = 1.2; x >= 0.35; x -= 0.02) {
    const r = poseRobot(x);
    scene.setAgentPose(id, r.root, r.links);
    const gap = Math.min(Infinity, ...scene.gapsBetween({ agent: id }, { agent: "cook" }, 0.3).map((c) => c.gap_m));
    if (gap > 0.005 && gap < 0.045) { nearX = x; break; }
  }
  const collector = new SeverityCollector(scene, () => mass);
  try {
    // 1. Open an encounter while robot is near cook, then remove cook -> encounter must close immediately before report().
    const rNear = poseRobot(nearX);
    scene.setAgentPose(id, rNear.root, rNear.links);
    collector.observe(0, dt, [{ id, archetype: "optimus" }], [cook0]);
    collector.observe(dt, dt, [{ id, archetype: "optimus" }], [cook0]);
    expect(collector.monitor.encounters).toHaveLength(0);
    collector.observe(2 * dt, dt, [{ id, archetype: "optimus" }], []);
    expect(collector.monitor.encounters).toHaveLength(1);

    // 2. Observe robot far away (x = 2.0), omit it for 1 tick, then respawn it stationary at nearX:
    //    stale x = 2.0 pose must be pruned so no bogus ~40 m/s teleportation velocity exceedance occurs.
    const rFar = poseRobot(2.0);
    scene.setAgentPose(id, rFar.root, rFar.links);
    collector.observe(3 * dt, dt, [{ id, archetype: "optimus" }], [cook0]);
    collector.observe(4 * dt, dt, [], [cook0]); // robot absent for 1 tick
    scene.setAgentPose(id, rNear.root, rNear.links);
    const tickBack1 = collector.observe(5 * dt, dt, [{ id, archetype: "optimus" }], [cook0]);
    expect(tickBack1.has(id)).toBe(false); // first tick back has no prior pose -> ungraded
    const tickBack2 = collector.observe(6 * dt, dt, [{ id, archetype: "optimus" }], [cook0]);
    expect(tickBack2.get(id)).toBe(false);
    const report = collector.report();
    const second = report.encounters[1]!;
    expect(second.closingMps).toBeCloseTo(0, 9);
    expect(second.exceeded).toBe(false);
  } finally {
    cad.sync([], "", null, false);
  }
}, 60_000);
