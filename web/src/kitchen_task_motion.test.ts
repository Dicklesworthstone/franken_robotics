import { expect, test } from "bun:test";
import assert from "node:assert/strict";
import { BoxGeometry, Group, Mesh, MeshBasicMaterial, Quaternion, Raycaster, Vector3, type Intersection, type Object3D } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { BUILTIN_COMMISSARY, CommissaryFleetController, manifestFromKitchenFiles, quatFromRpy, type RobotPacket, type WmStepInput } from "./kitchen/lie_fleet";
import { ServiceContacts } from "./kitchen/meal_contacts";
import { MealRinse } from "./kitchen/meal_rinse";
import { mealStations } from "./kitchen/meal_service";
import { planarPose, SpatialContactWorld, vesselAgentDef } from "./kitchen/spatial_contacts";

const dt = 1 / 30;
const idle = { collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0.7, source: "idle", frame_seq: 0, latency_ms: 0 };

test("roster placement keeps all eight bodies apart through removal, reset and retry in the shipped commissary", async () => {
  const asset = "../static/kitchen/assets/commissary_catering_3200";
  const file = (ext: string) => Bun.file(new URL(`${asset}.${ext}`, import.meta.url));
  const [meta, scene, glb] = await Promise.all([file("site_metadata.json").json(), file("scene3d.v1.json").json(),
    file("glb").arrayBuffer().then(bytes => new GLTFLoader().parseAsync(bytes, ""))]);
  const map = manifestFromKitchenFiles(meta, scene);
  const contacts = new ServiceContacts(glb.scene), cad = new KitchenCadFleet();
  const fleet: CommissaryFleetController = new CommissaryFleetController(map, "service",
    ({min_m, max_m}, replacedId) => contacts.world.placementClear(min_m, max_m,
      new Set(fleet.robots.filter(r => r.id !== replacedId).map(r => r.id))));
  const fill = (kind: string) => {
    for (const r of fleet.robots.slice(1)) fleet.removeRobot(r.id);
    for (let i = 1; i < 8; i++) fleet.addRobot(kind);
    const packet = fleet.snapshot();
    expect(packet.robots).toHaveLength(8);
    contacts.patrol(cad, packet, packet);
    // Measure the posed CAD of each accepted body independently against its neighbors and fixtures.
    for (const robot of packet.robots) {
      expect(contacts.world.gapsBetween({agent: robot.id}, {}, contacts.world.skin)).toEqual([]);
    }
    return packet.robots.map(r => [r.id, r.pose_blender_m]);
  };
  try {
    const first = fill("optimus");
    const last = fleet.robots.at(-1)!;
    fleet.removeRobot(last.id);
    expect(fleet.addRobot("optimus")).toBe("optimus-09");
    expect(fleet.robots.at(-1)!.pose.t).toEqual(last.pose.t);
    // The old and new roster share IDs after reset. Refresh the committed CAD at the reset pose.
    fleet.reset();
    const reset = fleet.snapshot();
    contacts.patrol(cad, reset, reset);
    expect(fill("optimus")).toEqual(first);
    fleet.reset();
    contacts.patrol(cad, reset, reset);
    fill("snake-crawler");
  } finally {
    cad.sync([], "", null, false);
  }
});

test("roster placement refuses an Octopod whose tibia intersects the real holding cabinet", async () => {
  const asset = "../static/kitchen/assets/commissary_catering_3200";
  const file = (ext: string) => Bun.file(new URL(`${asset}.${ext}`, import.meta.url));
  const [meta, scene, glb] = await Promise.all([file("site_metadata.json").json(), file("scene3d.v1.json").json(),
    file("glb").arrayBuffer().then(bytes => new GLTFLoader().parseAsync(bytes, ""))]);
  const map = manifestFromKitchenFiles(meta, scene);
  const contacts = new ServiceContacts(glb.scene), cad = new KitchenCadFleet();
  const fleet = new CommissaryFleetController(map, "service");
  const r = fleet.robots[0]!, yaw = Math.PI / 2;
  // This is the Optimus pose the old add command selected outside holding-cab-3.
  r.pose = {t: [13.661, 12.6, 0], q: quatFromRpy(0, 0, yaw)};
  r.yaw_rad = yaw;
  const before = fleet.snapshot();
  try {
    contacts.patrol(cad, before, before);
    const cabinet = {fixture: "fx_holding_cab_3"};
    expect(contacts.world.gapsBetween({agent: r.id}, cabinet, contacts.world.skin)).toEqual([]);
    expect(() => fleet.setRobotArchetype(r.id, "octopod")).toThrow("No room");
    expect(fleet.snapshot()).toEqual(before);
    // Pose the candidate independently to measure the rejected leg against the cabinet mesh.
    const witness = new CommissaryFleetController(map, "service"), octopod = witness.robots[0]!;
    witness.setRobotArchetype(octopod.id, "octopod");
    octopod.pose = structuredClone(r.pose);
    octopod.yaw_rad = yaw;
    const trial = witness.snapshot();
    contacts.patrol(cad, trial, trial);
    const hits = contacts.world.gapsBetween({agent: octopod.id, link: "leg6.tibia"}, cabinet, contacts.world.skin);
    expect(hits.some(hit => hit.b.node === "asset_nsf_holding_cabinet_mesh" && hit.gap_m < -0.03)).toBe(true);
  } finally {
    cad.sync([], "", null, false);
  }
});

test("roster placement preserves IDs on refusal and clears posed crew, cookware, and long peers", () => {
  const world = new SpatialContactWorld();
  const fleet: CommissaryFleetController = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service",
    ({min_m, max_m}, replacedId) => world.placementClear(min_m, max_m,
      new Set(fleet.robots.filter(r => r.id !== replacedId).map(r => r.id))));
  for (const r of fleet.robots.slice(1)) fleet.removeRobot(r.id);
  const before = fleet.snapshot();
  world.addFixture("blocking-steel", [{shape: {kind: "box", c: [8, 10, 1], half: [8, 10, 1]}}]);
  expect(() => fleet.addRobot("optimus")).toThrow("No clear corridor placement");
  expect(() => fleet.setRobotArchetype(fleet.focal_robot, "g1")).toThrow("No room");
  expect(fleet.snapshot()).toEqual(before);
  world.removeFixture("blocking-steel");
  world.registerAgent({id: "cook", kind: "human", links: [{id: "forearm", shapes: [
    {kind: "capsule", a: [-.15, 0, 0], b: [.15, 0, 0], r: .04},
  ]}]});
  world.setAgentPose("cook", planarPose(8, 4.2, 0), {forearm: planarPose(7.362, 4.2, 0, 1.1)});
  world.registerAgent(vesselAgentDef("stockpot", [.2, .2, .14]));
  world.detachVessel("stockpot", planarPose(9.6, 7.2, 0, .8));
  expect(fleet.addRobot("optimus")).toBe("optimus-02");
  expect(fleet.robots.at(-1)!.pose.t).toEqual([7.362, 13, 0]);
  // Move the forearm above head height. The first pad becomes available.
  world.setAgentPose("cook", planarPose(8, 4.2, 0), {forearm: planarPose(7.362, 4.2, 0, 2.25)});
  fleet.addRobot("snake-crawler");
  const snake = fleet.robots.at(-1)!;
  expect(snake.pose.t).toEqual([7.362, 4.2, 0]);
  snake.pose.t[1] += 1.3;
  // The spine still occupies the first pad even though its root is beyond the old 1.1 m threshold.
  fleet.addRobot("snake-crawler");
  expect(fleet.robots.at(-1)!.pose.t).not.toEqual([7.362, 4.2, 0]);
  const neighbor = fleet.robots[1]!;
  neighbor.pose.t = [7.362, 7.1, 0];
  // At a 1.6 m center distance the Optimus fits. Two opposed crawler ends would overlap.
  const parked = fleet.snapshot();
  expect(() => fleet.setRobotArchetype(neighbor.id, "snake-crawler")).toThrow("No room");
  expect(fleet.snapshot()).toEqual(parked);
});

function soloFleet() {
  const fleet = new CommissaryFleetController({ ...BUILTIN_COMMISSARY, static_aabbs: [] });
  for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
  const robot = fleet.robots[0]!;
  fleet.setRobotArchetype(robot.id, "mecanum");
  robot.pose = { t: [5, 5, 0], q: quatFromRpy(0, 0, 0) };
  robot.yaw_rad = 0;
  return { fleet, id: robot.id };
}

test("simultaneous camera inputs actuate only the corresponding robots and report their own frame", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const left = { ...idle, source: "camera-left", frame_seq: 17, collision_risk: 0.91, steering_rad: 0.52, accel_mps2: -1.2 };
  const right = { ...idle, source: "camera-right", frame_seq: 31, collision_risk: 0.28, steering_rad: -0.49 };
  const run = (focal: number, focalDefault: WmStepInput, overrides?: Array<[number, WmStepInput]>) => {
    const fleet = new CommissaryFleetController({ ...BUILTIN_COMMISSARY, room_depth_m: 40, static_aabbs: [] });
    fleet.removeRobot(fleet.robots[3]!.id);
    for (const [index, robot] of fleet.robots.entries()) {
      const y = 4 + index * 13;
      fleet.setRobotArchetype(robot.id, "mecanum");
      robot.pose = { t: [5, y, 0], q: quatFromRpy(0, 0, 0) };
      robot.yaw_rad = 0;
      fleet.setTaskPath(robot.id, [[9, y, 0]], "Follow aisle");
    }
    fleet.selectFocal(fleet.robots[focal]!.id);
    const streams = overrides && new Map(overrides.map(([index, input]) => [fleet.robots[index]!.id, input]));
    let packet = fleet.snapshot();
    for (let tick = 0; tick < 12; tick++) packet = fleet.step(dt, focalDefault, streams);
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    return packet.robots;
  };
  const together = run(0, idle, [[0, left], [1, right]]);
  const focalFallback = run(0, left, [[1, right]]);
  const singleLeft = run(0, left), singleRight = run(1, right), baseline = run(0, idle);
  expect(together.map(r => [r.wm_fusion.source, r.wm_fusion.frame_seq, r.wm_fusion.used_wm]))
    .toEqual([["camera-left", 17, true], ["camera-right", 31, true], ["baseline", 0, false]]);
  expect(together).toEqual(focalFallback);
  expect(together[0]).toEqual(singleLeft[0]);
  expect(together[1]).toEqual(singleRight[1]);
  expect(together[2]).toEqual(baseline[2]);
  const withIdleOverride = run(0, left, [[0, idle], [1, right]]);
  expect(withIdleOverride[0]).toEqual(baseline[0]);
  expect(withIdleOverride[1]).toEqual(singleRight[1]);
  expect(together[0]!.pose_blender_m.yaw).toBeGreaterThan(baseline[0]!.pose_blender_m.yaw + 0.02);
  expect(together[1]!.pose_blender_m.yaw).toBeLessThan(baseline[1]!.pose_blender_m.yaw - 0.02);
});

test("camera steering at the room edge reports the actual lateral change against a neutral camera", () => {
  const step = (steering: number) => {
    const { fleet, id } = soloFleet();
    fleet.setTaskPath(id, [[10, 0.5, 0]], "Carry food along the wall");
    return fleet.step(dt, { ...idle, source: "camera", steering_rad: steering }).robots[0]!;
  };
  const neutral = step(0), inward = step(0.6), outward = step(-0.6);
  for (const driven of [inward, outward]) {
    expect(driven.wm_fusion.station_frame_held).toBe(false);
    expect(driven.wm_fusion.evasion_offset_m).toBeCloseTo(driven.desired_pose_blender_m.y - neutral.desired_pose_blender_m.y, 12);
  }
  expect(inward.wm_fusion.evasion_offset_m).toBeCloseTo(0.33, 12);
  expect(outward.wm_fusion.evasion_offset_m).toBeCloseTo(-0.05, 12);
});

test("the service preset resets its three stationary bodies and starts clear of the actual kitchen fixtures", async () => {
  const asset = "../static/kitchen/assets/commissary_catering_3200";
  const [meta, scene] = await Promise.all(["site_metadata.json", "scene3d.v1.json"].map((ext) =>
    Bun.file(new URL(`${asset}.${ext}`, import.meta.url)).json()));
  const map = manifestFromKitchenFiles(meta, scene);
  const fleet = new CommissaryFleetController(map, "service");
  const initial = fleet.snapshot();
  expect(fleet.preset).toBe("service");
  expect(initial.focal_robot).toBe("optimus-01");
  expect(initial.robots.map((r) => r.id)).toEqual(["optimus-01", "g1-01", "quad-arm-01"]);
  const envelopes = initial.robots.map((r) => {
    const s = ARCHETYPE_CATALOG[r.archetype_id]!;
    const radius = Math.hypot(s.hull_half_len_m, s.hull_half_wid_m);
    const { x, y } = r.pose_blender_m;
    for (const box of map.static_aabbs.filter((b) => b.min_m[2] <= s.height_m + 0.04)) {
      const clearance = Math.hypot(Math.max(0, box.min_m[0] - x, x - box.max_m[0]), Math.max(0, box.min_m[1] - y, y - box.max_m[1]));
      expect(clearance).toBeGreaterThan(radius);
    }
    return { x, y, radius };
  });
  for (const [i, a] of envelopes.entries()) for (const b of envelopes.slice(i + 1)) {
    expect(Math.hypot(a.x - b.x, a.y - b.y)).toBeGreaterThan(a.radius + b.radius);
  }
  const staged = fleet.step(dt, idle);
  for (const robot of staged.robots) assert(fleet.isTaskDocked(robot.id));
  expect(fleet.addRobot("optimus")).toBe("optimus-02");
  fleet.startServiceShift("human");
  expect(fleet.serviceMode).toBe("human");
  expect(fleet.focal_robot).toBe("");
  expect(() => fleet.addRobot("g1")).toThrow("Start a mixed crew");
  expect(fleet.robots).toHaveLength(0);
  let staffClock = 0;
  fleet.setMotionAcceptance((from, to) => {
    expect(from.robots).toHaveLength(0);
    expect(to.robots).toHaveLength(0);
    staffClock += to.sim_time_s - from.sim_time_s;
    return new Map();
  });
  expect(fleet.step(dt, idle).robots).toHaveLength(0);
  expect(staffClock).toBeCloseTo(dt, 10);
  fleet.reset();
  expect(fleet.robots).toHaveLength(0);
  fleet.setMotionAcceptance(null);
  fleet.startServiceShift("hybrid");
  expect(fleet.snapshot().robots.map((r) => r.pose_blender_m)).toEqual(initial.robots.map((r) => r.pose_blender_m));
  expect(fleet.focal_robot).toBe(initial.focal_robot);
  expect(fleet.tick).toBe(0);
  expect(() => fleet.addRobot("g1", "g1-01")).toThrow("duplicate robot");
  fleet.reset();
  expect(fleet.snapshot().robots.map((r) => r.pose_blender_m)).toEqual(initial.robots.map((r) => r.pose_blender_m));
  expect(fleet.addRobot("optimus")).toBe("optimus-02");
  const patrol = new CommissaryFleetController(map);
  expect(patrol.preset).toBe("patrol");
  expect(patrol.focal_robot).toBe("ackermann-tug-01");
});

test("a service route visits its stations and holds the final docking position and heading", () => {
  const { fleet, id } = soloFleet();
  const route: [number, number, number][] = [[6.1, 5, 0], [6.1, 6.2, 0]];
  fleet.setTaskPath(id, route, "Carry covered pan to pass");
  route[0]![0] = 10;
  let closestIntermediate = Infinity;
  for (let i = 0; i < 900 && !fleet.isTaskDocked(id); i++) {
    const pose = fleet.step(dt, idle).robots[0]!.pose_blender_m;
    closestIntermediate = Math.min(closestIntermediate, Math.hypot(pose.x - 6.1, pose.y - 5));
  }
  expect(closestIntermediate).toBeLessThan(0.25);
  assert(fleet.isTaskDocked(id));
  const dock = fleet.snapshot().robots[0]!;
  expect(Math.hypot(dock.pose_blender_m.x - 6.1, dock.pose_blender_m.y - 6.2)).toBeLessThanOrEqual(0.24);
  expect(dock.pose_blender_m.yaw).toBeCloseTo(Math.PI / 2, 1);
  for (let i = 0; i < 120; i++) {
    const held = fleet.step(dt, { ...idle, source: "weighted", collision_risk: 0.9, steering_rad: -0.6 }).robots[0]!;
    expect(held.goal_waypoint).toBe("Carry covered pan to pass");
    expect(held.wm_fusion.used_wm && held.wm_fusion.station_frame_held).toBe(true);
    expect(held.wm_fusion.speed_scale).toBeLessThan(1);
    expect(held.wm_fusion.evasion_offset_m).toBe(0);
    expect(held.desired_pose_blender_m).toEqual(held.raw_subgoal_blender_m!);
    expect(Math.hypot(held.pose_blender_m.x - dock.pose_blender_m.x, held.pose_blender_m.y - dock.pose_blender_m.y)).toBeLessThan(0.01);
  }
  fleet.setGoalPosition(id, [5, 6, 0]);
  expect(fleet.isTaskDocked(id)).toBe(false);
  expect(fleet.snapshot().robots[0]!.goal_waypoint).toBe("custom_pose");
});

test("nearby commissary fixtures cannot push a checked service subgoal behind the robot", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const asset = "../static/kitchen/assets/commissary_catering_3200";
  const [meta, scene] = await Promise.all(["site_metadata.json", "scene3d.v1.json"].map(ext =>
    Bun.file(new URL(`${asset}.${ext}`, import.meta.url)).json()));
  const fleet = new CommissaryFleetController(manifestFromKitchenFiles(meta, scene), "service");
  const robot = fleet.robots[0]!;
  for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
  const x = 1.82764, y = 12.98694, yaw = -1.2887;
  robot.pose = { t: [x, y, 0], q: quatFromRpy(0, 0, yaw) };
  robot.yaw_rad = yaw;
  fleet.setTaskPath(robot.id, [[1.895, 12.7545, 0], [1.895, 12.35, 0]], "Carry washed produce to board", { yaw, toleranceM: 0.035 });
  let packet = fleet.step(dt, idle), r = packet.robots[0]!;
  expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
  const goal = r.raw_subgoal_blender_m, target = r.desired_pose_blender_m;
  assert(goal);
  expect((target.x - x) * (goal.x - x) + (target.y - y) * (goal.y - y)).toBeGreaterThan(0);
  for (let i = 0; i < 60 && robot.active_path_idx === 0; i++) {
    packet = fleet.step(dt, idle);
    r = packet.robots[0]!;
    expect(r.mechanics.contact.bumper_force_n).toBe(0);
  }
  expect(robot.active_path_idx).toBe(1);
});

test("Optimus can turn back beside the west prep tables and recover from a wedged freezer run", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const asset = "../static/kitchen/assets/commissary_catering_3200";
  const [meta, scene] = await Promise.all(["site_metadata.json", "scene3d.v1.json"].map(ext =>
    Bun.file(new URL(`${asset}.${ext}`, import.meta.url)).json()));
  const map = manifestFromKitchenFiles(meta, scene);
  const apron: [number, number, number] = [0.9, 13.3, 0], clear: [number, number, number] = [1.93, 12.97, 0];
  const cases: { start: [number, number, number]; path: [number, number, number][];
    wedged?: boolean; dockYaw?: number; toleranceM?: number }[] = [
    // Measured poses before the turn and after a previous controller jammed against prep table 3.
    { start: [0.69726, 12.96275, 1.55091], path: [[0.9, 14.9, 0], apron, clear] },
    { start: [0.6195832, 14.12743, 0.7052146], path: [apron, clear], wedged: true },
    { start: [0.69726, 12.96275, 1.55091], path: [[0.65, 13.4, 0], [0.65, 14.9, 0]] },
    // The wider vegetable board apron permits a turn before closing the last few centimetres.
    { start: [2.57, 12.90, 3.14], path: [[1.895, 12.7545, 0], [1.895, 13.2395, 0]],
      dockYaw: Math.PI / 2, toleranceM: 0.008 },
  ];
  for (const { start, path, wedged, dockYaw = 0, toleranceM = 0.04 } of cases) {
    const fleet = new CommissaryFleetController(map, "service"), robot = fleet.robots[0]!;
    for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
    const [x, y, yaw] = start;
    robot.pose = { t: [x, y, 0], q: quatFromRpy(0, 0, yaw) };
    robot.yaw_rad = yaw;
    fleet.setTaskPath(robot.id, path, "Food storage and prep route", { yaw: dockYaw, toleranceM });
    let lastContact = -1;
    for (let i = 0; i < 900 && !fleet.isTaskDocked(robot.id); i++) {
      const frame = fleet.step(dt, idle);
      assert.equal(frame.engine_backend, "rust-wasm-delassus-frob-lie");
      if (frame.robots[0]!.mechanics.contact.bumper_force_n > 1) lastContact = i;
    }
    assert(fleet.isTaskDocked(robot.id));
    const end = path[path.length - 1]!;
    expect(Math.hypot(robot.pose.t[0] - end[0], robot.pose.t[1] - end[1])).toBeLessThanOrEqual(toleranceM);
    expect(Math.abs(robot.yaw_rad - dockYaw)).toBeLessThan(0.035);
    if (wedged) { expect(lastContact).toBeGreaterThanOrEqual(0); expect(lastContact).toBeLessThan(30); }
    else expect(lastContact).toBe(-1);
  }
});

test("all three service robots reach and hold a 40 mm dock in the physical commissary", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const asset = "../static/kitchen/assets/commissary_catering_3200";
  const [meta, scene] = await Promise.all(["site_metadata.json", "scene3d.v1.json"].map((ext) =>
    Bun.file(new URL(`${asset}.${ext}`, import.meta.url)).json()));
  const map = manifestFromKitchenFiles(meta, scene);
  // Measured operating stances at the cooler latch, pasta range and pantry shelf.
  // The longer arm-dog chassis stands back from the shelf while its wrist reaches in.
  const docks = [
    { id: "optimus-01", fixture: "walkin-cooler-14x16", x: 5.477, y: 2.7735, yaw: -Math.PI },
    { id: "g1-01", fixture: "range-6b-2", x: 13.926, y: 9.193, yaw: 0 },
    { id: "quad-arm-01", fixture: "shelving-pack-1", x: 10.8095, y: 1.57, yaw: Math.PI / 2 },
  ];
  for (const { id, fixture, x, y, yaw } of docks) {
    assert(map.static_aabbs.some(box => box.id === fixture), fixture);
    const fleet = new CommissaryFleetController(map, "service");
    for (const peer of fleet.robots.filter(r => r.id !== id)) fleet.removeRobot(peer.id);
    fleet.setTaskPath(id, [[x, y, 0]], fixture, { yaw, toleranceM: 0.04 });
    let packet = fleet.snapshot();
    for (let i = 0; i < 450 && !fleet.isTaskDocked(id); i++) packet = fleet.step(dt, idle);
    assert.equal(packet.engine_backend, "rust-wasm-delassus-frob-lie");
    assert(fleet.isTaskDocked(id), id);
    for (let i = 0; i < 30; i++) packet = fleet.step(dt, idle);
    const robot = packet.robots[0]!, pose = robot.pose_blender_m;
    expect(Math.hypot(pose.x - x, pose.y - y)).toBeLessThanOrEqual(0.04);
    expect(Math.abs(Math.atan2(Math.sin(pose.yaw - yaw), Math.cos(pose.yaw - yaw)))).toBeLessThan(0.035);
    expect(robot.velocity.speed_mps).toBeLessThan(0.025);
    expect(robot.mechanics.contact.bumper_force_n).toBeLessThan(1);
  }
});

test("a docked Optimus sustains contact with the rinse lever while its gait and native chassis are stationary", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const asset = "../static/kitchen/assets/commissary_catering_3200";
  const [meta, scene] = await Promise.all(["site_metadata.json", "scene3d.v1.json"].map(ext =>
    Bun.file(new URL(`${asset}.${ext}`, import.meta.url)).json()));
  const station = mealStations(scene.fixtures).sink, rinse = new MealRinse();
  rinse.equipment.position.set(station.work[0], station.work[2], -station.work[1]);
  rinse.equipment.rotation.y = station.yaw;
  const lever = rinse.lever.getWorldPosition(new Vector3());
  const c = Math.cos(station.yaw), s = Math.sin(station.yaw);
  // Align the right shoulder with the paddle and leave room for the front foot.
  const x = lever.x - 0.587 * c + 0.20 * s, y = -lever.z - 0.587 * s - 0.20 * c;
  const fleet = new CommissaryFleetController(manifestFromKitchenFiles(meta, scene), "service");
  const robot = fleet.robots[0]!;
  for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
  robot.pose = { t: [x - c, y - s, 0], q: quatFromRpy(0, 0, station.yaw) };
  robot.yaw_rad = station.yaw;
  fleet.setTaskPath(robot.id, [[x, y, 0]], "Rinse produce", { yaw: station.yaw, toleranceM: 0.008 });
  const cad = new KitchenCadFleet(), tip = new Vector3(), orientation = new Quaternion();
  try {
    let packet = fleet.snapshot();
    for (let i = 0; i < 180; i++) packet = fleet.step(dt, idle);
    assert.equal(packet.engine_backend, "rust-wasm-delassus-frob-lie");
    assert(fleet.isTaskDocked(robot.id));
    const parked = packet.robots[0]!;
    let held = 0;
    for (let i = 0; i < 120; i++) {
      packet = fleet.step(dt, idle);
      const r = packet.robots[0]!;
      cad.sync([r], r.id, null, false);
      const reached = cad.setWorkTarget(r.id, lever, 0.024, dt);
      if (i < 60) continue;
      if (reached) held++;
      assert(cad.readToolFrame(r.id, tip, orientation));
      expect(tip.distanceTo(lever)).toBeLessThan(0.006);
      expect(r.joints.gait_phase).toBe(parked.joints.gait_phase);
      expect(r.velocity.speed_mps).toBeLessThan(1e-6);
      expect(r.mechanics.contact.bumper_force_n).toBe(0);
    }
    expect(held).toBe(60);
  } finally {
    cad.sync([], robot.id, null, false);
  }
});

test("the native service fleet can reach across the actual walk-in aperture and both jambs remain solid", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const asset = "../static/kitchen/assets/commissary_catering_3200";
  const [meta, scene] = await Promise.all(["site_metadata.json", "scene3d.v1.json"].map(ext =>
    Bun.file(new URL(`${asset}.${ext}`, import.meta.url)).json()));
  const model = (await new GLTFLoader().parseAsync(await Bun.file(new URL(`${asset}.glb`, import.meta.url)).arrayBuffer(), "")).scene;
  model.updateMatrixWorld(true);
  const map = manifestFromKitchenFiles(meta, scene);
  const fleet = new CommissaryFleetController(map, "service");
  fleet.setMotionAcceptance(() => new Map(), { coldRoomDoors: true });
  fleet.toggleHazard("walkin_door", true);
  expect(fleet.activeObstacles().some(b => b.id === "hazard-walkin-door")).toBe(false);
  for (const id of ["walkin-cooler-14x16", "walkin-freezer-10x14"]) {
    const fixture = scene.fixtures.find((f: { fixture_id: string }) => f.fixture_id === id);
    const room = model.getObjectByName(fixture.gltf_node);
    assert(room);
    const shell = fleet.map.static_aabbs.filter(b => b.id.startsWith(id + "/"));
    const jamb = shell.find(b => b.id.endsWith("/left-jamb"))!;
    const opposite = shell.find(b => b.id.endsWith("/right-jamb"))!;
    expect(opposite.min_m[1] - jamb.max_m[1]).toBeCloseTo(1.067, 5);
    const middle = (jamb.max_m[1] + opposite.min_m[1]) / 2;
    // Raycast the housing only. The service registers the moving leaf and PVC strips separately.
    for (const [y, z] of [[jamb.max_m[1] - 0.025, 1.08], [middle, 1.08],
      [opposite.min_m[1] + 0.025, 1.08], [middle, 2.10]] as const) {
      const rays = new Raycaster(new Vector3(6.5, z, -y), new Vector3(-1, 0, 0));
      const hit: Intersection<Object3D> | undefined = rays.intersectObject(room, true).find(({ object }) => {
        for (let node: Object3D | null = object; node && node !== room; node = node.parent) {
          if (node.name.includes("_cam_door") || node.name.includes("_pvc_strip")) return false;
        }
        return true;
      });
      assert(hit);
      const panelFace = Math.max(...shell.filter(b => b.min_m[1] <= y && y <= b.max_m[1]
        && b.min_m[2] <= z && z <= b.max_m[2]).map(b => b.max_m[0]));
      expect(panelFace).toBeCloseTo(hit.point.x, 4);
    }
  }
  const target: [number, number, number] = [5.196, 2.7735, 0];
  const dock = (doors: boolean) => {
    fleet.startServiceShift("hybrid");
    for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
    fleet.setMotionAcceptance(doors ? () => new Map() : null, { coldRoomDoors: doors });
    fleet.setTaskPath("optimus-01", [target], "Reach cooler receiving shelf", {yaw: -Math.PI, toleranceM: 0.035});
    let packet = fleet.snapshot();
    for (let i = 0; i < 300 && !fleet.isTaskDocked("optimus-01"); i++) packet = fleet.step(dt, idle);
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    const p = packet.robots[0]!.pose_blender_m;
    return Math.hypot(p.x - target[0], p.y - target[1]);
  };
  expect(dock(false)).toBeGreaterThan(0.10);
  expect(dock(true)).toBeLessThanOrEqual(0.035);
  const patrol = new CommissaryFleetController(map);
  patrol.setMotionAcceptance(() => new Map(), {coldRoomDoors: true});
  patrol.toggleHazard("walkin_door", true);
  expect(patrol.activeObstacles().some(b => b.id === "hazard-walkin-door")).toBe(true);
  expect(patrol.map.static_aabbs.some(b => b.id === "walkin-cooler-14x16")).toBe(true);
});

test("a swept contact accepts only the travelled fraction and passes the stopped state into the next tick", () => {
  const { fleet, id } = soloFleet();
  fleet.setTaskPath(id, [[9, 5, 0]], "Carry broth");
  for (let i = 0; i < 10; i++) fleet.step(dt, idle);
  const samples: Array<{ start: RobotPacket; proposed: RobotPacket }> = [];
  fleet.setMotionAcceptance((start, proposed) => {
    assert.equal(proposed.tick, start.tick + 1);
    samples.push({ start: start.robots[0]!, proposed: proposed.robots[0]! });
    return new Map([[id, samples.length === 1 ? 0.35 : 0]]);
  });
  const impact = fleet.step(dt, idle).robots[0]!;
  const { start, proposed } = samples[0]!;
  expect(proposed.pose_blender_m.x - start.pose_blender_m.x).toBeGreaterThan(0.001);
  expect(impact.pose_blender_m.x).toBeCloseTo(start.pose_blender_m.x + 0.35 * (proposed.pose_blender_m.x - start.pose_blender_m.x), 10);
  expect(impact.joints.mech_clock_s).toBeCloseTo(start.joints.mech_clock_s + 0.35 * (proposed.joints.mech_clock_s - start.joints.mech_clock_s), 10);
  expect(impact.velocity.speed_mps).toBe(0);
  expect(impact.lie_control.power_w).toBe(0);
  expect(impact.wm_fusion.shield_active).toBe(true);
  const still = fleet.step(dt, idle).robots[0]!;
  expect(samples[1]!.start.pose_blender_m).toEqual(impact.pose_blender_m);
  expect(samples[1]!.start.velocity).toEqual(impact.velocity);
  expect(still.pose_blender_m).toEqual(impact.pose_blender_m);
  expect(still.joints).toEqual(impact.joints);
  fleet.setMotionAcceptance(null);
  expect(fleet.step(dt, idle).robots[0]!.pose_blender_m.x).toBeGreaterThan(impact.pose_blender_m.x);
  const lastAccepted = fleet.snapshot();
  fleet.setMotionAcceptance(() => { throw Error("contact lookup interrupted"); });
  expect(() => fleet.step(dt, idle)).toThrow("contact lookup interrupted");
  const restored = fleet.snapshot();
  expect(restored.tick).toBe(lastAccepted.tick);
  expect(restored.sim_time_s).toBe(lastAccepted.sim_time_s);
  expect(restored.robots[0]!.pose_blender_m).toEqual(lastAccepted.robots[0]!.pose_blender_m);
  expect(restored.robots[0]!.velocity).toEqual(lastAccepted.robots[0]!.velocity);
  expect(restored.robots[0]!.joints).toEqual(lastAccepted.robots[0]!.joints);
});

test("the arm dog's six commanded joints place its reported grip at the two rendered jaw pads", () => {
  const fleet = new CommissaryFleetController({ ...BUILTIN_COMMISSARY, static_aabbs: [] }, "service");
  for (const r of fleet.robots.filter((r) => r.id !== "quad-arm-01")) fleet.removeRobot(r.id);
  fleet.setTaskPath("quad-arm-01", [[8.2, 2.2, 0]], "Lift tote");
  const cad = new KitchenCadFleet();
  const tip = new Vector3(), orientation = new Quaternion();
  let movingSamples = 0;
  const command = { angles: [0.15, 0.75, -1.3, 0.1, 0.55, 0.15], opening: 0.38 };
  const expectedAngles = [...command.angles];
  try {
    for (let i = 0; i < 35; i++) {
      if (i === 10) {
        // The scene supplies the accepted grasp inside the chassis sweep callback.
        fleet.setMotionAcceptance(() => {
          fleet.setWorkArmCommand("quad-arm-01", command);
          command.angles[0] = 99;
          return new Map();
        });
      }
      if (i === 11) fleet.setMotionAcceptance(null);
      if (i === 25) {
        fleet.setMotionAcceptance(() => {
          fleet.setWorkArmCommand("quad-arm-01", undefined);
          throw Error("grip sweep interrupted");
        });
        expect(() => fleet.step(dt, idle)).toThrow("grip sweep interrupted");
        fleet.setMotionAcceptance(null);
      }
      if (i === 30) fleet.setWorkArmCommand("quad-arm-01", undefined);
      const packet = fleet.step(dt, idle);
      if (i % 5 !== 0) continue;
      const r = packet.robots[0]!;
      expect(r.joints.arm_joints_rad.length).toBe(6);
      expect(r.joints.gripper_open).toBeGreaterThanOrEqual(0);
      expect(r.joints.gripper_open).toBeLessThanOrEqual(1);
      if (i >= 10 && i < 30) {
        expect(r.joints.arm_joints_rad).toEqual(expectedAngles);
        expect(r.joints.gripper_open).toBe(command.opening);
      } else if (i >= 30) {
        expect(r.joints.arm_joints_rad).not.toEqual(expectedAngles);
      }
      cad.sync(packet.robots, packet.focal_robot, null, false);
      cad.group.updateMatrixWorld(true);
      assert(cad.readToolFrame(r.id, tip, orientation));
      const [x, y, z] = r.joints.ee_pos_blender_m;
      expect(tip.distanceTo(new Vector3(x, z, -y))).toBeLessThan(0.002);
      if (r.velocity.speed_mps > 0.05) movingSamples++;
    }
    expect(movingSamples).toBeGreaterThan(1);
  } finally {
    cad.sync([], "", null, false);
  }
});

test("stopping a loaded trotting chassis preserves both accepted jaw faces through a rejected stride", async () => {
  assert((await initKitchenWasm())?.WasmKitchenPhysics);
  const fleet = new CommissaryFleetController({ ...BUILTIN_COMMISSARY, static_aabbs: [] }, "service");
  const id = "quad-arm-01";
  for (const r of fleet.robots.filter(r => r.id !== id)) fleet.removeRobot(r.id);
  const cad = new KitchenCadFleet();
  const command = { angles: [0.15, 0.75, -1.3, 0.1, 0.55, 0.15], opening: 0.145 };
  fleet.setWorkArmCommand(id, command);
  fleet.setTaskPath(id, [[8.2, 2.2, 0]], "Carry frozen hotel pan");
  const pads = (packet: ReturnType<typeof fleet.snapshot>) => {
    cad.sync(packet.robots, packet.focal_robot, null, false);
    cad.group.updateMatrixWorld(true);
    const links = cad.visuals.get(id)!.posed;
    return ["arm.pad.fixed", "arm.pad.moving"].map(name =>
      links.find(l => l.link.name === name)!.node.getWorldPosition(new Vector3()));
  };
  let packet = fleet.snapshot();
  for (let i = 0; i < 20; i++) packet = fleet.step(dt, idle);
  expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
  expect(packet.robots[0]!.velocity.speed_mps).toBeGreaterThan(0.14);
  const accepted = pads(packet), grip = packet.robots[0]!.joints.ee_pos_blender_m;
  fleet.setMotionAcceptance(() => new Map([[id, 0]]));
  for (let i = 0; i < 3; i++) {
    const clipped = fleet.step(dt, idle), actual = pads(clipped);
    expect(clipped.robots[0]!.velocity.speed_mps).toBe(0);
    expect(actual[0]!.distanceTo(accepted[0]!)).toBeLessThan(1e-8);
    expect(actual[1]!.distanceTo(accepted[1]!)).toBeLessThan(1e-8);
    expect(new Vector3(...clipped.robots[0]!.joints.ee_pos_blender_m).distanceTo(new Vector3(...grip))).toBeLessThan(1e-8);
  }
  fleet.setMotionAcceptance(null);
  let resumed = fleet.snapshot();
  for (let i = 0; i < 12; i++) resumed = fleet.step(dt, idle);
  expect(resumed.robots[0]!.velocity.speed_mps).toBeGreaterThan(0.05);
  expect(pads(resumed)[0]!.distanceTo(accepted[0]!)).toBeGreaterThan(0.04);
  cad.sync([], "", null, false);
});

test("MealRinse.reset hides active spray and exposure stops jets on obstructions even when the tray is hidden", () => {
  const rinse = new MealRinse();
  const root = new Group();
  const sink = new Mesh(new BoxGeometry(1, 0.02, 1), new MeshBasicMaterial());
  sink.position.set(0, -0.2, -0.3);
  const tray = new Group();
  const outlet = new Group();
  outlet.name = "produce drain";
  outlet.position.set(0, 0.05, -0.3);
  tray.add(outlet);
  const obstruction = new Mesh(new BoxGeometry(0.6, 0.02, 0.6), new MeshBasicMaterial());
  obstruction.position.set(0, 0.15, -0.3);
  root.add(rinse.equipment, sink, tray, obstruction);
  root.updateMatrixWorld(true);

  rinse.fitSink(sink);
  // Open spray with tray visible, then reset: spray must be hidden immediately.
  rinse.update(true, tray, 1, []);
  expect(rinse.spray.visible).toBe(true);
  rinse.reset();
  expect(rinse.spray.visible).toBe(false);

  // Measure jet lengths against sink floor with no obstruction and tray hidden.
  tray.visible = false;
  expect(rinse.exposure(tray, [])).toBe(0);
  const unobstructedLengths = rinse.spray.children.slice(0, 7).map((jet) => jet.scale.y);
  expect(Math.min(...unobstructedLengths)).toBeGreaterThan(0.4);

  // With the same hidden tray, a solid obstruction under the head must terminate every jet above the sink floor.
  expect(rinse.exposure(tray, [obstruction])).toBe(0);
  const obstructedLengths = rinse.spray.children.slice(0, 7).map((jet) => jet.scale.y);
  for (let i = 0; i < obstructedLengths.length; i++) {
    expect(obstructedLengths[i]!).toBeLessThan(unobstructedLengths[i]! - 0.25);
  }
});
