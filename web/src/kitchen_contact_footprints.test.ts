import { expect, test } from "bun:test";
import assert from "node:assert/strict";
import { Mesh, Vector3 } from "three";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { appendOptimusFootprint } from "./kitchen/contact_footprints";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import { CommissaryFleetController, quatFromRpy, type RobotPacket } from "./kitchen/lie_fleet";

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
