import { beforeAll, expect, test } from "bun:test";
import assert from "node:assert/strict";
import { Group, InstancedMesh, Matrix4, Mesh, Quaternion, Vector3 } from "three";
import { makers } from "./figures/bodies";
import { frames, ownPlace } from "./figures/envelope";
import {
  MOBILE_ARM,
  MOBILE_ARM_DOF,
  MOBILE_ARM_JOINTS,
  MOBILE_JAWS,
  MOBILE_ARM_REST,
  mobileArmCommand,
  mobileArmGripLocal,
  mobileArmGripperOriginLocal,
  mobileArmPointLocal,
} from "./figures/mobile-arm";
import { initKitchenWasm } from "./kitchen/badas_edge";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { ServiceContacts } from "./kitchen/meal_contacts";
import { ARCHETYPE_CATALOG } from "./kitchen/frankensim_physics";
import {
  BUILTIN_COMMISSARY,
  CommissaryFleetController,
  projectRobotMotion,
  type RobotPacket,
} from "./kitchen/lie_fleet";
import {
  articulatedRobotDef,
  bodyLinkShapeIndices,
  poseFromThreeMatrix,
  quatAngle,
  transformPoint,
  SpatialContactWorld,
  type RigidPose,
} from "./kitchen/spatial_contacts";
import { workToolForArchetype } from "./kitchen/work_grip";

const dt = 1 / 30;
const idleWm = {
  collision_risk: 0,
  steering_rad: 0,
  accel_mps2: 0,
  speed_mps: 0.72,
  source: "idle",
  frame_seq: 0,
  latency_ms: 0,
};

beforeAll(async () => {
  const bindings = await initKitchenWasm();
  const binary = Bun.file(new URL("../static/kitchen/pkg/frob_kitchen_wasm_bg.wasm", import.meta.url));
  if (await binary.exists()) assert(bindings?.WasmKitchenPhysics, "the shipped Rust physics module must load");
});

test("the accepted mobile jaws stop on a steel pin, back away and close after it clears", () => {
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "patrol"), id = "mobile-manip-01";
  for (const r of fleet.snapshot().robots) if (r.id !== id) fleet.removeRobot(r.id);
  const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
  const command = (opening: number) => fleet.setWorkArmCommand(id, {angles: [...MOBILE_ARM_REST], opening});
  command(1);
  let packet = fleet.snapshot(), robot = packet.robots[0]!;
  const dock = robot.pose_blender_m;
  fleet.setTaskPath(id, [[dock.x, dock.y, dock.z]], "park at the pin", {yaw: dock.yaw, toleranceM: .01});
  const pose = () => {
    cad.sync([robot], id, null, false);
    cad.group.updateMatrixWorld(true);
    return rubberPadWorldMidpoint(cad, id);
  };
  const open = pose(), center = open.mid.clone().lerp(open.left, .08);
  const pin = {kind: "sphere" as const, c: [center.x, -center.z, center.y] as [number, number, number], r: .012};
  contacts.world.addFixture("steel-pin", [{shape: pin}]);
  fleet.setMotionAcceptance((from, to) => contacts.patrol(cad, from, to));
  const step = () => {
    packet = fleet.step(dt, idleWm);
    robot = packet.robots[0]!;
    return pose();
  };
  const checkBothPads = (pads: ReturnType<typeof pose>) => {
    const accepted = contacts.world.committedPose(id)!;
    for (const jaw of MOBILE_JAWS) {
      const link = cad.visuals.get(id)!.posed.find(p => p.link.name === jaw.finger)!.link;
      const [pad] = bodyLinkShapeIndices(link, p => p.m === "rubber");
      const registered = contacts.world.agentSolids(id).find(s => s.link === jaw.finger && s.shape === pad);
      assert(registered?.solid.kind === "box");
      expect(registered.solid.half).toEqual([.007, .013, .0015]);
      const at = transformPoint(accepted.links[jaw.finger]!, registered.solid.c);
      const rendered = jaw.side === -1 ? pads.left : pads.right;
      expect(threeFromBlender(at).distanceTo(rendered)).toBeLessThan(1e-7);
    }
  };
  try {
    checkBothPads(step());
    command(0);
    expect(fleet.snapshot().robots[0]!.joints.gripper_open).toBe(1);
    const stopped = step(), opening = robot.joints.gripper_open;
    expect(opening).toBeGreaterThan(0);
    expect(opening).toBeLessThan(1);
    const jaw = MOBILE_JAWS[0], link = cad.visuals.get(id)!.posed.find(p => p.link.name === jaw.finger)!.link;
    const pad = bodyLinkShapeIndices(link, p => p.m === "rubber");
    expect(pad).toHaveLength(1);
    const gap = () => contacts.world.gapsBetween({agent:id,link:jaw.finger,shape:pad}, {fixture:"steel-pin"}, .05)[0]!.gap_m;
    const acceptedGap = gap();
    expect(acceptedGap).toBeGreaterThanOrEqual(-1e-6);
    expect(acceptedGap).toBeLessThan(2 * contacts.world.skin);
    // The pin meets the inner face of the same 3 mm lining drawn by the CAD.
    const normal = stopped.left.clone().sub(stopped.right).normalize();
    const faceGap = stopped.left.clone().sub(center).dot(normal) - .0015 - pin.r;
    expect(Math.abs(faceGap - acceptedGap)).toBeLessThan(.0002);
    let refused = false;
    for (let repeat = 0; repeat < 10; repeat++) {
      const before = robot.joints.gripper_open;
      step();
      expect(gap()).toBeGreaterThanOrEqual(-1e-6);
      if (contacts.last!.agents.get(id)!.fraction === 0) {
        expect(robot.joints.gripper_open).toBe(before);
        refused = true;
        break;
      }
    }
    expect(refused).toBe(true);
    command(1);
    const free = step();
    expect(robot.joints.gripper_open).toBe(1);
    expect(free.left.distanceTo(free.right)).toBeGreaterThan(stopped.left.distanceTo(stopped.right));
    contacts.world.removeFixture("steel-pin");
    command(0);
    const closed = step();
    expect(robot.joints.gripper_open).toBe(0);
    expect(closed.left.distanceTo(closed.right)).toBeCloseTo(.016, 7);
    checkBothPads(closed);
  } finally {
    cad.sync([], "", null, false);
  }
});

function rubberPadWorldMidpoint(cad: KitchenCadFleet, id: string): { mid: Vector3; left: Vector3; right: Vector3 } {
  const vis = cad.visuals.get(id)!;
  const centers = MOBILE_JAWS.map(jaw => {
    const finger = vis.posed.find(p => p.link.name === jaw.finger)!;
    const pad = finger.node.children.find((child): child is Mesh => {
      if (!(child instanceof Mesh)) return false;
      child.geometry.computeBoundingBox();
      return Math.abs(child.geometry.boundingBox!.getSize(new Vector3()).z - .003) < 1e-6;
    });
    assert(pad, "each finger must render its 3 mm rubber lining");
    return pad.localToWorld(pad.geometry.boundingBox!.getCenter(new Vector3()));
  });
  const [a, b] = centers as [Vector3, Vector3];
  return { mid: a.clone().lerp(b, 0.5), left: a, right: b };
}

function linkPosesKitchen(cad: KitchenCadFleet, id: string): Record<string, RigidPose> {
  const vis = cad.visuals.get(id)!;
  const out: Record<string, RigidPose> = {};
  for (const { link, node } of vis.posed) out[link.name] = poseFromThreeMatrix(node.matrixWorld);
  return out;
}

function threeFromBlender([x, y, z]: readonly [number, number, number]): Vector3 {
  return new Vector3(x, z, -y);
}

function quatDiffRad(a: Quaternion, b: Quaternion): number {
  return quatAngle([a.x, a.y, a.z, a.w], [b.x, b.y, b.z, b.w]);
}

function verifyBatchedMatchesRaw(cad: KitchenCadFleet, id: string) {
  const vis = cad.visuals.get(id)!;
  for (const { mesh, members } of vis.rigidInstances.groups) {
    const instance = new Matrix4();
    for (let slot = 0; slot < members.length; slot++) {
      mesh.getMatrixAt(slot, instance);
      instance.premultiply(mesh.matrixWorld);
      const raw = members[slot]!.matrixWorld;
      for (let i = 0; i < 16; i++) {
        expect(Math.abs(instance.elements[i]! - raw.elements[i]!)).toBeLessThan(3e-6);
      }
    }
  }
  for (const { mesh, members } of vis.rigidInstances.articulated) {
    let offset = 0;
    for (const [slot, source] of members.entries()) {
      const count = source.geometry.getAttribute("position").count;
      for (const idx of [0, Math.floor(count / 2), count - 1]) {
        const batched = mesh.localToWorld(mesh.getVertexPosition(offset + idx, new Vector3()));
        const raw = source.localToWorld(source.getVertexPosition(idx, new Vector3()));
        expect(batched.distanceTo(raw)).toBeLessThan(3e-6);
      }
      offset += count;
    }
  }
}

test("changing arm2 by +0.4 rad in a stationary accepted packet moves gripper, GPU batches, and collision links by exact 7-link FK", () => {
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "patrol");
  const robot = structuredClone(fleet.snapshot().robots.find((r) => r.archetype_id === "mobile-manipulator")!);
  const id = robot.id;
  robot.pose_blender_m = {
    ...robot.pose_blender_m,
    x: 4.2,
    y: 3.1,
    z: 0,
    yaw: 0.73,
    roll: 0.02,
    pitch: -0.03,
  };
  robot.velocity = { linear_mps: [0, 0, 0], angular_rps: [0, 0, 0], speed_mps: 0 };
  robot.joints.mech_clock_s = 1.25;
  robot.joints.arm_joints_rad = [...MOBILE_ARM_REST];
  robot.joints.gripper_open = 0.4;

  const cad = new KitchenCadFleet();
  try {
    cad.sync([robot], id, null, false);
    cad.group.updateMatrixWorld(true);
    verifyBatchedMatchesRaw(cad, id);

    const vis = cad.visuals.get(id)!;
    const gripperNode = vis.posed.find((p) => p.link.name === MOBILE_ARM.gripperLink)!.node;
    const arm2Node = vis.posed.find((p) => p.link.name === "arm2")!.node;

    const beforeGripOrigin = gripperNode.getWorldPosition(new Vector3());
    const beforePads = rubberPadWorldMidpoint(cad, id);
    const beforeArm2Q = arm2Node.quaternion.clone();
    const beforeLinks = linkPosesKitchen(cad, id);
    const beforeRoot = poseFromThreeMatrix(vis.modelRoot.matrixWorld);

    const expectedBeforeOrigin = new Vector3(...mobileArmGripperOriginLocal(robot.joints.arm_joints_rad))
      .applyMatrix4(vis.modelRoot.matrixWorld);
    const expectedBeforePad = new Vector3(...mobileArmGripLocal(robot.joints.arm_joints_rad, robot.joints.gripper_open))
      .applyMatrix4(vis.modelRoot.matrixWorld);
    expect(beforeGripOrigin.distanceTo(expectedBeforeOrigin)).toBeLessThan(1e-6);
    expect(beforePads.mid.distanceTo(expectedBeforePad)).toBeLessThan(1e-6);

    // Perturb only the second arm joint by +0.4 rad while keeping chassis and mech_clock_s stationary.
    const perturbed = structuredClone(robot);
    perturbed.joints.arm_joints_rad[1] = robot.joints.arm_joints_rad[1]! + 0.4;
    cad.sync([perturbed], id, null, false);
    cad.group.updateMatrixWorld(true);
    verifyBatchedMatchesRaw(cad, id);

    const afterGripOrigin = gripperNode.getWorldPosition(new Vector3());
    const afterPads = rubberPadWorldMidpoint(cad, id);
    const afterLinks = linkPosesKitchen(cad, id);
    const afterRoot = poseFromThreeMatrix(vis.modelRoot.matrixWorld);

    const expectedAfterOrigin = new Vector3(...mobileArmGripperOriginLocal(perturbed.joints.arm_joints_rad))
      .applyMatrix4(vis.modelRoot.matrixWorld);
    const expectedAfterPad = new Vector3(...mobileArmGripLocal(perturbed.joints.arm_joints_rad, perturbed.joints.gripper_open))
      .applyMatrix4(vis.modelRoot.matrixWorld);

    // Must move by the exact 7-link FK (far from the old 0 m bug!).
    const actualMove = afterGripOrigin.distanceTo(beforeGripOrigin);
    const expectedMove = expectedAfterOrigin.distanceTo(expectedBeforeOrigin);
    expect(actualMove).toBeGreaterThan(0.15);
    expect(Math.abs(actualMove - expectedMove)).toBeLessThan(1e-6);
    expect(afterGripOrigin.distanceTo(expectedAfterOrigin)).toBeLessThan(1e-6);
    expect(afterPads.mid.distanceTo(expectedAfterPad)).toBeLessThan(1e-6);

    // arm2 rotates by exactly 0.4 rad on its authored local z axis; upstream base & arm1 do not move.
    const deltaQ = beforeArm2Q.clone().invert().multiply(arm2Node.quaternion);
    expect(2 * Math.atan2(deltaQ.z, deltaQ.w)).toBeCloseTo(0.4, 9);
    expect(Math.hypot(deltaQ.x, deltaQ.y)).toBeLessThan(1e-12);
    expect(new Vector3(...afterLinks.base!.p).distanceTo(new Vector3(...beforeLinks.base!.p))).toBeLessThan(1e-9);
    expect(new Vector3(...afterLinks.arm1!.p).distanceTo(new Vector3(...beforeLinks.arm1!.p))).toBeLessThan(1e-9);
    for (const name of ["arm3", "arm4", "arm5", "arm6", "arm7", "gripper"]) {
      const moved = new Vector3(...afterLinks[name]!.p).distanceTo(new Vector3(...beforeLinks[name]!.p));
      expect(moved).toBeGreaterThan(0.05);
    }

    // Continuous 3D contact solver sees the real 7-link collision geometry sweeping along the arm2 arc.
    const world = new SpatialContactWorld({ skin_m: 0.0015, slideIterations: 0 });
    world.registerAgent(articulatedRobotDef(id, vis.posed.map((p) => p.link)));
    world.setAgentPose(id, beforeRoot, beforeLinks);
    const linksMotion = Object.fromEntries(
      Object.keys(beforeLinks).map((name) => [name, { from: beforeLinks[name]!, to: afterLinks[name]! }]),
    );
    // Unobstructed sweep completes without false self-collision.
    const freeRes = world.resolve([{ id, root: { from: beforeRoot, to: afterRoot }, links: linksMotion }]).agents.get(id)!;
    expect(freeRes.fraction).toBe(1);

    // Place a solid obstacle right at the swept gripper destination; the contact solver must intercept the arm.
    const blockerCenter = afterLinks.gripper!.p;
    world.addFixture("arm_blocker", [
      { shape: { kind: "box", c: [blockerCenter[0], blockerCenter[1], blockerCenter[2]], half: [0.06, 0.06, 0.06] } },
    ]);
    world.setAgentPose(id, beforeRoot, beforeLinks);
    const hitRes = world.resolve([{ id, root: { from: beforeRoot, to: afterRoot }, links: linksMotion }]).agents.get(id)!;
    expect(hitRes.fraction).toBeLessThan(0.99);
    expect(hitRes.contacts.some((c) => c.a.link === "gripper" || c.b.link === "gripper" || c.a.link?.startsWith("arm") || c.b.link?.startsWith("arm"))).toBe(true);
  } finally {
    cad.sync([], "", null, false);
  }
});

test("each of the seven joints (arm1..arm7) and gripper_open moves the real CAD on its authored axis", () => {
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "patrol");
  const basePacket = structuredClone(fleet.snapshot().robots.find((r) => r.archetype_id === "mobile-manipulator")!);
  const id = basePacket.id;
  basePacket.joints.arm_joints_rad = [...MOBILE_ARM_REST];
  basePacket.joints.gripper_open = 0.5;
  basePacket.joints.mech_clock_s = 0.42;

  const cad = new KitchenCadFleet();
  try {
    cad.sync([basePacket], id, null, false);
    cad.group.updateMatrixWorld(true);
    const vis = cad.visuals.get(id)!;
    const gripperNode = vis.posed.find((p) => p.link.name === MOBILE_ARM.gripperLink)!.node;
    const baseGripPos = gripperNode.getWorldPosition(new Vector3());
    const baseGripQ = gripperNode.getWorldQuaternion(new Quaternion());
    const offAxisLocal: [number, number, number] = [0, 0.022, 0.049];
    const baseOffAxis = new Vector3(...offAxisLocal).applyMatrix4(gripperNode.matrixWorld);

    for (let i = 0; i < MOBILE_ARM_DOF; i++) {
      const joint = MOBILE_ARM_JOINTS[i]!;
      const p = structuredClone(basePacket);
      p.joints.arm_joints_rad[i] = basePacket.joints.arm_joints_rad[i]! + 0.4;
      cad.sync([p], id, null, false);
      cad.group.updateMatrixWorld(true);

      const linkNode = vis.posed.find((row) => row.link.name === joint.name)!.node;
      const expectedQ = new Quaternion().setFromAxisAngle(
        joint.axis === "x" ? new Vector3(1, 0, 0) : joint.axis === "y" ? new Vector3(0, 1, 0) : new Vector3(0, 0, 1),
        p.joints.arm_joints_rad[i]!,
      );
      expect(quatDiffRad(linkNode.quaternion, expectedQ)).toBeLessThan(1e-9);

      const expectedOrigin = new Vector3(...mobileArmGripperOriginLocal(p.joints.arm_joints_rad))
        .applyMatrix4(vis.modelRoot.matrixWorld);
      const expectedPad = new Vector3(...mobileArmGripLocal(p.joints.arm_joints_rad, p.joints.gripper_open))
        .applyMatrix4(vis.modelRoot.matrixWorld);
      const expectedOffAxis = new Vector3(...mobileArmPointLocal(p.joints.arm_joints_rad, offAxisLocal))
        .applyMatrix4(vis.modelRoot.matrixWorld);

      const actualOrigin = gripperNode.getWorldPosition(new Vector3());
      const actualPad = rubberPadWorldMidpoint(cad, id).mid;
      const actualOffAxis = new Vector3(...offAxisLocal).applyMatrix4(gripperNode.matrixWorld);

      expect(actualOrigin.distanceTo(expectedOrigin)).toBeLessThan(1e-6);
      expect(actualPad.distanceTo(expectedPad)).toBeLessThan(1e-6);
      expect(actualOffAxis.distanceTo(expectedOffAxis)).toBeLessThan(1e-6);

      if (i < 6) {
        expect(actualOrigin.distanceTo(baseGripPos)).toBeGreaterThan(0.01);
      } else {
        // arm7 rolls the gripper around its local y axis: orientation turns 0.4 rad and off-axis housing/fingers sweep.
        expect(gripperNode.getWorldQuaternion(new Quaternion()).angleTo(baseGripQ)).toBeCloseTo(0.4, 6);
        expect(actualOffAxis.distanceTo(baseOffAxis)).toBeGreaterThan(0.015);
      }
    }

    // Parallel gripper opening drives the two rendered rubber pads symmetrically while stationary.
    const closed = structuredClone(basePacket);
    closed.joints.gripper_open = 0;
    cad.sync([closed], id, null, false);
    cad.group.updateMatrixWorld(true);
    const padsClosed = rubberPadWorldMidpoint(cad, id);

    const open = structuredClone(basePacket);
    open.joints.gripper_open = 1;
    cad.sync([open], id, null, false);
    cad.group.updateMatrixWorld(true);
    const padsOpen = rubberPadWorldMidpoint(cad, id);

    const closedSpan = padsClosed.left.distanceTo(padsClosed.right);
    const openSpan = padsOpen.left.distanceTo(padsOpen.right);
    const expectedStroke = 2 * MOBILE_ARM.gripperReachM * Math.sin(MOBILE_ARM.gripperMaxLeanRad);
    expect(openSpan - closedSpan).toBeCloseTo(expectedStroke, 6);
    expect(padsOpen.mid.distanceTo(new Vector3(...mobileArmGripLocal(open.joints.arm_joints_rad, 1)).applyMatrix4(vis.modelRoot.matrixWorld))).toBeLessThan(1e-6);
  } finally {
    cad.sync([], "", null, false);
  }
});

test("zero accepted fraction retains actual prior pose across direct projection, legacy packets, and live WASM/fallback rejection", () => {
  const cad = new KitchenCadFleet();
  try {
    // 1. Direct projection for native 7-axis, custom stationary 7-axis, and legacy 6-axis packets.
    for (const useWasm of [true, false]) {
      const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "patrol", undefined, useWasm);
      const id = "mobile-manip-01";
      for (const r of fleet.robots.filter((r) => r.id !== id)) fleet.removeRobot(r.id);
      let prev = fleet.snapshot();
      for (let i = 0; i < 12; i++) prev = fleet.step(dt, idleWm);
      expect(prev.engine_backend).toBe(useWasm ? "rust-wasm-delassus-frob-lie" : "ts-delassus-se3-fallback");

      const fromRobot = prev.robots[0]!;
      cad.sync([fromRobot], id, null, false);
      cad.group.updateMatrixWorld(true);
      const acceptedLinks = linkPosesKitchen(cad, id);
      const acceptedGrip = [...fromRobot.joints.ee_pos_blender_m];
      const acceptedAngles = [...fromRobot.joints.arm_joints_rad];
      const acceptedOpen = fromRobot.joints.gripper_open;

      // Reject 3 consecutive live controller steps with fraction = 0.
      fleet.setMotionAcceptance(() => new Map([[id, 0]]));
      for (let i = 0; i < 3; i++) {
        const clipped = fleet.step(dt, idleWm);
        const r = clipped.robots[0]!;
        expect(r.velocity.speed_mps).toBe(0);
        expect(r.joints.arm_joints_rad).toEqual(acceptedAngles);
        expect(r.joints.gripper_open).toBeCloseTo(acceptedOpen, 12);
        expect(new Vector3(...r.joints.ee_pos_blender_m).distanceTo(new Vector3(...acceptedGrip))).toBeLessThan(1e-8);
        cad.sync([r], id, null, false);
        cad.group.updateMatrixWorld(true);
        const nowLinks = linkPosesKitchen(cad, id);
        for (const name of Object.keys(acceptedLinks)) {
          expect(new Vector3(...nowLinks[name]!.p).distanceTo(new Vector3(...acceptedLinks[name]!.p))).toBeLessThan(1e-8);
        }
      }

      // Release rejection and confirm motion resumes.
      fleet.setMotionAcceptance(null);
      let resumed = fleet.snapshot();
      for (let i = 0; i < 12; i++) resumed = fleet.step(dt, idleWm);
      expect(resumed.robots[0]!.velocity.speed_mps).toBeGreaterThan(0.05);
      expect(resumed.robots[0]!.joints.arm_joints_rad).not.toEqual(acceptedAngles);
    }

    // 2. Custom stationary 7-axis packet and legacy 6-axis packet both stay exact at fraction = 0,
    // and partial acceptance (fraction = 0.5) follows exact 7-link FK rather than a straight chord.
    const refFleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "patrol");
    const fromCustom = structuredClone(refFleet.snapshot().robots.find((r) => r.archetype_id === "mobile-manipulator")!);
    fromCustom.joints.arm_joints_rad = [0.2, -0.1, 0.3, -0.7, -0.2, -0.5, 0.35];
    fromCustom.joints.gripper_open = 0.25;
    const toPacket = structuredClone(fromCustom);
    toPacket.pose_blender_m = { ...toPacket.pose_blender_m, x: fromCustom.pose_blender_m.x + 0.12, yaw: fromCustom.pose_blender_m.yaw + 0.15 };
    toPacket.joints.mech_clock_s = fromCustom.joints.mech_clock_s + 0.8;
    toPacket.joints.arm_joints_rad = [0.8, -0.9, -0.4, -1.3, 0.5, -0.1, -0.45];
    toPacket.joints.gripper_open = 0.85;
    toPacket.mechanics.contact.bumper_force_n = 180;

    const zeroCustom = projectRobotMotion(fromCustom, toPacket, 0);
    expect(zeroCustom.joints.arm_joints_rad).toEqual(fromCustom.joints.arm_joints_rad);
    expect(zeroCustom.joints.gripper_open).toBe(fromCustom.joints.gripper_open);
    cad.sync([zeroCustom], zeroCustom.id, null, false);
    cad.group.updateMatrixWorld(true);
    expect(rubberPadWorldMidpoint(cad, zeroCustom.id).mid.distanceTo(threeFromBlender(zeroCustom.joints.ee_pos_blender_m))).toBeLessThan(1e-6);

    const half = projectRobotMotion(fromCustom, toPacket, 0.5);
    expect(half.joints.arm_joints_rad).toHaveLength(7);
    cad.sync([half], half.id, null, false);
    cad.group.updateMatrixWorld(true);
    expect(rubberPadWorldMidpoint(cad, half.id).mid.distanceTo(threeFromBlender(half.joints.ee_pos_blender_m))).toBeLessThan(1e-6);

    const fromLegacy6: RobotPacket = structuredClone(fromCustom);
    fromLegacy6.joints.arm_joints_rad = [0.1, -0.5, 0.9, -0.4, 0.2, -0.6];
    const zeroLegacy = projectRobotMotion(fromLegacy6, toPacket, 0);
    expect(zeroLegacy.joints.arm_joints_rad).toEqual(fromLegacy6.joints.arm_joints_rad);
    cad.sync([zeroLegacy], zeroLegacy.id, null, false);
    cad.group.updateMatrixWorld(true);
    expect(rubberPadWorldMidpoint(cad, zeroLegacy.id).mid.distanceTo(threeFromBlender(zeroLegacy.joints.ee_pos_blender_m))).toBeLessThan(1e-6);

    // 3. Work arm command validation (7-axis for mobile-manipulator).
    refFleet.setWorkArmCommand("mobile-manip-01", { angles: [0.1, -0.4, 0.2, -0.8, 0.1, -0.6, 0.3], opening: 0.7 });
    const commanded = refFleet.snapshot().robots.find((r) => r.id === "mobile-manip-01")!;
    expect(commanded.joints.arm_control).toBe("work");
    expect(commanded.joints.arm_joints_rad).toEqual([0.1, -0.4, 0.2, -0.8, 0.1, -0.6, 0.3]);
    expect(commanded.joints.gripper_open).toBe(0.7);
    expect(() => refFleet.setWorkArmCommand("mobile-manip-01", { angles: [0, 0, 0, 0, 0, 0], opening: 0.5 })).toThrow();
  } finally {
    cad.sync([], "", null, false);
  }
});

test("supported legacy 6-axis and empty arm packets remain valid and never produce NaN", () => {
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "patrol");
  const base = structuredClone(fleet.snapshot().robots.find((r) => r.archetype_id === "mobile-manipulator")!);
  const id = base.id;
  const cad = new KitchenCadFleet();
  try {
    const legacy6 = structuredClone(base);
    legacy6.joints.mech_clock_s = 2.75;
    legacy6.joints.arm_joints_rad = [0.15, -0.45, 0.35, -0.85, 0.25, -0.55];
    legacy6.joints.gripper_open = 0.6;
    cad.sync([legacy6], id, null, false);
    cad.group.updateMatrixWorld(true);
    const vis = cad.visuals.get(id)!;
    const gripNode = vis.posed.find((p) => p.link.name === MOBILE_ARM.gripperLink)!.node;
    const arm7Node = vis.posed.find((p) => p.link.name === "arm7")!.node;
    // Missing 7th axis sits deterministically at authored rest (0 rad), independent of mech_clock_s.
    expect(quatDiffRad(arm7Node.quaternion, new Quaternion())).toBeLessThan(1e-12);
    const posBefore = gripNode.getWorldPosition(new Vector3());
    expect(posBefore.distanceTo(new Vector3(...mobileArmGripperOriginLocal(legacy6.joints.arm_joints_rad)).applyMatrix4(vis.modelRoot.matrixWorld))).toBeLessThan(1e-6);

    const legacy6Moved = structuredClone(legacy6);
    legacy6Moved.joints.arm_joints_rad[1] = legacy6.joints.arm_joints_rad[1]! + 0.4;
    cad.sync([legacy6Moved], id, null, false);
    cad.group.updateMatrixWorld(true);
    const posAfter = gripNode.getWorldPosition(new Vector3());
    expect(posAfter.distanceTo(posBefore)).toBeGreaterThan(0.15);
    expect(posAfter.distanceTo(new Vector3(...mobileArmGripperOriginLocal(legacy6Moved.joints.arm_joints_rad)).applyMatrix4(vis.modelRoot.matrixWorld))).toBeLessThan(1e-6);

    // Empty arm array falls back cleanly to authored link.turn(t) with finite transforms.
    const empty = structuredClone(base);
    empty.joints.arm_joints_rad = [];
    cad.sync([empty], id, null, false);
    cad.group.updateMatrixWorld(true);
    for (const { node } of vis.posed) {
      expect(node.matrixWorld.elements.every(Number.isFinite)).toBe(true);
    }
  } finally {
    cad.sync([], "", null, false);
  }
});

test("normal admitted catalog spawn matches 7-axis state and FK on both WASM and TS fallback", () => {
  const cad = new KitchenCadFleet();
  try {
    const wasmFleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "service", undefined, true);
    const tsFleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "service", undefined, false);
    const wasmId = wasmFleet.addRobot("mobile-manipulator");
    const tsId = tsFleet.addRobot("mobile-manipulator");
    expect(wasmId).toBe(tsId);

    // Initial admitted spawn state must be identical across backends.
    const initWasm = wasmFleet.snapshot().robots.find((r) => r.id === wasmId)!;
    const initTs = tsFleet.snapshot().robots.find((r) => r.id === tsId)!;
    expect(initWasm.joints.arm_joints_rad).toHaveLength(MOBILE_ARM_DOF);
    expect(initTs.joints.arm_joints_rad).toEqual(initWasm.joints.arm_joints_rad);
    expect(initTs.joints.gripper_open).toBe(initWasm.joints.gripper_open);
    expect(initTs.joints.ee_pos_blender_m).toEqual(initWasm.joints.ee_pos_blender_m);

    for (const [label, fleet, expectedBackend] of [
      ["wasm", wasmFleet, "rust-wasm-delassus-frob-lie"],
      ["fallback", tsFleet, "ts-delassus-se3-fallback"],
    ] as const) {
      let movedArm = 0;
      for (let tick = 0; tick < 30; tick++) {
        const packet = fleet.step(dt, idleWm);
        expect(packet.engine_backend).toBe(expectedBackend);
        const r = packet.robots.find((row) => row.id === wasmId)!;
        expect(r.joints.arm_joints_rad).toHaveLength(MOBILE_ARM_DOF);
        const cmd = mobileArmCommand(r.joints.mech_clock_s);
        for (let j = 0; j < MOBILE_ARM_DOF; j++) {
          expect(r.joints.arm_joints_rad[j]!).toBeCloseTo(cmd.angles[j]!, 12);
        }
        expect(r.joints.gripper_open).toBeCloseTo(cmd.opening, 12);
        if (tick === 29) {
          movedArm = Math.abs(r.joints.arm_joints_rad[1]! - initWasm.joints.arm_joints_rad[1]!);
        }
        cad.sync([r], r.id, null, false);
        cad.group.updateMatrixWorld(true);
        const padMid = rubberPadWorldMidpoint(cad, r.id).mid;
        const reported = threeFromBlender(r.joints.ee_pos_blender_m);
        expect(padMid.distanceTo(reported)).toBeLessThan(1e-6);
      }
      expect({ label, movedArm: movedArm > 0.01 }).toEqual({ label, movedArm: true });
    }
  } finally {
    cad.sync([], "", null, false);
  }
});

test("both renderers that share the CAD (figures stage/lineup frames and KitchenCadFleet raw + GPU batches) agree across the full cycle", () => {
  const body = makers["mobile-manipulator"]!(false);
  const stageRig = frames(body);
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "patrol");
  const packet = structuredClone(fleet.snapshot().robots.find((r) => r.archetype_id === "mobile-manipulator")!);
  const id = packet.id;
  packet.pose_blender_m = { ...packet.pose_blender_m, x: 2.5, y: 4.1, z: 0, yaw: 0.85, roll: 0, pitch: 0 };
  packet.mechanics.contact.bumper_force_n = 0;
  packet.joints.impact_brace = undefined;
  const worldRoot = new Matrix4().makeRotationY(packet.pose_blender_m.yaw);
  worldRoot.setPosition(packet.pose_blender_m.x, packet.pose_blender_m.z, -packet.pose_blender_m.y);

  const cad = new KitchenCadFleet();
  const rubberParts = MOBILE_JAWS.map(jaw => {
    const link = body.links.findIndex(l => l.name === jaw.finger);
    return {link, own: ownPlace(body.links[link]!.parts.find(p => p.m === "rubber")!)};
  });
  assert.equal(rubberParts.length, 2);

  try {
    for (let s = 0; s < 12; s++) {
      const t = (s / 12) * MOBILE_ARM.cycle;
      const stageMats = stageRig.pose(t, worldRoot);

      const cmd = mobileArmCommand(t);
      packet.joints.mech_clock_s = t;
      packet.joints.arm_joints_rad = [...cmd.angles];
      packet.joints.gripper_open = cmd.opening;
      cad.sync([packet], id, null, false);
      cad.group.updateMatrixWorld(true);
      verifyBatchedMatchesRaw(cad, id);

      const vis = cad.visuals.get(id)!;
      // Check all 7 arm links + gripper + base agree between figures/stage renderer and KitchenCadFleet.
      for (const name of ["base", "arm1", "arm2", "arm3", "arm4", "arm5", "arm6", "arm7", "gripper"]) {
        const idx = body.links.findIndex((l) => l.name === name);
        const stagePos = new Vector3().setFromMatrixPosition(stageMats[idx]!);
        const stageQuat = new Quaternion().setFromRotationMatrix(stageMats[idx]!);
        const kitchenNode = vis.posed[idx]!.node;
        expect(kitchenNode.getWorldPosition(new Vector3()).distanceTo(stagePos)).toBeLessThan(1e-9);
        expect(quatDiffRad(kitchenNode.getWorldQuaternion(new Quaternion()), stageQuat)).toBeLessThan(1e-9);
      }

      const stagePads = rubberParts.map(({link, own}) => new Vector3().setFromMatrixPosition(
        new Matrix4().multiplyMatrices(stageMats[link]!, own)));
      const stageMid = stagePads[0]!.clone().lerp(stagePads[1]!, 0.5);
      const kitchenPads = rubberPadWorldMidpoint(cad, id);
      expect(kitchenPads.left.distanceTo(stagePads[0]!)).toBeLessThan(1e-8);
      expect(kitchenPads.right.distanceTo(stagePads[1]!)).toBeLessThan(1e-8);
      expect(kitchenPads.mid.distanceTo(stageMid)).toBeLessThan(1e-8);
      const fkMid = new Vector3(...mobileArmGripLocal(cmd.angles, cmd.opening)).applyMatrix4(stageMats[0]!);
      expect(fkMid.distanceTo(stageMid)).toBeLessThan(1e-11);
    }
  } finally {
    cad.sync([], "", null, false);
  }
});

test("mobile-manipulator keeps nine catalog DoF and receives no recipe work-tool credit without demonstrated grasp", () => {
  expect(ARCHETYPE_CATALOG["mobile-manipulator"]!.dof).toBe(9);
  expect(workToolForArchetype("mobile-manipulator")).toBeNull();
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "patrol");
  const r = fleet.snapshot().robots.find((row) => row.archetype_id === "mobile-manipulator")!;
  const cad = new KitchenCadFleet();
  try {
    cad.sync([r], r.id, null, false);
    expect(cad.workToolKind(r.id)).toBeUndefined();
    const vis = cad.visuals.get(r.id)!;
    // Confirm InstancedMesh / SkinnedMesh rendering path also builds cleanly on the 7-axis CAD.
    let meshCount = 0;
    vis.modelRoot.traverseVisible((obj) => {
      if (obj instanceof Mesh || obj instanceof InstancedMesh) meshCount++;
    });
    expect(meshCount).toBeGreaterThan(0);
  } finally {
    cad.sync([], "", null, false);
  }
});
