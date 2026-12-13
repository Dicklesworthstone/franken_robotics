import {beforeAll, expect, test} from "bun:test";
import {Group, Matrix4, Quaternion, Vector3} from "three";
import {makers, TROT, type Link, type Part} from "./figures/bodies";
import {frames} from "./figures/envelope";
import {QUAD_ARM, quadArmLinkAngle} from "./figures/quad-arm";
import {initKitchenWasm} from "./kitchen/badas_edge";
import {KitchenCadFleet} from "./kitchen/body_mesh";
import {ARCHETYPE_CATALOG, WET_FLOOR_MU} from "./kitchen/frankensim_physics";
import {BUILTIN_COMMISSARY, CommissaryFleetController} from "./kitchen/lie_fleet";
import {ServiceContacts} from "./kitchen/meal_contacts";
import {SOLE_FLOOR_MARGIN_M} from "./kitchen/sole_contact";
import {articulatedRobotDef, bodyLinkShapeIndices, bodyLinkShapes, planarPose, poseFromThreeMatrix, solidGap, SpatialContactWorld} from "./kitchen/spatial_contacts";
import {driveStance, nominalLegAngles, type LegSample} from "./kitchen/stance_drive";
import {quadStanceRig} from "./kitchen/quad_stance";

beforeAll(async () => { expect((await initKitchenWasm())?.WasmKitchenPhysics).toBeDefined(); });
const idle = {source: "idle", frame_seq: 0, collision_risk: 0, steering_rad: 0, accel_mps2: 0, speed_mps: 0, latency_ms: 0};
type Maneuver = "forward" | "reverse" | "turn" | "pivot" | "still" | "wet";
type Reading = {center: Vector3; rotation: Quaternion; gap: number};
const down = new Vector3(0, -1, 0);

test("all four knee conduits and thigh covers clear the moving metal through the CAD trot and the pantry turn", () => {
  const body = makers["quad-arm"]!(false), rig = frames(body), root = new Matrix4();
  const base = body.links[0]!, basePose = poseFromThreeMatrix(root);
  const part = (link: Link, select: (p: Part) => boolean) => {
    const indices = bodyLinkShapeIndices(link, select);
    expect(indices).toHaveLength(1);
    return bodyLinkShapes(link)[indices[0]!]!;
  };
  const flank = part(base, p => p.s === "box" && p.m === "shell" && p.p[0] === 0);
  const hips = body.links.filter(l => l.name.endsWith(".hip"));
  expect(hips).toHaveLength(4);
  for (const hip of hips) {
    const thigh = body.links.find(l => l.parent === body.links.indexOf(hip))!;
    const shank = body.links.find(l => l.parent === body.links.indexOf(thigh))!;
    const bracket = part(hip, p => p.s === "box"), hipMetal = bodyLinkShapes(hip);
    const cover = part(thigh, p => p.s === "box" && p.m === "shell");
    const cable = part(thigh, p => p.s === "cap"), calf = part(shank, p => p.s === "cyl" && p.d[0] !== p.d[2]);
    const pitchDrum = part(thigh, p => p.s === "cyl" && p.m === "dark");
    const kneeDrum = part(shank, p => p.s === "cyl" && p.m === "steel");
    if (cable.kind !== "capsule") throw Error("expected the drawn round knee conduit");
    expect(cable.r).toBeCloseTo(0.008, 8);
    expect(new Vector3(...cable.a).distanceTo(new Vector3(...cable.b))).toBeGreaterThan(0.19);
    // Both ends of the cover still meet the drums, and the swing bracket still spans both drives.
    const h0 = basePose, t0 = poseFromThreeMatrix(new Matrix4().makeTranslation(...thigh.at));
    const s0 = poseFromThreeMatrix(new Matrix4().makeTranslation(...thigh.at).multiply(new Matrix4().makeTranslation(...shank.at)));
    expect(solidGap(cover, t0, pitchDrum, t0).gap).toBeCloseTo(-0.005, 5);
    expect(solidGap(cover, t0, kneeDrum, s0).gap).toBeCloseTo(-0.005, 5);
    expect(solidGap(bracket, h0, hipMetal[0]!, h0).gap).toBeLessThan(-0.01);
    expect(solidGap(bracket, h0, pitchDrum, t0).gap).toBeLessThan(-0.01);
    let cableGap = Infinity, coverHipGap = Infinity, coverCalfGap = Infinity, flankGap = Infinity;
    for (let step = 0; step <= 96; ++step) {
      const poses = rig.pose(TROT.period * step / 96, root);
      const [h, t, s] = [hip, thigh, shank].map(l => poseFromThreeMatrix(poses[body.links.indexOf(l)]!));
      for (const metal of hipMetal) {
        cableGap = Math.min(cableGap, solidGap(cable, t!, metal, h!).gap);
        coverHipGap = Math.min(coverHipGap, solidGap(cover, t!, metal, h!).gap);
      }
      coverCalfGap = Math.min(coverCalfGap, solidGap(cover, t!, calf, s!).gap);
      // Move the roll output about its real chassis mounting axis in both directions.
      const roll = (step / 96 - 0.5) * 0.8;
      const turned = poseFromThreeMatrix(new Matrix4().makeRotationX(roll).setPosition(...hip.at));
      flankGap = Math.min(flankGap, solidGap(bracket, turned, flank, basePose).gap);
    }
    expect(cableGap).toBeGreaterThan(0.032);
    expect(coverHipGap).toBeGreaterThan(0.007);
    expect(coverCalfGap).toBeGreaterThan(0.005);
    expect(flankGap).toBeGreaterThan(0.009);
  }
});

// Compare the same rubber material at the two ends of the solver step. A
// rotating spherical paw can translate horizontally while rolling without slip.
function tangentialTravel(a: Reading, b: Reading, radius: number) {
  const material = down.clone().applyQuaternion(a.rotation.clone().invert())
    .add(down.clone().applyQuaternion(b.rotation.clone().invert())).normalize().multiplyScalar(radius);
  const before = material.clone().applyQuaternion(a.rotation).add(a.center);
  const after = material.applyQuaternion(b.rotation).add(b.center);
  return Math.hypot(after.x - before.x, after.z - before.z);
}

function maneuver(mode: Maneuver, turnSign = 1) {
  const fleet = new CommissaryFleetController({...BUILTIN_COMMISSARY, static_aabbs: []}, "service");
  const dog = fleet.robots.find(r => r.archetype_id === "quad-arm")!, id = dog.id;
  for (const peer of [...fleet.robots]) if (peer !== dog) fleet.removeRobot(peer.id);
  // The opposite turn needs 2 m on the side facing the room's south wall.
  if (turnSign < 0) dog.pose.t = [dog.pose.t[0], dog.pose.t[1] + 3, dog.pose.t[2]];
  if (mode === "wet") {
    // Centre all four native samples on the measured grease patch before the reverse.
    dog.pose.t = [7.35, 8.7, 0];
    fleet.toggleHazard("wet_floor", true);
  }
  const [x, y] = dog.pose.t, yaw = dog.yaw_rad;
  const reverse = mode === "reverse" || mode === "wet";
  if (mode === "pivot") fleet.setTaskPath(id, [[x, y, 0]], "Turn at the shelf", {yaw: yaw + turnSign * 1.35, toleranceM: 0.035, faceDockOnApproach: true});
  else if (mode !== "still") {
    const direction = yaw + (reverse ? Math.PI : mode === "turn" ? turnSign * 1.5 : 0);
    fleet.setTaskPath(id, [[x + 2 * Math.cos(direction), y + 2 * Math.sin(direction), 0]], "Cross the aisle",
      reverse ? {yaw, toleranceM: 0.035, faceDockOnApproach: true} : undefined);
  }
  const cad = new KitchenCadFleet();
  const contacts = new ServiceContacts(new Group());
  fleet.setMotionAcceptance((from, to) => contacts.patrol(cad, from, to));
  cad.sync(fleet.snapshot().robots, id, null, false);
  const rig = cad.visuals.get(id)!;
  const paws = rig.posed.filter(p => p.link.name.endsWith(".shank")).map(shank => {
    const paw = shank.link.parts.find(p => p.s === "ball" && p.m === "rubber")!;
    const thigh = rig.posed[shank.link.parent]!;
    const eye = thigh.moving.find(p => p.part.s === "ball" && p.part.span)!.mesh;
    const pin = shank.node.worldToLocal(eye.getWorldPosition(new Vector3()));
    const read = (): Reading => {
      const center = shank.node.localToWorld(new Vector3(...paw.p));
      return {center, rotation: shank.node.getWorldQuaternion(new Quaternion()), gap: center.y - paw.d[0]};
    };
    return {shank, eye, pin, shapes: bodyLinkShapes(shank.link), radius: paw.d[0], read, prior: read(), continuous: 0};
  });
  expect(paws).toHaveLength(4);
  let longStance = 0, plantedCount = 0, lifted = 0, minGap = Infinity, wetCount = 0, wetTravel = 0, peakSlip = 0, pinError = 0;
  let maxGroundStep = 0, peakYaw = 0, rootDistance = 0, finalYaw = yaw, signedDistance = 0, oldX = x, oldY = y;
  let opposingShankGap = Infinity, clippedSteps = 0;
  for (let i = 1; i <= 94; i++) {
    const packet = fleet.step(1 / 32, idle), r = packet.robots[0]!;
    expect(packet.engine_backend).toBe("rust-wasm-delassus-frob-lie");
    // The twelve driven leg axes belong to this same four-legged CAD body.
    expect(Object.keys(r.joints.leg_angles_rad ?? {}).length).toBe(12);
    cad.sync([r], id, null, false);
    if (contacts.last!.agents.get(id)!.fraction < 1) clippedSteps++;
    const shanks = paws.map(p => poseFromThreeMatrix(p.shank.node.matrixWorld));
    for (const [i, a] of paws.entries()) for (const [j, b] of paws.entries()) {
      if (!a.shank.link.name.includes(".left.") || !b.shank.link.name.includes(".right.")) continue;
      for (const sa of a.shapes) for (const sb of b.shapes)
        opposingShankGap = Math.min(opposingShankGap, solidGap(sa, shanks[i]!, sb, shanks[j]!).gap);
    }
    const pos = r.pose_blender_m, contact = r.mechanics.contact;
    rootDistance += Math.hypot(pos.x - oldX, pos.y - oldY);
    signedDistance = (pos.x - x) * Math.cos(yaw) + (pos.y - y) * Math.sin(yaw);
    oldX = pos.x; oldY = pos.y; finalYaw = pos.yaw - yaw;
    peakYaw = Math.max(peakYaw, Math.abs(r.velocity.angular_rps[2]));
    peakSlip = Math.max(peakSlip, contact.slip_ratio);
    for (const p of paws) {
      const s = p.read();
      lifted = Math.max(lifted, s.gap); minGap = Math.min(minGap, s.gap);
      const travel = tangentialTravel(p.prior, s, p.radius);
      if (p.prior.gap < 0.008 && s.gap < 0.008 && contact.slip_ratio < 1e-6) {
        p.continuous += travel;
        longStance = Math.max(longStance, p.continuous);
        if (p.prior.gap <= SOLE_FLOOR_MARGIN_M && s.gap <= SOLE_FLOOR_MARGIN_M) {
          maxGroundStep = Math.max(maxGroundStep, travel);
          plantedCount++;
        }
      } else p.continuous = 0;
      if (contact.mu_floor <= WET_FLOOR_MU + 1e-6 && contact.slip_ratio > 0.05 &&
          p.prior.gap < 0.008 && s.gap < 0.008) { wetCount++; wetTravel += travel; }
      const rod = p.eye.getWorldPosition(new Vector3());
      pinError = Math.max(pinError, p.shank.node.localToWorld(p.pin.clone()).distanceTo(rod));
      p.prior = s;
    }
  }
  cad.sync([], "", null, false);
  return {longStance, plantedCount, lifted, minGap, wetCount, wetTravel, peakSlip, pinError, maxGroundStep,
    peakYaw, rootDistance, signedDistance, finalYaw, opposingShankGap, clippedSteps};
}

for (const mode of ["forward", "reverse", "turn", "pivot"] as const) {
  test("the arm-dog plants and lifts its four real paw spheres on a native " + mode + " maneuver", () => {
    expect(ARCHETYPE_CATALOG["quad-arm"]!.gait_period_s).toBe(TROT.period);
    expect(QUAD_ARM.cycle).toBeCloseTo(10 * TROT.period, 12);
    const r = maneuver(mode);
    expect(r.plantedCount).toBeGreaterThan(140);
    expect(r.clippedSteps).toBe(0);
    expect(r.opposingShankGap).toBeGreaterThan(0.005);
    // The moving turn briefly saturates the dry drive during acceleration.
    // Preserve that native result while checking only supported dry intervals above.
    if (mode === "turn") {
      expect(r.peakSlip).toBeGreaterThan(0.001);
      expect(r.peakSlip).toBeLessThan(0.01);
    } else expect(r.peakSlip).toBeLessThan(1e-6);
    expect(r.longStance).toBeLessThan(0.008);
    expect(r.maxGroundStep).toBeLessThan(0.002);
    expect(r.lifted).toBeGreaterThan(0.070);
    expect(r.minGap).toBeGreaterThan(-0.00001);
    expect(r.pinError).toBeLessThan(2e-7);
    if (mode === "pivot") expect(r.rootDistance).toBeLessThan(0.00001);
    else expect(r.rootDistance).toBeGreaterThan(1.4);
    if (mode === "turn" || mode === "pivot") {
      expect(r.finalYaw).toBeGreaterThan(1.2);
      expect(r.peakYaw).toBeGreaterThan(1.5);
    } else expect((mode === "reverse" ? -1 : 1) * r.signedDistance).toBeGreaterThan(1.4);
  });
}

test("the arm-dog turns and pivots to the right on planted paws without crossing the opposite shank", () => {
  for (const mode of ["turn", "pivot"] as const) {
    const r = maneuver(mode, -1);
    expect(r.finalYaw).toBeLessThan(-1.2);
    if (mode === "turn") expect(r.rootDistance).toBeGreaterThan(1.4);
    else expect(r.rootDistance).toBeLessThan(0.00001);
    expect(r.clippedSteps).toBe(0);
    expect(r.opposingShankGap).toBeGreaterThan(0.005);
    expect(r.plantedCount).toBeGreaterThan(140);
    expect(r.longStance).toBeLessThan(0.008);
    expect(r.maxGroundStep).toBeLessThan(0.002);
  }
});

test("the flying front paw clears its planted partner through the original three 32 Hz pantry docking steps", () => {
  // Chassis encoder readings and leg angles just before the two front paws met, 3.875 s from raw pantry dispatch.
  const sample = (x: number, y: number, z: number, yaw: number, roll: number, pitch: number, time: number): LegSample =>
    ({x, y, z, yaw, roll, pitch, time, blend: 1, brace: 0});
  const start = sample(10.34889411, .98204909, -.00023636, .29477938, -.00614358, .00751913, 5.17666820);
  let previous: LegSample & {angles: NonNullable<LegSample["angles"]>} = {...start, angles: {
    "fore.left.hip": -.43532819, "fore.left.thigh": .79807675, "fore.left.shank": -1.13682595,
    "fore.right.hip": .24359373, "fore.right.thigh": .94571607, "fore.right.shank": -1.64402834,
    "hind.left.hip": -.17572385, "hind.left.thigh": -.84585753, "hind.left.shank": 1.66569568,
    "hind.right.hip": .14258483, "hind.right.thigh": -.58758308, "hind.right.shank": 1.23855259,
  }};
  const nextPoses = [
    sample(10.35631838, .98993117, -.00023372, .35571217, -.00633586, .00405947, 5.20360676),
    sample(10.36392570, .99852591, -.00023542, .41664496, -.00656154, .00096443, 5.23054533),
    sample(10.37162567, 1.00787010, -.00024068, .47757774, -.00682664, -.00172820, 5.25748389),
  ];
  const body = makers["quad-arm"]!(false), motors = {...previous.angles};
  const links = body.links.map(l => l.name in motors ? {...l, turn: () => motors[l.name]!} : l);
  const model = frames({...body, links}), root = new Matrix4();
  const paw = (name: string) => {
    const index = links.findIndex(l => l.name === name);
    return {index, rubber: bodyLinkShapes(links[index]!).find(s => s.kind === "sphere")!};
  };
  const left = paw("fore.left.shank"), right = paw("fore.right.shank");
  const relativeLift = () => {
    const pose = model.pose(0, root);
    return new Vector3(...right.rubber.c).applyMatrix4(pose[right.index]!).y -
      new Vector3(...left.rubber.c).applyMatrix4(pose[left.index]!).y;
  };
  expect(relativeLift()).toBeGreaterThan(0.05);
  let minimumGap = Infinity;
  for (const next of nextPoses) {
    const driven = driveStance("quad-arm", previous, next, 1 / 32, false);
    for (let tick = 0; tick <= 16; tick++) {
      for (const [name, angle] of Object.entries(driven)) {
        const from = previous.angles[name]!;
        motors[name] = from + (angle - from) * tick / 16;
      }
      const pose = model.pose(0, root);
      minimumGap = Math.min(minimumGap, solidGap(left.rubber, poseFromThreeMatrix(pose[left.index]!),
        right.rubber, poseFromThreeMatrix(pose[right.index]!)).gap);
    }
    previous = {...next, angles: driven};
  }
  expect(minimumGap).toBeGreaterThan(0.003);
  expect(Math.abs(relativeLift())).toBeLessThan(0.005);
});

test("a settled parked arm-dog retains all four admitted material contacts", () => {
  const r = maneuver("still");
  expect(r.plantedCount).toBe(4 * 94);
  expect(r.longStance).toBeLessThan(1e-8);
  expect(r.maxGroundStep).toBeLessThan(1e-8);
  expect(r.rootDistance).toBeLessThan(1e-8);
  expect(r.pinError).toBeLessThan(2e-7);
});

function pawSweep(initial: Record<string, number>, arm: readonly number[], aperture: number) {
  const body = makers["quad-arm"]!(false), motors = {...initial};
  for (const link of body.links) {
    const position = quadArmLinkAngle(link.name, arm, aperture);
    if (position !== undefined) motors[link.name] = position;
  }
  const model = frames({...body, links: body.links.map(l => l.name in motors ? {...l, turn: () => motors[l.name]!} : l)});
  const pose = (q: Record<string, number>) => {
    Object.assign(motors, q);
    const matrices = model.pose(0, new Matrix4());
    return Object.fromEntries(body.links.map((l, i) => [l.name, poseFromThreeMatrix(matrices[i]!)]));
  };
  const id = "quad-arm-01", root = planarPose(0, 0, 0), from = pose(initial);
  const world = new SpatialContactWorld();
  world.registerAgent(articulatedRobotDef(id, body.links));
  const sweep = (q: Record<string, number>) => {
    world.setAgentPose(id, root, from);
    const to = pose(q), links = Object.fromEntries(body.links.map(l => [l.name, {from: from[l.name]!, to: to[l.name]!}]));
    return world.resolve([{id, root: {from: root, to: root}, links}]).agents.get(id)!;
  };
  const shapes = (name: string) => bodyLinkShapes(body.links.find(l => l.name === name)!);
  return {body, pose, sweep, from, shapes};
}

test("the loaded arm-dog parts its front paw from the opposite ankle collar on the dry delivery turn", () => {
  // Seed 9, 32 Hz. The rubber centres still clear one another at the rejected step.
  const dt = 1 / 32, initial: Record<string, number> = {
    "fore.left.hip": -.230293340127266, "fore.left.thigh": .632102309317785, "fore.left.shank": -1.326214227743208,
    "fore.right.hip": .563278243237922, "fore.right.thigh": .687981566407483, "fore.right.shank": -1.177807869042244,
    "hind.left.hip": .239714944760613, "hind.left.thigh": -.699448833678425, "hind.left.shank": 1.166807372818667,
    "hind.right.hip": -.180805263006447, "hind.right.thigh": -.576696970724895, "hind.right.shank": 1.164474971945907,
  };
  const read = {x: 13.46481310324, y: 9.10242571889, z: -.00013104544, yaw: .00586646688,
    roll: -.00565894411, pitch: -.00257931885, time: 60.81740357069, blend: 1, brace: 0, angles: initial};
  const next = {x: 13.46646889160, y: 9.10642880920, z: -.00013135033, yaw: .00580262034,
    roll: -.00786036409, pitch: -.00346065025, time: 60.82547728125, blend: 1, brace: 0};
  const rejected = {"fore.left.hip": -.226990386074, "fore.left.thigh": .635875502640,
    "fore.left.shank": -1.317819837307, "fore.right.hip": .559478311080,
    "fore.right.thigh": .601931864066, "fore.right.shank": -1.207502729555,
    "hind.left.hip": .235915012602, "hind.left.thigh": -.794443779429, "hind.left.shank": 1.198383447587,
    "hind.right.hip": -.177005330848, "hind.right.thigh": -.560921968628, "hind.right.shank": 1.173214981393};
  const {pose, sweep, from, shapes} = pawSweep(initial, [-.00081857, 2.01119032, -1.84352607, 0, -.16766426, 0], .14373086);
  const left = shapes("fore.left.shank"), rubber = shapes("fore.right.shank")[2]!;
  const gap = (p: ReturnType<typeof pose>, shape: number) =>
    solidGap(left[shape]!, p["fore.left.shank"]!, rubber, p["fore.right.shank"]!).gap;
  expect(gap(from, 2)).toBeGreaterThan(SOLE_FLOOR_MARGIN_M);
  expect(gap(from, 3)).toBeCloseTo(0, 8);
  const stopped = sweep(rejected);
  expect(stopped.fraction).toBeLessThan(.001);
  expect(stopped.contacts.some(c => c.a.link === "fore.left.shank" && c.a.shape === 3 &&
    c.b.link === "fore.right.shank" && c.b.shape === 2)).toBe(true);
  const corrected = driveStance("quad-arm", read, next, dt, true);
  expect(sweep(corrected).fraction).toBe(1);
  expect(gap(pose(corrected), 3)).toBeGreaterThan(.0001);
  for (const leg of quadStanceRig().legs) leg.joints.forEach((joint, i) => {
    const delta = corrected[joint.name]! - initial[joint.name]!;
    expect(Math.abs(delta)).toBeLessThanOrEqual(leg.jointRates[i]! * dt + 1e-8);
  });
});

// Accepted encoders and the corresponding rejected motor requests after unloading
// dry pasta. The first contact was the steel collar at 132.40625 s. At 200.125 s
// the two rubber spheres were touching and the body stayed there beyond 594 s.
for (const sample of [{
  surface: "front ankle collar", shape: 3, refusedDepthM: .008,
  read: {x: 13.1658661876, y: 9.3958634001, z: -.0058584210, yaw: -.4120320738,
    roll: -.0130556303, pitch: -.0133598193, time: 62.8706572811, brace: .2799707745, blend: 1},
  next: {x: 13.1698607805, y: 9.3906358258, z: -.0081023586, yaw: -.4179332713,
    roll: -.0134872607, pitch: -.0302756455, time: 62.8792412034, brace: .2356337814, blend: 1},
  arm: [.16988914, 1.94320100, -2.34320100, .10038903, .4, .15444467], aperture: .22972427,
  motors: [
    ["fore.left", [.082841885459538, .041332708946435, -1.188958169649681], [.083727214301449, .030187034968061, -1.196306144322037]],
    ["fore.right", [-.004639619728251, 1.257746911625692, -1.360246114451841], [-.003754290886340, 1.238774580871354, -1.316029161026508]],
    ["hind.left", [-.003337004190570, .115001513609812, 1.291923277183092], [-.002451675348659, .139977652049621, 1.248575381563619]],
    ["hind.right", [-.149603329713167, -.953809754381347, 1.198531135008111], [-.148718000871256, -.971637499219752, 1.204571920616212]],
  ],
}, {
  surface: "front rubber paw", shape: 2, refusedDepthM: .00015,
  read: {x: 13.1659222896, y: 9.3950544934, z: -.0066736429, yaw: -.4119295849,
    roll: -.0095963635, pitch: -.0320358933, time: 62.8706572811, brace: .2682881163, blend: 1},
  next: {x: 13.1696273564, y: 9.3903548181, z: -.0178490576, yaw: -.4159623441,
    roll: .0156724824, pitch: -.0835942687, time: 62.8790963981, brace: .2239511232, blend: 1},
  arm: [.16988994, 1.94319910, -2.34319910, .10038951, .4, .15444540], aperture: .22972562,
  motors: [
    ["fore.left", [.083125167464678, .058272218902638, -1.187784678955821], [.083711889787917, .030379238504041, -1.196189505488101]],
    ["fore.right", [-.004356337723111, 1.230192305644844, -1.353927117576200], [-.003769615399872, 1.239131367626404, -1.316745707101525]],
    ["hind.left", [-.003053722185430, .093646649929612, 1.285943347630400], [-.002466999862192, .139622668479742, 1.249276430598579]],
    ["hind.right", [-.149320047708027, -.935479196252153, 1.196957822857044], [-.148733325384789, -.971340206369375, 1.204477700723909]],
  ],
}] as const) test("the arm-dog recovers its rear rubber paw from the " + sample.surface + " after braking at the range", () => {
  const dt = 1 / 32, initial: Record<string, number> = {}, rejected: Record<string, number> = {};
  for (const [leg, read, command] of sample.motors) {
    for (const [axis, name] of ["hip", "thigh", "shank"].entries()) {
      initial[leg + "." + name] = read[axis]!;
      rejected[leg + "." + name] = command[axis]!;
    }
  }
  const previous: LegSample = {...sample.read, angles: initial};
  const {body, pose, sweep, from, shapes} = pawSweep(initial, sample.arm, sample.aperture);
  const hind = "hind.left.shank", fore = "fore.left.shank";
  const rearPaw = shapes(hind)[2]!, frontPaw = shapes(fore)[2]!, collar = shapes(fore)[3]!;
  if (rearPaw.kind !== "sphere" || frontPaw.kind !== "sphere" || collar.kind !== "cylinder") throw Error("missing ankle solids");
  const contacted = sample.shape === 3 ? collar : frontPaw;
  const stopped = sweep(rejected);
  expect(stopped.fraction).toBeLessThan(.001);
  expect(stopped.contacts.some(c => c.a.link === hind && c.a.shape === 2 && c.b.link === fore && c.b.shape === sample.shape)).toBe(true);
  expect(solidGap(rearPaw, from[hind]!, contacted, from[fore]!).gap).toBeCloseTo(0, 8);
  const bad = pose(rejected);
  expect(solidGap(rearPaw, bad[hind]!, contacted, bad[fore]!).gap).toBeLessThan(-sample.refusedDepthM);
  const corrected = driveStance("quad-arm", previous, sample.next, dt, true);
  expect(sweep(corrected).fraction).toBe(1);
  const end = pose(corrected);
  for (const other of [frontPaw, collar]) {
    expect(solidGap(rearPaw, end[hind]!, other, end[fore]!).gap).toBeGreaterThan(rearPaw.r);
  }
  if (sample.shape === 2) {
    // These simultaneous motor demands leave clear endpoints; the path first
    // drives the paw centres together. The continuous sweep must refuse it.
    const together = {...corrected, "hind.left.hip": -.0059194574, "hind.left.thigh": -.1569208832, "hind.left.shank": 1.3091725897};
    const open = pose(together);
    expect(solidGap(rearPaw, open[hind]!, frontPaw, open[fore]!).gap).toBeGreaterThan(2 * rearPaw.r);
    expect(sweep(together).fraction).toBeLessThan(.001);
  }
  for (const l of body.links.filter(l => l.name in initial)) {
    const sample = TROT.period / 256;
    let topSpeed = 0;
    for (let i = 0; i < 256; ++i) topSpeed = Math.max(topSpeed, Math.abs(l.turn!((i + 1) * sample) - l.turn!(i * sample)) / sample);
    expect(Math.abs(corrected[l.name]! - initial[l.name]!)).toBeLessThanOrEqual(topSpeed * dt + 1e-8);
  }
});

test("a traction-limited arm-dog driven backwards on the real spill slides tangentially but supports its paws", () => {
  const r = maneuver("wet");
  expect(r.peakSlip).toBeGreaterThan(0.2);
  expect(r.wetCount).toBeGreaterThan(8);
  expect(r.wetTravel).toBeGreaterThan(0.025);
  expect(r.signedDistance).toBeLessThan(-1.3);
  expect(r.minGap).toBeGreaterThan(-0.00001);
  expect(r.pinError).toBeLessThan(2e-7);
});

test.each([30, 32] as const)("driveStance unloads and retracts only the contacted arm-dog leg along its 3D normal at %i Hz (frob-pk0ho)", (hz) => {
  const dt = 1 / hz;
  const {body, legs} = quadStanceRig();
  const foreLeg = legs.find(l => l.joints[0]!.name === "fore.right.hip")!;
  const stanceTime = ((0.15 - foreLeg.phase + 1) % 1) * TROT.period;
  const baseSample = {x: 13.34, y: 7.50, z: 0, yaw: 1.601, roll: 0, pitch: 0, time: stanceTime, blend: 1, brace: 0};
  const initial = nominalLegAngles("quad-arm", baseSample);
  const previous: LegSample = {...baseSample, angles: initial};
  const next: LegSample = {...baseSample, y: baseSample.y - 0.015, time: baseSample.time + dt};
  const normal: readonly [number, number, number] = [0.123, -0.869, 0.480];

  const plain = driveStance("quad-arm", previous, next, dt, false);
  const relieved = driveStance("quad-arm", previous, next, dt, false, {leg: "fore.right", normal});
  const downward = driveStance("quad-arm", previous, next, dt, false, {leg: "fore.right", normal: [0, -0.5, -0.866]});

  for (const leg of legs) {
    if (leg.joints[0]!.name === "fore.right.hip") continue;
    for (const j of leg.joints) {
      expect(relieved[j.name]).toBeCloseTo(plain[j.name]!, 12);
    }
  }

  const rootMat = (s: LegSample) => new Matrix4().makeRotationY(s.yaw).setPosition(s.x, s.z, -s.y);
  const pawWorld = (s: LegSample, q: Record<string, number>, legName: string) => {
    const model = frames({...body, links: body.links.map(l => l.name in q ? {...l, turn: () => q[l.name]!} : l)});
    const mats = model.pose(s.time, rootMat(s));
    const idx = body.links.findIndex(l => l.name === legName + ".shank");
    const paw = body.links[idx]!.parts.find(p => p.s === "ball" && p.m === "rubber")!;
    return {center: new Vector3(...paw.p).applyMatrix4(mats[idx]!), radius: paw.d[0], pose: poseFromThreeMatrix(mats[idx]!)};
  };

  const pOld = pawWorld(previous, initial, "fore.right");
  const pPlain = pawWorld(next, plain, "fore.right");
  const pRel = pawWorld(next, relieved, "fore.right");
  const pDown = pawWorld(next, downward, "fore.right");
  const nThree = new Vector3(normal[0], normal[2], -normal[1]).normalize();

  expect(pPlain.center.y - pPlain.radius).toBeLessThan(0.002);
  expect(pRel.center.y - pRel.radius).toBeGreaterThan(SOLE_FLOOR_MARGIN_M + 0.005);
  const relAlong = pRel.center.clone().sub(pOld.center).dot(nThree);
  const plainAlong = pPlain.center.clone().sub(pOld.center).dot(nThree);
  expect(relAlong).toBeGreaterThan(0.015);
  expect(plainAlong).toBeLessThan(0.004);
  expect(relAlong).toBeGreaterThan(plainAlong + 0.012);
  expect(pDown.center.y - pDown.radius).toBeGreaterThanOrEqual(SOLE_FLOOR_MARGIN_M);

  expect(relieved["fore.right.shank"]!).toBeGreaterThanOrEqual(foreLeg.kneeMin - 1e-9);
  expect(relieved["fore.right.shank"]!).toBeLessThanOrEqual(foreLeg.kneeMax + 1e-9);
  for (const j of foreLeg.joints) {
    expect(Math.abs(relieved[j.name]! - initial[j.name]!)).toBeLessThanOrEqual(foreLeg.rate * dt + 1e-8);
  }
  for (const name of ["fore.left", "fore.right", "hind.left", "hind.right"]) {
    const pw = pawWorld(next, relieved, name);
    expect(pw.center.y - pw.radius).toBeGreaterThanOrEqual(-1e-5);
  }
  const fl = pawWorld(next, relieved, "fore.left");
  expect(fl.center.distanceTo(pRel.center) - fl.radius - pRel.radius).toBeGreaterThan(0.005);
});
