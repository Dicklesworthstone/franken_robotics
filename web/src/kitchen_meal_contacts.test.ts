import { expect, spyOn, test } from "bun:test";
import { Box3, BoxGeometry, Group, Mesh, type Object3D, Quaternion, Raycaster, Scene, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { KitchenCadFleet } from "./kitchen/body_mesh";
import { CommissaryFleetController, manifestFromKitchenFiles } from "./kitchen/lie_fleet";
import { type MovingFixtures, ServiceContacts, visibleSolids } from "./kitchen/meal_contacts";
import { MealProps, type PhysicalProp } from "./kitchen/meal_props";
import { KitchenMealService, mealStations } from "./kitchen/meal_service";
import { stockpotOpening } from "./kitchen/meal_pot_filler";
import { measureKitchenLab } from "./kitchen/meal_thermal";
import { MealWorkcell } from "./kitchen/meal_workcell";
import { parseStaffManifest } from "./kitchen/kitchen_staff";
import { composePose, invertPose, kitchenLocalPoseFromThreeMatrix, planarPose, poseFromThreeMatrix, solidGap, threeFromKitchen,
  transformPoint, type Vec3, vesselAgentDef, type RigidPose } from "./kitchen/spatial_contacts";
import stanceDropJson from "./kitchen/testdata/recorded-stance-drop.json";
import type { WorkGripSnapshot } from "./kitchen/work_grip";
import * as engine from "../static/kitchen/thermal/fs_kitchen_engine.js";

const stanceDrop = stanceDropJson as unknown as {
  grip: Omit<WorkGripSnapshot, "rig">; lift: number[]; tray: RigidPose;
  steps: Array<{pose: {x: number; y: number; z: number; roll: number; pitch: number; yaw: number}; world_root: [number, number, number];
    leg_angles_rad: Record<string, number>}>;
};

test("the bean carrier keeps its full wrist rotation when the working fingers hold still", () => {
  const controller = new CommissaryFleetController(), id = controller.robots[0]!.id;
  controller.setRobotArchetype(id, "optimus");
  const packet = controller.snapshot();
  packet.robots = packet.robots.filter(robot => robot.id === id);
  const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
  const pose = () => cad.sync(packet.robots, id, null, false);
  pose();
  const rig = cad.visuals.get(id)!;
  const shoulder = rig.posed.find(p => p.link.name === "left.shoulder.pitch")!;
  const target = shoulder.node.getWorldPosition(new Vector3())
    .add(new Vector3(.30, -.16, -.06).applyQuaternion(rig.container.quaternion));
  const dt = 1 / 30;
  for (let i = 0; i < 65 && !cad.setWorkTarget(id, target, .024, dt); i++) pose();
  expect(cad.workContactReached(id, target, .024)).toBe(true);
  const position = new Vector3(), orientation = new Quaternion();
  expect(cad.readToolFrame(id, position, orientation)).toBe(true);
  expect(Math.hypot(orientation.x, orientation.z)).toBeGreaterThan(.1);

  contacts.resolve(cad, packet, packet, [], pose, [], new Map([[id, "beans"]]), dt, []);
  const grip = contacts["nextGrips"].get(id)!;
  expect(grip.rigidLink).toBe("left.wrist.yaw");
  const kitchenOrientation = new Quaternion(orientation.x, -orientation.z, orientation.y, orientation.w);
  for (const frame of [grip.from, grip.to]) {
    expect(frame.p).toEqual([position.x, -position.z, position.y]);
    expect(new Quaternion(...frame.q).angleTo(kitchenOrientation)).toBeLessThan(1e-7);
  }
});

async function loadContactProps() {
  const asset = (s: string) => Bun.file(new URL("../static/kitchen/" + s, import.meta.url));
  const spec = await asset("assets/commissary_catering_3200.scene3d.v1.json").json();
  return MealProps.load(mealStations(spec.fixtures), async id =>
    (await new GLTFLoader().parseAsync(await asset("meal/" + id + ".glb").arrayBuffer(), "")).scene);
}

test("a native stance change sweeps the loaded wrist from the last committed tray to the rinse lever", async () => {
  // Measured on either side of the 30 Hz stance update between ticks 4566 and 4567.
  const prior: RigidPose = {
    p: [2.277675575898793, 18.782712688070003, .9890701104047995],
    q: [.003221292024883832, .0023375088722080166, .6591678431190082, .7519853149681831],
  };
  const measured: RigidPose = {
    p: [2.285190078733119, 18.78819630541236, .9886008459580341],
    q: [.003090915231929115, .002302879865925617, .6543899102676044, .7561474646702909],
  };
  const paddle = planarPose(2.387, 18.907, Math.PI / 2, 1.059);
  const props = await loadContactProps();
  function place(obj: Object3D, {p, q}: RigidPose) {
    obj.position.set(p[0], p[2], -p[1]);
    obj.quaternion.set(q[0], q[2], -q[1], q[3]);
    obj.updateMatrixWorld(true);
  }
  for (const archetype of ["optimus", "quad-arm"] as const) {
    const ctrl = new CommissaryFleetController(), id = ctrl.robots[0]!.id;
    ctrl.setRobotArchetype(id, archetype);
    const packet = ctrl.snapshot();
    packet.robots = packet.robots.filter(r => r.id === id);
    packet.robots[0]!.joints.physics = "frankensim-world";
    const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
    const tray = props.cargo.get("produce")!.clone(true), lever = props.rinse.trigger.clone(true);
    place(tray, prior);
    place(lever, paddle);
    const shapes = visibleSolids(tray), paddleShapes = visibleSolids(lever);
    const gap = (p: RigidPose) => solidGap(shapes[6]!, p, paddleShapes[1]!, paddle).gap;
    expect(gap(prior)).toBeCloseTo(.000596809, 8);
    expect(gap(measured)).toBeCloseTo(-.000751033, 8);
    const tick = (blocked: boolean) => {
      const held: PhysicalProp[] = [{id: "produce", mesh: tray, holder: id}];
      if (blocked) held.push({id: "rinse-sprayer", mesh: lever, holder: null});
      return contacts.resolve(cad, packet, packet, [], () => cad.sync(packet.robots, id, null, false),
        held, new Map([[id, "produce"]]), 1 / 30, []).get(id)!;
    };
    const accepted = () => contacts.world.committedPose("produce")!.root;
    expect(tick(true)).toBe(1);
    expect(gap(accepted())).toBeCloseTo(gap(prior), 8);
    const carrier = () => contacts.world.committedPose(id)!.root;
    const inCarrier = () => composePose(invertPose(carrier()), accepted());
    const pickup = inCarrier();
    place(cad.group, composePose(measured, invertPose(prior)));
    for (let i = 0; i < 2; i++) {
      const start = accepted();
      const body = carrier();
      // This correction comes entirely from stance, so shortening the
      // commanded step alone cannot clear it. Both must stay at rest.
      expect(tick(true)).toBe(0);
      expect(carrier()).toEqual(body);
      // Rigid attachments compose the wrist transform and its inverse.
      start.p.forEach((x, j) => expect(accepted().p[j]).toBeCloseTo(x, 12));
      start.q.forEach((x, j) => expect(accepted().q[j]).toBeCloseTo(x, 12));
      expect(gap(contacts.cargoMotion("produce")!.from)).toBeCloseTo(gap(start), 8);
      expect(gap(accepted())).toBeGreaterThanOrEqual(-1e-9);
    }
    expect(tick(false)).toBe(1);
    expect(gap(accepted())).toBeCloseTo(gap(measured), 8);
    const after = inCarrier();
    pickup.p.forEach((x, i) => expect(after.p[i]).toBeCloseTo(x, 8));
    pickup.q.forEach((x, i) => expect(after.q[i]).toBeCloseTo(x, 8));
  }
});

/** Optimus with the produce tray in its hand at the start of a recorded knee bend, its shoulder resting on its waist. */
async function stanceDropScene() {
  const ctrl = new CommissaryFleetController(), id = ctrl.robots[0]!.id;
  ctrl.setRobotArchetype(id, "optimus");
  const packet = ctrl.snapshot(), robot = packet.robots.find(r => r.id === id)!;
  robot.joints.physics = "frankensim-world";
  const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
  const stand = ({pose, world_root, leg_angles_rad}: (typeof stanceDrop.steps)[number]) => {
    Object.assign(robot.pose_blender_m, pose);
    Object.assign(robot.joints, {world_root, leg_angles_rad});
    cad.sync(packet.robots, id, null, false);
    cad.group.updateMatrixWorld(true);
  };
  stand(stanceDrop.steps[0]!);
  expect(cad.restoreWorkGrip(id, {...cad.saveWorkGrip(id)!, ...stanceDrop.grip})).toBe(true);
  const props = await loadContactProps(), tray = props.cargo.get("produce")!.clone(true);
  const {p, q} = stanceDrop.tray;
  tray.position.set(p[0], p[2], -p[1]);
  tray.quaternion.set(q[0], q[2], -q[1], q[3]);
  tray.updateMatrixWorld(true);
  const held: PhysicalProp[] = [{id: "produce", mesh: tray, holder: id}];
  /** One step asking for the lift the loaded arm asked for, or for none. */
  const tick = (lift: readonly number[], to = packet) => {
    const now = cad.saveWorkGrip(id)!;
    const raised = {...now, angles: [now.angles[0]!, now.angles[1]!.map((a, i) => a + (lift[i] ?? 0))]};
    const fractions = contacts.resolve(cad, packet, to, [], (shown, advance) => {
      cad.sync(shown.robots, id, null, false);
      if (advance) cad.restoreWorkGrip(id, now, 1, raised);
    }, held, new Map([[id, "produce"]]), 1 / 30, []);
    cad.restoreWorkGrip(id, now, fractions.get(id)!);
    return fractions;
  };
  return {id, packet, cad, contacts, props, tray, held, stand, tick,
    scene: () => contacts.world.committedPose(id)!, load: () => contacts.world.committedPose("produce")!.root};
}

test("the accepted pose follows Optimus's bending knees while its shoulder rests on its waist", async () => {
  // It had crept off its dock with the tray in its hand, and its knees bent to step. Swept on one chord with that
  // bend, the arm's lift caught the shoulder on the waist. Each refusal left the accepted pose where it was, until it
  // was 19 cm and a quarter turn behind the body.
  const {id, cad, stand, tick, scene, load} = await stanceDropScene();
  const inWrist = () => composePose(invertPose(scene().links["left.wrist.yaw"]!), load());
  expect(tick([]).get(id)).toBe(1);
  const carried = inWrist();
  for (const step of stanceDrop.steps.slice(1)) {
    stand(step);
    expect(tick(stanceDrop.lift).get(id)).toBe(1);
    expect(scene().root).toEqual(poseFromThreeMatrix(cad.visuals.get(id)!.modelRoot.matrixWorld));
    inWrist().p.forEach((x, i) => expect(x).toBeCloseTo(carried.p[i]!, 6));
  }
});

test("a lever under the tray stops Optimus's bending knees from taking its accepted pose and load along", async () => {
  const {id, packet, contacts, props, tray, held, stand, tick, scene, load} = await stanceDropScene();
  expect(tick([]).get(id)).toBe(1);
  // The first bend brings the tray 6 mm down. The shoulder stops that step before the tray is 5 mm down on the lever.
  const lever = props.rinse.trigger.clone(true), shapes = visibleSolids(tray), paddle = visibleSolids(lever), at = load();
  const under: RigidPose = {p: [at.p[0], at.p[1], at.p[2] - .3], q: [0, 0, 0, 1]};
  const gap = () => Math.min(...shapes.flatMap(a => paddle.map(b => solidGap(a, at, b, under).gap)));
  for (let i = 0; i < 40; i++) under.p[2] += gap() - .005;
  expect(gap()).toBeCloseTo(.005, 4);
  lever.position.set(under.p[0], under.p[2], -under.p[1]);
  lever.updateMatrixWorld(true);
  held.push({id: "rinse-sprayer", mesh: lever, holder: null});
  const stopped = scene();
  stand(stanceDrop.steps[1]!);
  // Another robot's step in the same tick is its own.
  const to = structuredClone(packet), other = to.robots.find(r => r.id !== id)!;
  other.pose_blender_m.x += .01;
  const follow = spyOn(contacts as unknown as {followBody: () => void}, "followBody");
  const fractions = tick(stanceDrop.lift, to);
  expect(follow).toHaveBeenCalledTimes(1);
  expect(fractions.get(id)).toBe(0);
  expect(scene()).toEqual(stopped);
  load().p.forEach((x, i) => expect(x).toBeCloseTo(at.p[i]!, 12));
  expect(fractions.get(other.id)).toBe(1);
  expect(contacts.world.committedPose(other.id)!.root.p[0]).toBeCloseTo(other.pose_blender_m.x, 6);
});

test("an unloaded reaching hand sweeps native stance corrections against a hinged paddle", async () => {
  const controller = new CommissaryFleetController(), id = controller.robots[0]!.id;
  controller.setRobotArchetype(id, "optimus");
  const packet = controller.snapshot();
  packet.robots = packet.robots.filter(r => r.id === id);
  packet.robots[0]!.joints.physics = "frankensim-world";
  const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
  const pose = () => cad.sync(packet.robots, id, null, false);
  pose();
  const rig = cad.visuals.get(id)!;
  const finger = rig.posed.find(p => p.link.name === "left.hand.index.pip")!;
  const shoulder = rig.posed.find(p => p.link.name === "left.shoulder.pitch")!;
  const target = shoulder.node.getWorldPosition(new Vector3())
    .add(new Vector3(.30, -.16, -.06).applyQuaternion(rig.container.quaternion));
  const dt = 1 / 32;
  for (let i = 0; i < 80 && !cad.setWorkTarget(id, target, .048, dt); i++) pose();
  expect(cad.workContactReached(id, target, .048)).toBe(true);

  const { rinse } = await loadContactProps(), prop = "rinse-sprayer";
  const step = new Vector3(.12, 0, 0).applyQuaternion(rig.container.quaternion);
  // Position the complete assembly so the unchecked step would put the
  // index joint at the centre of the lever. Keep its bearing and pad rules.
  rinse.equipment.removeFromParent();
  rinse.equipment.quaternion.copy(rig.container.quaternion);
  const end = finger.node.getWorldPosition(new Vector3()).add(step);
  const offset = rinse.lever.getWorldPosition(new Vector3());
  rinse.equipment.position.add(end.clone().sub(offset));
  rinse.equipment.updateMatrixWorld(true);
  expect(rinse.lever.getWorldPosition(new Vector3()).distanceTo(end)).toBeLessThan(1e-12);
  const tick = () => contacts.resolve(cad, packet, packet, [], pose,
    [{id: "rinse-supply", mesh: rinse.plumbing, holder: null},
      {id: prop, mesh: rinse.trigger, holder: null, rinsePaddle: rinse}], new Map([[id, prop]]), dt, []).get(id)!;
  expect(tick()).toBe(1);
  const start = contacts.world.committedPose(id)!.root;
  expect(contacts.world.hasCarriedVessel(id)).toBe(false);
  expect(contacts.grasp.handleOf(prop).length).toBeGreaterThan(0);
  cad.group.position.copy(step);
  expect(tick()).toBe(0);
  expect(contacts.world.committedPose(id)!.root).toEqual(start);
  expect(contacts.last!.contacts.some(c => c.a.link?.includes(".hand.") && c.b.agent === prop)).toBe(true);
  expect(contacts.world.gapsBetween({agent: id}, {agent: prop}, 0)).toHaveLength(0);
  cad.group.position.negate();
  expect(tick()).toBe(1);
  expect(contacts.world.committedPose(id)!.root.p).not.toEqual(start.p);
});

test("a closing hand's rigid thumb stays where the scene stopped it on a placed handle while the body sways on", () => {
  // On the new world module the scene stopped Optimus's thumb shell 0.04 µm off the produce tray's bar, and its body
  // then swayed the hand on by about 1 µm a tick. Started from the body, the thumb sank 8 µm into the steel unswept.
  const controller = new CommissaryFleetController(), id = controller.robots[0]!.id;
  controller.setRobotArchetype(id, "optimus");
  const packet = controller.snapshot();
  packet.robots = packet.robots.filter(r => r.id === id);
  packet.robots[0]!.joints.physics = "frankensim-world";
  const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group()), world = contacts.world;
  const pose = () => cad.sync(packet.robots, id, null, false);
  pose();
  const rig = cad.visuals.get(id)!;
  const shoulder = rig.posed.find(p => p.link.name === "left.shoulder.pitch")!;
  const target = shoulder.node.getWorldPosition(new Vector3())
    .add(new Vector3(.30, -.16, -.06).applyQuaternion(rig.container.quaternion));
  const dt = 1 / 30;
  for (let i = 0; i < 65 && !cad.setWorkTarget(id, target, .048, dt); i++) pose();
  expect(cad.workContactReached(id, target, .048)).toBe(true);
  const intent = new Map([[id, "produce"]]);
  const tick = (physical: PhysicalProp[]) =>
    contacts.resolve(cad, packet, packet, [], pose, physical, intent, dt, []).get(id)!;
  expect(tick([])).toBe(1);

  // A steel ball for a handle, 5 µm behind the thumb's rigid shell, its lining on the other side.
  const side = cad.saveWorkGrip(id)!.hand === 1 ? "left" : "right", thumb = side + ".hand.thumb.ip";
  const shell = world.agentSolids(id).find(s => s.link === thumb && s.shape === 1)!.solid;
  const at = world.committedPose(id)!.links[thumb]!, origin = transformPoint(at, [0, 0, 0]);
  const back = transformPoint(at, [0, 0, side === "left" ? -1 : 1]).map((x, i) => x - origin[i]!) as Vec3;
  const ball = new Group(), grip = new Group();
  grip.name = "meal_grip";
  ball.add(grip);
  ball.userData.contactShapes = [{kind: "sphere", c: [0, 0, 0], r: .003}];
  const centre = transformPoint(at, [0, -.016, 0]).map((x, i) => x + .02 * back[i]!) as Vec3;
  const gap = (c: Vec3) => solidGap(shell, at, {kind: "sphere", c, r: .003}, null).gap;
  for (let i = 0; i < 40; i++) {
    const g = gap(centre) - .000005;
    for (let k = 0; k < 3; k++) centre[k] = centre[k]! - g * back[k]!;
  }
  expect(gap(centre)).toBeCloseTo(.000005, 10);
  ball.position.set(...threeFromKitchen(centre));
  ball.updateMatrixWorld(true);
  const tray: PhysicalProp = {id: "produce", mesh: ball, holder: null};
  expect(tick([tray])).toBe(1);
  expect(contacts.grasp.handleOf("produce", "optimus")).toEqual([0]);
  const near = () => world.gapsBetween({agent: id}, {agent: "produce"}, .001);
  expect(near().map(c => [c.a.link, c.a.shape])).toEqual([[thumb, 1]]);
  expect(near()[0]!.gap_m).toBeCloseTo(.000005, 10);
  const audit = () => contacts.grasp.audit.get(id + "\u0000produce")!;

  // The body sways 20 µm toward the steel. That would put the shell 15 µm inside, so the accepted pose stands.
  const start = world.committedPose(id)!;
  cad.group.position.set(...threeFromKitchen(back.map(x => .00002 * x) as Vec3));
  for (let i = 0; i < 3; i++) {
    expect(tick([tray])).toBe(0);
    expect(world.committedPose(id)).toEqual(start);
    expect(near()[0]!.gap_m).toBeCloseTo(.000005, 10);
    expect(contacts.last!.contacts.some(c => c.a.link === thumb && c.a.shape === 1 && c.b.fixture === "vessel:produce")).toBe(true);
  }
  expect(audit().deepest.forbidden).toBe(0);

  // Picked up there, the hand keeps the grip the scene accepted, and the scene goes on with the body.
  tray.holder = id;
  expect(tick([tray])).toBe(1);
  expect(world.committedPose(id)!.root).toEqual(poseFromThreeMatrix(rig.modelRoot.matrixWorld));
  expect(world.hasCarriedVessel(id)).toBe(true);
  expect(near()[0]!.gap_m).toBeCloseTo(.000005, 9);
  expect(audit().deepest.forbidden).toBe(0);
  expect(audit().overlapTicks.forbidden).toBe(0);
});

test("an unladen world robot holds its accepted pose instead of coasting unswept into a carried vessel", async () => {
  const controller = new CommissaryFleetController();
  const carrierId = controller.robots[0]!.id, bystanderId = controller.robots[1]!.id;
  controller.setRobotArchetype(carrierId, "optimus");
  controller.setRobotArchetype(bystanderId, "quad-arm");
  const packet = controller.snapshot();
  packet.robots = packet.robots.filter(r => r.id === carrierId || r.id === bystanderId);
  const carrier = packet.robots.find(r => r.id === carrierId)!;
  const bystander = packet.robots.find(r => r.id === bystanderId)!;
  carrier.pose_blender_m = { x: 5.0, y: 5.0, z: 0, roll: 0, pitch: 0, yaw: 0, quat_xyzw: [0, 0, 0, 1] };
  bystander.pose_blender_m = { x: 5.0, y: 6.1, z: 0, roll: 0, pitch: 0, yaw: -Math.PI / 2, quat_xyzw: [0, 0, -Math.SQRT1_2, Math.SQRT1_2] };
  carrier.joints.physics = "frankensim-world";
  bystander.joints.physics = "frankensim-world";
  const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
  const props = await loadContactProps();
  const tray = props.cargo.get("dry-pasta")!.clone(true);
  // Seat the carried tray directly between carrier and bystander (just outside bystander's initial chassis).
  tray.position.set(5.0, 0.55, -5.45);
  tray.updateMatrixWorld(true);
  const held: PhysicalProp[] = [{ id: "dry-pasta", mesh: tray, holder: carrierId }];
  const dt = 1 / 32;
  const tick = (fromPkt = packet, toPkt = packet) =>
    contacts.resolve(cad, fromPkt, toPkt, [], p => cad.sync(p.robots, carrierId, null, false),
      held, new Map([[carrierId, "dry-pasta"]]), dt, []);
  expect(tick().get(bystanderId)).toBe(1);
  expect(contacts.world.gapsBetween({ agent: bystanderId }, { agent: "dry-pasta" }, 0)).toHaveLength(0);
  const acceptedBefore = contacts.world.committedPose(bystanderId)!;
  // Unclipped world coast puts bystander inside the carried tray without an intent on it.
  bystander.pose_blender_m.y = 5.45;
  const fractions = tick();
  expect(fractions.get(bystanderId)).toBeLessThan(1);
  expect(contacts.world.gapsBetween({ agent: bystanderId }, { agent: "dry-pasta" }, 0)).toHaveLength(0);
  expect(contacts.world.committedPose(bystanderId)!.root.p[1]).toBeGreaterThan(acceptedBefore.root.p[1] - 0.35);
  // Stepping cleanly away restores full acceptance.
  bystander.pose_blender_m.y = 6.25;
  expect(tick().get(bystanderId)).toBe(1);
  expect(contacts.world.committedPose(bystanderId)!.root.p[1]).toBeCloseTo(6.25, 4);
});

test("a holding world robot's coast-over does not starve a separating peer's full step", () => {
  const controller = new CommissaryFleetController();
  const holderId = controller.robots[0]!.id, peerId = controller.robots[1]!.id;
  controller.setRobotArchetype(holderId, "optimus");
  controller.setRobotArchetype(peerId, "optimus");
  const from = controller.snapshot();
  from.robots = from.robots.filter(r => r.id === holderId || r.id === peerId);
  const holder = from.robots.find(r => r.id === holderId)!;
  const peer = from.robots.find(r => r.id === peerId)!;
  holder.pose_blender_m = { x: 5.0, y: 5.0, z: 0, roll: 0, pitch: 0, yaw: 0, quat_xyzw: [0, 0, 0, 1] };
  peer.pose_blender_m = { x: 5.52, y: 5.0, z: 0, roll: 0, pitch: 0, yaw: 0, quat_xyzw: [0, 0, 0, 1] };
  holder.joints.physics = "frankensim-world";
  peer.joints.physics = undefined;
  const cad = new KitchenCadFleet(), contacts = new ServiceContacts(new Group());
  const dt = 1 / 32;
  const sync = (p: typeof from) => cad.sync(p.robots, holderId, null, false);
  expect(contacts.resolve(cad, from, from, [], sync, [], new Map(), dt, []).get(holderId)).toBe(1);
  expect(contacts.world.gapsBetween({ agent: holderId }, { agent: peerId }, 0)).toHaveLength(0);
  const holderAccepted = contacts.world.committedPose(holderId)!.root.p;
  // Holder coasts forward into peer's current body while peer takes a 3 cm separating step (+x).
  holder.pose_blender_m.x = 5.42;
  const to = structuredClone(from);
  to.robots.find(r => r.id === peerId)!.pose_blender_m.x = 5.55;
  const fractions = contacts.resolve(cad, from, to, [], sync, [], new Map(), dt, [], undefined, {
    pose: () => { throw new Error("no staff in test"); },
    physical: () => [],
    waitingForPeer: id => (id === holderId ? peerId : undefined),
  });
  expect(fractions.get(holderId)).toBe(0);
  expect(contacts.world.committedPose(holderId)!.root.p).toEqual(holderAccepted);
  expect(fractions.get(peerId)).toBe(1);
  expect(contacts.world.committedPose(peerId)!.root.p[0]).toBeCloseTo(5.55, 4);
});

test("trunk pitch holds when slewing forward would close an active arm-to-hip self-contact", () => {
  const controller = new CommissaryFleetController(), id = controller.robots[0]!.id;
  controller.setRobotArchetype(id, "optimus");
  const packet = controller.snapshot();
  packet.robots = packet.robots.filter(r => r.id === id);
  const cad = new KitchenCadFleet();
  const pose = () => cad.sync(packet.robots, id, null, false);
  pose();
  const rig = cad.visuals.get(id)!;
  const shoulder = rig.posed.find(p => p.link.name === "left.shoulder.pitch")!;
  const wrist = rig.posed.find(p => p.link.name === "left.wrist.yaw")!;
  const target = shoulder.node.getWorldPosition(new Vector3())
    .add(new Vector3(.26, -.22, -.05).applyQuaternion(rig.container.quaternion));
  const dt = 1 / 32;
  for (let i = 0; i < 40; i++) {
    pose();
    cad.setWorkTarget(id, target, .055, dt, -0.15);
  }
  const before = cad.saveWorkGrip(id)!;
  expect(before.waistPitch).toBeDefined();
  const wristPos = wrist.node.getWorldPosition(new Vector3());
  // Kitchen coordinates: (x, -z, y); a normal pointing upward/outward (+z kitchen, +y three)
  // is closed when waist.pitch pitches further negative (forward lean drops the wrist).
  const hipContact = {
    a: { agent: id, link: "left.wrist.yaw", shape: 0 },
    b: { agent: id, link: "left.hip.roll", shape: 1 },
    gap_m: 0,
    toi: 0,
    pass: 0,
    point: [wristPos.x, -wristPos.z, wristPos.y] as [number, number, number],
    normal: [0, 0, 1] as [number, number, number],
    compliant: false,
  };
  cad.setWorkTarget(id, target, .055, dt, -0.35, { selfContacts: [hipContact] });
  const held = cad.saveWorkGrip(id)!;
  expect(held.waistPitch).toBeCloseTo(before.waistPitch!, 9);
  // Once the self-contact clears, trunk resumes slewing toward -0.35.
  cad.setWorkTarget(id, target, .055, dt, -0.35);
  const resumed = cad.saveWorkGrip(id)!;
  expect(resumed.waistPitch!).toBeLessThan(before.waistPitch! - 1e-4);
});

test("the physical spare cookware rests on GLB shelves and leaves both worktops clear", async () => {
  const assets = new URL("../static/kitchen/assets/commissary_catering_3200.glb", import.meta.url);
  const room = (await new GLTFLoader().parseAsync(await Bun.file(assets).arrayBuffer(), "")).scene;
  const scene = new Scene();
  const { addRichKitchenProps } = await import(
    new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href
  );
  const equipment: Group = addRichKitchenProps(scene, 15.24, 19.507, 3.658);
  scene.add(room);
  scene.updateMatrixWorld(true);
  const pieces = equipment.children.filter((node) => node.name.startsWith("spare-"));
  expect(pieces.length).toBe(14);
  const checked = new Map<string, Box3>();
  for (const piece of pieces) {
    const bounds = new Box3().setFromObject(piece), table = piece.name.split("-").at(-1);
    const support = piece.name.includes("-lid-")
      ? equipment.getObjectByName("spare-pot-" + table)
      : piece.name.includes("-knob-")
      ? equipment.getObjectByName("spare-pot-lid-" + table)
      : room.getObjectByName("fx_preptable_prep_" + table);
    expect(support).toBeDefined();
    const origin = bounds.getCenter(new Vector3());
    origin.y = bounds.min.y + 0.008;
    const ray = new Raycaster(origin, new Vector3(0, -1, 0), 0, 0.015);
    const [hit] = ray.intersectObject(support!, true);
    expect(hit, piece.name + " needs its named support").toBeDefined();
    expect(Math.abs(hit!.point.y - bounds.min.y)).toBeLessThan(0.0002);
    expect(bounds.max.y).toBeLessThan(0.874); // Underside of the worktop
    for (const [name, other] of checked) {
      const depth = bounds.clone().intersect(other).getSize(new Vector3());
      expect(Math.min(depth.x, depth.y, depth.z), piece.name + " intersects " + name).toBeLessThan(0.0002);
    }
    checked.set(piece.name, bounds);
  }
});

test("the combi controls sit on the oven and its handle follows the opening door", async () => {
  const base = "../static/kitchen/assets/commissary_catering_3200.";
  const glb = Bun.file(new URL(base + "glb", import.meta.url));
  const room = (await new GLTFLoader().parseAsync(await glb.arrayBuffer(), "")).scene;
  const manifest = await Bun.file(new URL(base + "scene3d.v1.json", import.meta.url)).json();
  const { createKitchenMovers, addRichKitchenProps } = await import(
    new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href
  );
  const scene = new Scene(), equipment = addRichKitchenProps(scene, 15.24, 19.507, 3.658);
  scene.add(room);
  scene.updateMatrixWorld(true);
  // A hand approaching the oven from the aisle used to hit a second faceplate in mid-air.
  for (const [height, z] of [[1.435, -10.85], [1.08, -10.52]]) {
    const ray = new Raycaster(new Vector3(13.9, height, z!), new Vector3(1, 0, 0), 0, 0.46);
    expect(ray.intersectObject(equipment, true)).toHaveLength(0);
  }
  const movers = createKitchenMovers(room, manifest);
  const contacts = new ServiceContacts(room, movers, equipment, manifest.fixtures);
  expect(contacts.applianceHeat()).toEqual({ steamOn: true, holdingOn: true });
  const oven = room.getObjectByName("fx_combi_rollin_1")!;
  const door = oven.getObjectByName("fx_combi_rollin_1_cavity_door")!;
  const screen = oven.children.find((n) => n instanceof Mesh && n.material.name === "digital_led_green");
  const latch = door.children.find((n) => n instanceof Mesh && n.material.name === "polymer_handle_dark");
  expect(screen).toBeDefined();
  expect(latch).toBeDefined();
  const center = (node: typeof door) => new Box3().setFromObject(node, true).getCenter(new Vector3());
  const fixed = center(screen!), closed = center(latch!);
  movers.updateHazards(null, 1, ["combi_door"]);
  expect(contacts.applianceHeat()).toEqual({ steamOn: false, holdingOn: true });
  room.updateMatrixWorld(true);
  expect(center(screen!).distanceTo(fixed)).toBeLessThan(1e-6);
  expect(center(latch!).distanceTo(closed)).toBeGreaterThan(0.5);
  movers.updateHazards(null, 2, ["warmer_door"]);
  expect(contacts.applianceHeat()).toEqual({ steamOn: true, holdingOn: false });
});

test("the actual cam door rises, stops against a solid in mid-air and clears after removal", async () => {
  const file = (name: string) =>
    Bun.file(new URL("../static/kitchen/assets/commissary_catering_3200." + name, import.meta.url));
  const model = (await new GLTFLoader().parseAsync(await file("glb").arrayBuffer(), "")).scene;
  const manifest = await file("scene3d.v1.json").json(), site = await file("site_metadata.json").json();
  const source = new URL("../static/kitchen/kitchen_scene.mjs", import.meta.url).href;
  const { createKitchenMovers }: {
    createKitchenMovers: (group: Group, manifest: unknown) => MovingFixtures;
  } = await import(source);
  const scene = new Scene(), movers = createKitchenMovers(model, manifest);
  scene.add(model, movers.rack);
  const contacts = new ServiceContacts(model, movers, undefined, manifest.fixtures);
  const ctrl = new CommissaryFleetController(manifestFromKitchenFiles(site, manifest), "service");
  ctrl.startServiceShift("human");
  const frame = ctrl.snapshot(), cad = new KitchenCadFleet();
  const gate = movers.doors.find((h) => h.door.name.includes("cooler"))!;
  const restY = gate.door.position.y;
  function step(open: boolean, solids: PhysicalProp[] = []) {
    contacts.resolve(cad, frame, frame, [], () => {}, solids, new Map(), 1 / 30, open ? ["walkin_door"] : []);
  }
  let halfway: Vector3 | undefined;
  for (let i = 0; i < 60; i++) {
    step(true);
    if (gate.angle > 0.85 && !halfway) {
      halfway = new Box3().setFromObject(gate.door, true).getCenter(new Vector3());
    }
  }
  expect(gate.angle).toBeGreaterThan(1.85);
  expect(gate.door.position.y - restY).toBeCloseTo(0.024 * gate.angle / Math.PI, 7);
  for (let i = 0; i < 70; i++) step(false);
  expect(gate.angle).toBeLessThan(0.001);
  const occluder = new Mesh(new BoxGeometry(0.14, 0.16, 0.12));
  occluder.position.copy(halfway!);
  scene.add(occluder);
  occluder.updateMatrixWorld();
  expect(occluder.position.y).toBeGreaterThan(0.5);
  const solids = [{ id: "suspended-case", holder: null, mesh: occluder }];
  for (let i = 0; i < 45; i++) step(true, solids);
  const blocked = gate.angle;
  expect(blocked).toBeGreaterThan(0.1);
  expect(blocked).toBeLessThan(1.4);
  expect(
    contacts.last!.agents.get(gate.door.name)!.contacts.some((c) => c.b.fixture === "vessel:suspended-case"),
  ).toBe(true);
  for (let i = 0; i < 25; i++) step(true, solids);
  expect(gate.angle).toBeCloseTo(blocked, 5);
  for (let i = 0; i < 60; i++) step(true);
  expect(gate.angle).toBeGreaterThan(1.85);
}, 30000);

for (const [menu, size, hz] of [["pasta","8qt",30],["soup","20qt",32]] as const) {
  test(`the ${size} lid and original steel ladle stop each other's swept motion at ${hz} Hz`, async () => {
    const dir = new URL("../static/kitchen/",import.meta.url), file = (s:string) => Bun.file(new URL(s,dir));
    const glb = async (s:string) => (await new GLTFLoader().parseAsync(await file(s).arrayBuffer(),"")).scene;
    const spec = await file("assets/commissary_catering_3200.scene3d.v1.json").json();
    const stations = mealStations(spec.fixtures);
    engine.initSync({module:await file("thermal/fs_kitchen_engine_bg.wasm").arrayBuffer()});
    const lab = measureKitchenLab(engine);
    let batch = new KitchenMealService(stations,lab,"human");
    const props = await MealProps.load(stations, id => glb("meal/"+id+".glb"));
    props.update(batch);
    const potId = "stockpot-"+menu, lidId = potId+"-lid", spoonId = "stove-ladle-soup";
    const pot = props.physical(batch).find(p => p.id === potId)!.mesh;
    const {mouth,lid} = stockpotOpening(pot,size);
    const mount = lid.parent!, seatedPosition = lid.position.clone(), seatedRotation = lid.quaternion.clone();
    const spoon = props.stirring.soupLadle().tool;
    const contacts = new ServiceContacts(await glb("assets/commissary_catering_3200.glb"));
    const {world} = contacts, fleet = new CommissaryFleetController(undefined,"service"), cad = new KitchenCadFleet();
    fleet.startServiceShift("human");
    let packet = fleet.snapshot();
    const tick = () => {
      props.root.updateMatrixWorld(true);
      const physical = props.physical(batch).filter(p => p.id === potId || p.id === lidId);
      contacts.resolve(cad,packet,packet,[],() => {},physical,new Map(),1/hz,[]);
    };
    tick(); // Record this uncovered pot before its lid is shown or moved.
    const potShapes = world.agentSolids(potId).length;
    world.registerAgent(vesselAgentDef(spoonId,[0,0,0],visibleSolids(spoon.mesh)));
    spoon.applyPose(planarPose(0,0,0));
    const lip = spoon.socketWorld("pour_target",new Vector3());
    const at = (center:Vector3,height:number) =>
      planarPose(center.x-lip.x,lip.z-center.z,0,center.y+height-lip.y);
    const hold = (p:RigidPose) => { spoon.applyPose(p);world.setAgentPose(spoonId,p); };
    const centre = () => new Box3().setFromObject(lid,true).getCenter(new Vector3());
    const move = (to:Vector3) => {
      const origin = lid.getWorldPosition(new Vector3()).add(to.clone().sub(centre()));
      lid.position.copy(lid.parent!.worldToLocal(origin));
      lid.updateWorldMatrix(false,true);
    };
    const stroke = (center:Vector3) => {
      const root = {from:at(center,.16),to:at(center,-.09)};
      hold(root.from);
      const accepted = world.resolve([{id:spoonId,root,links:{body:root}}]).agents.get(spoonId)!;
      spoon.applyPose(accepted.root);
      return accepted;
    };
    const a = mouth.clone().add(new Vector3(-.55,.38,0)), b = a.clone().add(new Vector3(-.46,0,0));
    hold(at(a,.35));
    lid.visible=true;
    move(a);
    tick();
    const covered = stroke(a);
    expect(covered.fraction).toBeGreaterThan(0);
    expect(covered.fraction).toBeLessThan(1);
    expect(covered.contacts.some(c => c.b.agent === lidId || c.a.agent === lidId)).toBe(true);
    expect(world.agentSolids(potId)).toHaveLength(potShapes);
    expect(world.agentSolids(lidId)).toHaveLength(visibleSolids(lid).length);
    hold(at(a,.35));
    move(b);
    tick();
    expect(centre().distanceTo(b)).toBeLessThan(1e-8);
    expect(stroke(a).fraction).toBe(1);
    expect(stroke(b).fraction).toBeLessThan(1);

    // Both endpoints are clear. Only sweeping the actual moving steel can find the ladle in between.
    const far = b.clone().add(new Vector3(-.72,0,0)), middle = b.clone().lerp(far,.5);
    const fixed = at(middle,.02);
    hold(fixed);
    const bowl = world.agentSolids(spoonId), steel = visibleSolids(lid);
    const gap = (utensil=fixed) => {
      const pose = kitchenLocalPoseFromThreeMatrix(lid.matrixWorld);
      return Math.min(...steel.flatMap(s => bowl.map(k => solidGap(s,pose,k.solid,utensil).gap)));
    };
    expect(gap()).toBeGreaterThan(.04);
    move(far);
    expect(gap()).toBeGreaterThan(.04);
    tick();
    const caught = contacts.last!.agents.get(lidId)!;
    expect(caught.fraction).toBeGreaterThan(0);
    expect(caught.fraction).toBeLessThan(1);
    expect(caught.contacts.some(c => c.b.agent===spoonId || c.a.agent===spoonId)).toBe(true);
    expect(centre().distanceTo(far)).toBeGreaterThan(.04);
    expect(gap()).toBeGreaterThan(-1e-6);
    expect(gap()).toBeLessThan(.00151);
    expect(world.committedPose(lidId)!.root.p).toEqual(kitchenLocalPoseFromThreeMatrix(lid.matrixWorld).p);
    let lastMove=Infinity;
    for(let frame=0;frame<hz;frame++){
      const stopped=centre();
      move(far);
      tick();
      lastMove=centre().distanceTo(stopped);
      expect(contacts.last!.agents.get(lidId)!.fraction).toBeLessThan(1);
      expect(gap()).toBeGreaterThan(-1e-6);
    }
    expect(lastMove).toBeLessThan(2e-6);
    hold(at(middle,.32));
    move(far);
    tick();
    expect(centre().distanceTo(far)).toBeLessThan(1e-8);
    pot.position.y += .043;
    pot.rotation.y += .09;
    pot.updateWorldMatrix(true,true);
    tick();
    expect(centre().distanceTo(far)).toBeLessThan(1e-8);
    expect(centre().y).toBeCloseTo(far.y,8);
    lid.visible=false;
    tick();
    expect(world.hasAgent(lidId)).toBe(false);
    expect(stroke(far).fraction).toBe(1);
    // Restore the source mounting pose. When the kettle rotates, the covered
    // lid and the real two loop handles must move together in the collision world.
    lid.position.copy(seatedPosition);
    lid.quaternion.copy(seatedRotation);
    lid.visible=true;
    tick();
    const beforeRotation = centre();
    pot.rotation.y+=.12;
    pot.position.y+=.03;
    pot.updateWorldMatrix(true,true);
    const onRim = centre();
    tick();
    expect(onRim.distanceTo(beforeRotation)).toBeGreaterThan(.02);
    expect(centre().distanceTo(onRim)).toBeLessThan(1e-8);
    expect(world.committedPose(potId)!.root.p).toEqual(kitchenLocalPoseFromThreeMatrix(pot.matrixWorld).p);
    expect(world.agentSolids(potId).length).toBe(potShapes+visibleSolids(lid).length);
    expect(stroke(onRim).contacts.some(c=>c.b.fixture==="vessel:"+potId)).toBe(true);
    // Release the previously fitted compound. The first moving frame must still
    // sweep from its last seated steel, even though its new body ID is being created.
    const overhead=at(onRim,.23),raised=onRim.clone().add(new Vector3(0,.53,0));
    hold(overhead);
    expect(gap(overhead)).toBeGreaterThan(.04);
    move(raised);
    expect(gap(overhead)).toBeGreaterThan(.04);
    tick();
    const lifted=contacts.last!.agents.get(lidId)!;
    expect(lifted.fraction).toBeGreaterThan(0);
    expect(lifted.fraction).toBeLessThan(1);
    expect(lifted.contacts.some(c=>c.a.agent===spoonId||c.b.agent===spoonId)).toBe(true);
    expect(gap(overhead)).toBeGreaterThan(-1e-6);
    hold(at(far,.35));

    const cell=new MealWorkcell({scene:new Scene(),controller:fleet,contacts,cadFleet:cad,manifest:spec},
      stations,parseStaffManifest(await file("staff/staff_rig_manifest.json").json()),lab,props);
    const restart=(mode:"human"|"hybrid")=>{
      batch=new KitchenMealService(stations,lab,mode,mode==="human"?"minestrone":"soup-and-broccoli");
      cell.start(mode,batch.menu,batch);
      packet=fleet.snapshot();
      tick();
      expect(lid.parent).toBe(mount);
      expect(lid.position.distanceTo(seatedPosition)).toBeLessThan(1e-9);
      expect(lid.quaternion.angleTo(seatedRotation)).toBeLessThan(1e-8);
      expect(lid.visible).toBe(false);
      expect(world.hasAgent(lidId)).toBe(false);
      expect(world.agentSolids(potId)).toHaveLength(potShapes);
    };
    restart("human");
    lid.visible=true;
    tick();
    const originalLocal=lid.matrix.clone(),closed=centre();
    // Reuse *exactly* the mounting-frame numbers under two successive, different world frames.
    const relocated=new Group();
    props.root.add(relocated);
    const frameToRoot=props.root.matrixWorld.clone().invert().multiply(mount.matrixWorld);
    frameToRoot.decompose(relocated.position,relocated.quaternion,relocated.scale);
    relocated.position.y+=.43;
    relocated.add(lid);
    expect(lid.matrix.equals(originalLocal)).toBe(true);
    tick();
    expect(lid.matrix.equals(originalLocal)).toBe(true);
    expect(centre().y-closed.y).toBeCloseTo(.43,8);
    expect(world.hasAgent(lidId)).toBe(true);
    expect(world.agentSolids(potId)).toHaveLength(potShapes);
    const shifted=relocated.clone(false);
    props.root.add(shifted);
    shifted.position.x-=.23;
    shifted.add(lid);
    const previousWorld=world.committedPose(lidId)!.root.p;
    tick();
    expect(world.committedPose(lidId)!.root.p[0]-previousWorld[0]).toBeCloseTo(-.23,8);
    props.root.attach(lid);
    tick();
    restart("hybrid");
    lid.visible=true;
    tick();
    expect(world.agentSolids(potId).length).toBe(potShapes+visibleSolids(lid).length);
  }, 18000);
}

test("ServiceContacts.supportsPlacement guards absent fixtures and reset purges tracked robot/staff agents", async () => {
  const controller = new CommissaryFleetController(), id = controller.robots[0]!.id;
  controller.setRobotArchetype(id, "optimus");
  const packet = controller.snapshot();
  packet.robots = packet.robots.filter((r) => r.id === id);
  const cad = new KitchenCadFleet();
  const shelf = new Mesh(new BoxGeometry(1.0, 0.04, 1.0));
  shelf.name = "fx_test_shelf";
  shelf.position.set(1.0, 0.80, -2.0);
  shelf.updateMatrixWorld(true);
  const room = new Group();
  room.add(shelf);
  const contacts = new ServiceContacts(room);
  const propMesh = new Mesh(new BoxGeometry(0.20, 0.10, 0.20));
  propMesh.name = "test-tray";
  propMesh.position.set(1.0, 0.8705, -2.0);
  propMesh.updateMatrixWorld(true);
  const rigSpec = parseStaffManifest(
    await Bun.file(new URL("../static/kitchen/staff/staff_rig_manifest.json", import.meta.url)).json(),
  );
  const crew = new (await import("./kitchen/kitchen_staff")).KitchenStaffCrew(rigSpec);
  crew.dispatch({
    staff_id: "chef-reset",
    preset: "p50",
    seq: 1,
    at: { x: 4.0, y: 4.0, yaw: 0 },
    goal: { x: 4.0, y: 4.0, yaw: 0 },
    activity: "prep",
  });
  const staffProposals = crew.propose(1 / 30);

  contacts.resolve(
    cad,
    packet,
    packet,
    staffProposals,
    () => cad.sync(packet.robots, id, null, false),
    [{ id: "test-tray", mesh: propMesh, holder: id }],
    new Map([[id, "test-tray"]]),
    1 / 30,
    [],
  );

  // Positive control: resting within 2 mm of the registered shelf returns true.
  expect(contacts.supportsPlacement("test-tray", id, "test-shelf", 0.002)).toBe(true);
  // Missing fixture names must return false cleanly instead of throwing "unknown fixture".
  expect(contacts.supportsPlacement("test-tray", id, "vessel:absent-vessel", 0.002)).toBe(false);
  expect(contacts.supportsPlacement("test-tray", id, "nonexistent-counter", 0.002)).toBe(false);
  expect(contacts.world.hasAgent(id)).toBe(true);
  expect(contacts.world.hasAgent("chef-reset")).toBe(true);
  expect(contacts["staffPresets"].has("chef-reset")).toBe(true);
  expect(contacts["nextGrips"].size).toBeGreaterThan(0);

  // Even if `last` was cleared (or did not contain every tracked agent), reset() must remove all of them.
  contacts.last = null;
  contacts.reset();
  expect(contacts.world.hasAgent(id)).toBe(false);
  expect(contacts.world.hasAgent("chef-reset")).toBe(false);
  expect(contacts.world.hasAgent("test-tray")).toBe(false);
  expect(contacts["bodyIdentity"].size).toBe(0);
  expect(contacts["staffPresets"].size).toBe(0);
  expect(contacts["nextGrips"].size).toBe(0);
});
