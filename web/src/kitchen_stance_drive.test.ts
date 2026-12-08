import {beforeAll, expect, test} from "bun:test";
import {Matrix4, Quaternion, Vector3} from "three";
import {MeshoptDecoder} from "three/examples/jsm/libs/meshopt_decoder.module.js";
import {G1_JOINTS} from "./figures/g1_model";
import {frames, ownPlace} from "./figures/envelope";
import {optimus, OPTIMUS_GAIT} from "./figures/optimus";
import {addPack, solid} from "./figures/three-kit";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {BUILTIN_COMMISSARY, CommissaryFleetController, type RobotPacket} from "./kitchen/lie_fleet";
import {ARCHETYPE_CATALOG, gaitGroundRate, WET_FLOOR_MU} from "./kitchen/frankensim_physics";
import type {FootContact} from "./kitchen/sole_contact";
import {articulatedRobotDef, bodyLinkShapeIndices, bodyLinkShapes, poseFromThreeMatrix, solidGap,
  SpatialContactWorld} from "./kitchen/spatial_contacts";
import {driveStance, type LegSample} from "./kitchen/stance_drive";

beforeAll(async () => {
  await MeshoptDecoder.ready;
  addPack("g1", new Uint8Array(await Bun.file(new URL("../static/figures/g1.bin", import.meta.url)).arrayBuffer()), MeshoptDecoder);
  expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined();
});
const noPrediction = {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0};
type Rig = NonNullable<ReturnType<KitchenCadFleet["visuals"]["get"]>>;
type Soles = {left: FootContact; right: FootContact};

function travel(a: Soles, b: Soles) {
  let length = 0, points = 0;
  for (const side of ["left", "right"] as const) {
    if (!a[side].nearFloor || !b[side].nearFloor) continue;
    length += b[side].stanceTravelM! - a[side].stanceTravelM!;
    points++;
  }
  return {length, points};
}

function motorPins(rig: Rig, side: "left" | "right") {
  // The eye mesh belongs to the parent link. Its clevis belongs to a separate
  // moving distal link. Measure their world-space separation in the actual scene.
  const hip = rig.posed.find(p => p.link.name === side + ".hip.pitch")!;
  const knee = rig.posed.find(p => p.link.name === side + ".knee")!;
  const ankle = rig.posed.find(p => p.link.name === side + ".ankle.roll")!;
  const eyes = [...hip.moving, ...knee.moving].filter(p => p.part.s === "ball" && p.part.span);
  expect(eyes.length).toBe(3);
  const clevis = [
    knee.node.localToWorld(new Vector3(-0.036, 0.034, 0)),
    ankle.node.localToWorld(new Vector3(-0.052, 0.012, -0.021)),
    ankle.node.localToWorld(new Vector3(-0.052, 0.012, 0.021)),
  ];
  return Math.max(...eyes.map(({mesh}, i) => mesh.getWorldPosition(new Vector3()).distanceTo(clevis[i]!)));
}

const limits = G1_JOINTS.filter(j => j.limit && /_hip_|_knee_|_ankle_/.test(j.name)).map(j => ({
  name: j.name.replace(/_joint$/, "").replaceAll("_", "."),
  sign: Math.sign(j.axis![0] || -j.axis![1] || j.axis![2]),
  ...j.limit!,
}));

function optimusKneeGap() {
  const body = optimus(false), root = new Matrix4();
  let motors: NonNullable<LegSample["angles"]> = {};
  const rig = frames({...body, links: body.links.map(link => ({...link,
    turn: link.turn && ((t: number) => motors[link.name] ?? link.turn!(t)),
  }))});
  const bearings = ["left", "right"].map(side => {
    const link = body.links.findIndex(l => l.name === side + ".knee");
    return {link, shape: bodyLinkShapes(body.links[link]!)[0]!};
  });
  return (sample: LegSample) => {
    motors = sample.angles!;
    const world = rig.pose(sample.time, root), [left, right] = bearings;
    return solidGap(left!.shape, poseFromThreeMatrix(world[left!.link]!), right!.shape, poseFromThreeMatrix(world[right!.link]!)).gap;
  };
}

test("the Optimus knee bearings clear each other through left and right aisle turns", () => {
  const spec = ARCHETYPE_CATALOG.optimus!, gap = optimusKneeGap();
  const approaches = [
    {phase: 0.23, approach: 0.8, forward: 0.33, lateral: 0, lead: 14, ramp: 5},
    {phase: 0, approach: 0.61, forward: 0.1, lateral: 0.16, lead: 15, ramp: 7},
    {phase: 0.55, approach: 0.61, forward: 0.1, lateral: -0.16, lead: 15, ramp: 7},
  ];
  for (const path of approaches) for (const direction of [-1, 1]) {
    const dt = 1 / 30;
    let previous: LegSample = {x: 0, y: 0, z: 0, yaw: 0, roll: 0, pitch: 0, time: path.phase, blend: 1, brace: 0};
    let clearance = Infinity;
    for (let i = 0; i < 70; ++i) {
      const engage = Math.max(0, Math.min(1, (i - path.lead) / path.ramp));
      const speed = path.lateral ? path.approach + (path.forward - path.approach) * engage :
        i < path.lead ? path.approach : path.forward;
      const side = direction * path.lateral * engage, yawRate = direction * 1.5 * engage;
      const heading = previous.yaw + dt * yawRate / 2;
      const next = {...previous, x: previous.x + dt * (speed * Math.cos(heading) - side * Math.sin(heading)),
        y: previous.y + dt * (speed * Math.sin(heading) + side * Math.cos(heading)), yaw: previous.yaw + dt * yawRate,
        time: previous.time + dt * gaitGroundRate(spec, Math.hypot(speed, side), yawRate) / spec.nominal_speed_mps};
      previous = {...next, angles: driveStance("optimus", previous, next, dt, false)};
      clearance = Math.min(clearance, gap(previous));
    }
    expect(clearance).toBeGreaterThan(0.001);
  }
});

test("the loaded Optimus can step away from its real bilateral knee contact", () => {
  // Browser tick 417, carrying produce out of the walk-in. The measured gap was 11.6793 micrometres.
  const sample = {x: 5.76064497636, y: 2.93179977587, z: -0.00009158969, yaw: 2.49077525946,
    roll: 0.00237360748, pitch: -0.02827650899, time: 4.32126907940, blend: 1, brace: 0,
    angles: {
      "left.hip.yaw": -0.21307542747, "left.hip.roll": 0.03502441325, "left.hip.pitch": 0.46231608784,
      "left.knee": -0.76047846441, "left.ankle.pitch": 0.40271996440, "left.ankle.roll": -0.03926641352,
      "right.hip.yaw": 0.29997696591, "right.hip.roll": 0.00392559378, "right.hip.pitch": 0.45168277568,
      "right.knee": -0.56783618332, "right.ankle.pitch": 0.11419055209, "right.ankle.roll": -0.01212950559,
    }};
  const gap = optimusKneeGap(), initialGap = gap(sample), dt = 1 / 30, spec = ARCHETYPE_CATALOG.optimus!;
  expect(initialGap).toBeCloseTo(0.0000116793, 9);
  for (const yawRate of [-0.6, -1, -1.5]) for (const forward of [0, 0.1, 0.3]) {
    const heading = sample.yaw + yawRate * dt / 2;
    const next = {...sample, x: sample.x + dt * forward * Math.cos(heading), y: sample.y + dt * forward * Math.sin(heading),
      yaw: sample.yaw + yawRate * dt, time: sample.time + dt * gaitGroundRate(spec, forward, yawRate) / spec.nominal_speed_mps};
    const solved = driveStance("optimus", sample, next, dt, false);
    let previousGap = initialGap;
    for (const f of [0.25, 0.5, 0.75, 1]) {
      const angles = Object.fromEntries(Object.entries(sample.angles).map(([name, old]) => [name, old + (solved[name]! - old) * f]));
      const distance = gap({...sample, time: sample.time + (next.time - sample.time) * f, angles});
      expect(distance).toBeGreaterThan(previousGap);
      previousGap = distance;
    }
    expect(previousGap).toBeGreaterThan(0.02);
  }
});

test("the Optimus hip-roll caps stay clear of the yaw motors during sideways steps in either direction", () => {
  const body = optimus(false), spec = ARCHETYPE_CATALOG.optimus!, root = new Matrix4();
  let motors: NonNullable<LegSample["angles"]> = {};
  const rig = frames({...body, links: body.links.map(link => ({...link,
    turn: link.turn && ((t: number) => motors[link.name] ?? link.turn!(t)),
  }))});
  const hips = ["left", "right"].map(side => {
    const roll = body.links.findIndex(l => l.name === side + ".hip.roll");
    const yaw = body.links.findIndex(l => l.name === side + ".hip.yaw");
    return {roll, yaw, cap: bodyLinkShapes(body.links[roll]!)[1]!, housing: bodyLinkShapes(body.links[yaw]!)[0]!};
  });
  const speed = 0.24, dt = 1/30;
  for (const direction of [-1, 1]) {
    let sample: LegSample = {x: 0, y: 0, z: 0, roll: 0, pitch: 0, yaw: 0, time: 0, blend: 1, brace: 0};
    const smallest = [Infinity, Infinity];
    for (let i = 0; i < 75; ++i) {
      const next = {...sample, y: sample.y + direction * speed * dt,
        time: sample.time + dt * speed / spec.nominal_speed_mps};
      motors = driveStance("optimus", sample, next, dt, false);
      sample = {...next, angles: motors};
      const world = rig.pose(sample.time, root);
      hips.forEach(({roll, yaw, cap, housing}, j) => {
        const gap = solidGap(cap, poseFromThreeMatrix(world[roll]!), housing, poseFromThreeMatrix(world[yaw]!)).gap;
        smallest[j] = Math.min(smallest[j]!, gap);
      });
    }
    for (const gap of smallest) {
      expect(gap).toBeGreaterThan(0.001);
      expect(gap).toBeLessThan(0.002);
    }
  }
});

for (const side of ["right", "left"] as const) test("the loaded Optimus clears its " + side + " free hand during a turning step", () => {
  // The trained board delivery at tick 5364 swung its right thigh into the little finger.
  // Reflect the same leg motors and gait phase for a tray carried in the other hand.
  const sign = side === "right" ? 1 : -1, other = side === "right" ? "left" : "right";
  const fleet = new CommissaryFleetController(BUILTIN_COMMISSARY, "service");
  const robot = fleet.snapshot().robots.find(r => r.archetype_id === "optimus")!, id = robot.id;
  Object.assign(robot.joints, {mech_clock_s: 58.75160063265 + (sign < 0 ? OPTIMUS_GAIT.period / 2 : 0),
    gait_phase: 369.14719386834 + (sign < 0 ? Math.PI : 0), gait_blend: 1, impact_brace: .28,
    waist_yaw_rad: sign * .1223003873});
  const cad = new KitchenCadFleet();
  cad.sync([robot], id, null, false);
  const rig = cad.visuals.get(id)!;
  const link = (name: string) => rig.posed.find(p => p.link.name === name)!;
  const thigh = link(side + ".hip.pitch"), finger = link(side + ".hand.little.pip");
  const waist = link("waist.pitch"), shoulder = link(side + ".shoulder.roll");
  const world = new SpatialContactWorld({skin_m: .0015, slideIterations: 0});
  world.registerAgent(articulatedRobotDef(id, rig.posed.map(p => p.link)));
  function surface(node: typeof thigh, index: number) {
    const part = node.link.parts.find(part => bodyLinkShapeIndices(node.link, p => p === part).includes(index))!;
    const vertices = solid(part.s, part.d).getAttribute("position"), local = ownPlace(part);
    const shape = bodyLinkShapes(node.link)[index]!;
    return {shape, minProjection(axis: Vector3) {
      const position = new Vector3(), transform = new Matrix4().multiplyMatrices(node.node.matrixWorld, local);
      let min = Infinity;
      for (let i = 0; i < vertices.count; i++) min = Math.min(min, position.fromBufferAttribute(vertices, i).applyMatrix4(transform).dot(axis));
      return min;
    }};
  }
  const shell = surface(thigh, 1), pad = surface(finger, 2);
  function pose(t: number, inward = 0) {
    const legs: Record<string, number> = {};
    for (const [name, yaw, roll, pitch, knee, anklePitch, ankleRoll] of [
      [side, -.486088, -.113761, .766818, -.798921, .097579, .113648],
      [other, .033862, .050153, .141185, -.631076, .489923, -.050152],
    ] as const) {
      legs[name + ".hip.yaw"] = sign * t * yaw;
      legs[name + ".hip.roll"] = sign * t * roll;
      legs[name + ".hip.pitch"] = pitch;
      legs[name + ".knee"] = knee;
      legs[name + ".ankle.pitch"] = anklePitch;
      legs[name + ".ankle.roll"] = sign * t * ankleRoll;
    }
    robot.joints.leg_angles_rad = legs;
    cad.sync([robot], id, null, false);
    // Keep a working lean within the waist motor range. Only the negative control
    // asks the free shoulder to roll back into the path of the advancing thigh.
    waist.node.quaternion.copy(waist.set).multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 0, 1), -.22));
    shoulder.node.quaternion.multiply(new Quaternion().setFromAxisAngle(new Vector3(1, 0, 0), sign * inward));
    rig.container.updateWorldMatrix(true, true);
    const frames = Object.fromEntries(rig.posed.map(p => [p.link.name, poseFromThreeMatrix(p.node.matrixWorld)]));
    const gap = solidGap(shell.shape, frames[thigh.link.name]!, pad.shape, frames[finger.link.name]!);
    const normal = new Vector3(gap.n[0], gap.n[2], -gap.n[1]);
    return {frames, root: poseFromThreeMatrix(rig.modelRoot.matrixWorld), gap: gap.gap,
      triangleGap: shell.minProjection(normal) + pad.minProjection(normal.negate())};
  }
  function sweep(from: ReturnType<typeof pose>, to: ReturnType<typeof pose>) {
    world.setAgentPose(id, from.root, from.frames);
    const links = Object.fromEntries(Object.entries(from.frames).map(([name, p]) => [name, {from: p, to: to.frames[name]!}]));
    return world.resolve([{id, root: {from: from.root, to: to.root}, links}]).agents.get(id)!;
  }
  let previous = pose(0), minimumGap = previous.gap, minimumTriangleGap = previous.triangleGap;
  for (let i = 1; i <= 32; i++) {
    const next = pose(i / 32);
    expect(sweep(previous, next).fraction).toBe(1);
    minimumGap = Math.min(minimumGap, next.gap);
    minimumTriangleGap = Math.min(minimumTriangleGap, next.triangleGap);
    previous = next;
  }
  expect(minimumGap).toBeGreaterThan(.025);
  expect(minimumTriangleGap).toBeGreaterThan(.025);
  expect(pose(1, .18).gap).toBeLessThan(-.015);
  let arrest = false;
  for (let i = 1; i <= 18; i++) {
    const step = pose(1, i * .01), move = sweep(previous, step);
    if (move.fraction < 1) {
      expect(i).toBeGreaterThan(1);
      expect(move.contacts.some(c => [c.a.link, c.b.link].includes(thigh.link.name) &&
        [c.a.link, c.b.link].some(l => l?.startsWith(side + ".hand.")))).toBe(true);
      expect(sweep(previous, pose(1, (i - 2) * .01)).fraction).toBe(1);
      arrest = true;
      break;
    }
    previous = step;
  }
  expect(arrest).toBe(true);
}, 30000);

function maneuver(kind: "optimus" | "g1", wet: boolean) {
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
  const id = kind + "-01";
  for (const other of [...fleet.robots]) if (other.id !== id) fleet.removeRobot(other.id);
  const robot = fleet.robots[0]!;
  // The service map's actual spill covers this point. Point both robots across
  // the aisle so the maneuver requires a substantial, measured change of heading.
  robot.pose.t = [7.15, 8.2, 0];
  fleet.toggleHazard("wet_floor", wet);
  const dir = robot.yaw_rad + 1.2;
  fleet.setTaskPath(id, [[7.15 + 2.5 * Math.cos(dir), 8.2 + 2.5 * Math.sin(dir), 0]], "Cross aisle");
  const cad = new KitchenCadFleet(), straight = new KitchenCadFleet();
  const read = (source: KitchenCadFleet, r: RobotPacket, t: number) => {
    source.sync([r], id, null, false);
    source.sampleAcceptedSoles(t);
    return source.visuals.get(id)!.soles!.reading!;
  };
  const start = fleet.snapshot().robots[0]!;
  let previous = read(cad, start, 0), oldStraight = read(straight, start, 0);
  let old = start, dry = 0, nominal = 0, drySamples = 0, nominalSamples = 0;
  let saturated = 0, slipping = 0, swing = 0, maxLoss = 0, maxYawSpeed = 0, pinError = 0, limitError = 0, worstRate = 0;
  let openLoopChecks = 0, excessYaw = 0;
  for (let i = 1; i <= 100; i++) {
    const dt = 1 / 50, packet = fleet.step(dt, noPrediction), r = packet.robots[0]!;
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    const c = r.mechanics.contact, angles = r.joints.leg_angles_rad!;
    expect(Object.keys(angles).length).toBe(12);
    const soles = read(cad, r, i);
    // Same accepted chassis, phase, bend and bumper response. Remove only the
    // new commands to measure what the unsteered CAD gait would have done.
    const unsteered = read(straight, {...r, joints: {...r.joints, leg_angles_rad: undefined}}, i);
    const current = travel(previous, soles), original = travel(oldStraight, unsteered);
    if (c.slip_ratio < 1e-6 && Math.abs(r.velocity.angular_rps[2]) > 0.3) {
      dry += current.length; drySamples += current.points;
      nominal += original.length; nominalSamples += original.points;
    }
    if (c.slip_ratio > 0.05 && c.mu_floor <= WET_FLOOR_MU + 1e-6) {
      saturated += current.points; slipping += current.length;
      // Rejected traction must not be turned into a virtual welded foot. These
      // real hip-yaw motors may move only through the remaining authored increment.
      if (old.joints.leg_angles_rad) for (const {link} of cad.visuals.get(id)!.posed.filter(p => p.link.name.endsWith(".hip.yaw"))) {
        const commanded = (p: RobotPacket) => {
          const blend = p.joints.gait_blend ?? Math.min(1, p.velocity.speed_mps / 0.14);
          return link.turn!(0) * (1 - blend) + link.turn!(p.joints.mech_clock_s) * blend;
        };
        const turn = angles[link.name]! - old.joints.leg_angles_rad[link.name]!;
        excessYaw = Math.max(excessYaw, Math.abs(turn) - Math.abs(commanded(r) - commanded(old)));
        openLoopChecks++;
      }
    }
    maxLoss = Math.max(c.slip_ratio, maxLoss);
    maxYawSpeed = Math.max(maxYawSpeed, Math.abs(r.velocity.angular_rps[2]));
    swing = Math.max(swing, soles.left.floorGapM, soles.right.floorGapM);
    if (kind === "optimus") for (const side of ["left", "right"] as const) pinError = Math.max(pinError, motorPins(cad.visuals.get(id)!, side));
    if (kind === "g1") for (const joint of limits) {
      const urdf = joint.sign * angles[joint.name]!;
      limitError = Math.max(limitError, joint.lower - urdf, urdf - joint.upper);
      if (old.joints.leg_angles_rad) worstRate = Math.max(worstRate, Math.abs(angles[joint.name]! - old.joints.leg_angles_rad[joint.name]!) / (dt * joint.velocity));
    }
    previous = soles; oldStraight = unsteered; old = r;
  }
  cad.sync([], "", null, false);
  straight.sync([], "", null, false);
  return {dry, nominal, drySamples, nominalSamples, saturated, slipping, swing, maxLoss, maxYawSpeed, pinError, limitError, worstRate, openLoopChecks, excessYaw};
}

for (const kind of ["g1", "optimus"] as const) {
  test(kind + " engages its gait progressively on a loaded dock withdrawal", () => {
    const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
    const carrier = fleet.robots.find(r => r.archetype_id === kind)!;
    for (const other of [...fleet.robots]) if (other !== carrier) fleet.removeRobot(other.id);
    const [x, y] = carrier.pose.t, yaw = carrier.yaw_rad, dt = 1 / 30;
    const back = [-Math.cos(yaw), -Math.sin(yaw)] as const;
    fleet.setPayload(carrier.id, 3.2, [0.42, 0.08, 1.03]);
    fleet.setTaskPath(carrier.id, [[x + 0.55 * back[0], y + 0.55 * back[1], 0]], "Withdraw loaded tray",
      {yaw, toleranceM: 0.035, faceDockOnApproach: true});
    const period = ARCHETYPE_CATALOG[kind]!.gait_period_s!;
    let prior = 0, peakSlip = 0, reverseM = 0, engagedUnderAcceleration = false, reachedFullGait = false;
    for (let i = 0; i < 60; i++) {
      const packet = fleet.step(dt, noPrediction), robot = packet.robots[0]!;
      expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
      const blend = robot.joints.gait_blend ?? Math.min(1, robot.velocity.speed_mps / 0.14);
      expect(Math.abs(blend - prior)).toBeLessThanOrEqual(dt * Math.PI / period + 1e-10);
      engagedUnderAcceleration ||= robot.velocity.linear_mps[0] < -0.14 && blend < 0.5;
      reachedFullGait ||= blend === 1;
      peakSlip = Math.max(peakSlip, robot.mechanics.contact.slip_ratio);
      reverseM = (robot.pose_blender_m.x - x) * back[0] + (robot.pose_blender_m.y - y) * back[1];
      prior = blend;
    }
    expect(engagedUnderAcceleration).toBe(true);
    // The loaded Gen 2 saturates on the first dry reverse step in the real cooler.
    if (kind === "optimus") expect(peakSlip).toBeGreaterThan(0.2);
    expect(reachedFullGait).toBe(true);
    expect(reverseM).toBeGreaterThan(0.4);
  });
  test(kind + " steers its actual planted shoes through a native turn while lifting the swing foot", () => {
    const r = maneuver(kind, false);
    expect(r.maxYawSpeed).toBeGreaterThan(1.3);
    expect(r.swing).toBeGreaterThan(0.035);
    expect(r.drySamples).toBeGreaterThan(20);
    expect(r.nominalSamples).toBeGreaterThan(20);
    expect(r.nominal).toBeGreaterThan(0.08);
    expect(r.dry / r.drySamples).toBeLessThan(0.15 * r.nominal / r.nominalSamples);
    if (kind === "optimus") expect(r.pinError).toBeLessThan(2e-7);
    else {
      expect(r.limitError).toBeLessThan(1e-8);
      expect(r.worstRate).toBeLessThanOrEqual(1.000001);
    }
  });
  test(kind + " preserves native traction clipping and measurable CAD travel on a real spill", () => {
    const r = maneuver(kind, true);
    expect(r.maxLoss).toBeGreaterThan(0.2);
    expect(r.saturated).toBeGreaterThan(4);
    expect(r.slipping).toBeGreaterThan(0.015);
    expect(r.openLoopChecks).toBeGreaterThan(4);
    expect(r.excessYaw).toBeLessThan(1e-9);
  });
}
