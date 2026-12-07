import { expect, test } from "bun:test";
import assert from "node:assert/strict";
import { Mesh, Vector3 } from "three";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { appendOptimusFootprint } from "./kitchen/contact_footprints";
import { CommissaryFleetController } from "./kitchen/lie_fleet";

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
