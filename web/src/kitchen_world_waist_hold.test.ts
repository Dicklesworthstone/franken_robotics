import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { InstancedMesh, Quaternion, Vector3 } from "three";
import type { KitchenWorldBindings } from "./kitchen/frankensim_world";
import { CommissaryFleetController } from "./kitchen/lie_fleet";
import { WorldFleet } from "./kitchen/world_fleet";
import { worldRobotModels } from "./kitchen/world_models";
import { KitchenCadFleet } from "./kitchen/body_mesh";

// The shipped wasm32 package (web/static/kitchen/world, built from apps/kitchen_world_wasm).
async function bindings(): Promise<KitchenWorldBindings> {
  const pkg = new URL("../static/kitchen/world/", import.meta.url);
  const b = await import(new URL("frob_kitchen_world.js", pkg).href);
  b.initSync({ module: new WebAssembly.Module(readFileSync(new URL("frob_kitchen_world_bg.wasm", pkg))) });
  return b as KitchenWorldBindings;
}

test("a work grip holds Optimus's chest square to its pelvis, and stopping with a tray held out, its waist stays put", async () => {
  const b = await bindings();
  // The figure the kitchen draws, its left hand out to the side and front at drainboard height, as it carries the
  // produce tray from the cooler to the sink.
  const packet = new CommissaryFleetController(undefined, "service").snapshot();
  const cad = new KitchenCadFleet();
  cad.sync(packet.robots, packet.focal_robot, null, false);
  cad.group.updateMatrixWorld(true);
  const id = "optimus-01", r = packet.robots.find((x) => x.id === id)!;
  const yaw = r.pose_blender_m.yaw, base = new Vector3(r.pose_blender_m.x, 0, -r.pose_blender_m.y);
  const forward = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw)), left = new Vector3(-Math.sin(yaw), 0, -Math.cos(yaw));
  const target = base.clone().addScaledVector(forward, 0.42).addScaledVector(left, 0.22).setY(1.0);
  // Drawn without the world, the grip leaves the chest to the gait, as before the hold.
  for (let k = 0; k < 90; k++) cad.setWorkTarget(id, target, 0.024, 1 / 30, -0.07);
  expect(cad.workArmAngles(id)!["waist.yaw"]).toBeUndefined();
  expect(cad.saveWorkGrip(id)!.waistYaw).toBeUndefined();
  // A robot in the world is held (`KitchenCadFleet` asks for it at sync), here asked for directly.
  for (let k = 0; k < 90; k++) cad.setWorkTarget(id, target, 0.024, 1 / 30, -0.07, { holdChest: true });
  const angles = cad.workArmAngles(id)!;
  console.log(`grip posture: ${Object.keys(angles).length} joints, waist yaw ${angles["waist.yaw"]}, waist pitch ` +
    `${angles["waist.pitch"]?.toFixed(3)}, left shoulder pitch ${angles["left.shoulder.pitch"]?.toFixed(3)}`);
  expect(angles["left.shoulder.pitch"]).toBeDefined();
  expect(angles["right.shoulder.pitch"]).toBeUndefined();
  expect(angles["waist.yaw"]).toBeCloseTo(0, 9);

  // Asked to, the grip turns the chest at its work rate, its hand staying on the target, and turns it square again when
  // no longer asked. Turned to the right, the left shoulder reaches further forward over a drainboard.
  const turnedFrom = (k: number, chestTurn?: number) => {
    for (let i = 0; i < k; i++) cad.setWorkTarget(id, target, 0.024, 1 / 30, -0.07, { chestTurn });
    return cad.workArmAngles(id)!["waist.yaw"]!;
  };
  expect(turnedFrom(1, -0.2)).toBeCloseTo(-0.4 / 30, 9);
  expect(turnedFrom(30, -0.2)).toBeCloseTo(-0.2, 9);
  expect(cad.saveWorkGrip(id)!.waistYaw).toBeCloseTo(-0.2, 9);
  const frame = new Vector3(), attitude = new Quaternion();
  cad.readToolFrame(id, frame, attitude);
  console.log(`chest turned -0.2 rad: hand ${(frame.distanceTo(target) * 1e3).toFixed(1)} mm from its target`);
  expect(frame.distanceTo(target)).toBeLessThan(0.002);
  expect(turnedFrom(30)).toBeCloseTo(0, 9);

  // In FrankenSim's world, walking with the 2.2 kg tray held so and stopping. Left to the controller's soft posture row
  // (the waist yaw not held), its chest turned 0.15 to 0.2 rad on the pelvis; at the sink the held tray's far end swung
  // 13 cm across the counter into the rinse trigger and stuck there. Held with the arm, the chest stays square.
  const twist = (posture: Record<string, number>) => {
    const fleet = new WorldFleet(b, worldRobotModels());
    fleet.sync([{ id: "o", archetype: "optimus", x: 0, y: 0, yaw: 0 }], []);
    fleet.posture("o", posture);
    fleet.payload("o", 2.17, 0.14);
    fleet.step(2);
    let peak = 0;
    for (let t = 0; t < 8; t += 1 / 32) {
      const walking = t < 4;
      fleet.command("o", walking ? 0.25 : 0, 0, 0);
      if (!walking) {
        const now = fleet.read("o")!;
        fleet.stance("o", [now.station[0], now.station[1], now.yaw]);
      }
      fleet.step(1 / 32);
      if (t > 3) peak = Math.max(peak, Math.abs(fleet.read("o")!.angles["waist.yaw"] ?? 0));
    }
    const end = fleet.read("o")!;
    fleet.dispose();
    expect(end.fallen).toBe(false);
    expect(end.controller.qpFailures).toBe(0);
    return peak;
  };
  const { ["waist.yaw"]: _, ...loose } = angles;
  const held = twist(angles), free = twist(loose);
  console.log(`stopping with the tray held out, the waist turns ${held.toFixed(4)} rad held, ${free.toFixed(4)} rad free`);
  expect(free).toBeGreaterThan(0.08);
  expect(held).toBeLessThan(0.02);
}, 300_000);

test("KitchenCadFleet.workArmAngles reports all seven active quad-arm joints", () => {
  const packet = new CommissaryFleetController(undefined, "service").snapshot();
  const cad = new KitchenCadFleet();
  cad.sync(packet.robots, packet.focal_robot, null, false);
  cad.group.updateMatrixWorld(true);
  const id = "quad-arm-01", r = packet.robots.find((x) => x.id === id)!;
  const yaw = r.pose_blender_m.yaw, base = new Vector3(r.pose_blender_m.x, 0, -r.pose_blender_m.y);
  const forward = new Vector3(Math.cos(yaw), 0, -Math.sin(yaw));
  const target = base.clone().addScaledVector(forward, 0.55).setY(0.55);
  for (let k = 0; k < 60; k++) cad.setWorkTarget(id, target, 0.024, 1 / 30);
  const angles = cad.workArmAngles(id);
  expect(angles).not.toBeNull();
  const expected = ["arm.shoulder.yaw", "arm.shoulder.pitch", "arm.elbow.pitch", "arm.elbow.roll", "arm.wrist.pitch", "arm.wrist.roll", "arm.jaw"];
  expect(Object.keys(angles!).sort()).toEqual([...expected].sort());
  const cmd = cad.readWorkArmCommand(id)!;
  for (let i = 0; i < 6; i++) expect(angles![expected[i]!]).toBeCloseTo(cmd.angles[i]!, 6);
  expect(angles!["arm.jaw"]).toBeCloseTo(cmd.opening * Math.PI / 2, 6);
});

test("KitchenCadFleet disposes tracked-flipper belt InstancedMeshes and clears per-robot skid/impact state on removal", () => {
  const fleet = new CommissaryFleetController(undefined, "service");
  const id = fleet.robots[0]!.id;
  fleet.setRobotArchetype(id, "tracked-flipper");
  const robot = fleet.snapshot().robots.find((r) => r.id === id)!;
  const cad = new KitchenCadFleet();
  cad.sync([robot], id, null, false, false, 1.0);
  const vis = cad.visuals.get(id)!;
  const beltMeshes = vis.posed.flatMap((p) => p.belt?.meshes ?? []);
  expect(beltMeshes).toHaveLength(18);

  const internals = cad as unknown as {
    lastSkidPos: Map<string, [number, number]>;
    lastImpactAt: Map<string, number>;
  };
  internals.lastSkidPos.set(id, [1, 2]);
  internals.lastImpactAt.set(id, 1.0);

  const disposed = new Set<InstancedMesh>();
  const origDispose = InstancedMesh.prototype.dispose;
  InstancedMesh.prototype.dispose = function (this: InstancedMesh) {
    disposed.add(this);
    return origDispose.call(this);
  };
  try {
    cad.sync([], id, null, false, false, 2.0);
  } finally {
    InstancedMesh.prototype.dispose = origDispose;
  }

  for (const mesh of beltMeshes) expect(disposed.has(mesh)).toBe(true);
  expect(internals.lastSkidPos.has(id)).toBe(false);
  expect(internals.lastImpactAt.has(id)).toBe(false);
});
