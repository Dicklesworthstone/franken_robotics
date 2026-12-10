import { expect, test } from "bun:test";
import assert from "node:assert/strict";
import { Group, Mesh, Quaternion, Vector3 } from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { appendOptimusFootprint } from "./kitchen/contact_footprints";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { BUILTIN_COMMISSARY, CommissaryFleetController, projectFleetMotion, projectRobotMotion, quatFromRpy,
  type FleetPacket, type RobotPacket } from "./kitchen/lie_fleet";
import { ServiceContacts } from "./kitchen/meal_contacts";
import type { FixtureRow } from "./kitchen/meal_service";
import { poseFromThreeMatrix, solidGap } from "./kitchen/spatial_contacts";

test("Optimus peer contacts follow the projected articulated CAD through turns, gait and bracing", () => {
  const robot = new CommissaryFleetController(undefined, "service").snapshot().robots[0]!;
  assert.equal(robot.archetype_id, "optimus");
  const cad = new KitchenCadFleet();
  const vertex = new Vector3();
  const directions = Array.from({ length: 12 }, (_, i) => {
    const angle = 2 * Math.PI * (i + 0.31) / 12;
    return [Math.cos(angle), Math.sin(angle)] as const;
  });
  const cases = [[0, 0, 0, 0], [0.27, 0.54, -0.4, 0], [0.73, 0.68, 0.8, 420], [3.08, 0.45, -0.15, 946]];
  for (const [time, speed, yawRate, force] of cases as [number, number, number, number][]) {
    const phase = time * 2 * Math.PI;
    Object.assign(robot.pose_blender_m, { x: 0, y: 0, z: 0, roll: 0.02, pitch: -0.01, yaw: 0 });
    Object.assign(robot.joints, { mech_clock_s: time, gait_phase: phase, mast_yaw_rad: 0.3, mast_pitch_rad: -0.1 });
    robot.velocity.linear_mps = [speed, 0, 0];
    robot.velocity.angular_rps = [0, 0, yawRate];
    robot.velocity.speed_mps = speed;
    robot.mechanics.contact.bumper_force_n = force;
    const outline: number[] = [];
    appendOptimusFootprint(outline, 1, { time, phase, speed, yawRate, bumperForce: force,
      roll: 0.02, pitch: -0.01, gazeYaw: 0.3, gazePitch: -0.1 });
    cad.sync([robot], robot.id, null, false);
    cad.group.updateMatrixWorld(true);
    const seen = directions.map(() => -Infinity);
    let vertexCount = 0;
    for (const { node } of cad.visuals.get(robot.id)!.posed) for (const mesh of node.children) {
      if (!(mesh instanceof Mesh) || "isInstancedMesh" in mesh) continue;
      const positions = mesh.geometry.getAttribute("position");
      vertexCount += positions.count;
      for (let i = 0; i < positions.count; i++) {
        vertex.fromBufferAttribute(positions, i).applyMatrix4(mesh.matrixWorld);
        for (const [j, [x, y]] of directions.entries()) seen[j] = Math.max(seen[j]!, vertex.x * x - vertex.z * y);
      }
    }
    expect(vertexCount).toBeGreaterThan(100_000);
    for (const [j, [x, y]] of directions.entries()) {
      let support = -Infinity;
      for (let i = 2; i < outline.length; i += 2) support = Math.max(support, outline[i]! * x + outline[i + 1]! * y);
      expect(support - seen[j]!).toBeGreaterThanOrEqual(-0.002);
      expect(support - seen[j]!).toBeLessThan(0.05);
    }
  }
  cad.sync([], "", null, false);
});

test("a rejected chassis advance keeps the accepted Optimus toe pose after the outgoing twist stops", async () => {
  await initKitchenWasm();
  const fleet = new CommissaryFleetController(undefined, "service");
  const robot = fleet.robots[0]!;
  for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
  robot.pose = { t: [6.7, 1.6, 0], q: quatFromRpy(0, 0, 0) };
  robot.yaw_rad = 0;
  fleet.setTaskPath(robot.id, [[10.2, 1.6, 0]], "Carry stock along the aisle");
  const idle = { source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0 };
  let walking = fleet.snapshot().robots[0]!;
  // Exercise a fully engaged stride at the same foot phase, after the startup ramp.
  const at = ARCHETYPE_CATALOG.optimus!.gait_period_s! + 0.3;
  for (let i = 0; i < 180 && walking.joints.mech_clock_s < at; i++) {
    walking = fleet.step(1 / 30, idle).robots[0]!;
  }
  expect(walking.joints.mech_clock_s).toBeGreaterThanOrEqual(at);
  expect(walking.joints.gait_blend ?? Math.min(1, walking.velocity.speed_mps / 0.14)).toBe(1);
  expect(walking.velocity.speed_mps).toBeGreaterThan(0.2);
  const cad = new KitchenCadFleet();
  const toeTip = (r: RobotPacket) => {
    cad.sync([r], r.id, null, false);
    cad.group.updateMatrixWorld(true);
    const toe = cad.visuals.get(r.id)!.posed.find(({ link }) => link.name === "left.toe");
    assert(toe);
    return new Vector3(0.08, 0, 0).applyMatrix4(toe.node.matrixWorld);
  };
  const before = toeTip(walking);
  const neutral = structuredClone(walking);
  neutral.velocity.linear_mps = [0, 0, 0];
  neutral.joints.gait_blend = 0;
  expect(toeTip(neutral).distanceTo(before)).toBeGreaterThan(0.03);
  fleet.setMotionAcceptance(() => new Map([[robot.id, 0]]));
  for (let i = 0; i < 3; i++) {
    const stopped = fleet.step(1 / 30, idle).robots[0]!;
    expect(stopped.velocity.speed_mps).toBe(0);
    expect(toeTip(stopped).distanceTo(before)).toBeLessThan(1e-7);
  }
  fleet.setMotionAcceptance(null);
  fleet.setTaskPath(robot.id, [[...robot.pose.t]], "Hold in place");
  const released = fleet.step(1 / 30, idle).robots[0]!;
  expect(released.joints.gait_blend).toBeGreaterThan(0.8);
  expect(released.joints.gait_blend).toBeLessThan(1);
  let settled = released;
  for (let i = 0; i < 30; i++) settled = fleet.step(1 / 30, idle).robots[0]!;
  expect(settled.joints.gait_blend).toBeUndefined();
  expect(settled.velocity.speed_mps).toBeLessThan(0.02);
  cad.sync([], "", null, false);
});

for (const approach of [
  {name: "a turning Optimus wrist and then its thigh", x: 5.45, y: 13.264, links: ["left.wrist.yaw", "left.hip.pitch"],
    links30: ["left.wrist.yaw", "left.hip.roll", "left.hip.pitch", "left.knee", "left.hip.roll"]},
  {name: "the advancing knee before the wrist on the longer turn", x: 5.45, links: ["left.knee"]},
  {name: "the outer knee on the aisle-side turn", x: 5.10, links: ["left.knee"]},
  {name: "the working thumb reaching for the surveyed socket", x: null, links: ["left.hand.thumb.mcp"]},
]) test("the steel prep table stops " + approach.name + " at both service rates", async () => {
  const reaching = approach.x === null;
  await initKitchenWasm();
  const assets = new URL("../static/kitchen/", import.meta.url);
  const load = async (name: string) =>
    (await new GLTFLoader().parseAsync(await Bun.file(new URL(name, assets)).arrayBuffer(), "")).scene;
  const room = await load("assets/commissary_catering_3200.glb");
  const manifest = await Bun.file(new URL("assets/commissary_catering_3200.scene3d.v1.json", assets)).json();
  const { installEquipmentContacts } = await import(new URL("equipment.mjs", assets).href);
  installEquipmentContacts(room, manifest, await load("fixtures/equipment_contacts.glb"));
  const table = new Group();
  table.attach(room.getObjectByName("fx_preptable_prep_4")!);
  const fixture = (manifest.fixtures as FixtureRow[]).find(f => f.fixture_id === "preptable-prep-4")!;
  const socket = fixture.sockets.find(s => s.socket_id === "grip_L")!;
  const [sx, sy, sz] = socket.local_pos_m as [number, number, number];
  const grip = new Vector3(sx, sz, -sy).applyAxisAngle(new Vector3(0, 1, 0), fixture.pose.yaw_rad)
    .add(new Vector3(fixture.pose.x_m, fixture.pose.z_m, -fixture.pose.y_m));

  for (const hz of [30, 32]) {
    const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
    const robot = fleet.robots[0]!, id = robot.id;
    for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
    const aisleX = approach.x ?? grip.x;
    robot.pose = {t: [aisleX, approach.y ?? 13.22, 0], q: quatFromRpy(0, 0, 0)};
    robot.yaw_rad = 0;
    fleet.setTaskPath(id, [[aisleX, 15.55, 0]], "Turn at prep table four");
    const cad = new KitchenCadFleet(), contacts = new ServiceContacts(table);
    const pose = (frame: FleetPacket) => cad.sync(frame.robots, id, null, false);
    pose(fleet.snapshot());
    const rig = cad.visuals.get(id)!, waist = rig.posed.find(p => p.link.name === "waist.yaw")!;
    const wrist = rig.posed.find(p => p.link.name === "left.wrist.yaw")!.node;
    // Measure the steering rotation on the original joint, independently of the published motor command.
    const compensation = (r: RobotPacket) => {
      const turn = waist.link.turn!, zero = turn(0), blend = r.joints.gait_blend ?? Math.min(1, r.velocity.speed_mps / 0.14);
      return 2 * Math.atan2(waist.node.quaternion.y, waist.node.quaternion.w) -
        (zero + (turn(r.joints.mech_clock_s) - zero) * blend);
    };
    let before = 0, proposed = 0, partial = false, held = false, closestSteel = Infinity;
    const strikingLinks: string[] = [];
    const oldEye = new Vector3(), oldAxes = new Quaternion(), oldWrist = new Vector3();
    let predicted: RobotPacket;
    fleet.setMotionAcceptance((a, b) => {
      let prior: ReturnType<KitchenCadFleet["saveWorkGrip"]>;
      const fractions = contacts.resolve(cad, a, b, [], (frame, advance) => {
        pose(frame);
        if (advance) {
          if (reaching) cad.setWorkTarget(id, grip, 0.024, 1 / hz);
          proposed = compensation(frame.robots[0]!);
        } else {
          if (reaching) prior = cad.saveWorkGrip(id);
          before = compensation(frame.robots[0]!);
          cad.readEyeCamera(id, oldEye, oldAxes);
          wrist.getWorldPosition(oldWrist);
        }
      }, [], new Map(), 1 / hz, []);
      if (reaching) expect(cad.restoreWorkGrip(id, prior, fractions.get(id) ?? 0)).toBe(true);
      predicted = projectFleetMotion(a, b, fractions).robots[0]!;
      return fractions;
    });

    for (let tick = 0; tick < 2 * hz && !held; tick++) {
      const packet = fleet.step(1 / hz, {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0});
      pose(packet);
      const result = contacts.last!.agents.get(id)!;
      if (result.fraction === 1) continue;
      expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
      const hit = result.contacts.find(c => c.b.fixture === "fx_preptable_prep_4");
      if (!hit) continue;
      if (hit.a.link !== strikingLinks.at(-1)) strikingLinks.push(hit.a.link!);
      if (reaching) expect(cad.saveWorkGrip(id)?.activeMask).toBe(2);
      assert(hit.gap_m > 0);
      rig.container.updateWorldMatrix(true, true);
      const solids = contacts.world.agentSolids(id);
      const steel = contacts.world.fixtureSolids("fx_preptable_prep_4").find(s => s.shape === hit.b.shape && s.node === hit.b.node)!;
      const hitPart = solids.find(s => s.link === hit.a.link && s.shape === hit.a.shape)!;
      const node = rig.posed.find(p => p.link.name === hit.a.link)!.node;
      const gap = solidGap(hitPart.solid, poseFromThreeMatrix(node.matrixWorld), steel.solid, null).gap;
      expect(gap).toBeGreaterThan(0);
      closestSteel = Math.min(closestSteel, gap);
      const links = new Set(solids.map(s => s.link));
      expect(links.size).toBeGreaterThan(50);
      for (const {link, node} of rig.posed) {
        if (!links.has(link.name)) continue;
        const fitted = poseFromThreeMatrix(node.matrixWorld), admitted = result.links[link.name]!;
        expect(new Vector3(...fitted.p).distanceTo(new Vector3(...admitted.p))).toBeLessThan(1e-9);
        expect(new Quaternion(...fitted.q).angleTo(new Quaternion(...admitted.q))).toBeLessThan(1e-7);
      }
      const stopped = packet.robots[0]!;
      expect(stopped.pose_blender_m).toEqual(predicted!.pose_blender_m);
      expect(stopped.joints).toEqual(predicted!.joints);
      expect(stopped.velocity.angular_rps[2]).toBe(0);
      expect(compensation(stopped)).toBeCloseTo(before + (proposed - before) * result.fraction, 10);
      if (result.fraction > 0) {
        expect(Math.abs(before)).toBeGreaterThan(0.005);
        partial = true;
      } else {
        const eye = new Vector3(), axes = new Quaternion();
        expect(cad.readEyeCamera(id, eye, axes)).toBe(true);
        expect(eye.distanceTo(oldEye)).toBeLessThan(1e-9);
        expect(axes.angleTo(oldAxes)).toBeLessThan(1e-7);
        expect(wrist.getWorldPosition(new Vector3()).distanceTo(oldWrist)).toBeLessThan(1e-9);
        held = true;
      }
    }
    expect(partial && held).toBe(true);
    expect(strikingLinks).toEqual(hz === 30 && approach.links30 ? approach.links30 : approach.links);
    expect(closestSteel).toBeLessThan(0.002);
    cad.sync([], "", null, false);
  }
});

test("catalog wheel and leg poses can be redrawn from a retained packet after a rejected sweep", async () => {
  await initKitchenWasm();
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
  const robot = fleet.robots[0]!, id = robot.id;
  for (const peer of fleet.robots.slice(1)) fleet.removeRobot(peer.id);
  const cad = new KitchenCadFleet(), replay = new KitchenCadFleet();
  const step = () => fleet.step(1/30, {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0});
  for (const kind of ["mecanum", "swerve-4", "quad-mammal"]) {
    fleet.setMotionAcceptance(null);
    fleet.setRobotArchetype(id, kind);
    const [x, y] = robot.pose.t;
    fleet.setTaskPath(id, [[x + 1, y + 3, 0]], "Turn into the aisle");
    let prior = fleet.snapshot();
    cad.sync(prior.robots, id, null, false);
    for (let i = 0; i < 20; i++) {
      prior = step();
      cad.sync(prior.robots, id, null, false);
    }
    expect(prior.robots[0]!.velocity.speed_mps).toBeGreaterThan(0.14);
    const rig = cad.visuals.get(id)!;
    const previous = rig.posed.map(p => p.node.quaternion.clone());
    expect(previous.some((q, i) => q.angleTo(rig.posed[i]!.set) > 0.05)).toBe(true);
    // A new renderer and the collision pass must both reconstruct the physical packet without frame history.
    replay.sync(prior.robots, id, null, false);
    for (const [i, p] of replay.visuals.get(id)!.posed.entries()) expect(p.node.quaternion.angleTo(previous[i]!)).toBeLessThan(1e-7);
    fleet.setMotionAcceptance((from, to) => {
      cad.sync(from.robots, id, null, false);
      cad.sync(to.robots, id, null, false);
      return new Map([[id, 0]]);
    });
    const stopped = step();
    expect(stopped.robots[0]!.velocity.speed_mps).toBe(0);
    cad.sync(stopped.robots, id, null, false);
    for (const [i, p] of rig.posed.entries()) expect(p.node.quaternion.angleTo(previous[i]!)).toBeLessThan(1e-7);
  }
  cad.sync([], "", null, false);
  replay.sync([], "", null, false);
});

test("a partial dog work-arm trial projects the held jaw and the unloaded return from their actual motors", async () => {
  await initKitchenWasm();
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
  const robot = fleet.robots.find(r => r.archetype_id === "quad-arm")!, id = robot.id;
  const cad = new KitchenCadFleet(), read = (packet: FleetPacket) => packet.robots.find(r => r.id === id)!;
  const [x, y] = robot.pose.t;
  fleet.setTaskPath(id, [[x + 1, y + 0.5, 0]], "Carry the handle along the aisle");
  const dt = 1 / 30;
  for (const action of ["take", "hold", "release"] as const) {
    let predicted: RobotPacket;
    fleet.setMotionAcceptance((a, b) => {
      const start = read(a), end = read(b), f = 0.45;
      const input = JSON.stringify([start, end]);
      if (action === "take") {
        cad.sync([start], id, null, false);
        const before = cad.saveWorkGrip(id)!;
        cad.sync([end], id, null, false);
        const grip = cad.visuals.get(id)!.modelRoot.localToWorld(new Vector3(0.62, 0.30, 0.08));
        cad.setWorkTarget(id, grip, 0.024, dt);
        expect(cad.restoreWorkGrip(id, before, f, cad.saveWorkGrip(id)!)).toBe(true);
        const measured = cad.readWorkArmCommand(id)!;
        expect(measured.angles.some((v, i) => Math.abs(v - start.joints.arm_joints_rad[i]!) > 0.001)).toBe(true);
        predicted = projectRobotMotion(start, end, f, measured);
        fleet.setWorkArmCommand(id, measured);
      } else if (action === "hold") {
        predicted = projectFleetMotion(a, b, new Map([[id, f]])).robots.find(r => r.id === id)!;
        expect(predicted.joints.arm_control).toBe("work");
      } else {
        cad.setWorkTarget(id, null);
        predicted = projectRobotMotion(start, end, f, null);
        fleet.setWorkArmCommand(id, undefined);
      }
      expect(JSON.stringify([start, end])).toBe(input);
      return new Map([[id, f]]);
    });
    const actual = read(fleet.step(dt, {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0}));
    expect(actual.pose_blender_m).toEqual(predicted!.pose_blender_m);
    expect(actual.joints).toEqual(predicted!.joints);
    expect(actual.velocity).toEqual(predicted!.velocity);
    cad.sync([actual], id, null, false);
    const jaw = new Vector3();
    expect(cad.readToolFrame(id, jaw, new Quaternion())).toBe(true);
    const [x, y, z] = predicted!.joints.ee_pos_blender_m;
    expect(jaw.distanceTo(new Vector3(x, z, -y))).toBeLessThan(1e-8);
  }
  cad.sync([], "", null, false);
});
