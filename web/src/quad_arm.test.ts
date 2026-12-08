import { expect, test } from "bun:test";
import { Matrix4, Mesh, Quaternion, Raycaster, Vector3 } from "three";
import { archetypes, roster } from "./figures/archetypes";
import { makers, type V3 } from "./figures/bodies";
import { frames, ownPlace } from "./figures/envelope";
import { QUAD_ARM, QUAD_ARM_JOINTS, quadArmCommand, quadArmGripLocal, quadArmLinkAngle, quadArmOpeningForHandle, quadArmReach } from "./figures/quad-arm";
import { solid } from "./figures/three-kit";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { ARCHETYPE_CATALOG, ARCHETYPE_LIST } from "./kitchen/frankensim_physics";
import { CommissaryFleetController } from "./kitchen/lie_fleet";
import { quadArmHull } from "./kitchen/quad_arm_hull";
import { articulatedRobotDef, planarPose, poseFromThreeMatrix, solidGap, SpatialContactWorld, type SolidShape } from "./kitchen/spatial_contacts";
import { kitchenRobotBody } from "./kitchen/contact_footprints";

test("the machined jaw clears the wrist through its pantry opening and stops at the real cowl", () => {
  const dog = kitchenRobotBody("quad-arm"), id = "quad-arm-01", jaw = "arm.jaw", wrist = "arm.wrist.pitch";
  const jawIdx = dog.links.findIndex(l => l.name === jaw), wristIdx = dog.links.findIndex(l => l.name === wrist);
  const cowl = dog.links[wristIdx]!.parts.find(p => p.s === "cap" && p.m === "amber")!;
  // Each of these two original surfaces is convex, so its rendered vertices bound its exact triangle solid.
  const drawn = (part: typeof cowl): SolidShape => {
    const position = solid(part.s, part.d).getAttribute("position"), placement = ownPlace(part);
    const points = Array.from({length: position.count}, (_, i) =>
      new Vector3().fromBufferAttribute(position, i).applyMatrix4(placement).toArray() as V3);
    return {kind: "hull", points};
  };
  const drawnJaw = drawn(dog.links[jawIdx]!.parts[0]!), drawnCowl = drawn(cowl);
  const definition = articulatedRobotDef(id, dog.links), world = new SpatialContactWorld(), root = planarPose(0, 0, 0);
  const jawBar = definition.links.find(l => l.id === jaw)!.shapes[0]!;
  const wristCowl = definition.links.find(l => l.id === wrist)!.shapes.find(s => s.kind === "capsule")!;
  world.registerAgent(definition);
  const patrol = quadArmCommand(QUAD_ARM.cycle / 2);
  let opening = quadArmOpeningForHandle(.030);
  const rig = frames({...dog, links: dog.links.map(link => {
    const turn = link.turn;
    return turn ? {...link, turn: () => quadArmLinkAngle(link.name, patrol.angles, opening) ?? turn(0)} : link;
  })});
  function pose() {
    const matrices = rig.pose(0, new Matrix4());
    return Object.fromEntries(dog.links.map((link, i) => [link.name, poseFromThreeMatrix(matrices[i]!)]));
  }
  let held = pose();
  world.setAgentPose(id, root, held);
  function drive(target: number) {
    // At 32 Hz this is at most 0.63 rad/s of actual jaw travel.
    const start = opening, count = Math.ceil(Math.abs(target - start) * Math.PI / 2 / .0196);
    for (let i = 1; i <= count; i++) {
      const before = opening;
      opening = start + (target - start) * i / count;
      const next = pose(), links = Object.fromEntries(Object.entries(held).map(([name, from]) => [name, {from, to: next[name]!}]));
      const accepted = world.resolve([{id, root: {from: root, to: root}, links}]).agents.get(id)!;
      opening = before + (opening - before) * accepted.fraction;
      held = pose();
      if (accepted.fraction < 1) return accepted.contacts;
    }
    return [];
  }
  expect(drive(patrol.opening)).toEqual([]);
  const actual = solidGap(drawnJaw, held[jaw]!, drawnCowl, held[wrist]!).gap;
  const registered = solidGap(jawBar, held[jaw]!, wristCowl, held[wrist]!).gap;
  expect(actual).toBeGreaterThan(.002);
  expect(registered).toBeGreaterThan(.0019);
  expect(registered).toBeLessThanOrEqual(actual);
  const stops = drive(1);
  expect(stops.some(hit => hit.a.link === jaw && hit.b.link === wrist || hit.a.link === wrist && hit.b.link === jaw)).toBe(true);
  expect(opening).toBeGreaterThan(.94);
  expect(opening).toBeLessThan(.97);
  expect(solidGap(drawnJaw, held[jaw]!, drawnCowl, held[wrist]!).gap).toBeGreaterThan(0);
  const stop = opening;
  opening = 1;
  const unguarded = pose();
  expect(solidGap(drawnJaw, unguarded[jaw]!, drawnCowl, unguarded[wrist]!).gap).toBeLessThan(-.0004);
  opening = stop;
  expect(drive(patrol.opening)).toEqual([]);
  expect(opening).toBeCloseTo(patrol.opening, 12);
});

const body = makers["quad-arm"]!();
const plain = makers["quad-mammal"]!();
const spec = ARCHETYPE_CATALOG["quad-arm"]!;
const linkIndex = (name: string) => body.links.findIndex(l => l.name === name);
const position = (m: Matrix4) => new Vector3().setFromMatrixPosition(m);

test("both selectors offer the arm-equipped trotter alongside the original 18 chassis", () => {
  expect(archetypes).toHaveLength(18);
  expect(ARCHETYPE_LIST.map(a => a.id)).toEqual(roster.map(a => a.id));
  expect(roster.find(a => a.id === "quad-arm")).toMatchObject({ name: "Robot dog with arm", of: "quad-mammal", dof: 19 });
  expect(spec.motionClass).toBe("legged");
  expect(ARCHETYPE_CATALOG["quad-mammal"]!.dof).toBe(12);
  expect(body.links.filter(l => l.joint !== "fixed" && l.joint !== "free" && !l.passive)).toHaveLength(19);
  for (const [i, link] of plain.links.entries()) {
    const same = body.links[i]!;
    expect([same.name, same.parent, same.joint, same.at]).toEqual([link.name, link.parent, link.joint, link.at]);
    for (const t of [0, 0.17, 0.44, 0.91]) expect(same.turn?.(t)).toBe(link.turn?.(t));
  }
  expect(QUAD_ARM.massKg - QUAD_ARM.armMassKg).toBe(ARCHETYPE_CATALOG["quad-mammal"]!.mass_kg);
  expect(spec.mass_kg).toBe(QUAD_ARM.massKg);
  expect(QUAD_ARM.upperM + QUAD_ARM.foreM + QUAD_ARM.wristM + QUAD_ARM.fingerM).toBeCloseTo(0.98407, 8);
  expect(spec.hull_half_len_m).toBeGreaterThan(ARCHETYPE_CATALOG["quad-mammal"]!.hull_half_len_m);
  expect(spec.height_m).toBeGreaterThan(ARCHETYPE_CATALOG["quad-mammal"]!.height_m);
});

test("six independent axes, a moving upper jaw and a fixed lower jaw place the grip at the actual rubber faces", () => {
  const posed = frames(body);
  const world = new Matrix4().makeRotationY(0.94);
  world.setPosition(2, 0.8, -3);
  const fixed = linkIndex(QUAD_ARM.fixedPad);
  const moving = linkIndex(QUAD_ARM.movingPad);
  expect(body.links[fixed]!.parts[0]!.m).toBe("rubber");
  expect(body.links[moving]!.parts[0]!.d[0]).toBe(QUAD_ARM.jawDepthM);
  for (const j of QUAD_ARM_JOINTS) expect(body.links[linkIndex(j.name)]!.joint).toBe(j.axis);
  for (let step = 0; step < 64; step++) {
    const t = step / 64 * QUAD_ARM.cycle;
    const links = posed.pose(t, world);
    const command = quadArmCommand(t);
    const a = position(links[fixed]!);
    const b = position(links[moving]!);
    const requestedGap = 0.020 + 0.050 * (1 - Math.cos(t * 2 * Math.PI / QUAD_ARM.cycle));
    expect(a.distanceTo(b)).toBeCloseTo(requestedGap, 10);
    const predicted = new Vector3(...quadArmGripLocal(command.angles, command.opening)).applyMatrix4(links[0]!);
    expect(predicted.distanceTo(a.lerp(b, 0.5))).toBeLessThan(1e-11);
  }
});

test("reachable tote handles solve at loading, carrying and unloading height with either jaw opening", () => {
  const targets: V3[] = [[0.70,-0.04,-0.08], [0.49,0.32,0], [0.60,0.40,0.15], [0.67,0.50,-0.14]];
  for (const target of targets) {
    for (const opening of [0, quadArmOpeningForHandle(0.024), 0.8]) {
      const command = quadArmReach(target, opening);
      expect(command).not.toBeNull();
      expect(new Vector3(...quadArmGripLocal(command!.angles, opening)).distanceTo(new Vector3(...target))).toBeLessThan(1e-10);
    }
  }
  expect(quadArmReach([1.65, 0.2, 0], 0)).toBeNull();
  expect(quadArmReach([0.0, 1.6, 0.0], 0.5)).toBeNull();
});

test("fully extended and sideways commands expand the collision hull beyond the stowed hull", () => {
  const extended = [0, 0, 0, 0, 0, 0];
  const forward = quadArmHull(extended, 0);
  const side = quadArmHull([Math.PI / 2, ...extended.slice(1)], 0);
  const stowed = quadArmHull(quadArmCommand(0).angles, 0);
  expect(forward.halfLen).toBeGreaterThan(1.0);
  expect(forward.halfLen - stowed.halfLen).toBeGreaterThan(0.20);
  expect(side.halfWid).toBeGreaterThan(0.98);
  expect(side.halfLen).toBeLessThan(0.2);
  const raised = quadArmHull([0, 1.3, 0, 0, 0, 0], 1);
  expect(raised.height).toBeGreaterThan(forward.height + 0.7);
});

test("front stereo camera and hand RGB camera see past their own real geometry during the reach cycle", () => {
  expect(spec.eyeMount.linkName).toBe("base");
  expect(body.links[linkIndex(QUAD_ARM.wristCamera)]!.parts.some(p => p.m === "lens")).toBe(true);
  const solids = body.links.flatMap((link, i) => link.parts.filter(p => !p.coarse && !p.span && !p.spin).map(p => ({
    i, local: ownPlace(p), mesh: new Mesh(solid(p.s, p.d)),
  })));
  const posed = frames(body);
  const ray = new Raycaster();
  ray.near = 0.025;
  ray.far = 0.85;
  for (let i = 0; i < 12; i++) {
    const links = posed.pose(i / 12 * QUAD_ARM.cycle, new Matrix4());
    for (const {i, local, mesh} of solids) mesh.matrixWorld.multiplyMatrices(links[i]!, local);
    const eye = new Vector3(...spec.eyeMount.localPos).applyMatrix4(links[0]!);
    const handFrame = links[linkIndex(QUAD_ARM.wristCamera)]!;
    for (const [p, direction, frame] of [
      [eye, new Vector3(1, Math.tan(spec.eyeMount.pitchRad), 0), links[0]!],
      [position(handFrame), new Vector3(1, 0, 0), handFrame],
    ] as const) {
      ray.set(p, direction.transformDirection(frame));
      expect(ray.intersectObjects(solids.map(s => s.mesh), false)).toHaveLength(0);
    }
  }
});

test("a stationary kitchen robot obeys commanded arm and gripper positions in the physical world frame", () => {
  const fleet = new CommissaryFleetController();
  const id = fleet.robots[0]!.id;
  fleet.setRobotArchetype(id, "quad-arm");
  const robot = fleet.snapshot().robots.find(r => r.id === id)!;
  robot.pose_blender_m = { ...robot.pose_blender_m, x: 4.3, y: 2.1, yaw: 0.91, roll: 0.03, pitch: -0.02 };
  const cad = new KitchenCadFleet();
  const pos = new Vector3(), quat = new Quaternion();
  const snapshots: Vector3[] = [];
  for (const command of [
    quadArmReach([0.71,-0.04,-0.05], 0.75)!,
    quadArmReach([0.48,0.32,0], quadArmOpeningForHandle(0.024))!,
    { angles: [-0.4, 1.2, -1.8, 0.7, 0.5, 0.9], opening: 0.15 },
  ]) {
    robot.joints.arm_joints_rad = command.angles;
    robot.joints.gripper_open = command.opening;
    cad.sync([robot], id, null, false);
    expect(cad.readToolFrame(id, pos, quat)).toBe(true);
    const render = cad.visuals.get(id)!;
    const expected = new Vector3(...quadArmGripLocal(command.angles, command.opening)).applyMatrix4(render.modelRoot.matrixWorld);
    expect(pos.distanceTo(expected)).toBeLessThan(1e-8);
    expect(quat.angleTo(render.modelRoot.getObjectByName("arm.wrist.roll")!.getWorldQuaternion(new Quaternion()))).toBeLessThan(1e-7);
    snapshots.push(pos.clone());
  }
  expect(snapshots[0]!.distanceTo(snapshots[1]!)).toBeGreaterThan(0.3);
  expect(cad.readEyeCamera(id, pos, quat)).toBe(true);
  expect(cad.readToolFrame("unknown", pos, quat)).toBe(false);
  fleet.setRobotArchetype(id, "quad-mammal");
  cad.sync([fleet.snapshot().robots.find(r => r.id === id)!], id, null, false);
  expect(cad.readToolFrame(id, pos, quat)).toBe(false);
  cad.sync([], id, null, false);
});
